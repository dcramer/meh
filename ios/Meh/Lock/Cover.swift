import SwiftUI
import UIKit

struct LockCover: UIViewRepresentable {
    let lock: Lock
    let look: Look
    @Environment(\.textScale) private var scale

    func makeUIView(context: Context) -> CoverAnchor { CoverAnchor(lock: lock, look: look, scale: scale) }

    func updateUIView(_ view: CoverAnchor, context: Context) {
        (view.look, view.scale) = (look, scale)
        view.settle(isUp: lock.isUp)
    }
}

final class CoverWindow: UIWindow {}

final class CoverAnchor: UIView {
    var look: Look
    var scale: TextScale
    private let lock: Lock
    private var cover: CoverWindow?
    private var isLeaving = false

    init(lock: Lock, look: Look, scale: TextScale) {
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
        if window == nil { takeAway() } else { settle(isUp: lock.isUp) }
    }

    func settle(isUp: Bool) {
        let covers = isUp || (isLeaving && lock.isOn && !Platform.isMac)
        guard covers else { return takeAway() }
        guard let scene = window?.windowScene else { return }
        let screen = LockedScreen(lock: lock, look: look, scale: scale)
        if let shown = cover?.rootViewController as? UIHostingController<LockedScreen> {
            shown.rootView = screen
            return
        }
        window?.endEditing(true)
        Keyboard.dismiss()
        let new = CoverWindow(windowScene: scene)
        new.windowLevel = .alert + 1
        new.overrideUserInterfaceStyle = look.isDark ? .dark : .light
        new.rootViewController = UIHostingController(rootView: screen)
        new.rootViewController?.view.accessibilityViewIsModal = true
        new.makeKeyAndVisible()
        cover = new
        window?.accessibilityElementsHidden = true
    }

    private func takeAway() {
        guard let cover else { return }
        cover.isHidden = true
        self.cover = nil
        window?.accessibilityElementsHidden = false
        window?.makeKey()
        window?.endEditing(true)
        window?.rootViewController?.view.setNeedsLayout()
    }

    @objc private func leaves(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = !lock.isChecking
        settle(isUp: lock.isUp)
    }

    @objc private func isGone(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = true
        settle(isUp: lock.isUp)
    }

    @objc private func isBack(_ note: Notification) {
        guard note.object as? UIScene === window?.windowScene else { return }
        isLeaving = false
        settle(isUp: lock.isUp)
    }
}
