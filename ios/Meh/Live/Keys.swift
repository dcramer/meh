import UIKit

typealias Input = [String: Any]

final class Keys: UITextView, UITextViewDelegate {
    private static let named = [
        "\t": "Tab", UIKeyCommand.inputEscape: "Escape", UIKeyCommand.inputDelete: "Delete",
        UIKeyCommand.inputUpArrow: "ArrowUp", UIKeyCommand.inputDownArrow: "ArrowDown",
        UIKeyCommand.inputLeftArrow: "ArrowLeft", UIKeyCommand.inputRightArrow: "ArrowRight",
        UIKeyCommand.inputHome: "Home", UIKeyCommand.inputEnd: "End",
        UIKeyCommand.inputPageUp: "PageUp", UIKeyCommand.inputPageDown: "PageDown",
        "a": "a", "z": "z",
    ]
    private static let held: [UIKeyModifierFlags] = [[], .shift, .alternate, .command, [.shift, .alternate], [.shift, .command]]

    var does: (Input) -> Void = { _ in }
    var turned: (Bool) -> Void = { _ in }

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 1, height: 1), textContainer: nil)
        alpha = 0
        delegate = self
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        autocapitalizationType = .none
        autocorrectionType = .no
        spellCheckingType = .no
        smartQuotesType = .no
        smartDashesType = .no
        smartInsertDeleteType = .no
        inlinePredictionType = .no
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("it's only made in code") }

    override var hasText: Bool { true }

    override func deleteBackward() {
        text.isEmpty ? press("Backspace") : super.deleteBackward()
    }

    func textViewDidBeginEditing(_: UITextView) { turned(true) }
    func textViewDidEndEditing(_: UITextView) { turned(false) }

    func textViewDidChange(_: UITextView) {
        guard markedTextRange == nil, let typed = text, !typed.isEmpty else { return }
        text = ""
        switch typed {
        case "\n": press("Enter", typing: "\r")
        case "\t": press("Tab")
        default: does(["do": "text", "text": typed])
        }
    }

    private func press(_ key: String, typing text: String? = nil, held: UIKeyModifierFlags = []) {
        var input: Input = [
            "do": "key", "key": key,
            "held": [
                "alt": held.contains(.alternate), "ctrl": held.contains(.control),
                "meta": held.contains(.command), "shift": held.contains(.shift),
            ],
        ]
        input["text"] = text
        does(input)
    }

    override var keyCommands: [UIKeyCommand]? {
        Self.named.keys.flatMap { input in
            Self.held.filter { input.first?.isLetter != true || $0.contains(.command) }.map { held in
                let command = UIKeyCommand(input: input, modifierFlags: held, action: #selector(pressed))
                command.wantsPriorityOverSystemBehavior = true
                return command
            }
        }
    }

    @objc private func pressed(_ command: UIKeyCommand) {
        guard let key = command.input.flatMap({ Self.named[$0] }) else { return }
        press(key, held: command.modifierFlags)
    }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        switch action {
        case #selector(copy(_:)), #selector(cut(_:)): true
        case #selector(paste(_:)): UIPasteboard.general.hasStrings
        default: super.canPerformAction(action, withSender: sender)
        }
    }

    override func copy(_: Any?) { does(["do": "copy"]) }
    override func cut(_: Any?) { does(["do": "copy", "cut": true]) }
    override func paste(_: Any?) {
        if let text = UIPasteboard.general.string { does(["do": "text", "text": text]) }
    }
}
