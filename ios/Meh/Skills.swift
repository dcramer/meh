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

@MainActor
@Observable
final class SkillPicker {
    var selection: TextSelection?
    var composer: CGRect = .zero
    private(set) var menu: SkillMenu?
    private(set) var chosen: Int?
    @ObservationIgnored private(set) var tookEnter = false
    @ObservationIgnored private var typing: Typing?
    @ObservationIgnored private var left: Name?

    private struct Name: Equatable {
        let draft: String
        let start: Int
    }

    struct Typing: Equatable {
        let draft: String
        let text: String
        let cursor: Int
        let project: String
        let isOnline: Bool
    }

    func cursor(in text: String) -> Int? {
        guard case .selection(let range) = selection?.indices, range.isEmpty,
            let at = String.Index(range.lowerBound, within: text)
        else { return nil }
        return text.utf8.distance(from: text.startIndex, to: at)
    }

    func read(_ typing: Typing?, from gateway: Gateway) async {
        guard let typing else {
            (menu, left) = (nil, nil)
            return
        }
        let asked: [String: Any] = [
            "ask": "skills", "project": typing.project, "text": typing.text, "cursor": typing.cursor,
        ]
        let answer = try? await gateway.ask(asked)
        guard !Task.isCancelled else { return }
        let read = answer.flatMap { Gateway.read(SkillMenu.self, from: $0) }
        if left != read.map({ Name(draft: typing.draft, start: $0.start) }) { left = nil }
        (self.typing, chosen) = (typing, read?.likely)
        menu = left == nil && read?.choices.isEmpty == false ? read : nil
    }

    func pick(_ choice: SkillChoice, of gateway: Gateway) {
        guard let menu, let typing, gateway.drafts[typing.draft] == typing.text else { return }
        var text = typing.text
        let at = { (bytes: Int) in text.utf8.index(text.startIndex, offsetBy: bytes) }
        text.replaceSubrange(at(menu.start)..<at(menu.end), with: choice.written)
        leave()
        gateway.type(text, in: typing.draft)
        selection = TextSelection(insertionPoint: at(menu.start + choice.written.utf8.count))
    }

    func takes(_ press: KeyPress, of gateway: Gateway) -> KeyPress.Result {
        tookEnter = false
        guard let menu, press.modifiers.isDisjoint(with: [.shift, .control, .option, .command]) else { return .ignored }
        let count = menu.choices.count
        switch press.key {
        case .upArrow: chosen = ((chosen ?? count) + count - 1) % count
        case .downArrow: chosen = ((chosen ?? -1) + 1) % count
        case .escape: leave()
        default:
            guard let chosen else { return .ignored }
            let choice = menu.choices[chosen]
            if press.key == .return, choice.isTyped { return .ignored }
            pick(choice, of: gateway)
            tookEnter = press.key == .return
        }
        return .handled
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
            .onChange(of: menu.choices.map(\.written)) { list.scrollTo(0, anchor: .bottom) }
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
    let isTyping: Bool
    @Environment(Gateway.self) private var gateway

    nonisolated static let space = "skills"

    private var typing: SkillPicker.Typing? {
        let text = gateway.drafts[draft, default: ""]
        guard isTyping, let project, let cursor = picker.cursor(in: text) else { return nil }
        return .init(draft: draft, text: text, cursor: cursor, project: project, isOnline: gateway.standing == .online)
    }

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .topLeading) {
                if isTyping, let menu = picker.menu {
                    let room = max(picker.composer.minY - SkillList.gap, SkillList.oneRow)
                    SkillList(menu: menu, chosen: GCKeyboard.coalesced == nil ? nil : picker.chosen, room: room) {
                        picker.pick($0, of: gateway)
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
    func offersSkills(_ picker: SkillPicker, in draft: String, of project: String?, while isTyping: Bool) -> some View {
        modifier(OffersSkills(picker: picker, draft: draft, project: project, isTyping: isTyping))
    }

    func belowSkills(_ picker: SkillPicker) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(OffersSkills.space)) } action: { picker.composer = $0 }
    }

    func picksSkills(_ picker: SkillPicker, of gateway: Gateway, typing: FocusState<Bool>.Binding) -> some View {
        onKeyPress(keys: [.upArrow, .downArrow, .return, .tab, .escape]) { picker.takes($0, of: gateway) }
            .onSubmit { if picker.tookEnter { typing.wrappedValue = true } }
    }
}
