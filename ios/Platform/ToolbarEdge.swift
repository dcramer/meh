import SwiftUI
import UIKit

struct BarSide<Content: View>: View {
    @ViewBuilder let content: (HorizontalEdge?) -> Content

    var body: some View {
        if #available(iOS 27.1, *) {
            KnownBarSide(content: content)
        } else {
            content(nil)
        }
    }
}

@available(iOS 27.1, *)
private struct KnownBarSide<Content: View>: View {
    let content: (HorizontalEdge?) -> Content
    @Environment(\.toolbarVerticalEdge) private var edge

    var body: some View { content(edge) }
}

struct BarRoom: UIViewRepresentable {
    let edge: HorizontalEdge
    let width: CGFloat
    let heard: (CGRect) -> Void

    func makeUIView(context: Context) -> BarRoomView { BarRoomView(edge: edge, width: width) }

    func updateUIView(_ view: BarRoomView, context: Context) { view.heard = heard }
}

final class BarRoomView: UIView {
    var heard: ((CGRect) -> Void)?
    private let bar = Bar()

    init(edge: HorizontalEdge, width: CGFloat) {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        bar.translatesAutoresizingMaskIntoConstraints = false
        addSubview(bar)
        bar.moved = { [weak self] frame in
            DispatchQueue.main.async { self?.heard?(frame) }
        }
        guard #available(iOS 27.1, *) else { return }
        let side: NSDirectionalRectEdge = edge == .leading ? .leading : .trailing
        let room = layoutGuide(for: .bar(onEdge: side, extent: width))
        NSLayoutConstraint.activate([
            bar.leadingAnchor.constraint(equalTo: room.leadingAnchor),
            bar.trailingAnchor.constraint(equalTo: room.trailingAnchor),
            bar.topAnchor.constraint(equalTo: room.topAnchor),
            bar.bottomAnchor.constraint(equalTo: room.bottomAnchor),
        ])
    }

    required init?(coder: NSCoder) { nil }

    private final class Bar: UIView {
        var moved: ((CGRect) -> Void)?

        override var bounds: CGRect { didSet { tell() } }
        override var center: CGPoint { didSet { tell() } }
        private var told = CGRect.null

        private func tell() {
            guard frame != told, frame.height > 0 else { return }
            told = frame
            moved?(frame)
        }
    }
}
