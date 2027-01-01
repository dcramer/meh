import CoreText
import MehPhone
import SwiftUI

struct MessageField: View {
    static func line(at scale: TextScale) -> CGFloat { Lettering.reading.uiFont(at: scale).lineHeight.rounded(.up) }

    let draft: String
    let prompt: String
    let most: Int?
    let skills: SkillPicker
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    var body: some View {
        Writing(
            words: gateway.drafts[draft, default: ""],
            cursorAtStart: gateway.draftCursorAtStart[draft, default: 0],
            prompt: prompt, most: most, look: look, scale: scale, skills: skills,
            type: { gateway.type($0, in: draft) },
            attach: { gateway.attach($0, to: draft) { Brought.picture($0) } },
            clearedCursorAtStart: { gateway.draftCursorAtStart.removeValue(forKey: draft) }
        )
        .id(draft)
        .padding(.leading, -WritingView.pillEdge)
    }
}

extension MessageField {
    static func withMentionNames(_ words: String, color: Color) -> AttributedString {
        let text = words as NSString
        var shown = AttributedString()
        var from = 0
        for item in WritingView.parseMarkers(in: words) {
            guard case .mention(let label) = item.kind else { continue }
            let before = NSRange(location: from, length: item.marker.location - from)
            shown += AttributedString(text.substring(with: before))
            var name = AttributedString(label)
            name.foregroundColor = color
            shown += name
            from = item.marker.upperBound
        }
        return shown + AttributedString(text.substring(from: from))
    }
}

private struct Writing: UIViewRepresentable {
    let words: String
    let cursorAtStart: Int
    let prompt: String
    let most: Int?
    let look: Look
    let scale: TextScale
    let skills: SkillPicker
    let type: (String) -> Void
    let attach: ([UIImage]) -> Void
    let clearedCursorAtStart: () -> Void

    func makeCoordinator() -> Writer { Writer(skills: skills) }

    func makeUIView(context: Context) -> WritingView {
        let view = WritingView(scale: scale)
        view.delegate = context.coordinator
        (view.skills, skills.field) = (skills, view)
        return view
    }

    func updateUIView(_ view: WritingView, context: Context) {
        (context.coordinator.type, view.attach) = (type, attach)
        view.scale = scale
        view.paint(look)
        view.prompt = prompt
        if cursorAtStart > 0 {
            if view.text != words { view.text = words }
            view.selectedRange = NSRange(location: 0, length: 0)
            view.setContentOffset(.zero, animated: false)
            let writer = context.coordinator
            let clear = clearedCursorAtStart
            Task { @MainActor in
                clear()
                writer.sayCursor(in: view)
            }
            return
        }
        guard view.text != words else { return }
        view.text = words
        view.scrollRangeToVisible(view.selectedRange)
        let writer = context.coordinator
        Task { writer.sayCursor(in: view) }
    }

    static func dismantleUIView(_ view: WritingView, coordinator: Writer) {
        if view.isFirstResponder { view.resignFirstResponder() }
        if view.skills?.field === view { view.skills?.field = nil }
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView view: WritingView, context: Context) -> CGSize? {
        guard let width = proposal.width, width > 0, width.isFinite else { return nil }
        let line = view.lineHeight.rounded(.up)
        let limit = most.map { (view.lineHeight * CGFloat($0)).rounded(.up) } ?? .infinity
        let room = max(min(limit, proposal.height ?? .infinity), line)
        return CGSize(width: width, height: min(max(view.wantedHeight(in: width), line), room))
    }
}

private final class WritingView: UITextView {
    fileprivate enum MarkerKind {
        case bullet
        case ordered(String)
        case task(checked: Bool)
        case mention(label: String)
    }

    private struct Mention {
        let whole: NSRange
        let label: NSRange
        var hidden: NSRange { NSRange(location: label.upperBound, length: whole.upperBound - label.upperBound) }
    }

    static let pillEdge: CGFloat = 5

    private struct StyledMarker {
        let line: NSRange
        let marker: NSRange
        let kind: MarkerKind
        let style: NSParagraphStyle
    }

    private struct WireMarker: Decodable {
        let line_start: Int
        let line_end: Int
        let marker_start: Int
        let marker_end: Int
        let kind: String
        let label: String
    }

    var scale: TextScale {
        didSet { if scale != oldValue { scaleChanged() } }
    }
    private var face: UIFont
    private var tabularFace: UIFont
    private var pillFace: UIFont

    private let asking = UILabel()
    private let pillLayer = CAShapeLayer()
    private let fillLayer = CAShapeLayer()
    private let strokeLayer = CAShapeLayer()
    private let checkLayer = CAShapeLayer()
    private var markers: [StyledMarker] = []
    private var mentions: [Mention] = []
    private var styledText = ""
    private var lastSelected = NSRange(location: 0, length: 0)
    private var hasPainted = false
    private var textInk = UIColor.label
    private var quietInk = UIColor.secondaryLabel
    private var groundInk = UIColor.systemBackground
    private var pillInk = UIColor.secondarySystemFill
    var attach: ([UIImage]) -> Void = { _ in }
    weak var skills: SkillPicker?
    private var measured: [CGFloat: CGFloat] = [:]

    var prompt = "" {
        didSet { asking.text = prompt }
    }
    override var text: String! {
        didSet { wordsChanged() }
    }
    var lineHeight: CGFloat { face.lineHeight }

    init(scale: TextScale) {
        self.scale = scale
        (face, tabularFace, pillFace) = Self.faces(at: scale)
        super.init(frame: .zero, textContainer: nil)
        font = face
        backgroundColor = .clear
        textContainerInset = UIEdgeInsets(top: 0, left: Self.pillEdge, bottom: 0, right: 0)
        textContainer.lineFragmentPadding = 0
        isScrollEnabled = false
        keyboardDismissMode = .interactive
        setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        accessibilityIdentifier = "Message"
        accessibilityLabel = "Message"
        asking.font = face
        asking.isAccessibilityElement = false
        addSubview(asking)
        configureMarkerLayers()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("it's only made in code") }

    private static func faces(at scale: TextScale) -> (UIFont, UIFont, UIFont) {
        (
            Lettering.reading.uiFont(at: scale), Lettering.reading.monospacedDigit().uiFont(at: scale),
            Lettering.control.uiFont(at: scale)
        )
    }

    private func scaleChanged() {
        (face, tabularFace, pillFace) = Self.faces(at: scale)
        asking.font = face
        wordsChanged()
    }

    private func configureMarkerLayers() {
        let instant: [String: any CAAction] = [
            "path": NSNull(),
            "fillColor": NSNull(),
            "strokeColor": NSNull(),
        ]
        pillLayer.actions = instant
        pillLayer.zPosition = -1
        fillLayer.actions = instant
        fillLayer.zPosition = 1
        strokeLayer.actions = instant
        strokeLayer.fillColor = nil
        strokeLayer.lineWidth = 1
        strokeLayer.zPosition = 1
        checkLayer.actions = instant
        checkLayer.fillColor = nil
        checkLayer.lineWidth = 1.5
        checkLayer.lineCap = .round
        checkLayer.lineJoin = .round
        checkLayer.zPosition = 2
        layer.insertSublayer(pillLayer, at: 0)
        layer.addSublayer(fillLayer)
        layer.addSublayer(strokeLayer)
        layer.addSublayer(checkLayer)
    }

    override var accessibilityValue: String? {
        get {
            guard !text.isEmpty else { return prompt }
            guard styledText == text else { return text }
            let shown = NSMutableString(string: text)
            for mention in mentions.reversed() { shown.deleteCharacters(in: mention.hidden) }
            return shown as String
        }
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

    func wantedHeight(in width: CGFloat) -> CGFloat {
        if let height = measured[width] { return height }
        let height = sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        measured[width] = height
        return height
    }

    override func willMove(toWindow newWindow: UIWindow?) {
        if newWindow == nil, isFirstResponder { resignFirstResponder() }
        super.willMove(toWindow: newWindow)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { skills?.isThere(self) }
    }

    override func layoutSubviews() {
        let overflows = bounds.width > 0 && wantedHeight(in: bounds.width) > bounds.height + 0.1
        let startsToScroll = overflows && !isScrollEnabled
        if isScrollEnabled != overflows { isScrollEnabled = overflows }
        super.layoutSubviews()
        if startsToScroll { scrollRangeToVisible(selectedRange) }
        asking.frame = CGRect(
            x: Self.pillEdge, y: 0, width: bounds.width - Self.pillEdge, height: lineHeight.rounded(.up))
        updateMarkerLayers()
    }

    func paint(_ look: Look) {
        let nextText = UIColor(look.text)
        let nextQuiet = UIColor(look.quiet)
        let nextGround = UIColor(look.composer)
        let nextPill = UIColor(look.pick)
        if hasPainted, textInk == nextText, quietInk == nextQuiet, groundInk == nextGround, pillInk == nextPill {
            return
        }
        hasPainted = true
        textInk = nextText
        quietInk = nextQuiet
        groundInk = nextGround
        pillInk = nextPill
        textColor = nextText
        tintColor = nextText
        asking.textColor = nextQuiet
        pillLayer.fillColor = nextPill.cgColor
        fillLayer.fillColor = nextQuiet.cgColor
        strokeLayer.strokeColor = nextQuiet.cgColor
        checkLayer.strokeColor = nextGround.cgColor
        styleLists()
    }

    func wordsChanged() {
        measured = [:]
        asking.isHidden = !text.isEmpty
        styleLists()
        invalidateIntrinsicContentSize()
    }

    func markerEnding(at location: Int) -> NSRange? {
        markers.first(where: { $0.marker.upperBound == location })?.marker
    }

    func withWholeMentions(_ range: NSRange) -> NSRange {
        if styledText != text { styleLists() }
        return mentions.filter { NSIntersectionRange($0.whole, range).length > 0 }
            .reduce(range) { NSUnionRange($0, $1.whole) }
    }

    func keepSelectionOutsideMentions() {
        let selected = selectedRange
        guard markedTextRange == nil, styledText == text else {
            lastSelected = selected
            return
        }
        func outside(_ at: Int, was: Int?, edge: (Mention) -> Int) -> Int {
            guard let mention = mentions.first(where: { at > $0.whole.location && at < $0.whole.upperBound })
            else { return at }
            let (start, end) = (mention.whole.location, mention.whole.upperBound)
            if was == start { return end }
            if was == end { return start }
            return edge(mention)
        }
        let start: Int
        let end: Int
        if selected.length == 0 {
            start = outside(selected.location, was: lastSelected.upperBound) {
                selected.location - $0.whole.location <= $0.label.length / 2 ? $0.whole.location : $0.whole.upperBound
            }
            end = start
        } else {
            let keepsEnd = selected.upperBound == lastSelected.upperBound
            let keepsStart = selected.location == lastSelected.location
            start = outside(selected.location, was: keepsEnd ? lastSelected.location : nil) { $0.whole.location }
            end = outside(selected.upperBound, was: keepsStart ? lastSelected.upperBound : nil) { $0.whole.upperBound }
        }
        let kept = NSRange(location: min(start, end), length: abs(end - start))
        lastSelected = kept
        if kept != selected { selectedRange = kept }
    }

    override func caretRect(for position: UITextPosition) -> CGRect {
        let rect = super.caretRect(for: position)
        let at = offset(from: beginningOfDocument, to: position)
        guard let mention = mentions.first(where: { $0.whole.upperBound == at }),
            let label = textRange(of: mention.label),
            let line = selectionRects(for: label).last(where: { $0.rect.width > 0 })?.rect
        else { return rect }
        let x = min(line.maxX + Self.pillEdge, bounds.width - rect.width)
        return CGRect(x: x, y: line.minY, width: rect.width, height: line.height)
    }

    private func textRange(of range: NSRange) -> UITextRange? {
        guard let start = position(from: beginningOfDocument, offset: range.location),
            let end = position(from: start, offset: range.length)
        else { return nil }
        return textRange(from: start, to: end)
    }

    func syncTypingAttributes() {
        let cursor = selectedRange.location
        let style = markers.first(where: {
            cursor >= $0.line.location && cursor <= $0.line.upperBound
        })?.style ?? NSParagraphStyle.default
        typingAttributes = [
            .font: face,
            .foregroundColor: textInk,
            .paragraphStyle: style,
        ]
    }

    private func styleLists() {
        guard markedTextRange == nil else { return }
        let full = text ?? ""
        let nsText = full as NSString
        let whole = NSRange(location: 0, length: textStorage.length)
        let parsed = Self.parseMarkers(in: full)
        let spaceWidth = (" " as NSString).size(withAttributes: [.font: face]).width
        var styled: [StyledMarker] = []
        styled.reserveCapacity(parsed.count)
        var mentioned: [Mention] = []

        textStorage.beginEditing()
        if whole.length > 0 {
            textStorage.addAttributes(
                [
                    .font: face,
                    .foregroundColor: textInk,
                    .paragraphStyle: NSParagraphStyle.default,
                ],
                range: whole
            )
            textStorage.removeAttribute(.kern, range: whole)
        }

        for item in parsed {
            guard item.line.upperBound <= whole.length,
                item.marker.upperBound <= whole.length,
                item.marker.length > 0
            else { continue }
            if case .mention = item.kind {
                let hidden = nsText.range(of: " [", options: .backwards, range: item.marker)
                guard hidden.location != NSNotFound else { continue }
                let shown = NSRange(
                    location: item.marker.location, length: hidden.location - item.marker.location)
                let mention = Mention(whole: item.marker, label: shown)
                stylePill(mention, startsLine: item.line.location == item.marker.location, line: item.line)
                mentioned.append(mention)
                continue
            }
            let indentRange = NSRange(location: item.line.location, length: item.marker.location - item.line.location)
            let indentWidth = indentRange.length > 0
                ? (nsText.substring(with: indentRange) as NSString).size(withAttributes: [.font: face]).width
                : 0
            let rawMarker = nsText.substring(with: item.marker)
            let endsWithSpace = rawMarker.hasSuffix(" ")
            let lastChar = NSRange(location: item.marker.upperBound - 1, length: 1)
            let style = NSMutableParagraphStyle()

            switch item.kind {
            case .bullet:
                let leftPad: CGFloat = 8
                let advance: CGFloat = 14
                let rawWidth = (rawMarker as NSString).size(withAttributes: [.font: face]).width
                style.firstLineHeadIndent = leftPad
                style.headIndent = indentWidth + leftPad + advance
                textStorage.addAttribute(.paragraphStyle, value: style, range: item.line)
                textStorage.addAttribute(.foregroundColor, value: UIColor.clear, range: item.marker)
                if endsWithSpace {
                    textStorage.addAttribute(.kern, value: advance - rawWidth, range: lastChar)
                }
            case .ordered(let label):
                let leftPad: CGFloat = 6
                let minLabelWidth: CGFloat = 12
                let rightPad: CGFloat = 6
                let labelWidth = (label as NSString).size(withAttributes: [.font: tabularFace]).width
                let labelSlot = max(labelWidth, minLabelWidth)
                style.firstLineHeadIndent = leftPad + max(0, labelSlot - labelWidth)
                style.headIndent = indentWidth + leftPad + labelSlot + rightPad
                textStorage.addAttribute(.paragraphStyle, value: style, range: item.line)
                let labelRange = endsWithSpace
                    ? NSRange(location: item.marker.location, length: item.marker.length - 1)
                    : item.marker
                textStorage.addAttributes(
                    [.font: tabularFace, .foregroundColor: quietInk],
                    range: labelRange
                )
                if endsWithSpace {
                    textStorage.addAttribute(.kern, value: rightPad - spaceWidth, range: lastChar)
                }
            case .task:
                let leftPad: CGFloat = 6
                let advance: CGFloat = 20
                let rawWidth = (rawMarker as NSString).size(withAttributes: [.font: face]).width
                style.firstLineHeadIndent = leftPad
                style.headIndent = indentWidth + leftPad + advance
                textStorage.addAttribute(.paragraphStyle, value: style, range: item.line)
                textStorage.addAttribute(.foregroundColor, value: UIColor.clear, range: item.marker)
                if endsWithSpace {
                    let delta = advance - rawWidth
                    if delta < 0 {
                        textStorage.addAttribute(.kern, value: delta / CGFloat(item.marker.length), range: item.marker)
                    } else {
                        textStorage.addAttribute(.kern, value: delta, range: lastChar)
                    }
                }
            case .mention:
                continue
            }

            styled.append(StyledMarker(line: item.line, marker: item.marker, kind: item.kind, style: style))
        }
        textStorage.endEditing()

        markers = styled
        mentions = mentioned
        styledText = full
        syncTypingAttributes()
        setNeedsLayout()
        updateMarkerLayers()
    }

    private func stylePill(_ mention: Mention, startsLine: Bool, line: NSRange) {
        textStorage.addAttribute(.font, value: pillFace, range: mention.label)
        textStorage.addAttributes(
            [.font: UIFont.systemFont(ofSize: 0.01), .foregroundColor: UIColor.clear], range: mention.hidden)
        textStorage.addAttribute(
            .kern, value: Self.pillEdge, range: NSRange(location: mention.hidden.location, length: 1))
        if startsLine {
            let style = NSMutableParagraphStyle()
            style.firstLineHeadIndent = Self.pillEdge
            textStorage.addAttribute(.paragraphStyle, value: style, range: line)
        } else {
            let before = mention.whole.location - 1
            let kern = textStorage.attribute(.kern, at: before, effectiveRange: nil) as? CGFloat ?? 0
            textStorage.addAttribute(
                .kern, value: kern + Self.pillEdge, range: NSRange(location: before, length: 1))
        }
    }

    private func updateMarkerLayers() {
        let pills = UIBezierPath()
        for mention in mentions {
            guard let label = textRange(of: mention.label) else { continue }
            let lines = selectionRects(for: label).map(\.rect).filter { $0.width > 0 }
            let words = textStorage.attributedSubstring(from: mention.label).size().width
            for line in lines {
                let start = lines.count == 1 ? line.maxX - words : line.minX
                let left = max(start - Self.pillEdge, 0)
                let right = min(line.maxX + Self.pillEdge, bounds.width)
                let height = min(line.height, lineHeight)
                let pill = CGRect(x: left, y: line.midY - height / 2, width: right - left, height: height)
                pills.append(UIBezierPath(roundedRect: pill, cornerRadius: Rounded.small))
            }
        }
        pillLayer.path = pills.cgPath
        let fills = UIBezierPath()
        let strokes = UIBezierPath()
        let checks = UIBezierPath()
        for item in markers {
            guard let start = position(from: beginningOfDocument, offset: item.marker.location) else { continue }
            let rect = caretRect(for: start)
            guard !rect.isNull, !rect.isInfinite, rect.height > 0 else { continue }
            switch item.kind {
            case .bullet:
                let dot: CGFloat = 5
                let circle = CGRect(x: rect.origin.x, y: rect.midY - dot / 2, width: dot, height: dot)
                fills.append(UIBezierPath(ovalIn: circle))
            case .task(let checked):
                let side: CGFloat = 13
                let box = CGRect(x: rect.origin.x, y: rect.midY - side / 2, width: side, height: side)
                if checked {
                    fills.append(UIBezierPath(roundedRect: box, cornerRadius: 3))
                    let tick = UIBezierPath()
                    tick.move(to: CGPoint(x: box.minX + 3, y: box.midY))
                    tick.addLine(to: CGPoint(x: box.minX + 5.5, y: box.maxY - 3.5))
                    tick.addLine(to: CGPoint(x: box.maxX - 2.8, y: box.minY + 3.5))
                    checks.append(tick)
                } else {
                    strokes.append(UIBezierPath(roundedRect: box.insetBy(dx: 0.5, dy: 0.5), cornerRadius: 2.5))
                }
            case .ordered, .mention:
                break
            }
        }
        fillLayer.path = fills.cgPath
        strokeLayer.path = strokes.cgPath
        checkLayer.path = checks.cgPath
    }

    fileprivate static func parseMarkers(in text: String) -> [(line: NSRange, marker: NSRange, kind: MarkerKind)] {
        guard !text.isEmpty else { return [] }
        var answer = ""
        withUnsafeMutablePointer(to: &answer) { pointer in
            meh_phone_list_markers(
                text,
                { context, said in
                    guard let context, let said else { return }
                    context.assumingMemoryBound(to: String.self).pointee = String(cString: said)
                }, pointer)
        }
        guard !answer.isEmpty,
            let decoded = try? JSONDecoder().decode([WireMarker].self, from: Data(answer.utf8))
        else { return [] }
        return decoded.compactMap { item in
            guard let lineFrom = text.utf8.index(text.startIndex, offsetBy: item.line_start, limitedBy: text.endIndex),
                let lineTo = text.utf8.index(text.startIndex, offsetBy: item.line_end, limitedBy: text.endIndex),
                let markFrom = text.utf8.index(text.startIndex, offsetBy: item.marker_start, limitedBy: text.endIndex),
                let markTo = text.utf8.index(text.startIndex, offsetBy: item.marker_end, limitedBy: text.endIndex)
            else { return nil }
            let kind: MarkerKind
            switch item.kind {
            case "bullet": kind = .bullet
            case "ordered": kind = .ordered(item.label)
            case "task_open": kind = .task(checked: false)
            case "task_done": kind = .task(checked: true)
            case "mention": kind = .mention(label: item.label)
            default: return nil
            }
            return (
                line: NSRange(lineFrom..<lineTo, in: text),
                marker: NSRange(markFrom..<markTo, in: text),
                kind: kind
            )
        }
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
        guard view.markedTextRange == nil else { return true }
        if text.isEmpty,
            range.length == 1,
            let writing = view as? WritingView,
            let marker = writing.markerEnding(at: range.location + range.length),
            range.location >= marker.location,
            replace(in: view, range: marker, with: "")
        {
            return false
        }
        if range.length > 0, let writing = view as? WritingView {
            let whole = writing.withWholeMentions(range)
            if whole != range, replace(in: view, range: whole, with: text) { return false }
        }
        guard text == "\n",
            let full = view.text,
            let selected = Range(range, in: full),
            let edit = Self.newline(in: full, selected: selected),
            let from = full.utf8.index(full.startIndex, offsetBy: edit.start, limitedBy: full.endIndex),
            let to = full.utf8.index(full.startIndex, offsetBy: edit.end, limitedBy: full.endIndex)
        else { return true }
        let target = NSRange(from..<to, in: full)
        return !replace(in: view, range: target, with: edit.insert)
    }

    private func replace(in view: UITextView, range: NSRange, with insert: String) -> Bool {
        guard let start = view.position(from: view.beginningOfDocument, offset: range.location),
            let end = view.position(from: start, offset: range.length),
            let textRange = view.textRange(from: start, to: end)
        else { return false }
        view.replace(textRange, withText: insert)
        view.scrollRangeToVisible(view.selectedRange)
        return true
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

    func textViewDidChangeSelection(_ view: UITextView) {
        (view as? WritingView)?.keepSelectionOutsideMentions()
        (view as? WritingView)?.syncTypingAttributes()
        sayCursor(in: view)
    }

    func textViewDidBeginEditing(_ view: UITextView) {
        skills.isTyping = true
        (view as? WritingView)?.syncTypingAttributes()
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
