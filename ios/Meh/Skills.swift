import GameController
import SwiftUI

struct SkillChoice: Codable, Sendable {
    let name: String
    let about: String
    let from: String
    let written: String
    let isTyped: Bool

    var said: String {
        [name, about, from.isEmpty ? "" : "from \(from)"].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

struct SkillMenu: Codable, Sendable {
    let start: Int
    let end: Int
    let choices: [SkillChoice]
    let likely: Int?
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
    @ObservationIgnored weak var field: UITextView?
    @ObservationIgnored private(set) var typing: Typing?
    @ObservationIgnored private var left: Name?

    private struct Name: Equatable {
        let draft: String
        let start: Int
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
        guard let menu else { return [] }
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
        let place = kept.flatMap { kept in read?.choices.firstIndex { $0.name == kept.name && $0.from == kept.from } }
        (self.typing, chosen) = (typing, place ?? read?.likely)
        menu = left == nil && read?.choices.isEmpty == false ? read : nil
    }

    func pick(_ choice: SkillChoice) {
        guard let menu, let typing, let field, field.text == typing.text else { return }
        let at = { (bytes: Int) in typing.text.utf8.index(typing.text.startIndex, offsetBy: bytes) }
        leave()
        field.selectedRange = NSRange(at(menu.start)..<at(menu.end), in: typing.text)
        field.insertText(choice.written)
    }

    func focus() { field?.becomeFirstResponder() }

    func putCursor(at bytes: Int, in text: String) {
        guard let field, let at = text.utf8.index(text.startIndex, offsetBy: bytes, limitedBy: text.endIndex)
        else { return }
        if field.text != text { field.text = text }
        field.selectedRange = NSRange(at..<at, in: text)
        field.scrollRangeToVisible(field.selectedRange)
    }

    func press(_ key: SkillKey) {
        guard let menu else { return }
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
    static let oneRow = Size.row + around * 2

    let menu: SkillMenu
    let typed: String?
    let chosen: Int?
    let room: CGFloat
    let pick: (SkillChoice) -> Void
    @Environment(\.look) private var look

    private var height: CGFloat {
        let rows = min(CGFloat(menu.choices.count), Self.mostRows) * Size.row + Self.around * 2
        return min(rows, room)
    }

    var body: some View {
        ScrollViewReader { list in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(Array(menu.choices.enumerated()), id: \.offset) { at, choice in
                        SkillRow(choice: choice, isChosen: at == chosen) { pick(choice) }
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
        .overlay { RoundedRectangle(cornerRadius: Rounded.popup).strokeBorder(look.line, lineWidth: 1) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Skills")
        .named("Skills")
    }
}

private struct SkillRow: View {
    let choice: SkillChoice
    let isChosen: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Text(choice.name)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .layoutPriority(2)
                Text(choice.about)
                    .font(.note)
                    .foregroundStyle(isChosen ? look.quiet : look.faint)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(choice.from)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .layoutPriority(1)
            }
            .lineLimit(1)
            .padding(.horizontal, 9)
            .frame(height: Size.row)
            .background(isChosen ? look.raise3 : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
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
                    let room = max(picker.composer.minY - SkillList.gap, SkillList.oneRow)
                    SkillList(
                        menu: menu, typed: picker.typing?.text,
                        chosen: GCKeyboard.coalesced == nil ? nil : picker.chosen, room: room
                    ) {
                        picker.pick($0)
                    }
                    .frame(width: min(SkillList.widest, picker.composer.width))
                    .frame(height: room, alignment: .bottom)
                    .offset(x: picker.composer.minX)
                }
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
