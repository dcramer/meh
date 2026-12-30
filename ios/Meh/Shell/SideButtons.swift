import SwiftUI

struct SideButtons: View {
    enum Act { case back, list, look, panel, pages, go(Place), newSpace }

    static let slot = TalkSize.besideOthers.height
    private static let gap: CGFloat = 10
    private static let topToBottom: CGFloat = 24
    private static let shape = RoundedRectangle(cornerRadius: slot / 2)

    let trail: Trail
    let side: SideLayout
    let height: CGFloat
    let isTyping: Bool
    let isLooking: Bool
    let showsPages: Bool
    let act: (Act) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(Choosing.self) private var choosing
    @Environment(ThreadCard.self) private var card
    @Environment(\.look) private var look

    private var isCovered: Bool { choosing.showsAll || card.showsAll }
    private var isList: Bool { side.shown == [.threads] }
    private var hasList: Bool { side.shown.contains(.threads) }
    private var thread: String? {
        guard !isList, let thread = trail.place.thread, gateway.threads[thread] != nil else { return nil }
        return thread
    }
    private var openPage: SidebarPage? {
        guard !isList, case .page(let on) = trail.place else { return nil }
        return gateway.page(for: trail.page?.currentPlace ?? on)
    }
    private var hasPages: Bool { isList && gateway.hasPages }
    private var pr: PullRequests? { thread.flatMap { gateway.threads[$0]?.pr } }
    private var spaceView: String? { thread.flatMap { gateway.threads[$0]?.space?.view } }
    private var ground: Color { !look.isDark && (side.isOpen || isList) ? look.raise2 : look.raise }
    private var othersNeedYou: Bool { gateway.needsYou.contains { $0 != trail.place.thread } }

    private func fits(top: [Int], bottom: [Int] = []) -> Bool {
        let high = { (groups: [Int]) in
            CGFloat(groups.reduce(0, +)) * Self.slot + CGFloat(max(groups.count - 1, 0)) * Self.gap
        }
        return high(top) + (bottom.isEmpty ? 0 : Self.topToBottom + high(bottom)) <= height
    }

    private var hasPullRequest: Bool { pr != nil && !isTyping && fits(top: [1, spaceView != nil ? 4 : 3]) }
    private var hasNewsAndSettings: Bool {
        let isNewThreadAlone = !hasList && trail.place == .newThread && !isTyping
        return (isList || isNewThreadAlone) && fits(top: isList ? (hasPages ? [1] : []) : [1], bottom: [2])
    }
    private var hasNewThread: Bool {
        if !gateway.canOperate || isTyping || (!isList && trail.place == .newThread) { return false }
        if isList { return fits(top: hasPages ? [1] : [], bottom: [2, 1]) }
        let middle = 2 + (spaceView != nil ? 1 : 0) + (hasPullRequest ? 1 : 0)
        let top = thread != nil ? [1, middle] : openPage != nil ? [1, 1] : [1]
        return fits(top: top, bottom: [1])
    }

    var body: some View {
        VStack(spacing: Self.gap) {
            if trail.last == .panel || !isList || hasPages { group { top } }
            if let thread { group { middle(thread) } }
            else if let openPage { group { pagePin(openPage) } }
            Spacer(minLength: 0)
            if hasNewsAndSettings {
                group {
                    button(Icons.notifications, gateway.newsName, dot: gateway.news, updating: gateway.updating) {
                        act(.go(.notifications))
                    }
                    button(Icons.settings, "Settings") { act(.go(.settings)) }
                }
            }
            if hasNewThread {
                group {
                    button("square-pen", "New thread") { act(.go(.newThread)) }
                        .contentShape(.contextMenuPreview, Self.shape)
                        .contextMenu {
                            if gateway.canCreateSpace {
                                Button {
                                    act(.go(.newThread))
                                } label: {
                                    Text("New thread")
                                    Drawings.shared.inMenu("square-pen")
                                }
                                .named("New thread")
                                Button {
                                    act(.newSpace)
                                } label: {
                                    Text("New space")
                                    Drawings.shared.inMenu(Icons.space)
                                }
                                .named("New space")
                            }
                        }
                }
            }
        }
        .frame(width: Self.slot, height: height)
        .opacity(isCovered ? 0 : 1)
        .allowsHitTesting(!isCovered)
        .accessibilityHidden(isCovered)
        .follows(isCovered)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { choosing.sideButtons = $0 }
        .onDisappear { choosing.sideButtons = nil }
    }

    @ViewBuilder
    private var top: some View {
        if trail.last == .panel {
            button("chevron-left", "Back") { act(.back) }
        } else if isList {
            button("layout-grid", "Pages", says: gateway.pagesLabel, isOn: showsPages, pageDot: gateway.unpinnedPagesUnread) {
                act(.pages)
            }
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
    private func pagePin(_ page: SidebarPage) -> some View {
        let actionName = page.isPinned ? "Unpin" : "Pin"
        button(
            page.isPinned ? "pinned" : "pin",
            actionName,
            says: "\(actionName) \(page.name)",
            isOn: page.isPinned
        ) {
            gateway.pinPage(extension: page.extensionId, page: page.page, pinned: !page.isPinned)
        }
    }

    @ViewBuilder
    private func middle(_ thread: String) -> some View {
        if let view = spaceView {
            let isTranscript = view == "transcript"
            button(
                isTranscript ? "view-transcript" : "view-summary",
                "Transcript",
                isOn: isTranscript
            ) {
                gateway.setConversationView(isTranscript ? "summary" : "transcript")
            }
        }
        button(
            "layout-grid", "Overview", isOn: trail.panel != nil, dot: gateway.looks.hasSomethingNew(in: thread) ? .unread : nil
        ) { act(.panel) }
        if let pr, hasPullRequest {
            PullRequestButton(pr: pr) {
                Slot(icon: pr.icon, colour: look.colour(of: pr.tone))
            }
            .accessibilityLabel(pr.says)
            .named("Pull request")
        }
        button("ellipsis", "More", isOn: card.isOpen) { card.open(thread, hasOnlyPull: !hasPullRequest) }
            .opensCard(card, isBeside: true)
    }

    private func group<Slots: View>(@ViewBuilder _ slots: () -> Slots) -> some View {
        VStack(spacing: 0) { slots() }
            .background(ground, in: Self.shape)
            .accessibilityElement(children: .contain)
    }

    private func button(
        _ icon: String, _ name: String, says customSays: String? = nil, isOn: Bool = false,
        dot: RowState? = nil, pageDot: String? = nil, updating: UpdateMark? = nil,
        action: @escaping () -> Void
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
                    } else if let pageDot, !pageDot.isEmpty {
                        Circle()
                            .fill(look.pageUnread(pageDot))
                            .frame(width: 8, height: 8)
                            .frame(width: Size.icon, height: Size.icon)
                            .background { Circle().fill(isOn ? look.raise3 : ground).frame(width: 12, height: 12) }
                            .padding(.top, 6)
                            .padding(.trailing, 5)
                    } else if let updating {
                        BellUpdate(mark: updating)
                            .background { Circle().fill(isOn ? look.raise3 : ground).frame(width: 12, height: 12) }
                            .padding(.top, 6)
                            .padding(.trailing, 5)
                    }
                }
        }
        .buttonStyle(Press())
        .accessibilityLabel(customSays ?? says(name, icon: icon, dot: dot))
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(name)
    }

    private func says(_ name: String, icon: String, dot: RowState?) -> String {
        switch (icon, dot) {
        case ("panel-left", .needsYou): "\(name), another needs you"
        case ("layout-grid", .unread): "\(name), something new"
        default: name
        }
    }

    private struct Slot: View {
        let icon: String
        let colour: Color

        var body: some View {
            Icon(name: icon, size: Size.iconAlone)
                .foregroundStyle(colour)
                .frame(width: SideButtons.slot, height: SideButtons.slot)
                .contentShape(Rectangle())
        }
    }
}
