import SwiftUI

struct MenuKeys: View {
    let isOpen: Bool
    let isShown: Bool
    let back: () -> Void

    var body: some View {
        ZStack {
            Keeper(isOpen: isOpen, isShown: isShown).frame(width: 0, height: 0)
            if isOpen { escape }
        }
        .accessibilityHidden(true)
    }

    private var escape: some View {
        Button("", action: back)
            .keyboardShortcut(.cancelAction)
            .opacity(0)
            .allowsHitTesting(false)
    }
}

private struct Keeper: UIViewRepresentable {
    let isOpen: Bool
    let isShown: Bool

    func makeUIView(context: Context) -> FocusKeeper { FocusKeeper() }

    func updateUIView(_ view: FocusKeeper, context: Context) { view.settle(isOpen: isOpen, isShown: isShown) }
}

private final class FocusKeeper: UIView {
    private weak var before: UIView?
    private var isOpen = false
    private var isShown = false

    init() {
        super.init(frame: .zero)
        NotificationCenter.default.addObserver(
            self, selector: #selector(isKey), name: UIWindow.didBecomeKeyNotification, object: nil)
    }

    required init?(coder: NSCoder) { nil }

    private var isCovered: Bool {
        guard let over = window?.rootViewController?.presentedViewController else { return false }
        return !over.isBeingDismissed
    }

    override var canBecomeFirstResponder: Bool { true }

    override var keyCommands: [UIKeyCommand]? {
        guard isShown else { return nil }
        return [UIKeyModifierFlags(), .shift].map { held in
            let command = UIKeyCommand(input: "\t", modifierFlags: held, action: #selector(stay))
            command.wantsPriorityOverSystemBehavior = true
            return command
        }
    }

    func settle(isOpen: Bool, isShown: Bool) {
        let (shows, closes) = (isShown && !self.isShown, self.isOpen && !isOpen)
        (self.isOpen, self.isShown) = (isOpen, isShown)
        if shows { Task { take() } }
        if closes { Task { giveBack() } }
    }

    private func take() {
        guard isShown, Keyboard.isHardware, !isFirstResponder, !isCovered else { return }
        if before == nil { before = window?.focused }
        becomeFirstResponder()
    }

    private func giveBack() {
        guard !isOpen else { return }
        if isFirstResponder {
            if before?.window == nil || before?.becomeFirstResponder() != true { resignFirstResponder() }
        }
        before = nil
    }

    @objc private func isKey(_ note: Notification) {
        guard note.object as? UIWindow === window else { return }
        Task { take() }
    }

    @objc private func stay() {}
}

private extension UIView {
    var focused: UIView? {
        if isFirstResponder { return self }
        for view in subviews {
            if let its = view.focused { return its }
        }
        return nil
    }
}
