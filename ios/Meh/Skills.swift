import SwiftUI

struct SkillChoice: Codable, Sendable {
    let name: String
    let about: String
    let from: String
    let icon: String?
    let written: String
    let isTyped: Bool
    let review: SkillToReview?

    private var standing: String {
        guard let review else { return "" }
        return review.hasChanged ? "off, needs approval" : "not turned on yet"
    }

    var said: String {
        [name, standing, about].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

struct SkillToReview: Codable, Equatable, Sendable {
    let from: String
    let id: String
    let name: String
    let source: String
    let hasChanged: Bool
    let isOn: Bool?
    let takesAll: Bool?

    var asked: [String: Any] {
        [
            "from": from,
            "id": id,
            "name": name,
            "source": source,
            "has_changed": hasChanged,
            "is_on": isOn ?? false,
            "takes_all": takesAll ?? false,
        ]
    }
}

struct CommandUsage: Codable, Sendable {
    let text: String
    let about: String
}

struct SkillMenu: Codable, Sendable {
    let start: Int
    let end: Int
    let usage: CommandUsage?
    let choices: [SkillChoice]
    let likely: Int?

    var rows: Int { choices.count + (usage == nil ? 0 : 1) }
}

enum SkillKey: CaseIterable {
    case up, down, enter, tab, leave

    var input: String {
        switch self {
        case .up: UIKeyCommand.inputUpArrow
        case .down: UIKeyCommand.inputDownArrow
        case .enter: "\r"
        case .tab: "\t"
        case .leave: UIKeyCommand.inputEscape
        }
    }
}

@MainActor
@Observable
final class SkillPicker {
    var cursor: Int?
    var isTyping = false
    var composer: CGRect = .zero
    private(set) var menu: SkillMenu?
    private(set) var chosen: Int?
    var reviewing: Reviewing?
    @ObservationIgnored weak var field: UITextView?
    @ObservationIgnored private(set) var typing: Typing?
    @ObservationIgnored private var left: Name?
    @ObservationIgnored private var focusesNext = false

    private struct Name: Equatable {
        let draft: String
        let start: Int
    }

    struct Reviewing: Identifiable {
        let id = UUID()
        let skill: SkillToReview
        fileprivate let written: Written
    }

    fileprivate struct Written {
        let text: String
        let start: Int
        let end: Int
        let words: String
    }

    struct Typing: Equatable {
        let draft: String
        let text: String
        let cursor: Int
        let project: String?
        let start: StartChoices?
        let isOnline: Bool
        let heard: Int
    }

    var keys: [SkillKey] {
        guard let menu, !menu.choices.isEmpty else { return [] }
        guard let chosen else { return [.up, .down, .leave] }
        return SkillKey.allCases.filter { $0 != .enter || !menu.choices[chosen].isTyped }
    }

    func read(_ typing: Typing?, from gateway: Gateway) async {
        guard let typing else {
            (menu, left) = (nil, nil)
            return
        }
        var asked: [String: Any] = ["ask": "skills", "text": typing.text, "cursor": typing.cursor]
        if typing.draft == Gateway.newThread {
            asked["project"] = typing.project
        } else {
            asked["thread"] = typing.draft
        }
        let answer = try? await gateway.ask(asked)
        guard !Task.isCancelled else { return }
        let read = answer.flatMap { Gateway.read(SkillMenu.self, from: $0) }
        if left != read.map({ Name(draft: typing.draft, start: $0.start) }) { left = nil }
        let kept = self.typing?.text == typing.text ? chosenByKey : nil
        let place = kept.flatMap { kept in read?.choices.firstIndex { $0.name == kept.name } }
        (self.typing, chosen) = (typing, place ?? read?.likely)
        menu = left == nil && (read?.rows ?? 0) > 0 ? read : nil
    }

    func pick(_ choice: SkillChoice) {
        guard let menu, let typing, let field, field.text == typing.text else { return }
        let written = Written(text: typing.text, start: menu.start, end: menu.end, words: choice.written)
        leave()
        guard let skill = choice.review else { return write(written) }
        reviewing = Reviewing(skill: skill, written: written)
    }

    func isOn(_ reviewed: Reviewing) {
        reviewing = nil
        focus()
        write(reviewed.written)
    }

    private func write(_ written: Written) {
        guard let field, field.text == written.text else { return }
        let at = { (bytes: Int) in written.text.utf8.index(written.text.startIndex, offsetBy: bytes) }
        field.selectedRange = NSRange(at(written.start)..<at(written.end), in: written.text)
        field.insertText(written.words)
    }

    func focus() {
        if let field, field.window != nil { field.becomeFirstResponder() } else { focusesNext = true }
    }

    func cancelFocus() {
        focusesNext = false
    }

    func isThere(_ field: UITextView) {
        guard focusesNext else { return }
        focusesNext = false
        Task {
            guard field.window != nil else { return }
            field.becomeFirstResponder()
        }
    }

    func putCursor(at bytes: Int, in text: String) {
        guard let field, let at = text.utf8.index(text.startIndex, offsetBy: bytes, limitedBy: text.endIndex)
        else { return }
        if field.text != text { field.text = text }
        field.selectedRange = NSRange(at..<at, in: text)
        field.scrollRangeToVisible(field.selectedRange)
    }

    func press(_ key: SkillKey) {
        guard let menu, !menu.choices.isEmpty else { return }
        let count = menu.choices.count
        switch key {
        case .up: chosen = ((chosen ?? count) + count - 1) % count
        case .down: chosen = ((chosen ?? -1) + 1) % count
        case .leave: leave()
        case .enter, .tab: if let chosen { pick(menu.choices[chosen]) }
        }
    }

    private var chosenByKey: SkillChoice? {
        guard let menu, let chosen, chosen != menu.likely else { return nil }
        return menu.choices[chosen]
    }

    private func leave() {
        if let menu, let typing { left = Name(draft: typing.draft, start: menu.start) }
        menu = nil
    }
}

private struct SkillList: View {
    static let mostRows = 5.5
    static let widest: CGFloat = 520
    static let around: CGFloat = 5
    static let gap: CGFloat = 8

    let menu: SkillMenu
    let typed: String?
    let chosen: Int?
    let room: CGFloat
    let pick: (SkillChoice) -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var hasMarks: Bool { menu.choices.contains { $0.review != nil } }

    private var height: CGFloat {
        min(Self.height(of: min(CGFloat(menu.rows), Self.mostRows), scale), room)
    }

    static func height(of rows: CGFloat, _ scale: TextScale) -> CGFloat {
        rows * scale.holds(Size.row) + around * 2
    }

    var body: some View {
        ScrollViewReader { list in
            ScrollView {
                LazyVStack(spacing: 0) {
                    if let usage = menu.usage { UsageRow(usage: usage) }
                    ForEach(Array(menu.choices.enumerated()), id: \.offset) { at, choice in
                        SkillRow(choice: choice, isChosen: at == chosen, hasMarks: hasMarks) { pick(choice) }
                    }
                }
                .padding(Self.around)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollIndicatorsFlash(onAppear: true)
            .scrollDismissesKeyboard(.never)
            .onChange(of: chosen) { if let chosen { list.scrollTo(chosen) } }
            .onChange(of: typed) { list.scrollTo(0, anchor: .bottom) }
        }
        .frame(height: height)
        .background(look.pop)
        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        .outlined(RoundedRectangle(cornerRadius: Rounded.popup))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Skills")
        .named("Skills")
    }
}

private struct UsageRow: View {
    let usage: CommandUsage
    @Environment(\.look) private var look

    var body: some View {
        BesideOrBelow(spacing: 8, isApart: false) {
            Text(usage.text)
                .font(.control)
                .foregroundStyle(look.quiet)
                .layoutPriority(2)
        } second: {
            Text(usage.about)
                .font(.note)
                .foregroundStyle(look.faint)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .lineLimit(1)
        .padding(.horizontal, 9)
        .holdsText()
        .accessibilityElement(children: .combine)
        .named(usage.text)
    }
}

private struct SkillRow: View {
    let choice: SkillChoice
    let isChosen: Bool
    let hasMarks: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    @ViewBuilder
    private var mark: some View {
        switch choice.review?.hasChanged {
        case .some(true): Circle().fill(look.needsYou).frame(width: 8, height: 8)
        case .some(false): Icon(name: "plus", size: 14).foregroundStyle(look.quiet)
        case .none: Color.clear
        }
    }

    private var name: Text {
        guard choice.name.hasPrefix(choice.from) else { return Text(choice.name) }
        return Text("\(Text(choice.from).foregroundStyle(look.quiet))\(choice.name.dropFirst(choice.from.count))")
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let icon = choice.icon { Icon(name: icon).foregroundStyle(look.quiet) }
                BesideOrBelow(spacing: 8, isApart: false) {
                    name
                        .font(.control)
                        .foregroundStyle(look.text)
                        .truncationMode(.middle)
                        .layoutPriority(2)
                } second: {
                    Text(choice.about)
                        .font(.note)
                        .foregroundStyle(isChosen ? look.quiet : look.faint)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                if hasMarks { mark.frame(width: 14, height: 14).layoutPriority(2) }
            }
            .lineLimit(1)
            .padding(.horizontal, 9)
            .holdsText()
            .background(isChosen ? look.buttonPointedAt : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(choice.said)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
        .named(choice.name)
    }
}

private struct OffersSkills: ViewModifier {
    let picker: SkillPicker
    let draft: String
    let project: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.textScale) private var scale

    nonisolated static let space = "skills"

    private var typing: SkillPicker.Typing? {
        let text = gateway.drafts[draft, default: ""]
        guard picker.isTyping, let cursor = picker.cursor, cursor <= text.utf8.count else { return nil }
        return .init(
            draft: draft, text: text, cursor: cursor, project: project,
            start: draft == Gateway.newThread ? gateway.start : nil,
            isOnline: gateway.standing == .online, heard: gateway.skillsHeard
        )
    }

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .topLeading) {
                if picker.isTyping, let menu = picker.menu {
                    let room = max(picker.composer.minY - SkillList.gap, SkillList.height(of: 1, scale))
                    SkillList(
                        menu: menu, typed: picker.typing?.text,
                        chosen: Keyboard.isHardware ? picker.chosen : nil, room: room
                    ) {
                        picker.pick($0)
                    }
                    .frame(width: min(SkillList.widest, picker.composer.width))
                    .frame(height: room, alignment: .bottom)
                    .offset(x: picker.composer.minX)
                }
            }
            .sheet(item: Bindable(picker).reviewing) { reviewing in
                SkillReview(skill: reviewing.skill) { picker.isOn(reviewing) }.coversToasts()
            }
            .coordinateSpace(.named(Self.space))
            .task(id: typing) { await picker.read(typing, from: gateway) }
    }
}

extension View {
    func offersSkills(_ picker: SkillPicker, in draft: String, of project: String? = nil) -> some View {
        modifier(OffersSkills(picker: picker, draft: draft, project: project))
    }

    func belowSkills(_ picker: SkillPicker) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(OffersSkills.space)) } action: { picker.composer = $0 }
    }
}
