import SwiftUI

struct Layout {
    static let sidebar: ClosedRange<CGFloat> = 280...320
    static let readable: CGFloat = 320
    static let gap: CGFloat = 16
    static let margin: CGFloat = 16
    static let form: CGFloat = 640
    static let narrow: CGFloat = 440

    let size: CGSize
    let reserved: EdgeInsets
    let isTyping: Bool
    let arrangement: Arrangement

    var mostColumns: Int { size.width >= 1080 ? 3 : 2 }

    func seen(of trail: Trail, listHidden: Bool, panelWide: Bool) -> [Step] {
        switch arrangement {
        case .drawer, .sideButtonsClosed:
            trail.shown(1)
        case .aboveAndBelow, .sideButtonsOpen(_, .some):
            trail.shown(2)
        case .sideButtonsOpen(_, nil):
            trail.shown(2).filter { $0 != .threads || !listHidden }
        case .columns:
            trail.shown(mostColumns).filter { step in
                switch step {
                case .threads: !listHidden
                case .place: !panelWide || trail.panel == nil
                case .panel: true
                }
            }
        }
    }

    var room: EdgeInsets {
        let beside = arrangement.isWide ? Self.gap : 0
        return EdgeInsets(
            top: max(Self.gap - reserved.top, 0), leading: max(beside - reserved.leading, 0),
            bottom: max(Self.gap - reserved.bottom, 0), trailing: max(beside - reserved.trailing, 0))
    }
    var bottom: CGFloat {
        guard isTyping else { return room.bottom }
        return arrangement.isWide ? Self.gap : 0
    }

    var sidebarWidth: CGFloat {
        min(max(size.width * 0.37, Self.sidebar.lowerBound), Self.sidebar.upperBound) - room.leading
    }

    func sheetWidth(sidebarOut: Bool, hasPanel: Bool) -> CGFloat {
        let rest = size.width - room.leading - room.trailing - (sidebarOut ? sidebarWidth + Self.gap : 0)
        return hasPanel ? max((rest - Self.gap) / 2, Self.readable) : rest
    }
}

struct OpenThreadOverview {
    let run: (String) -> Void
    func callAsFunction(_ thread: String) { run(thread) }
}

extension EnvironmentValues {
    @Entry var showSidebar: ShowSidebar?
    @Entry var openThreadOverview: OpenThreadOverview?
    @Entry var column = Column.narrow
    @Entry var isCovered = false
    @Entry var hasSideButtons = false
    @Entry var talkSize = TalkSize.onItsOwn
    @Entry var hasKeyboard = false
    @Entry var topLine = Size.bar / 2
    @Entry var bottomLine: CGFloat?
}

private struct OnTopLine: ViewModifier {
    let height: CGFloat
    @Environment(\.topLine) private var topLine
    @Environment(\.textScale) private var scale

    private func grown(_ height: CGFloat) -> CGFloat { scale.holds(height) - height }

    func body(content: Content) -> some View {
        content
            .frame(height: scale.isLarge ? nil : height)
            .holdsText(height)
            .padding(.top, topLine + (grown(Size.bar) - grown(height) - height) / 2)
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
    @State private var panelWide = false
    @State private var isLooking = false
    @State private var showsPages = false
    @State private var spaceSheetPresenting = false
    @State private var lastSpaceForm: SpaceFormState?
    @State private var permissionSheetPresenting = false
    @State private var lastPermissionSheet: PermissionSheetState?
    @State private var reserved: EdgeInsets?
    @State private var keyboard = KeyboardWatch()
    @State private var card = ThreadCard()
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale
    @Environment(\.verticalSizeClass) private var high

    var body: some View {
        BarSide { edge in
            GeometryReader { space in
                let all = space.safeAreaInsets
                let reserved = reserved ?? all
                let layout = Layout(
                    size: space.size, reserved: reserved, isTyping: all.bottom > reserved.bottom + 1,
                    arrangement: Arrangement(
                        width: space.size.width, isShort: high == .compact, buttonsOn: edge, crease: Platform.crease(in: space)))
                let isAway = !seen(in: layout).contains(.place)
                let hasPagesSheet = showsPages && gateway.hasPages
                let hasSpaceSheet = gateway.spaceForm != nil || spaceSheetPresenting
                let hasPermissionSheet = gateway.permissionSheet != nil || permissionSheetPresenting
                let isCovered = gateway.showsUsage != nil || hasPagesSheet || hasSpaceSheet || hasPermissionSheet || card.showsAll || isAway
                let hasModalPanel = layout.arrangement == .drawer && trail.panel != nil
                let hasCoveringSheet = gateway.coveringSheets > 0 || card.showsAll
                let toastsVisible = !hasCoveringSheet
                Group {
                    switch layout.arrangement {
                    case .drawer:
                        Drawer(
                            layout: layout, trail: $trail, isLooking: $isLooking, showsPages: showsPages,
                            isPushed: isPushed, go: go, showPages: openPages, backToPanel: backToPanel
                        ) { main } panel: { panel(layout) }
                    case .columns:
                        Columns(
                            layout: layout, seen: seen(in: layout), trail: $trail, listHidden: $listHidden,
                            isLooking: $isLooking, showsPages: showsPages, go: go, showPages: openPages
                        ) { main } panel: { panel(layout) }
                    case .aboveAndBelow(let crease):
                        AboveAndBelow(
                            layout: layout, crease: crease, trail: trail, isLooking: $isLooking,
                            showsPages: showsPages, go: go, showPages: openPages
                        ) { main } panel: { panel(layout) }
                    case .sideButtonsClosed(let edge), .sideButtonsOpen(let edge, _):
                        BesideButtons(
                            layout: layout, edge: edge, keyboard: space.size.height + all.top, seen: seen(in: layout),
                            trail: $trail, listHidden: $listHidden, isLooking: $isLooking, showsPages: showsPages,
                            isPushed: isPushed, panelIsDeep: trail.panel?.path.isEmpty == false,
                            go: go, showPages: openPages, turnPanel: turnPanel, backToPanel: backToPanel
                        ) { main } panel: { panel(layout) }
                    }
                }
                .overlay {
                    if !hasModalPanel && !hasCoveringSheet {
                        shellToasts(in: layout)
                    }
                }
                .environment(\.hasKeyboard, layout.isTyping)
                .environment(\.talkSize, layout.arrangement.talkSize.holding(scale))
                .background { if layout.arrangement.isWide { Staying(trail: $trail) } }
                .environment(\.isCovered, isCovered)
                .environment(\.openThreadOverview, OpenThreadOverview { thread in
                    gateway.chose(thread)
                    move(to: .thread(thread))
                    panelWide = false
                    trail.open(OpenPanel(thread: thread))
                })
                .onChange(of: isCovered, initial: true) { _, covered in
                    gateway.tell(["ask": "covered", "on": covered])
                }
                .onChange(of: toastsVisible, initial: true) { _, visible in
                    gateway.setToastsVisible(visible)
                }
                .onDisappear { gateway.setToastsVisible(false) }
                .onChange(of: isFullOfHtml(in: layout), initial: true) { _, isFull in Platform.turns = isFull }
                .onDisappear { Platform.turns = false }
                .onChange(of: card.showsAll && isAway) { _, isHidden in
                    if isHidden { bringThread(in: layout) }
                }
                .onChange(of: gateway.replyPickedFromPanel) { _, picked in
                    guard picked != nil else { return }
                    gateway.replyPickedFromPanel = nil
                    panelWide = false
                    if layout.arrangement == .drawer { trail.panel = nil }
                }
            }
            .ignoresSafeArea(keyboard.isShown && !keyboard.isOnASheet ? [] : .keyboard, edges: .bottom)
        }
        .background {
            Color.clear
                .onGeometryChange(for: EdgeInsets.self, of: \.safeAreaInsets) { reserved = $0 }
                .ignoresSafeArea(.keyboard)
        }
        .overlay { OpenThreadCard(card: card, acts: acts, go: go) }
        .modifier(Asking(acts: acts))
        .modifier(ShowsUsage { go(to: .profile($0)) })
        .environment(acts)
        .environment(card)
        .onChange(of: gateway.panelOpen) { _, incoming in
            guard let incoming else { return }
            gateway.panelOpen = nil
            Keyboard.dismiss()
            panelWide = false
            if trail.place.thread != incoming.thread {
                go(to: .thread(incoming.thread))
            }
            if trail.panel == nil { trail.open(incoming) } else { withoutMoving { trail.open(incoming) } }
        }
        .onChange(of: gateway.html.openPrompt) { _, incoming in
            guard incoming != nil else { return }
            Keyboard.dismiss()
            trail.go(to: .newThread)
        }
        .onChange(of: Notifications.shared.wanted, initial: true) { _, wanted in
            guard let wanted else { return }
            Notifications.shared.wanted = nil
            move(to: wanted)
        }
        .onChange(of: Notifications.shared.wantedSignIn, initial: true) { _, wanted in
            guard let wanted else { return }
            Notifications.shared.wantedSignIn = nil
            gateway.signIn(wanted)
        }
        .sheet(isPresented: Binding(get: { showsPages && gateway.hasPages }, set: { showsPages = $0 })) {
            PagesSheet { chosen in
                showsPages = false
                go(to: chosen)
            }
            .coversToasts()
            .environment(gateway)
            .environment(\.look, look)
        }
        .onChange(of: gateway.hasPages) { _, has in
            if !has { showsPages = false }
        }
        .onChange(of: gateway.spaceForm, initial: true) { _, next in
            if let next { lastSpaceForm = next }
        }
        .onChange(of: gateway.permissionSheet, initial: true) { _, next in
            if let next { lastPermissionSheet = next }
        }
        .sheet(
            isPresented: Binding(get: { gateway.spaceForm != nil }, set: { if !$0 { gateway.closeSpaceForm() } }),
            onDismiss: {
                spaceSheetPresenting = false
                lastSpaceForm = nil
            }
        ) {
            if let form = gateway.spaceForm ?? lastSpaceForm {
                SpaceFormSheet(form: form)
                    .coversToasts()
                    .onAppear { spaceSheetPresenting = true }
                    .environment(gateway)
                    .environment(\.look, look)
            }
        }
        .sheet(
            isPresented: Binding(get: { gateway.permissionSheet != nil }, set: { if !$0 { gateway.closePermissionSheet() } }),
            onDismiss: {
                permissionSheetPresenting = false
                lastPermissionSheet = nil
            }
        ) {
            if let sheet = gateway.permissionSheet ?? lastPermissionSheet {
                PermissionSheet(sheet: sheet)
                    .coversToasts()
                    .onAppear { permissionSheetPresenting = true }
                    .environment(gateway)
                    .environment(\.look, look)
            }
        }
        .sheet(item: Binding(get: { gateway.signInSheet }, set: { gateway.signInSheet = $0 })) { sheet in
            Group {
                switch sheet {
                case .profile(let prompt):
                    if let profile = gateway.profiles.first(where: { $0.id == prompt.profile }) {
                        AddProfileSheet(existing: profile, initialDevice: prompt.device, habitat: prompt.habitat) { _ in
                            gateway.signInSheet = nil
                        }
                        .coversToasts()
                    } else {
                        Color.clear.onAppear { gateway.signInSheet = nil }
                    }
                case .page(let url): SignInPage(url: url, done: gateway.stopSignIn).coversToasts()
                }
            }
            .environment(gateway)
            .environment(\.look, look)
        }
        .animation(Motion.usual, value: listHidden)
        .animation(Motion.usual, value: trail.last)
        .onChange(of: trail.place, initial: true) { _, now in
            card.close()
            gateway.open = now.thread
            if let thread = now.thread {
                gateway.tell(["ask": "open", "thread": thread])
            } else {
                gateway.tell(["ask": "close"])
            }
            switch now {
            case .profiles: show([.profiles])
            case .profile(let id): show([.profiles, .profile(id)])
            case .devices: show([.devices])
            case .device(let id): show([.devices, .device(id)])
            case .connectors: show([.connectors])
            case .connector(let id): show([.connectors, .connector(id)])
            case .skills: show([.skills])
            case .skillSource(let id): show([.skills, .skillSource(id)])
            case .extensions: show([.extensions])
            case .extensionDetail(let id): show([.extensions, .extensionDetail(id)])
            case .speech: show([.speech])
            case .words: show([.speech, .words])
            case .about: show([.about])
            case .credits: show([.about, .credits])
            case .licenses: show([.about, .credits, .licenses])
            case .settings: break
            default: show([])
            }
        }
        .onChange(of: navPath.count) { _, count in
            guard count == 0 else { return }
            switch trail.place {
            case .profiles, .profile, .devices, .device, .connectors, .connector, .skills, .skillSource, .extensions,
                .extensionDetail, .speech, .words, .about, .credits, .licenses:
                trail.place = .settings
            default: break
            }
        }
    }

    private var isPushed: Bool { !navPath.isEmpty || trail.behind.isEmpty && !trail.abovePage.isEmpty }

    private func show(_ routes: [SettingsRoute]) {
        guard !navPath.isEmpty || !routes.isEmpty else { return }
        var still = Transaction()
        still.disablesAnimations = true
        withTransaction(still) { navPath = NavigationPath(routes) }
    }

    private func seen(in layout: Layout) -> [Step] {
        layout.seen(of: trail, listHidden: listHidden, panelWide: panelWide)
    }

    private func isFullOfHtml(in layout: Layout) -> Bool {
        guard !layout.arrangement.isWide, gateway.showsUsage == nil, !showsPages, gateway.spaceForm == nil, !spaceSheetPresenting, gateway.permissionSheet == nil, !permissionSheetPresenting else { return false }
        switch trail.last {
        case .threads: return false
        case .place: return trail.place.thread == nil && gateway.looks.isHtml(trail.page)
        case .panel: return gateway.looks.isHtml(trail.panel?.looking)
        }
    }

    private func showMessage(in layout: Layout) {
        let isBeside = layout.seen(of: trail, listHidden: listHidden, panelWide: false).contains(.place)
        if isBeside { panelWide = false } else { trail.back() }
    }

    private func bringThread(in layout: Layout) {
        panelWide = false
        trail.stay()
        if !layout.seen(of: trail, listHidden: listHidden, panelWide: false).contains(.place) { trail.panel = nil }
    }

    private func popNav() {
        if !navPath.isEmpty { navPath.removeLast() }
    }

    @ViewBuilder
    private func shellToasts(in layout: Layout) -> some View {
        let bar = scale.holds(Size.bar)
        switch layout.arrangement {
        case .drawer:
            ToastOverlay(
                alignment: .top,
                topInset: layout.room.top + bar + 8,
                leadingInset: Layout.margin,
                trailingInset: Layout.margin
            )
        case .columns:
            ToastOverlay(
                alignment: .topTrailing,
                topInset: layout.room.top + bar + 8,
                leadingInset: Layout.margin,
                trailingInset: layout.room.trailing + Layout.margin
            )
        case .aboveAndBelow(let crease):
            let top = layout.room.top + bar + 8
            let upper = max(crease.lowerBound - SideLayout.besideCrease - top - 8, 80)
            ToastOverlay(
                alignment: .top,
                topInset: top,
                leadingInset: layout.room.leading + Layout.margin,
                trailingInset: layout.room.trailing + Layout.margin,
                maxHeight: upper
            )
        case .sideButtonsClosed(let edge), .sideButtonsOpen(let edge, _):
            let side = SideLayout(layout, on: edge, shown: seen(in: layout))
            let active = side.shown.last ?? .place
            let span = side.span(of: active)
            let leading = span.lowerBound + SideLayout.margin
            let trailing = max(layout.size.width - span.upperBound, 0) + SideLayout.margin
            let top = side.top(of: active) + max(side.topLine(in: active) + bar / 2 + 8, bar + 8)
            ToastOverlay(
                alignment: side.isOpen ? .topTrailing : .top,
                topInset: top,
                leadingInset: leading,
                trailingInset: trailing
            )
        }
    }

    @ViewBuilder
    private func panel(_ layout: Layout) -> some View {
        if let panel = trail.panel {
            let open = Binding(get: { trail.panel ?? panel }, set: { if trail.panel != nil { trail.panel = $0 } })
            PanelPane(
                open: open, canExpand: layout.arrangement == .columns,
                isModal: layout.arrangement == .drawer, isWide: $panelWide,
                showMessage: { showMessage(in: layout) },
                openThread: { thread in
                    if thread == trail.place.thread { return showMessage(in: layout) }
                    trail.opensFromPanel(thread, isExpanded: panelWide)
                },
                openProject: { project in
                    gateway.compose(project: project)
                    panelWide = false
                    go(to: .newThread)
                }
            ) { trail.back() }
            .environment(\.hasKeyboard, keyboard.isShown)
            .environment(\.isCovered, gateway.showsUsage != nil || (showsPages && gateway.hasPages) || gateway.spaceForm != nil || spaceSheetPresenting || gateway.permissionSheet != nil || permissionSheetPresenting || !seen(in: layout).contains(.panel))
        }
    }

    private var toPanel: (() -> Void)? { trail.behind.isEmpty ? nil : { backToPanel() } }

    private func backToPanel() {
        Keyboard.dismiss()
        panelWide = trail.behind.last?.isExpanded == true
        withoutMoving { trail.backToPanel() }
    }

    private func backInPage() {
        Keyboard.dismiss()
        trail.backInPage()
    }

    private func turnPanel() {
        Keyboard.dismiss()
        if trail.panel?.path.isEmpty == true {
            trail.back()
        } else if let thread = trail.place.thread {
            if trail.panel == nil { panelWide = false }
            trail.open(OpenPanel(thread: thread))
        }
    }

    private func openPages() {
        Keyboard.dismiss()
        showsPages = true
    }

    private func go(to place: Place) {
        gateway.chose(place.thread)
        move(to: place)
    }

    private func move(to place: Place) {
        Keyboard.dismiss()
        isLooking = false
        if place == .settings, !navPath.isEmpty { navPath = NavigationPath() }
        trail.go(to: place)
    }

    @ViewBuilder
    private var main: some View {
        if trail.page != nil {
            PageStack(trail: $trail) { thread in
                screen(of: thread, back: toPanel ?? { backInPage() })
            }
        } else {
            others
        }
    }

    private func screen(of thread: String, back: (() -> Void)? = nil) -> some View {
        ThreadScreen(
            thread: thread, host: host,
            go: { trail.go(to: .thread($0)) },
            turnPanel: turnPanel,
            showsPanel: trail.panel != nil,
            back: back
        )
    }

    private var others: some View {
        NavigationStack(path: $navPath) {
            Group {
                switch trail.place {
                case .thread(let thread):
                    screen(of: thread, back: toPanel)
                case .newThread:
                    NewThreadScreen { trail.go(to: .thread($0)) }
                case .settings, .profiles, .profile, .devices, .device, .connectors, .connector, .skills, .skillSource,
                    .extensions, .extensionDetail, .speech, .words, .about, .credits, .licenses:
                    SettingsScreen { navPath.append($0) }
                case .notifications:
                    NotificationsScreen { trail.go(to: .thread($0)) }
                case .artifact(let id, let name):
                    ArtifactPage(
                        thread: nil,
                        artifactId: id,
                        initialName: name,
                        buttons: nil,
                        back: { trail.back() },
                        onStartThread: { project in
                            if let project, !project.isEmpty {
                                UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject)
                                gateway.tell(["ask": "compose", "project": project])
                            }
                            trail.go(to: .newThread)
                        }
                    )
                    .id(id)
                case .nothing, .page:
                    Empty { trail.go(to: .newThread) }
                }
            }
            .nativeStackRoot(depth: navPath.count)
            .navigationDestination(for: SettingsRoute.self) { route in
                Group {
                    switch route {
                    case .profiles:
                        ProfilesScreen(back: popNav) { id in
                            navPath.append(SettingsRoute.profile(id))
                        }
                    case .profile(let id):
                        ProfileScreen(id: id, back: popNav)
                    case .devices:
                        DevicesScreen(back: popNav) { id in
                            navPath.append(SettingsRoute.device(id))
                        }
                    case .device(let id):
                        DeviceScreen(id: id, back: popNav) { thread in
                            navPath = NavigationPath()
                            trail.go(to: .thread(thread))
                        }
                    case .connectors:
                        ConnectorsScreen(back: popNav) { id in
                            navPath.append(SettingsRoute.connector(id))
                        }
                    case .connector(let id):
                        ConnectorScreen(id: id, back: popNav) { sourceId in
                            navPath.append(SettingsRoute.skillSource(sourceId))
                        }
                    case .skills:
                        SkillsScreen(back: popNav) { id in
                            navPath.append(SettingsRoute.skillSource(id))
                        }
                    case .skillSource(let id):
                        SkillSourceScreen(
                            id: id,
                            back: popNav,
                            openConnector: { navPath.append(SettingsRoute.connector($0)) },
                            openExtension: { navPath.append(SettingsRoute.extensionDetail($0)) }
                        )
                    case .extensions:
                        ExtensionsScreen(back: popNav) { id in
                            navPath.append(SettingsRoute.extensionDetail(id))
                        }
                    case .extensionDetail(let id):
                        ExtensionScreen(
                            id: id,
                            back: popNav,
                            openProfile: { navPath.append(SettingsRoute.profile($0)) },
                            openSkills: { navPath.append(SettingsRoute.skillSource($0)) },
                            openPage: { whereTo in
                                navPath = NavigationPath()
                                trail.go(to: .page(whereTo))
                            }
                        )
                    case .speech:
                        SpeechScreen(back: popNav) { navPath.append(SettingsRoute.words) }
                    case .words:
                        WordsScreen(back: popNav)
                    case .about:
                        AboutScreen(back: popNav) { navPath.append(SettingsRoute.credits) }
                    case .credits:
                        CreditsScreen(back: popNav) { navPath.append(SettingsRoute.licenses) }
                    case .licenses:
                        LicensesScreen(back: popNav)
                    }
                }
                .nativePushDestination()
            }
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

struct EdgeStrip: View {
    private static let far = Layout.sidebar.lowerBound / 3

    var height: CGFloat?

    func goesBack(_ back: @escaping () -> Void) -> some View {
        gesture(
            DragGesture(minimumDistance: 12).onEnded { moved in
                if moved.predictedEndTranslation.width > Self.far { back() }
            })
    }

    var body: some View {
        Color.clear
            .frame(width: Layout.margin, height: height)
            .contentShape(Rectangle())
            .frame(maxHeight: .infinity, alignment: .top)
            .accessibilityHidden(true)
    }
}
