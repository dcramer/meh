import SwiftUI
import UIKit

@MainActor
@Observable
final class RowMenu {
    var highlighted: String?
    @ObservationIgnored var frames: [String: CGRect] = [:]
    @ObservationIgnored var visible: Set<String> = []

    func row(at location: CGPoint, in sections: [SidebarSection]) -> SidebarRow? {
        sections.flatMap(\.rows).first { visible.contains($0.id) && frames[$0.id]?.contains(location) == true }
    }
}

struct RowMenuInteraction: UIViewRepresentable {
    let menu: RowMenu
    let drag: RowDrag
    let selectedThread: String?
    let gateway: Gateway
    let acts: Acts

    func makeUIView(context: Context) -> RowMenuView { RowMenuView(self) }

    func updateUIView(_ view: RowMenuView, context: Context) {
        (view.content, view.environment) = (self, context.environment)
    }
}

final class RowMenuView: UIView, UIContextMenuInteractionDelegate, UIGestureRecognizerDelegate {
    var content: RowMenuInteraction
    var environment = EnvironmentValues()
    private lazy var interaction = UIContextMenuInteraction(delegate: self)
    private lazy var pan = HeldPanRecognizer(target: self, action: #selector(dragRow))
    private weak var previewView: UIView?
    private weak var presented: UIContextMenuConfiguration?
    private var row: SidebarRow?

    init(_ content: RowMenuInteraction) {
        self.content = content
        super.init(frame: .zero)
        (pan.cancelsTouchesInView, pan.delegate) = (false, self)
    }

    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        interaction.view?.removeInteraction(interaction)
        pan.view?.removeGestureRecognizer(pan)
        content.menu.highlighted = nil
        content.drag.cancel()
        guard let window, let list = sequence(first: self as UIView, next: \.superview).first(where: { $0 is UIScrollView })
        else { return }
        list.addInteraction(interaction)
        window.addGestureRecognizer(pan)
    }

    func gestureRecognizer(_ recognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        touch.phase != .began && content.menu.highlighted != nil && row?.canDrag == true
    }

    func gestureRecognizer(
        _ recognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer
    ) -> Bool {
        true
    }

    @objc private func dragRow() {
        let finger = pan.location(in: self).y
        let isInList = interaction.view.map { $0.bounds.contains(pan.location(in: $0)) } ?? false
        switch pan.state {
        case .began:
            guard let id = row?.id else { return }
            previewView?.isHidden = true
            content.menu.highlighted = nil
            content.drag.begin(id, in: content.gateway.sections, at: convert(pan.start, from: window).y)
            content.drag.move(to: finger, isInList: isInList)
            interaction.dismissMenu()
        case .changed: content.drag.move(to: finger, isInList: isInList)
        case .ended: content.drag.drop(in: content.gateway)
        default: content.drag.cancel()
        }
    }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint
    ) -> UIContextMenuConfiguration? {
        guard content.drag.row == nil else { return nil }
        pan.start = interaction.location(in: window)
        row = content.menu.row(at: interaction.location(in: self), in: content.gateway.sections)
        guard let row, let menu = content.acts.menu(for: row.thread) else { return nil }
        return UIContextMenuConfiguration(actionProvider: { _ in menu })
    }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
        highlightPreviewForItemWithIdentifier identifier: any NSCopying
    ) -> UITargetedPreview? {
        (content.menu.highlighted, presented) = (interaction.menuAppearance == .compact ? nil : row?.id, configuration)
        return preview()
    }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, configuration: UIContextMenuConfiguration,
        dismissalPreviewForItemWithIdentifier identifier: any NSCopying
    ) -> UITargetedPreview? {
        preview()
    }

    func contextMenuInteraction(
        _ interaction: UIContextMenuInteraction, willEndFor configuration: UIContextMenuConfiguration,
        animator: (any UIContextMenuInteractionAnimating)?
    ) {
        let end = { if self.presented === configuration { self.content.menu.highlighted = nil } }
        if let animator { animator.addCompletion(end) } else { end() }
    }

    private func preview() -> UITargetedPreview? {
        guard let row, let frame = content.menu.frames[row.id] else { return nil }
        let label = RowLabel(row: row, isOpen: row.thread == content.selectedThread)
        let renderer = ImageRenderer(content: label.frame(width: frame.width).environment(\.self, environment))
        renderer.scale = environment.displayScale
        let view = content.drag.row == nil ? UIImageView(image: renderer.uiImage) : UIView()
        view.frame.size = frame.size
        previewView = view
        let parameters = UIPreviewParameters()
        parameters.backgroundColor = .clear
        let target = UIPreviewTarget(container: self, center: CGPoint(x: frame.midX, y: frame.midY))
        return UITargetedPreview(view: view, parameters: parameters, target: target)
    }
}

private final class HeldPanRecognizer: UIGestureRecognizer {
    var start = CGPoint.zero

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        let finger = location(in: view)
        if state != .possible {
            state = .changed
        } else if hypot(finger.x - start.x, finger.y - start.y) > 10 {
            state = .began
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        state = state == .possible ? .failed : .ended
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        state = state == .possible ? .failed : .cancelled
    }
}
