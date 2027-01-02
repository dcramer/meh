import SwiftUI

@MainActor
@Observable
final class ThreadCard {
    struct Anchor: Equatable {
        let frame: CGRect
        let isBeside: Bool
    }

    static let pulls = "Pull requests"
    static let usage = "Usage"

    private(set) var thread: String?
    private(set) var path: [String] = []
    private(set) var showsAll = false
    private(set) var hasOnlyPull = false
    var turnsOn: TurnsOn?
    var button: Anchor?

    var isOpen: Bool { thread != nil }

    func open(_ thread: String, hasOnlyPull: Bool = false) {
        if !Keyboard.isHardware { Keyboard.dismiss() }
        (self.thread, path, showsAll, self.hasOnlyPull) = (thread, [], false, hasOnlyPull)
    }

    func close() { (thread, path, showsAll) = (nil, [], false) }

    func go(to page: String) { path.append(page) }

    func showAll() { showsAll = true }

    func back() {
        if showsAll {
            showsAll = false
        } else if !path.isEmpty {
            path.removeLast()
        } else {
            close()
        }
    }

    func pick(_ choice: Choice, _ gateway: Gateway) {
        if let thread { gateway.tell(["ask": "pick", "thread": thread, "pick": choice.pick.said]) }
        (path, showsAll) = ([], false)
    }

    func list(from gateway: Gateway) -> ChoiceList? {
        thread.flatMap { gateway.models[$0] }.flatMap { [$0].list(at: path) }
    }

    func settle(_ gateway: Gateway) {
        while isOpen, !hasPage(gateway) { back() }
    }

    func hasPage(_ gateway: Gateway) -> Bool {
        guard let info = thread.flatMap({ gateway.threads[$0] }) else { return false }
        if showsAll { return list(from: gateway)?.all != nil }
        return switch path.last {
        case nil: true
        case Self.pulls: (info.pr?.each.count ?? 0) > 1
        case Self.usage: gateway.profiles.contains { $0.id == info.profile }
        default: list(from: gateway) != nil
        }
    }

    func openForShot(_ thread: String, _ pages: [String]) {
        open(thread)
        pages.forEach(go)
    }
}

extension View {
    func opensCard(_ card: ThreadCard, isBeside: Bool) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: {
            card.button = ThreadCard.Anchor(frame: $0, isBeside: isBeside)
        }
    }
}

struct OpenThreadCard: View {
    private static let width: CGFloat = 300
    private static let gap: CGFloat = 8
    private static let around: CGFloat = 6

    @Bindable var card: ThreadCard
    let acts: Acts
    let go: (Place) -> Void
    @State private var menuHeight: CGFloat = 0
    @AccessibilityFocusState private var focused: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var info: ThreadInfo? { card.thread.flatMap { gateway.threads[$0] } }
    private var isShown: Bool { info != nil && !card.showsAll }

    var body: some View {
        ZStack {
            MenuKeys(isOpen: card.isOpen, isShown: isShown && card.turnsOn == nil, back: card.back)
            if isShown, let button = card.button { veil(around: button) }
            GeometryReader { space in
                if isShown, let thread = card.thread, let info, let button = card.button {
                    let room = space.frame(in: .global)
                    opened(thread, info, at: button, in: room)
                        .transition(.opacity.combined(with: .scale(scale: 0.94, anchor: corner(of: button, in: room))))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(isShown ? .isModal : [])
        .accessibilityAction(.escape, card.back)
        .ignoresSafeArea(.keyboard)
        .follows(isShown)
        .onChange(of: card.isOpen && !card.hasPage(gateway)) { _, isGone in if isGone { card.settle(gateway) } }
        .modifier(TurnsOnModels(its: $card.turnsOn))
    }

    private func veil(around button: ThreadCard.Anchor) -> some View {
        Button(action: card.close) {
            GeometryReader { space in
                let its = space.frame(in: .global)
                let lit = button.frame.offsetBy(dx: -its.minX, dy: -its.minY)
                Veil(around: button.isBeside ? lit : lit.insetBy(dx: 7, dy: 7), corner: button.isBeside ? lit.width / 2 : Rounded.control)
                    .fill(look.ink.opacity(0.6), style: FillStyle(eoFill: true))
                    .contentShape(Rectangle())
            }
        }
        .buttonStyle(Press(whenPressed: 1))
        .ignoresSafeArea()
        .accessibilityLabel("Close the menu")
        .named("Close the menu")
        .transition(.opacity)
    }

    private func corner(of button: ThreadCard.Anchor, in room: CGRect) -> UnitPoint {
        let at = place(of: button, in: room)
        let isLeft = button.isBeside && button.frame.midX < room.midX
        return UnitPoint(
            x: (at.minX + (isLeft ? 0 : at.width) - room.minX) / max(room.width, 1), y: (at.minY - room.minY) / max(room.height, 1))
    }

    private func place(of button: ThreadCard.Anchor, in space: CGRect) -> CGRect {
        let its = button.frame
        var room = space.insetBy(dx: Self.gap, dy: Self.gap)
        if button.isBeside, its.midX < space.midX {
            room = CGRect(x: its.maxX + Self.gap, y: room.minY, width: room.maxX - its.maxX - Self.gap, height: room.height)
        } else if button.isBeside {
            room.size.width = its.minX - Self.gap - room.minX
        }
        let width = min(scale.holds(Self.width), room.width)
        let left = button.isBeside && its.midX < space.midX ? room.minX : min(its.maxX, room.maxX) - width
        let top = max(button.isBeside ? min(its.minY, room.maxY - menuHeight) : its.maxY + Self.gap, room.minY)
        return CGRect(x: max(left, room.minX), y: top, width: width, height: max(room.maxY - top, 0))
    }

    private func opened(_ thread: String, _ info: ThreadInfo, at button: ThreadCard.Anchor, in space: CGRect) -> some View {
        let at = place(of: button, in: space)
        return ZStack(alignment: .top) {
            VStack(spacing: 0) {
                if let page = card.path.last {
                    ChoiceHead(name: page, closes: false, action: card.back)
                        .accessibilityFocused($focused, equals: "Back")
                }
                ViewThatFits(in: .vertical) {
                    rows(thread, info)
                    ScrollView { rows(thread, info) }
                        .scrollIndicatorsFlash(onAppear: true)
                        .fadesWhereCut(.vertical, over: scale.holds(ChoiceRow.height))
                }
            }
            .id(card.path)
            .transition(.opacity)
        }
        .padding(Self.around)
        .frame(width: at.width)
        .background(look.pop)
        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        .outlined(RoundedRectangle(cornerRadius: Rounded.popup))
        .frame(maxHeight: at.height, alignment: .top)
        .follows(card.path)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(card.path.last ?? info.title)
        .offset(x: at.minX - space.minX, y: at.minY - space.minY)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: card.path, initial: true) { was, now in
            let from = now.count < was.count ? was[now.count] : now.isEmpty ? "Model" : "Back"
            Task { focused = from }
        }
        .onChange(of: card.path.last == ThreadCard.usage, initial: true) { _, isOn in
            gateway.tell(["ask": "usage", "by": "menu", "on": isOn])
        }
        .onDisappear { gateway.tell(["ask": "usage", "by": "menu", "on": false]) }
    }

    @ViewBuilder
    private func rows(_ thread: String, _ info: ThreadInfo) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            switch card.path.last {
            case nil: menu(thread, info)
            case ThreadCard.pulls: ForEach(info.pr?.each ?? [], id: \.url, content: pull)
            case ThreadCard.usage: usage(of: info.profile)
            default: if let list = card.list(from: gateway) { models(list) }
            }
        }
        .onGeometryChange(for: CGFloat.self, of: \.size.height) { height in
            if card.path.isEmpty { menuHeight = height + Self.around * 2 }
        }
    }

    @ViewBuilder
    private func menu(_ thread: String, _ info: ThreadInfo) -> some View {
        if let pr = info.pr, pr.each.count > 1 {
            CardLine(name: pr.says, opens: true) { card.go(to: ThreadCard.pulls) } mark: {
                Icon(name: pr.icon, size: 18).foregroundStyle(look.colour(of: pr.tone))
            }
            .accessibilityFocused($focused, equals: ThreadCard.pulls)
            line
        } else if card.hasOnlyPull, let only = info.pr?.each.first {
            CardLine(name: "Pull request #\(String(only.number))", says: only.status) {
                card.close()
                gateway.open(only)
            } mark: {
                Icon(name: only.icon, size: 18).foregroundStyle(look.colour(of: only.tone))
            }
            line
        }
        if let model = gateway.models[thread] {
            CardLine(name: model.name, says: model.says, opens: true) {
                if let its = model.turnsOn { card.turnsOn = its } else { card.go(to: model.name) }
            } mark: {
                ChoiceMarkView(mark: model.mark)
            }
            .accessibilityFocused($focused, equals: model.name)
        } else {
            CardLine(name: "Model", says: info.modelName) {} mark: { Icon(name: "cpu", size: 18) }
                .disabled(true)
        }
        if let says = info.profileSays {
            let opens = gateway.profiles.contains { $0.id == info.profile }
            CardLine(name: ThreadCard.usage, says: says, opens: opens) { card.go(to: ThreadCard.usage) } mark: {
                Icon(name: "gauge", size: 18)
            }
            .disabled(!opens)
            .accessibilityFocused($focused, equals: ThreadCard.usage)
        }
        let isTranscript = gateway.conversationView == "transcript"
        CardLine(name: "View", says: isTranscript ? "Transcript" : "Summary") {
            card.close()
            gateway.setConversationView(isTranscript ? "summary" : "transcript")
        } mark: {
            Icon(name: isTranscript ? "view-transcript" : "view-summary", size: 18)
        }
        CardLine(name: "Find") {
            card.close()
            gateway.startFind(in: thread)
        } mark: {
            Icon(name: "search", size: 18)
        }
        ForEach(Array(acts.on(thread, info.menu).enumerated()), id: \.offset) { _, group in
            line
            ForEach(group) { one in
                CardLine(name: one.name) {
                    card.close()
                    one.act()
                } mark: {
                    Icon(name: one.icon, size: 18)
                }
            }
        }
    }

    @ViewBuilder
    private func models(_ list: ChoiceList) -> some View {
        ForEach(list.rows) { choice in
            ChoiceRow(choice: choice, ground: look.buttonPointedAt, keepsMark: true) { card.pick(choice, gateway) }
        }
        if let all = list.all {
            line
            CardLine(name: all.name, says: "\(all.count)", opens: true, action: card.showAll) { Icon(name: "search", size: 18) }
        }
        if !list.lists.isEmpty { line }
        ForEach(list.lists) { its in
            CardLine(name: its.name, says: its.says, opens: true) { card.go(to: its.name) } mark: {
                ChoiceMarkView(mark: its.mark)
            }
            .accessibilityFocused($focused, equals: its.name)
        }
    }

    private func pull(_ one: PullRequest) -> some View {
        CardLine(name: one.title, says: one.about, isBelow: true) {
            card.close()
            gateway.open(one)
        } mark: {
            Icon(name: one.icon, size: 18).foregroundStyle(look.colour(of: one.tone))
        }
    }

    @ViewBuilder
    private func usage(of profile: String) -> some View {
        let all = gateway.usage?.profiles ?? []
        let others = all.filter { $0.id != profile }
        if let its = all.first(where: { $0.id == profile }) {
            ProfileUsage(profile: its) { open(.profile(its.id)) }.padding(.horizontal, 12)
        }
        if !others.isEmpty {
            OtherProfiles().padding(.horizontal, 12).padding(.top, 16).padding(.bottom, 4)
            ForEach(others) { other in
                CardLine(name: other.name, says: other.left, opens: true) { open(.profile(other.id)) } mark: {
                    Icon(name: other.icon, size: 18)
                }
            }
        }
    }

    private func open(_ place: Place) {
        card.close()
        go(place)
    }

    private var line: some View {
        Rectangle().fill(look.line).frame(height: 1).padding(.horizontal, 12).frame(height: 11)
    }
}
