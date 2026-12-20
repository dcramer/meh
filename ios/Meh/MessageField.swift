import MehPhone
import SwiftUI

struct MessageField: View {
    let draft: String
    let prompt: String
    let lines: ClosedRange<Int>
    let skills: SkillPicker
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        Writing(
            words: gateway.drafts[draft, default: ""], prompt: prompt, lines: lines, look: look, skills: skills,
            type: { gateway.type($0, in: draft) },
            attach: { copied in gateway.attach(to: draft) { copied.map { Attached.picture($0) } } }
        )
        .id(draft)
    }
}

private struct Writing: UIViewRepresentable {
    let words: String
    let prompt: String
    let lines: ClosedRange<Int>
    let look: Look
    let skills: SkillPicker
    let type: (String) -> Void
    let attach: ([UIImage]) -> Void

    func makeCoordinator() -> Writer { Writer(skills: skills) }

    func makeUIView(context: Context) -> WritingView {
        let view = WritingView()
        view.delegate = context.coordinator
        (view.skills, skills.field) = (skills, view)
        return view
    }

    func updateUIView(_ view: WritingView, context: Context) {
        (context.coordinator.type, view.attach) = (type, attach)
        view.paint(look)
        view.prompt = prompt
        guard view.text != words else { return }
        view.text = words
        view.scrollRangeToVisible(view.selectedRange)
        let writer = context.coordinator
        Task { writer.sayCursor(in: view) }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView view: WritingView, context: Context) -> CGSize? {
        guard let width = proposal.width, width > 0, width.isFinite else { return nil }
        let line = view.lineHeight
        let wanted = view.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        let most = (line * CGFloat(lines.upperBound)).rounded(.up)
        view.isScrollEnabled = wanted > most
        return CGSize(width: width, height: min(max(wanted, (line * CGFloat(lines.lowerBound)).rounded(.up)), most))
    }
}

private final class WritingView: UITextView {
    private static let face = UIFont(name: "Geist-Regular", size: Size.body) ?? .systemFont(ofSize: Size.body)
    private let asking = UILabel()
    var attach: ([UIImage]) -> Void = { _ in }
    weak var skills: SkillPicker?

    var prompt = "" {
        didSet { asking.text = prompt }
    }
    override var text: String! {
        didSet { wordsChanged() }
    }
    var lineHeight: CGFloat { Self.face.lineHeight }

    init() {
        super.init(frame: .zero, textContainer: nil)
        font = Self.face
        backgroundColor = .clear
        textContainerInset = .zero
        textContainer.lineFragmentPadding = 0
        isScrollEnabled = false
        setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        accessibilityIdentifier = "Message"
        accessibilityLabel = "Message"
        asking.font = Self.face
        asking.isAccessibilityElement = false
        addSubview(asking)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("it's only made in code") }

    override var accessibilityValue: String? {
        get { text.isEmpty ? prompt : text }
        set { super.accessibilityValue = newValue }
    }

    private var hasOnlyPictures: Bool { UIPasteboard.general.hasImages && !UIPasteboard.general.hasStrings }

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)), hasOnlyPictures { return true }
        return super.canPerformAction(action, withSender: sender)
    }

    override func paste(_ sender: Any?) {
        guard hasOnlyPictures else { return super.paste(sender) }
        attach(UIPasteboard.general.images ?? [])
    }

    override var keyCommands: [UIKeyCommand]? {
        guard let skills else { return super.keyCommands }
        return skills.keys.map { key in
            let command = UIKeyCommand(input: key.input, modifierFlags: [], action: #selector(pressed))
            command.wantsPriorityOverSystemBehavior = true
            return command
        } + (super.keyCommands ?? [])
    }

    @objc private func pressed(_ command: UIKeyCommand) {
        guard let key = SkillKey.allCases.first(where: { $0.input == command.input }) else { return }
        skills?.press(key)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        asking.frame = CGRect(x: 0, y: 0, width: bounds.width, height: lineHeight.rounded(.up))
    }

    func paint(_ look: Look) {
        textColor = UIColor(look.text)
        tintColor = UIColor(look.text)
        asking.textColor = UIColor(look.quiet)
    }

    func wordsChanged() {
        asking.isHidden = !text.isEmpty
        invalidateIntrinsicContentSize()
    }
}

@MainActor
private final class Writer: NSObject, UITextViewDelegate {
    private struct Edit: Decodable {
        let start: Int
        let end: Int
        let insert: String
    }

    let skills: SkillPicker
    var type: (String) -> Void = { _ in }

    init(skills: SkillPicker) { self.skills = skills }

    func textView(_ view: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
        guard text == "\n",
            view.markedTextRange == nil,
            let full = view.text,
            let selected = Range(range, in: full),
            let edit = Self.newline(in: full, selected: selected),
            let from = full.utf8.index(full.startIndex, offsetBy: edit.start, limitedBy: full.endIndex),
            let to = full.utf8.index(full.startIndex, offsetBy: edit.end, limitedBy: full.endIndex)
        else { return true }
        let replace = NSRange(from..<to, in: full)
        guard let start = view.position(from: view.beginningOfDocument, offset: replace.location),
            let end = view.position(from: start, offset: replace.length),
            let textRange = view.textRange(from: start, to: end)
        else { return true }
        view.replace(textRange, withText: edit.insert)
        view.scrollRangeToVisible(view.selectedRange)
        return false
    }

    private static func newline(in text: String, selected: Range<String.Index>) -> Edit? {
        let asked: [String: Any] = [
            "text": text,
            "start": text.utf8.distance(from: text.startIndex, to: selected.lowerBound),
            "end": text.utf8.distance(from: text.startIndex, to: selected.upperBound),
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: asked),
            let json = String(data: data, encoding: .utf8)
        else { return nil }
        var answer = ""
        withUnsafeMutablePointer(to: &answer) { pointer in
            meh_phone_newline(
                json,
                { context, said in
                    guard let context, let said else { return }
                    context.assumingMemoryBound(to: String.self).pointee = String(cString: said)
                }, pointer)
        }
        guard !answer.isEmpty else { return nil }
        return try? JSONDecoder().decode(Edit.self, from: Data(answer.utf8))
    }

    func textViewDidChange(_ view: UITextView) {
        (view as? WritingView)?.wordsChanged()
        type(view.text)
        sayCursor(in: view)
    }

    func textViewDidChangeSelection(_ view: UITextView) { sayCursor(in: view) }

    func textViewDidBeginEditing(_ view: UITextView) {
        skills.isTyping = true
        sayCursor(in: view)
    }

    func textViewDidEndEditing(_ view: UITextView) { skills.isTyping = false }

    func sayCursor(in view: UITextView) {
        let text: String = view.text
        let at = Range(view.selectedRange, in: text).flatMap { $0.isEmpty ? $0.lowerBound : nil }
        let cursor = at.map { text.utf8.distance(from: text.startIndex, to: $0) }
        if skills.cursor != cursor { skills.cursor = cursor }
    }
}
