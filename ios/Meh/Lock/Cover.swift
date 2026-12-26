import SwiftUI
import UIKit

struct AppCover: UIViewRepresentable {
    let gateway: Gateway
    let lock: Lock
    let look: Look
    @Environment(\.textScale) private var scale

    func makeUIView(context: Context) -> CoverAnchor {
        CoverAnchor(gateway: gateway, lock: lock, look: look, scale: scale)
    }

    func updateUIView(_ view: CoverAnchor, context: Context) {
        (view.look, view.scale) = (look, scale)
        view.settle()
    }
}

final class CoverWindow: UIWindow {}

private enum CoverMode: Equatable {
    case none
    case blocked
    case locked
}

final class CoverAnchor: UIView {
    var look: Look
    var scale: TextScale
    private let gateway: Gateway
    private let lock: Lock
    private var cover: CoverWindow?
    private var mode: CoverMode = .none
    private var isLeaving = false

    init(gateway: Gateway, lock: Lock, look: Look, scale: TextScale) {
        self.gateway = gateway
        self.lock = lock
        self.look = look
        self.scale = scale
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(leaves), name: UIScene.willDeactivateNotification, object: nil)
        center.addObserver(self, selector: #selector(isGone), name: UIScene.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(isBack), name: UIScene.didActivateNotification, object: nil)
    }

    required init?(coder: NSCoder) { nil }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { takeAway() } else { settle() }
    }

    private func desiredMode() -> CoverMode {
        if lock.isUp || (isLeaving && lock.isOn && !Platform.isMac) { return .locked }
        if gateway.isBlocked { return .blocked }
        return .none
    }

    func settle() {
        let next = desiredMode()
        guard next != .none else { return takeAway() }
        guard let scene = window?.windowScene else { return }
        let content = CoverContent(mode: next, gateway: gateway, lock: lock, look: look, scale: scale)
        if let shown = cover?.rootViewController as? UIHostingController<CoverContent> {
            cover?.overrideUserInterfaceStyle = look.isDark ? .dark : .light
            shown.rootView = content
            if mode != next {
                window?.endEditing(true)
                Keyboard.dismiss()
                cover?.makeKeyAndVisible()
                window?.accessibilityElementsHidden = true
                mode = next
            }
            return
        }
        window?.endEditing(true)
        Keyboard.dismiss()
        let new = CoverWindow(windowScene: scene)
        new.windowLevel = .alert + 1
        new.overrideUserInterfaceStyle = look.isDark ? .dark : .light
        new.rootViewController = UIHostingController(rootView: content)
        new.rootViewController?.view.accessibilityViewIsModal = true
        new.makeKeyAndVisible()
        cover = new
        mode = next
        window?.accessibilityElementsHidden = true
    }

    private func takeAway() {
        guard let cover else { return }
        cover.isHidden = true
        self.cover = nil
        mode = .none
        window?.accessibilityElementsHidden = false
        window?.makeKey()
        window?.endEditing(true)
        window?.rootViewController?.view.setNeedsLayout()
    }

    @objc private func leaves(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = !lock.isChecking
        settle()
    }

    @objc private func isGone(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = true
        settle()
    }

    @objc private func isBack(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = false
        settle()
    }
}

private struct CoverContent: View {
    let mode: CoverMode
    let gateway: Gateway
    let lock: Lock
    let look: Look
    let scale: TextScale

    var body: some View {
        Group {
            switch mode {
            case .locked:
                LockedScreen(lock: lock, look: look, scale: scale)
            case .blocked:
                BlockedScreen(gateway: gateway, look: look, scale: scale)
            case .none:
                look.ink.ignoresSafeArea()
            }
        }
    }
}
