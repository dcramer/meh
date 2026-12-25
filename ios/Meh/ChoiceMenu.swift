import SwiftUI

@MainActor
@Observable
final class Choosing {
    private(set) var isOpen = false
    private(set) var path: [String] = []
    private(set) var showsAll = false
    private(set) var picked = 0
    var turnsOn: TurnsOn?
    var title = CGRect.zero
    var sideButtons: CGRect?

    func open() { (isOpen, path, showsAll) = (true, [], false) }

    func go(into list: ChoiceList) {
        guard let its = list.turnsOn else { return path.append(list.name) }
        close()
        turnsOn = its
    }

    func showAll() {
        Keyboard.dismiss()
        showsAll = true
    }

    func back() {
        if showsAll {
            showsAll = false
        } else if !path.isEmpty {
            path.removeLast()
        } else {
            close()
        }
    }

    func close() { (isOpen, path, showsAll) = (false, [], false) }

    func pick(_ choice: Choice, _ gateway: Gateway) {
        gateway.tell(["ask": "pick", "pick": choice.pick.said])
        picked += 1
        showsAll = false
        if lists(from: gateway).count > 1 { path = [] } else { close() }
    }

    func lists(from gateway: Gateway) -> [ChoiceList] {
        isOpen ? gateway.start?.lists ?? [] : []
    }

    func current(from gateway: Gateway) -> ChoiceList? {
        lists(from: gateway).list(at: path)
    }
}

extension [ChoiceList] {
    func list(at path: [String]) -> ChoiceList? {
        var (lists, its) = (self, ChoiceList?.none)
        for name in path {
            its = lists.first { $0.name == name }
            lists = its?.lists ?? []
        }
        return its
    }
}

@MainActor
private struct ChoiceCard: @MainActor Identifiable {
    static let width: CGFloat = 290
    static let line: CGFloat = 11
    static let around: CGFloat = 6
    private static let first = "Start in"

    let name: String?
    let rows: [Choice]
    let all: AllOfThem?
    let lists: [ChoiceList]
    let isFirst: Bool
    let row: CGFloat
    let measured: CGFloat
    var id: String { name ?? "" }

    static func all(of choosing: Choosing, _ gateway: Gateway, _ scale: TextScale, _ measured: [String: CGFloat]) -> [ChoiceCard] {
        let row = scale.holds(ChoiceRow.height)
        var lists = choosing.lists(from: gateway)
        var cards: [ChoiceCard] = []
        if choosing.isOpen, !lists.isEmpty {
            cards.append(
                ChoiceCard(
                    name: first, rows: [], all: nil, lists: lists, isFirst: true, row: row,
                    measured: measured[first] ?? 0))
        }
        for name in choosing.path {
            guard let its = lists.first(where: { $0.name == name }) else { break }
            cards.append(
                ChoiceCard(
                    name: name, rows: its.rows, all: its.all, lists: its.lists, isFirst: cards.isEmpty, row: row,
                    measured: measured[name] ?? 0))
            lists = its.lists
        }
        return cards
    }

    private var head: CGFloat { name == nil ? 0 : row }
    private var toLists: CGFloat {
        let rows = CGFloat(self.rows.count + (all == nil ? 0 : 1)) * row
        let hasLine = !self.rows.isEmpty && !lists.isEmpty
        return rows + (all == nil ? 0 : Self.line) + (hasLine ? Self.line : 0)
    }

    var scrolling: CGFloat { max(toLists + CGFloat(lists.count) * row, measured) }
    var height: CGFloat { head + scrolling + Self.around * 2 }

    func top(of list: String) -> CGFloat {
        let at = lists.firstIndex { $0.name == list } ?? 0
        return head + toLists + CGFloat(at) * row
    }
}

struct ChoiceMenu: View {
    private static let gap: CGFloat = 8

    @Bindable var choosing: Choosing
    @State private var measured: [String: CGFloat] = [:]
    @AccessibilityFocusState private var focused: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var isShown: Bool { choosing.isOpen && !choosing.showsAll }

    var body: some View {
        ZStack {
            KeepsFocus(isOpen: choosing.isOpen, isShown: isShown)
            if isShown { menu.transition(.opacity) }
        }
        .follows(isShown)
        .follows(choosing.path)
        .modifier(TurnsOnModels(its: $choosing.turnsOn))
    }

    private var menu: some View {
        ZStack {
            Button(action: choosing.close) {
                GeometryReader { space in
                    Veil(around: title(in: space.frame(in: .global)))
                        .fill(look.ink.opacity(0.6), style: FillStyle(eoFill: true))
                        .contentShape(Rectangle())
                }
            }
            .buttonStyle(.plain)
            .ignoresSafeArea()
            .keyboardShortcut(.cancelAction)
            .accessibilityLabel("Close the menu")
            .named("Close the menu")
            GeometryReader { space in cards(in: space.frame(in: .global)) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, choosing.back)
    }

    private func title(in space: CGRect) -> CGRect {
        choosing.title.offsetBy(dx: -space.minX, dy: -space.minY)
    }

    private func cards(in space: CGRect) -> some View {
        let all = ChoiceCard.all(of: choosing, gateway, scale, measured)
        let room = room(in: space)
        let tops = tops(of: all, in: room)
        let width = min(scale.holds(ChoiceCard.width), room.width)
        let left = max(min(choosing.title.minX - Self.gap, room.maxX - width), room.minX)
        return ZStack(alignment: .topLeading) {
            ForEach(Array(all.enumerated()), id: \.element.id) { at, card in
                let behind = CGFloat(all.count - 1 - at)
                self.card(card, width: width, height: min(card.height, room.height))
                    .overlay { look.ink.opacity(min(behind * 0.3, 0.6)).allowsHitTesting(false) }
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    .scaleEffect(1 - behind * 0.05)
                    .allowsHitTesting(behind == 0)
                    .accessibilityHidden(behind > 0)
                    .accessibilityFocused($focused, equals: card.id)
                    .offset(x: left - space.minX, y: tops[at] - space.minY)
                    .transition(.opacity.combined(with: .scale(scale: 0.94, anchor: .top)))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: all.last?.id, initial: true) { _, now in
            Task { focused = now }
        }
    }

    private func card(_ card: ChoiceCard, width: CGFloat, height: CGFloat) -> some View {
        VStack(spacing: 0) {
            if let name = card.name {
                ChoiceHead(name: name, closes: card.isFirst, action: choosing.back)
            }
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(card.rows) { choice in
                        ChoiceRow(choice: choice, ground: look.raise3) { choosing.pick(choice, gateway) }
                    }
                    if let all = card.all {
                        line
                        ChoiceLine(icon: "search", name: all.name, says: "\(all.count)", action: choosing.showAll)
                    }
                    if !card.rows.isEmpty, !card.lists.isEmpty { line }
                    ForEach(card.lists) { list in
                        ChoiceLine(mark: list.mark, name: list.name, says: list.says) { choosing.go(into: list) }
                    }
                }
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { measured[card.id] = $0 }
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.never)
        }
        .padding(ChoiceCard.around)
        .frame(width: width, height: height)
        .background(look.pop)
    }

    private var line: some View {
        Rectangle().fill(look.line).frame(height: 1).padding(.horizontal, 12).frame(height: ChoiceCard.line)
    }

    private func room(in space: CGRect) -> CGRect {
        var room = space.insetBy(dx: Self.gap, dy: Self.gap)
        guard let buttons = choosing.sideButtons else { return room }
        if buttons.midX > space.midX {
            room.size.width = min(room.maxX, buttons.minX - Self.gap) - room.minX
        } else {
            let left = max(room.minX, buttons.maxX + Self.gap)
            room = CGRect(x: left, y: room.minY, width: room.maxX - left, height: room.height)
        }
        return room
    }

    private func tops(of cards: [ChoiceCard], in room: CGRect) -> [CGFloat] {
        var tops: [CGFloat] = []
        var from = choosing.title.maxY + Self.gap
        for (at, card) in cards.enumerated() {
            if at > 0, let name = card.name { from = tops[at - 1] + cards[at - 1].top(of: name) }
            tops.append(max(min(from, room.maxY - card.height), room.minY))
        }
        return tops
    }
}

struct TurnsOnModels: ViewModifier {
    @Binding var its: TurnsOn?
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        content.sheet(item: $its) { key in
            KeyModelsSheet(key: key.key, name: key.name) { its = nil }
                .onDisappear { gateway.tell(["ask": "look_at_key", "key": NSNull()]) }
        }
    }
}

struct Veil: Shape {
    let around: CGRect
    var corner: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        var path = Path(rect)
        path.addRoundedRect(in: around, cornerSize: CGSize(width: corner, height: corner))
        return path
    }
}
