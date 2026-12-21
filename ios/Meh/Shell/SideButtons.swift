import SwiftUI

struct SideButtons: View {
    enum Act { case back, list, look, changes, signIn, go(Place) }

    static let slot: CGFloat = 48
    private static let gap: CGFloat = 10
    private static let topToBottom: CGFloat = 24
    private static let shape = RoundedRectangle(cornerRadius: slot / 2)

    let trail: Trail
    let side: SideLayout
    let height: CGFloat
    let isTyping: Bool
    let isLooking: Bool
    let act: (Act) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(Choosing.self) private var choosing
    @Environment(\.look) private var look

    private var isList: Bool { side.shown == [.threads] }
    private var hasList: Bool { side.shown.contains(.threads) }
    private var thread: String? {
        guard !isList, let thread = trail.place.thread, gateway.threads[thread] != nil else { return nil }
        return thread
    }
    private var pr: PullRequest? { thread.flatMap { gateway.threads[$0]?.pr } }
    private var ground: Color { !look.isDark && (side.isOpen || isList) ? look.raise2 : look.raise }
    private var signIns: String? { gateway.signIns?.line }
    private var othersNeedYou: Bool { gateway.needsYou.contains { $0 != trail.place.thread } }

    private func fits(top: [Int], bottom: [Int] = []) -> Bool {
        let high = { (groups: [Int]) in
            CGFloat(groups.reduce(0, +)) * Self.slot + CGFloat(max(groups.count - 1, 0)) * Self.gap
        }
        return high(top) + (bottom.isEmpty ? 0 : Self.topToBottom + high(bottom)) <= height
    }

    private var hasPullRequest: Bool { pr != nil && !isTyping && fits(top: [1, 3]) }
    private var hasNewThread: Bool {
        if isTyping || (!isList && trail.place == .newThread) { return false }
        if isList { return fits(top: [1], bottom: [signIns == nil ? 2 : 3, 1]) }
        return fits(top: thread == nil ? [1] : [1, pr == nil ? 2 : 3], bottom: [1])
    }

    var body: some View {
        VStack(spacing: Self.gap) {
            group { top }
            if let thread { group { middle(thread) } }
            Spacer(minLength: 0)
            if isList, fits(top: [1], bottom: [signIns == nil ? 2 : 3]) {
                group {
                    if let signIns {
                        button("log-in", signIns, dot: .needsYou) { act(.signIn) }
                    }
                    button("bell", gateway.newsName, dot: gateway.news) { act(.go(.notifications)) }
                    button("settings", "Settings") { act(.go(.settings)) }
                }
            }
            if hasNewThread {
                group {
                    button("square-pen", "New thread") { act(.go(.newThread)) }
                }
            }
        }
        .frame(width: Self.slot, height: height)
        .opacity(choosing.showsAll ? 0 : 1)
        .allowsHitTesting(!choosing.showsAll)
        .accessibilityHidden(choosing.showsAll)
        .follows(choosing.showsAll)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { choosing.sideButtons = $0 }
        .onDisappear { choosing.sideButtons = nil }
    }

    @ViewBuilder
    private var top: some View {
        if trail.last == .panel {
            button("chevron-left", "Back") { act(.back) }
        } else if isList {
            button("search", "Jump to anything", isOn: isLooking) { act(.look) }
        } else if !side.isOpen {
            button("panel-left", "Threads", dot: othersNeedYou ? .needsYou : nil) { act(.back) }
        } else {
            button(
                "panel-left", hasList ? "Hide the list" : "Threads", isOn: hasList,
                dot: !hasList && othersNeedYou ? .needsYou : nil
            ) { act(.list) }
            .disabled(side.isFolded)
        }
    }

    @ViewBuilder
    private func middle(_ thread: String) -> some View {
        button("file", "Changes and files", isOn: trail.showsFiles) { act(.changes) }
        if let pr, hasPullRequest {
            Button { open(pr) } label: {
                Slot(icon: pr.icon, colour: look.colour(of: pr.tone))
            }
            .buttonStyle(Press())
            .accessibilityLabel(pr.says)
            .named("Pull request")
        }
        Menu {
            if let pr, !hasPullRequest {
                Button { open(pr) } label: { Label(pr.says, image: pr.icon) }
                Divider()
            }
            ThreadMenu(thread: thread)
        } label: {
            Slot(icon: "ellipsis", colour: look.quiet)
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
        .accessibilityLabel("More")
        .named("More")
    }

    private func open(_ pr: PullRequest) {
        gateway.tell(["ask": "open_link", "url": pr.url])
    }

    private func group<Slots: View>(@ViewBuilder _ slots: () -> Slots) -> some View {
        VStack(spacing: 0) { slots() }
            .background(ground, in: Self.shape)
    }

    private func button(
        _ icon: String, _ name: String, isOn: Bool = false, dot: RowState? = nil, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Slot(icon: icon, colour: isOn ? look.text : look.quiet)
                .background(isOn ? look.raise3 : .clear, in: Self.shape)
                .overlay(alignment: .topTrailing) {
                    if let dot {
                        StateMark(state: dot)
                            .background { Circle().fill(isOn ? look.raise3 : ground).frame(width: 12, height: 12) }
                            .padding(.top, 6)
                            .padding(.trailing, 5)
                    }
                }
        }
        .buttonStyle(Press())
        .accessibilityLabel(dot == .needsYou && icon == "panel-left" ? "\(name), another needs you" : name)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(name)
    }

    private struct Slot: View {
        let icon: String
        let colour: Color

        var body: some View {
            Icon(name: icon, size: 19)
                .foregroundStyle(colour)
                .frame(width: SideButtons.slot, height: SideButtons.slot)
                .contentShape(Rectangle())
        }
    }
}
