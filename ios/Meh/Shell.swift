import SwiftUI

struct Layout {
    static let sidebar: ClosedRange<CGFloat> = 280...320
    static let readable: CGFloat = 320
    static let gap: CGFloat = 16
    static let roomBeside: CGFloat = 56
    static let margin: CGFloat = 16
    static let form: CGFloat = 640
    static let narrow: CGFloat = 440

    let size: CGSize
    let reserved: EdgeInsets
    let isTyping: Bool
    let crease: Crease?
    let hasSideButtons: Bool

    var hasColumns: Bool { size.width >= Self.sidebar.lowerBound + Self.readable }
    var mostSteps: Int { !hasColumns ? 1 : size.width >= 1080 ? 3 : 2 }

    func seen(of trail: Trail, listHidden: Bool, panelWide: Bool) -> [Step] {
        guard hasColumns else { return trail.shown(1) }
        switch (hasSideButtons, crease) {
        case (true, .down), (false, .across):
            return trail.shown(2)
        case (true, _):
            return trail.shown(2).filter { $0 != .threads || !listHidden }
        case (false, _):
            return trail.shown(mostSteps).filter { step in
                switch step {
                case .threads: !listHidden
                case .place: !panelWide || trail.panel == nil
                case .panel: true
                }
            }
        }
    }

    var room: EdgeInsets {
        let beside = hasColumns ? Self.gap : 0
        return EdgeInsets(
            top: max(Self.gap - reserved.top, 0), leading: max(beside - reserved.leading, 0),
            bottom: max(Self.gap - reserved.bottom, 0), trailing: max(beside - reserved.trailing, 0))
    }
    var bottom: CGFloat {
        guard isTyping else { return room.bottom }
        return hasColumns ? Self.gap : 0
    }

    var sidebarWidth: CGFloat {
        min(max(size.width * 0.37, Self.sidebar.lowerBound), Self.sidebar.upperBound) - room.leading
    }

    func sheetWidth(sidebarOut: Bool, hasPanel: Bool = false) -> CGFloat {
        let rest = size.width - room.leading - room.trailing - (sidebarOut ? sidebarWidth + Self.gap : 0)
        return hasPanel ? max((rest - Self.gap) / 2, Self.readable) : rest
    }
}

extension EnvironmentValues {
    @Entry var sidebarIsBeside = false
    @Entry var isSheet = false
    @Entry var column = Column.narrow
    @Entry var isCovered = false
    @Entry var hasSideButtons = false
    @Entry var hasKeyboard = false
    @Entry var topLine = Size.bar / 2
}

private struct OnTopLine: ViewModifier {
    let height: CGFloat
    @Environment(\.topLine) private var topLine

    func body(content: Content) -> some View {
        content.frame(height: height).padding(.top, topLine - height / 2)
    }
}

extension View {
    func onTopLine(height: CGFloat) -> some View {
        modifier(OnTopLine(height: height))
    }
}

struct Shell: View {
    let host: PageHost
    let acts: Acts
    @State var listHidden: Bool
    @Binding var trail: Trail
    @State private var navPath = NavigationPath()
    @State private var panelIsDeep = false
    @State private var promptedSignIn: SignInPrompt?
    @State private var panelWide = false
    @State private var isLooking = false
    @GestureState private var pulled: CGFloat = 0
    @State private var reserved: EdgeInsets?
    @State private var barRoom: CGRect?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        BarSide { edge in
            GeometryReader { space in
                let all = space.safeAreaInsets
                let reserved = reserved ?? all
                let layout = Layout(
                    size: space.size, reserved: reserved, isTyping: all.bottom > reserved.bottom + 1,
                    crease: Platform.crease(in: space), hasSideButtons: edge != nil)
                let isCovered = !seen(in: layout).contains(.place)
                Group {
                    if let edge {
                        besideButtons(layout, on: edge, keyboard: space.size.height + all.top)
                    } else if layout.hasColumns {
                        columns(layout)
                            .background(look.rail.ignoresSafeArea())
                    } else {
                        drawer(width: max(space.size.width - Layout.roomBeside, 0))
                            .environment(\.column, .within(space.size.width))
                            .safeAreaPadding(.top, layout.room.top)
                            .safeAreaPadding(.bottom, layout.bottom)
                            .background(look.ink.ignoresSafeArea())
                            .sheet(isPresented: hasPanel) {
                                if trail.panel != nil {
                                    panel(layout, canExpand: false)
                                        .environment(gateway)
                                        .presentationDetents([.large])
                                        .presentationDragIndicator(.visible)
                                }
                            }
                    }
                }
                .environment(\.hasKeyboard, layout.isTyping)
                .background { if layout.hasColumns { Staying(trail: $trail) } }
                .environment(\.isCovered, isCovered)
                .onChange(of: isCovered, initial: true) { _, covered in
                    gateway.tell(["ask": "covered", "on": covered])
                }
            }
        }
        .background {
            Color.clear
                .onGeometryChange(for: EdgeInsets.self, of: \.safeAreaInsets) { reserved = $0 }
                .ignoresSafeArea(.keyboard)
        }
        .modifier(Asking(acts: acts))
        .environment(acts)
        .onChange(of: gateway.panelOpen) { _, incoming in
            guard let incoming else { return }
            gateway.panelOpen = nil
            Keyboard.dismiss()
            panelWide = false
            trail.open(incoming)
        }
        .onChange(of: Notifications.shared.wanted, initial: true) { _, wanted in
            guard let wanted else { return }
            Notifications.shared.wanted = nil
            go(to: wanted)
        }
        .onChange(of: acts.left) { trail.place = .newThread }
        .onChange(of: gateway.signInPrompt) { _, prompt in
            if let prompt {
                gateway.signInPrompt = nil
                promptedSignIn = prompt
            }
        }
        .sheet(
            isPresented: Binding(
                get: { promptedSignIn != nil },
                set: { if !$0 { promptedSignIn = nil } }
            )
        ) {
            if let prompt = promptedSignIn,
               let profile = gateway.profiles.first(where: { $0.id == prompt.profile })
            {
                AddProfileSheet(existing: profile, initialDevice: prompt.device) { _ in
                    promptedSignIn = nil
                }
            }
        }
        .animation(Motion.usual, value: listHidden)
        .animation(Motion.usual, value: trail.last)
        .onChange(of: trail.place, initial: true) { _, now in
            gateway.open = now.thread
            if let thread = now.thread {
                gateway.tell(["ask": "open", "thread": thread])
            } else {
                gateway.tell(["ask": "close"])
            }
            switch now {
            case .usage: show([.usage])
            case .profiles: show([.profiles])
            case .profile(let id): show([.profiles, .profile(id)])
            case .devices: show([.devices])
            case .settings: break
            default: show([])
            }
        }
        .onChange(of: navPath.count) { _, count in
            guard count == 0 else { return }
            switch trail.place {
            case .usage, .profiles, .profile, .devices: trail.place = .settings
            default: break
            }
        }
    }

    private var isPushed: Bool { !navPath.isEmpty }

    private func show(_ routes: [SettingsRoute]) {
        guard isPushed || !routes.isEmpty else { return }
        var still = Transaction()
        still.disablesAnimations = true
        withTransaction(still) { navPath = NavigationPath(routes) }
    }

    private func seen(in layout: Layout) -> [Step] {
        layout.seen(of: trail, listHidden: listHidden, panelWide: panelWide)
    }

    private func showMessage(in layout: Layout) {
        let isBeside = layout.seen(of: trail, listHidden: listHidden, panelWide: false).contains(.place)
        if isBeside { panelWide = false } else { trail.back() }
    }

    private func popNav() {
        if isPushed { navPath.removeLast() }
    }

    private func drawer(width: CGFloat) -> some View {
        let isOut = trail.isAtThreads
        let shown = isOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
        return ZStack(alignment: .leading) {
            main { slide(out: true) }
                .accessibilityHidden(isOut)
            look.deep
                .opacity((look.isDark ? 0.6 : 0.4) * shown / max(width, 1))
                .ignoresSafeArea()
                .allowsHitTesting(isOut)
                .onTapGesture { slide(out: false) }
                .accessibilityHidden(true)
            Sidebar(place: trail.place, form: .drawer, isLooking: $isLooking, choose: go)
                .frame(width: width)
                .background(look.rail.ignoresSafeArea())
                .offset(x: shown - width)
                .environment(\.isOutOfSight, shown == 0)
                .accessibilityHidden(shown == 0)
                .simultaneousGesture(drag(width: width))
            pullStrip(width: width)
        }
    }

    private func panel(_ layout: Layout, canExpand: Bool) -> some View {
        PanelPane(
            panel: Binding(
                get: { trail.panel ?? OpenPanel(thread: "", panel: "changes") },
                set: { trail.open($0) }
            ),
            canExpand: canExpand, isWide: $panelWide, isDeep: $panelIsDeep,
            showMessage: { showMessage(in: layout) }
        ) { trail.back() }
    }

    private var hasPanel: Binding<Bool> {
        Binding(get: { trail.panel != nil }, set: { if !$0, trail.panel != nil { trail.back() } })
    }

    private func besideButtons(_ layout: Layout, on edge: HorizontalEdge, keyboard: CGFloat) -> some View {
        let side = SideLayout(
            width: layout.size.width, safeTop: layout.reserved.top, edge: edge, isOpen: layout.hasColumns,
            crease: layout.crease, shown: seen(in: layout))
        let isList = side.shown == [.threads]
        return ZStack(alignment: .topLeading) {
            SidePane(step: .threads, side: side, isTyping: layout.isTyping) {
                Sidebar(
                    place: isList ? .nothing : trail.place, form: side.isOpen ? .beside : .page, isLooking: $isLooking,
                    choose: go)
            }
            SidePane(step: .place, side: side, isTyping: layout.isTyping) {
                main {}
            }
            if trail.panel != nil {
                SidePane(step: .panel, side: side, isTyping: layout.isTyping) {
                    panel(layout, canExpand: false)
                }
            }
            if !side.isOpen, !trail.isAtThreads { backStrip }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .environment(\.hasSideButtons, true)
        .animation(Motion.usual, value: side)
        .background((side.isOpen || isList ? look.rail : look.ink).ignoresSafeArea())
        .overlay {
            ZStack(alignment: .topLeading) {
                BarRoom(edge: edge, width: SideButtons.slot) { barRoom = $0 }.id(edge)
                if let barRoom {
                    let end = min(barRoom.maxY, keyboard - SideLayout.gap)
                    SideButtons(
                        trail: trail, side: side, height: max(end - barRoom.minY, SideButtons.slot),
                        isTyping: layout.isTyping, isLooking: isLooking, act: act)
                        .offset(x: barRoom.minX, y: barRoom.minY)
                }
            }
            .ignoresSafeArea()
        }
    }

    private func act(_ what: SideButtons.Act) {
        Keyboard.dismiss()
        switch what {
        case .back: trail.back()
        case .list: listHidden.toggle()
        case .look: isLooking.toggle()
        case .changes: turnPanel("changes")
        case .go(let place): go(to: place)
        }
    }

    private func turnPanel(_ kind: String) {
        if trail.showsFiles {
            trail.back()
        } else if let thread = trail.place.thread {
            gateway.panelOpen = OpenPanel(thread: thread, panel: kind)
        }
    }

    private func go(to place: Place) {
        Keyboard.dismiss()
        isLooking = false
        if place == .settings, isPushed { navPath = NavigationPath() }
        trail.go(to: place)
    }

    @ViewBuilder
    private func columns(_ layout: Layout) -> some View {
        if case .across(let crease) = layout.crease {
            aboveAndBelow(crease, layout)
        } else {
            beside(layout)
        }
    }

    private func aboveAndBelow(_ crease: ClosedRange<CGFloat>, _ layout: Layout) -> some View {
        let room = layout.room
        let column = Column.within(layout.size.width - room.leading - room.trailing)
        return VStack(spacing: 0) {
            main {}
                .environment(\.isSheet, true)
                .environment(\.sidebarIsBeside, true)
                .frame(height: max(crease.lowerBound - SideLayout.besideCrease - room.top, 0))
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                .padding(.top, room.top)
                .padding(.bottom, crease.upperBound - crease.lowerBound + SideLayout.besideCrease * 2)
            Group {
                if trail.panel != nil {
                    panel(layout, canExpand: false)
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                } else {
                    Sidebar(place: trail.place, form: .drawer, isLooking: $isLooking, choose: go)
                }
            }
            .padding(.bottom, room.bottom)
        }
        .environment(\.column, column)
        .padding(.leading, room.leading)
        .padding(.trailing, room.trailing)
        .ignoresSafeArea(.keyboard, edges: .bottom)
    }

    private func beside(_ layout: Layout) -> some View {
        let room = layout.room
        let seen = seen(in: layout)
        let hasPanel = seen.contains(.panel)
        let hasList = seen.contains(.threads)
        let hasMain = seen.contains(.place)
        return HStack(spacing: 0) {
            if hasList {
                Sidebar(
                    place: trail.place, form: .column(hide: { slide(list: false) }), isLooking: $isLooking, choose: go)
                    .frame(width: layout.sidebarWidth)
                    .padding(.leading, room.leading)
                    .padding(.top, room.top)
                    .padding(.bottom, room.bottom)
                    .ignoresSafeArea(.keyboard, edges: .bottom)
                    .transition(.move(edge: .leading))
            }
            if hasMain {
                main {
                    if hasPanel, layout.mostSteps == 2 { trail.back() }
                    slide(list: true)
                }
                .environment(\.isSheet, true)
                .environment(\.sidebarIsBeside, hasList)
                .environment(\.column, .within(layout.sheetWidth(sidebarOut: hasList, hasPanel: hasPanel)))
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                .padding(.leading, hasList ? Layout.gap : room.leading)
                .padding(.top, room.top)
                .padding(.trailing, hasPanel ? 0 : room.trailing)
                .padding(.bottom, layout.bottom)
            }
            if hasPanel {
                panel(layout, canExpand: true)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    .padding(.leading, hasMain || hasList ? Layout.gap : room.leading)
                    .padding(.top, room.top)
                    .padding(.trailing, room.trailing)
                    .padding(.bottom, layout.bottom)
            }
        }
    }

    private func pullStrip(width: CGFloat) -> some View {
        edgeStrip
            .gesture(drag(width: width))
            .allowsHitTesting(!trail.isAtThreads && !isPushed)
    }

    private var backStrip: some View {
        edgeStrip
            .gesture(
                DragGesture(minimumDistance: 12).onEnded { moved in
                    if moved.predictedEndTranslation.width > Layout.sidebar.lowerBound / 3 { act(.back) }
                })
            .allowsHitTesting(trail.last == .panel ? !panelIsDeep : !isPushed)
    }

    private var edgeStrip: some View {
        Color.clear
            .frame(width: Layout.margin)
            .contentShape(Rectangle())
            .accessibilityHidden(true)
    }

    private func main(showSidebar: @escaping () -> Void) -> some View {
        NavigationStack(path: $navPath) {
            Group {
                switch trail.place {
                case .thread(let thread):
                    ThreadScreen(
                        thread: thread, host: host,
                        showSidebar: showSidebar,
                        go: { trail.go(to: .thread($0)) },
                        openPanel: turnPanel,
                        showsFiles: trail.showsFiles
                    )
                case .newThread:
                    NewThreadScreen(showSidebar: showSidebar) { trail.go(to: .thread($0)) }
                case .settings, .usage, .profiles, .profile, .devices:
                    SettingsScreen(
                        showSidebar: showSidebar,
                        open: { navPath.append($0) }
                    )
                case .notifications:
                    NotificationsScreen(showSidebar: showSidebar) { trail.go(to: .thread($0)) }
                case .nothing:
                    Empty(showSidebar: showSidebar) { trail.go(to: .newThread) }
                }
            }
            .nativeStackRoot(depth: navPath.count)
            .navigationDestination(for: SettingsRoute.self) { route in
                Group {
                    switch route {
                    case .profiles:
                        ProfilesScreen(showSidebar: showSidebar, back: popNav) { id in
                            navPath.append(SettingsRoute.profile(id))
                        }
                    case .profile(let id):
                        ProfileScreen(id: id, showSidebar: showSidebar, back: popNav)
                    case .usage:
                        UsageScreen(showSidebar: showSidebar, back: popNav) { id in
                            navPath.append(SettingsRoute.profile(id))
                        }
                    case .devices:
                        DevicesScreen(showSidebar: showSidebar, back: popNav) { id in
                            navPath.append(SettingsRoute.device(id))
                        }
                    case .device(let id):
                        DeviceScreen(id: id, showSidebar: showSidebar, back: popNav)
                    case .speech:
                        SpeechScreen(showSidebar: showSidebar, back: popNav)
                    case .about:
                        AboutScreen(showSidebar: showSidebar, back: popNav)
                    }
                }
                .nativePushDestination()
            }
        }
    }

    private func slide(out: Bool) {
        Keyboard.dismiss()
        if out { trail.back() } else { trail.stay() }
    }

    private func slide(list isShown: Bool) {
        Keyboard.dismiss()
        listHidden = !isShown
    }

    private func drag(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 12)
            .updating($pulled) { moved, pulled, _ in pulled = moved.translation.width }
            .onEnded { moved in
                let far = moved.predictedEndTranslation.width
                if trail.isAtThreads, far < -width / 3 { slide(out: false) }
                if !trail.isAtThreads, far > width / 3 { slide(out: true) }
            }
    }
}

struct Within: View {
    let title: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            Icon(name: "corner-left-up", size: 12)
                .foregroundStyle(look.faint)
            Text(title).lineLimit(1)
        }
    }
}

private struct Staying: View {
    @Binding var trail: Trail
    @Environment(Gateway.self) private var gateway

    var body: some View {
        Color.clear.onChange(of: gateway.touched) {
            if trail.isAtThreads { trail.stay() }
        }
    }
}

struct PullRequestIcon: View {
    let pr: PullRequest
    @Environment(\.look) private var look

    var body: some View {
        Icon(name: pr.icon, size: 12).foregroundStyle(look.colour(of: pr.tone))
    }
}

struct TopBarParent {
    let title: String
    let open: () -> Void
}

struct TopBarDevice {
    let icon: String
    let name: String
}

struct Bar<Content: View>: View {
    var back: (() -> Void)?
    let showSidebar: () -> Void
    @ViewBuilder let content: Content
    @Environment(\.sidebarIsBeside) private var sidebarIsBeside
    @Environment(\.column) private var column

    var body: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
            } else if !sidebarIsBeside {
                IconButton(icon: "panel-left", name: "Show the sidebar", action: showSidebar)
            }
            content
        }
        .padding(.leading, back != nil || !sidebarIsBeside ? column.margin - IconButton.around : column.margin)
        .padding(.trailing, column.margin - IconButton.around)
        .onTopLine(height: Size.bar)
    }
}

struct TopBar<Trailing: View>: View {
    let title: String
    var note: String?
    var noteIcon: String?
    var parent: TopBarParent?
    var device: TopBarDevice?
    var pr: PullRequest?
    var back: (() -> Void)?
    let showSidebar: () -> Void
    @ViewBuilder var trailing: Trailing
    @Environment(\.look) private var look
    @Environment(\.column) private var column
    @Environment(\.hasSideButtons) private var hasSideButtons

    var body: some View {
        if hasSideButtons { oneLine } else { bar }
    }

    private var oneLine: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
                    .padding(.leading, -IconButton.around)
            }
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(title)
                    .font(.barTitle)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                    .named("Heading")
                Group {
                    if let parent {
                        Button(action: parent.open) {
                            Within(title: parent.title)
                                .frame(minHeight: Size.row)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(Press())
                        .frame(height: Size.besideTitle)
                        .accessibilityLabel("In \(parent.title)")
                        .accessibilityHint("Opens \(parent.title)")
                        .named("Back to \(parent.title)")
                    } else if let note {
                        Text(note).lineLimit(1)
                    }
                    if let device { DeviceWords(device: device).fixedSize() }
                }
                .font(.besideTitle)
                .foregroundStyle(look.quiet)
            }
            Spacer(minLength: 0)
            trailing
        }
        .padding(.horizontal, column.margin)
        .onTopLine(height: Size.row)
    }

    private var bar: some View {
        Bar(back: back, showSidebar: showSidebar) {
            if let parent {
                Button(action: parent.open) {
                    words.frame(minHeight: Size.bar).contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .accessibilityLabel([title, "in \(parent.title)", pr?.says].compactMap(\.self).joined(separator: ", "))
                .accessibilityHint("Opens \(parent.title)")
                .named("Back to \(parent.title)")
            } else {
                words
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
            }
            Spacer(minLength: 0)
            trailing
        }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
                .font(.barTitle)
                .foregroundStyle(look.text)
                .lineLimit(1)
            if note != nil || parent != nil {
                HStack(spacing: 12) {
                    if let parent {
                        Within(title: parent.title)
                    } else if let note {
                        HStack(spacing: 5) {
                            if let noteIcon { Icon(name: noteIcon, size: 12).foregroundStyle(look.faint) }
                            Text(note).lineLimit(1)
                        }
                    }
                    if let device {
                        DeviceWords(device: device).layoutPriority(1)
                    }
                    if let pr { PullRequestNumber(pr: pr) }
                }
                .font(.besideTitle)
                .foregroundStyle(look.quiet)
            }
        }
    }
}

private struct DeviceWords: View {
    let device: TopBarDevice
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            Icon(name: device.icon, size: 12).foregroundStyle(look.faint)
            Text(device.name).lineLimit(1)
        }
    }
}

private struct PullRequestNumber: View {
    let pr: PullRequest

    var body: some View {
        HStack(spacing: 5) {
            PullRequestIcon(pr: pr)
            Text("#\(String(pr.number))").monospacedDigit()
        }
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(pr.says)
    }
}

struct Empty: View {
    let showSidebar: () -> Void
    let start: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "", showSidebar: showSidebar) { EmptyView() }
            Spacer()
            VStack(spacing: 14) {
                if !gateway.isSynced {
                    if gateway.standing == .connecting {
                        ProgressView()
                    } else {
                        Text("Waiting for \(gateway.gatewayName ?? "your gateway").")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 24)
                    }
                } else {
                    Text(gateway.threads.isEmpty ? "No threads yet." : gateway.allQuiet)
                        .font(.custom(Face.slab, fixedSize: Size.title).weight(.heavy))
                        .foregroundStyle(look.text)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 24)
                    PlainButton(words: "New thread", action: start)
                }
            }
            Spacer()
        }
        .background(look.ink)
    }
}
