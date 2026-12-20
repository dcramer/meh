import SwiftUI

enum Place: Hashable {
    case thread(String)
    case newThread
    case usage
    case settings
    case profile(String)
    case devices
    case notifications
    case nothing
}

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
    let seam: Seam?

    var hasColumns: Bool { size.width >= Self.sidebar.lowerBound + Self.readable }
    var canFitThreeColumns: Bool { seam == nil && size.width >= 1080 }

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
        let end = seam.map { $0.from - Self.gap }
        return (end ?? min(max(size.width * 0.37, Self.sidebar.lowerBound), Self.sidebar.upperBound)) - room.leading
    }
    var between: CGFloat { Self.gap + (seam.map { $0.to - $0.from + Self.gap } ?? 0) }

    func sheetWidth(sidebarOut: Bool, hasPanel: Bool = false) -> CGFloat {
        if hasPanel {
            if let seam { return max(seam.from - Self.gap - room.leading, Self.readable) }
            let rest = size.width - room.leading - room.trailing - (sidebarOut ? sidebarWidth + Self.gap : 0)
            return max((rest - Self.gap) / 2, Self.readable)
        }
        return size.width - room.leading - room.trailing - (sidebarOut ? sidebarWidth + between : 0)
    }
}

extension EnvironmentValues {
    @Entry var sidebarIsBeside = false
    @Entry var isSheet = false
    @Entry var column = Column.narrow
    @Entry var sidebarIsOver = false
}

struct Shell: View {
    let host: PageHost
    let acts: Acts
    @State var sidebarOut: Bool
    @Binding var place: Place
    @State private var navPath = NavigationPath()
    @State private var promptedSignIn: SignInPrompt?
    @State private var panel: OpenPanel?
    @State private var panelWide = false
    @State private var sidebarBeforePanel: Bool?
    @GestureState private var pulled: CGFloat = 0
    @State private var reserved: EdgeInsets?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        GeometryReader { space in
            let all = space.safeAreaInsets
            let reserved = reserved ?? all
            let layout = Layout(
                size: space.size, reserved: reserved, isTyping: all.bottom > reserved.bottom + 1,
                seam: Platform.seam(in: space))
            Group {
                if layout.hasColumns {
                    columns(layout)
                        .background(look.rail.ignoresSafeArea())
                } else {
                    drawer(width: max(space.size.width - Layout.roomBeside, 0))
                        .environment(\.column, .within(space.size.width))
                        .safeAreaPadding(.top, layout.room.top)
                        .safeAreaPadding(.bottom, layout.bottom)
                        .background(look.ink.ignoresSafeArea())
                        .sheet(
                            isPresented: Binding(
                                get: { panel != nil && !layout.hasColumns },
                                set: { if !$0 { closePanel() } }
                            )
                        ) {
                            if let active = panelBinding {
                                PanelPane(panel: active, canExpand: false, isWide: $panelWide) {
                                    closePanel()
                                }
                                .presentationDetents([.large])
                                .presentationDragIndicator(.visible)
                            }
                        }
                }
            }
            .onChange(of: gateway.panelOpen) { _, incoming in
                if let incoming {
                    gateway.panelOpen = nil
                    presentPanel(incoming, layout: layout)
                }
            }
            .onChange(of: layout.hasColumns) { _, hasColumns in
                if hasColumns, panel != nil, !layout.canFitThreeColumns, sidebarOut {
                    sidebarBeforePanel = true
                    sidebarOut = false
                }
            }
            .onChange(of: Notifications.shared.wanted, initial: true) { _, wanted in
                guard let wanted else { return }
                Notifications.shared.wanted = nil
                place = wanted
                if !layout.hasColumns { slide(out: false) }
            }
        }
        .background {
            Color.clear
                .onGeometryChange(for: EdgeInsets.self, of: \.safeAreaInsets) { reserved = $0 }
                .ignoresSafeArea(.keyboard)
        }
        .modifier(Asking(acts: acts))
        .environment(acts)
        .onChange(of: acts.left) { place = .newThread }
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
        .animation(Motion.usual, value: sidebarOut)
        .animation(Motion.usual, value: panel != nil)
        .onChange(of: place) { _, now in
            syncPlace(now)
        }
        .onChange(of: navPath.count) { _, count in
            if count == 0 {
                switch place {
                case .usage, .profile, .devices:
                    place = .settings
                default:
                    break
                }
            }
        }
        .onAppear {
            syncPlace(place)
        }
    }

    private var isPushed: Bool {
        !navPath.isEmpty
    }

    private func choose(_ chosen: Place) {
        if chosen == .settings, !navPath.isEmpty {
            navPath = NavigationPath()
        }
        place = chosen
    }

    private func setNavPath(_ routes: [SettingsRoute], animated: Bool) {
        var next = NavigationPath()
        for route in routes {
            next.append(route)
        }
        if animated {
            navPath = next
        } else {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                navPath = next
            }
        }
    }

    private func syncPlace(_ now: Place) {
        switch now {
        case .thread(let thread):
            if !navPath.isEmpty { setNavPath([], animated: false) }
            if panel?.thread != thread { closePanel() }
            gateway.open = thread
            gateway.tell(["ask": "open", "thread": thread])
        case .usage:
            closePanel()
            gateway.open = nil
            gateway.tell(["ask": "close"])
            setNavPath([.usage], animated: false)
        case .profile(let id):
            closePanel()
            gateway.open = nil
            gateway.tell(["ask": "close"])
            setNavPath([.profiles, .profile(id)], animated: false)
        case .devices:
            closePanel()
            gateway.open = nil
            gateway.tell(["ask": "close"])
            setNavPath([.devices], animated: false)
        case .settings:
            closePanel()
            gateway.open = nil
            gateway.tell(["ask": "close"])
        default:
            if !navPath.isEmpty { setNavPath([], animated: false) }
            closePanel()
            gateway.open = nil
            gateway.tell(["ask": "close"])
        }
    }

    private func popNav() {
        if !navPath.isEmpty {
            navPath.removeLast()
        }
    }

    private func drawer(width: CGFloat) -> some View {
        let shown = sidebarOut ? width + min(pulled, 0) : max(min(pulled, width), 0)
        return ZStack(alignment: .leading) {
            main { slide(out: true) }
                .environment(\.sidebarIsOver, sidebarOut)
                .accessibilityHidden(sidebarOut)
            look.deep
                .opacity((look.isDark ? 0.6 : 0.4) * shown / max(width, 1))
                .ignoresSafeArea()
                .allowsHitTesting(sidebarOut)
                .onTapGesture { slide(out: false) }
                .accessibilityHidden(true)
            Sidebar(place: place, hide: nil) { chosen in
                choose(chosen)
                slide(out: false)
            }
            .frame(width: width)
            .background(look.rail.ignoresSafeArea())
            .offset(x: shown - width)
            .environment(\.isOutOfSight, shown == 0)
            .accessibilityHidden(shown == 0)
            .simultaneousGesture(drag(width: width))
            pullStrip(width: width)
        }
        .onChange(of: sidebarOut, initial: true) { gateway.tell(["ask": "covered", "on": sidebarOut]) }
    }

    private var panelBinding: Binding<OpenPanel>? {
        guard panel != nil else { return nil }
        return Binding(
            get: { panel ?? OpenPanel(thread: "", panel: "changes") },
            set: { panel = $0 }
        )
    }

    private func presentPanel(_ next: OpenPanel, layout: Layout) {
        Keyboard.dismiss()
        if panel == nil && layout.hasColumns && !layout.canFitThreeColumns && sidebarOut {
            sidebarBeforePanel = true
            sidebarOut = false
        }
        panelWide = false
        panel = next
    }

    private func closePanel() {
        panel = nil
        panelWide = false
        if let wasOpen = sidebarBeforePanel {
            sidebarBeforePanel = nil
            sidebarOut = wasOpen
        }
    }

    private func columns(_ layout: Layout) -> some View {
        let room = layout.room
        let showingPanel = panelBinding != nil
        let showSidebarCol = sidebarOut && (!showingPanel || layout.canFitThreeColumns)
        let showMainCol = !(showingPanel && panelWide && layout.seam == nil)
        return HStack(spacing: 0) {
            if showSidebarCol {
                Sidebar(place: place, hide: { slide(out: false) }) { chosen in choose(chosen) }
                    .frame(width: layout.sidebarWidth)
                    .padding(.leading, room.leading)
                    .padding(.top, room.top)
                    .padding(.bottom, room.bottom)
                    .ignoresSafeArea(.keyboard, edges: .bottom)
                    .transition(.move(edge: .leading))
            }
            if showMainCol {
                main {
                    if showingPanel && !layout.canFitThreeColumns {
                        closePanel()
                    }
                    slide(out: true)
                }
                .environment(\.isSheet, true)
                .environment(\.sidebarIsBeside, showSidebarCol)
                .environment(\.column, .within(layout.sheetWidth(sidebarOut: showSidebarCol, hasPanel: showingPanel)))
                .frame(width: showingPanel && layout.seam != nil ? layout.sidebarWidth : nil)
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                .padding(.leading, showSidebarCol ? layout.between : room.leading)
                .padding(.top, room.top)
                .padding(.trailing, showingPanel ? 0 : room.trailing)
                .padding(.bottom, layout.bottom)
            }
            if let active = panelBinding {
                PanelPane(
                    panel: active,
                    canExpand: layout.seam == nil,
                    isWide: $panelWide
                ) {
                    closePanel()
                }
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                .padding(.leading, showMainCol ? (layout.seam != nil ? layout.between : Layout.gap) : (showSidebarCol ? Layout.gap : room.leading))
                .padding(.top, room.top)
                .padding(.trailing, room.trailing)
                .padding(.bottom, layout.bottom)
            }
        }
        .onAppear { gateway.tell(["ask": "covered", "on": false]) }
    }

    private func pullStrip(width: CGFloat) -> some View {
        Color.clear
            .frame(width: Layout.margin)
            .contentShape(Rectangle())
            .gesture(drag(width: width))
            .allowsHitTesting(!sidebarOut && !isPushed)
            .accessibilityHidden(true)
    }

    private func main(showSidebar: @escaping () -> Void) -> some View {
        NavigationStack(path: $navPath) {
            Group {
                switch place {
                case .thread(let thread):
                    ThreadScreen(
                        thread: thread, host: host,
                        showSidebar: showSidebar,
                        go: { place = .thread($0) },
                        openPanel: { kind in
                            if panel?.thread == thread && panel?.panel == kind {
                                closePanel()
                            } else {
                                gateway.panelOpen = OpenPanel(thread: thread, panel: kind)
                            }
                        },
                        panelIsOpen: panel?.thread == thread
                    )
                case .newThread:
                    NewThreadScreen(showSidebar: showSidebar) { place = .thread($0) }
                case .settings, .usage, .profile, .devices:
                    SettingsScreen(
                        showSidebar: showSidebar,
                        open: { navPath.append($0) }
                    )
                case .notifications:
                    NotificationsScreen(showSidebar: showSidebar) { place = .thread($0) }
                case .nothing:
                    Empty(showSidebar: showSidebar) { place = .newThread }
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
        sidebarOut = out
    }

    private func drag(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 12)
            .updating($pulled) { moved, pulled, _ in pulled = moved.translation.width }
            .onEnded { moved in
                let far = moved.predictedEndTranslation.width
                if sidebarOut, far < -width / 3 { slide(out: false) }
                if !sidebarOut, far > width / 3 { slide(out: true) }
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
    @Environment(\.sidebarIsBeside) private var sidebarIsBeside
    @Environment(\.column) private var column

    var body: some View {
        HStack(spacing: 0) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
            } else if !sidebarIsBeside {
                IconButton(icon: "panel-left", name: "Show the sidebar", action: showSidebar)
            }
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
        .padding(.leading, back != nil || !sidebarIsBeside ? column.margin - IconButton.around : column.margin)
        .padding(.trailing, column.margin - IconButton.around)
        .frame(height: Size.bar)
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
                .font(.heading)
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
                        HStack(spacing: 5) {
                            Icon(name: device.icon, size: 12).foregroundStyle(look.faint)
                            Text(device.name).lineLimit(1)
                        }
                        .layoutPriority(1)
                    }
                    if let pr {
                        HStack(spacing: 5) {
                            PullRequestIcon(pr: pr)
                            Text("#\(String(pr.number))").monospacedDigit()
                        }
                        .fixedSize()
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(pr.says)
                    }
                }
                .font(.note)
                .foregroundStyle(look.quiet)
            }
        }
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
                Text(gateway.threads.isEmpty ? "No threads yet." : gateway.allQuiet)
                    .font(.custom(Face.slab, fixedSize: Size.title).weight(.heavy))
                    .foregroundStyle(look.text)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
                PlainButton(words: "New thread", action: start)
            }
            Spacer()
        }
        .background(look.ink)
    }
}
