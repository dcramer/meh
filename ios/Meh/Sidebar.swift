import SwiftUI

struct HeardFound: Equatable, Sendable {
    let typed: String
    let groups: [FoundGroup]
    let empty: String?
    let note: String?
}

struct FoundMessage: Equatable, Sendable {
    struct Part: Equatable, Sendable {
        let text: String
        let isFound: Bool
    }

    let seq: UInt64
    let words: [String]
    let icon: String?
    let parts: [Part]

    var line: String { parts.map(\.text).joined() }

    init?(_ said: [String: Any]) {
        guard let seq = (said["seq"] as? NSNumber)?.uint64Value else { return nil }
        self.seq = seq
        words = said["words"] as? [String] ?? []
        icon = said["icon"] as? String
        parts = (said["parts"] as? [[String: Any]] ?? []).map {
            Part(text: $0["text"] as? String ?? "", isFound: $0["found"] as? Bool ?? false)
        }
    }
}

struct FoundGroup: Identifiable, Equatable, Sendable {
    let name: String
    let found: [Found]
    var id: String { name }
}

struct Found: Identifiable, Equatable, Sendable {
    let id: Int
    let title: String
    let detail: String
    let age: String
    let icon: String?
    let projectIcon: ProjectIconInfo?
    let isArchived: Bool
    let state: RowState
    let working: Bool
    let place: Place?
    let project: String?
    let opensNewSpace: Bool
    let message: FoundMessage?

    var said: String {
        [title, isArchived ? "Archived" : "", detail, age, message?.line ?? ""].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

private struct RenamedArtifact: Identifiable {
    let id: String
    let name: String
}

struct Sidebar: View {
    enum Form {
        case drawer
        case column(hide: () -> Void)
        case beside
        case page
    }

    fileprivate static let toIcon: CGFloat = 7
    fileprivate static let face: CGFloat = 18
    fileprivate static let markGap: CGFloat = 8
    fileprivate static let toWords: CGFloat = 33
    private static let markColumn = 15 - Size.row / 2

    let place: Place
    let form: Form
    @Binding var isLooking: Bool
    var showsPages = false
    let showPages: () -> Void
    let choose: (Place) -> Void
    @State private var looking = ""
    @FocusState private var searching: Bool
    @State private var found: [FoundGroup] = []
    @State private var nothingFound: String?
    @State private var foundNote: String?
    @State private var showsReachability = false
    @State private var renamingArtifact: RenamedArtifact?
    @State private var visibleFound: Set<String> = []
    @State private var drag = RowDrag()
    @State private var menu = RowMenu()
    @AppStorage("other_threads_open") private var otherThreadsOpen = false
    @AppStorage(FoldedSections.key) private var foldedSections = FoldedSections()
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(\.look) private var look
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.textScale) private var scale
    @Environment(\.openThreadOverview) private var openThreadOverview
    @Environment(\.scenePhase) private var scenePhase

    private var whenThreadsShow: String {
        "Threads will show up once \(gateway.gatewayName ?? "your gateway") is back."
    }

    private var gutter: EdgeInsets {
        if case .column = form { return EdgeInsets() }
        return EdgeInsets(top: 0, leading: 8, bottom: 0, trailing: 8)
    }
    private var hide: (() -> Void)? {
        if case .column(let hide) = form { hide } else { nil }
    }
    private var isPage: Bool {
        if case .page = form { true } else { false }
    }
    private var hasNewThread: Bool {
        guard gateway.canOperate else { return false }
        return switch form {
        case .drawer, .column: true
        case .beside, .page: false
        }
    }
    private var hasTyped: Bool { !looking.trimmingCharacters(in: .whitespaces).isEmpty }
    private var isInSettings: Bool {
        switch place {
        case .settings, .profiles, .profile, .devices, .device, .connectors, .connector, .skills, .skillSource,
            .extensions, .extensionDetail, .speech, .words, .about, .credits, .licenses:
            true
        default: false
        }
    }
    private var isOnUnpinnedPage: Bool {
        guard case .page(let on) = place else { return false }
        return gateway.page(for: on)?.isPinned == false
    }
    private var barHeight: CGFloat { TalkSize.besideOthers.holding(scale).height }

    private func foundKey(_ group: String, _ id: Int) -> String { "\(group):\(id)" }

    private var activeFoundRings: [String] {
        var keys: [String] = []
        for group in found {
            for item in group.found where item.icon == nil && item.state == .working && item.working {
                let key = foundKey(group.name, item.id)
                if visibleFound.contains(key) && !keys.contains(key) { keys.append(key) }
            }
        }
        return keys
    }

    var body: some View {
        let foundRings = activeFoundRings
        VStack(spacing: 0) {
            head
            if gateway.hasConnectionBox {
                ConnectionBox { showsReachability = true }
                    .padding(.bottom, 4)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if !hasTyped {
                        if !gateway.pinnedPages.isEmpty || !gateway.pinnedArtifacts.isEmpty {
                            VStack(alignment: .leading, spacing: Size.betweenThreads) {
                                ForEach(gateway.pinnedPages) { page in
                                    PageRow(page: page, isOpen: place == .page(page.place)) {
                                        go(.page(page.place))
                                    }
                                }
                                ForEach(gateway.pinnedArtifacts) { item in
                                    let isOpen = selectedArtifact == item.id
                                    HStack(spacing: 0) {
                                        Button {
                                            go(.artifact(item.id, item.name))
                                        } label: {
                                            HStack(spacing: 10) {
                                                Icon(name: item.icon, size: Size.markColumn)
                                                    .foregroundStyle(isOpen ? look.text : look.quiet)
                                                    .frame(width: Size.projectTile, height: Size.projectTile)
                                                Text(item.name)
                                                    .font(.threadTitle)
                                                    .foregroundStyle(isOpen ? look.text : look.thread)
                                                    .lineLimit(1)
                                                    .frame(maxWidth: .infinity, alignment: .leading)
                                            }
                                            .padding(.leading, Self.toIcon)
                                            .padding(.trailing, 4)
                                            .holdsText(Size.thread)
                                            .contentShape(Rectangle())
                                        }
                                        .buttonStyle(Press())
                                        Menu {
                                            ArtifactMenu(menu: item.menu ?? []) { run($0, on: item.id, named: item.name) }
                                        } label: {
                                            Icon(name: "ellipsis", size: 14)
                                                .foregroundStyle(look.faint)
                                                .frame(width: 44, height: 44)
                                                .contentShape(Rectangle())
                                        }
                                        .menuStyle(.button)
                                        .buttonStyle(Press())
                                        .accessibilityLabel("More for \(item.name)")
                                    }
                                    .background {
                                        RoundedRectangle(cornerRadius: Rounded.control)
                                            .fill(isOpen ? look.pick : .clear)
                                    }
                                    .contextMenu {
                                        ArtifactMenu(menu: item.menu ?? []) { run($0, on: item.id, named: item.name) }
                                    }
                                }
                            }
                            .padding(.top, 4)
                        }
                        ForEach(Array(gateway.sections.enumerated()), id: \.element.id) { index, section in
                            if index > 0 || !gateway.pinnedPages.isEmpty || !gateway.pinnedArtifacts.isEmpty {
                                Color.clear.frame(height: Size.aboveSection)
                            }
                            rows(of: section)
                        }
                        if gateway.hasView && gateway.sections.isEmpty && gateway.pinnedPages.isEmpty && gateway.pinnedArtifacts.isEmpty {
                            emptyState
                        }
                    } else {
                        ForEach(Array(found.enumerated()), id: \.element.id) { index, group in
                            if index > 0 {
                                Color.clear.frame(height: Size.aboveProject)
                            }
                            rows(of: group, rings: foundRings)
                        }
                        if let nothingFound {
                            Text(nothingFound)
                                .font(.threadTitle)
                                .foregroundStyle(look.quiet)
                                .padding(Self.toIcon)
                        }
                        if let foundNote {
                            Text(foundNote)
                                .font(.note)
                                .foregroundStyle(look.quiet)
                                .padding(Self.toIcon)
                        }
                    }
                }
                .padding(.bottom, Self.toIcon)
                .background {
                    RowMenuInteraction(menu: menu, drag: drag, selectedThread: selectedThread, gateway: gateway, acts: acts)
                }
                .coordinateSpace(.named(RowDrag.space))
            }
            .sensoryFeedback(trigger: [drag.before, drag.over]) { _, _ in drag.row == nil ? nil : .selection }
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
            .refreshable { await gateway.refresh() }
            bottomBar
        }
        .padding(gutter)
        .ignoresSafeArea(isLooking ? [] : .keyboard, edges: .bottom)
        .task(id: Asks(typed: looking, isOnline: gateway.standing == .online)) { await search() }
        .onChange(of: gateway.sections) { drag.update(gateway.sections) }
        .onChange(of: scenePhase) { if scenePhase != .active { drag.cancel() } }
        .onChange(of: gateway.found) { _, heard in show(heard) }
        .onChange(of: found) { _, groups in pruneVisibleFound(in: groups) }
        .onChange(of: isLooking) {
            drag.cancel()
            if isLooking {
                if Shot.asked == nil { searching = true }
            } else {
                stopLooking()
            }
        }
        .onChange(of: searching) {
            if searching {
                isLooking = true
            } else if looking.isEmpty {
                isLooking = false
            }
        }
        .onAppear {
            if let typed = Shot.asked?.typed { (looking, isLooking) = (typed, true) }
        }
        .sheet(isPresented: $showsReachability) {
            ReachabilitySheet()
                .coversToasts()
                .environment(gateway)
                .environment(\.look, look)
                .presentationDetents([.height(scale.holds(290)), .medium])
                .presentationDragIndicator(.visible)
        }
        .sheet(item: $renamingArtifact) { artifact in
            NameDialog(title: "Rename this artifact", action: "Rename", label: "Name", initial: artifact.name) { name in
                if name != artifact.name { gateway.artifact.rename(artifact: artifact.id, name: name) }
            }
        }
    }

    @ViewBuilder
    private var emptyState: some View {
        if gateway.isSynced {
            Text("No threads yet.")
                .font(.threadTitle)
                .foregroundStyle(look.quiet)
                .padding(Self.toIcon)
        } else if gateway.standing == .connecting {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading threads…")
                    .font(.threadTitle)
                    .foregroundStyle(look.quiet)
            }
            .padding(Self.toIcon)
        } else {
            Text(whenThreadsShow)
                .font(.threadTitle)
                .foregroundStyle(look.quiet)
                .padding(Self.toIcon)
        }
    }

    private func pruneVisibleFound(in groups: [FoundGroup]) {
        let alive = Set(groups.flatMap { group in group.found.map { foundKey(group.name, $0.id) } })
        visibleFound.formIntersection(alive)
    }

    private var selectedThread: String? {
        guard case .thread(let open) = place else { return nil }
        return gateway.threads[open]?.top ?? open
    }

    private var selectedArtifact: String? {
        guard case .artifact(let id, _) = place else { return nil }
        return id
    }

    @ViewBuilder
    private func rows(of section: SidebarSection) -> some View {
        SectionToggle(section: section) { toggle(section) }
        if ["spaces", "pinned"].contains(section.group) {
            VStack(alignment: .leading, spacing: 0) { threads(in: section) }
        } else {
            threads(in: section)
        }
    }

    private func threads(in section: SidebarSection) -> some View {
        let selected = selectedThread
        return ForEach(drag.rows(of: section)) { row in
            let isRowOpen = selected == row.thread
            let rowArtifacts = row.artifacts ?? []
            let totalArtifacts = row.totalArtifacts ?? rowArtifacts.count
            let hasArtifacts = totalArtifacts > 0
            let isExpanded = hasArtifacts && (row.artifactsExpanded ?? false)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 0) {
                    RowView(
                        row: row,
                        isOpen: isRowOpen,
                        isRaised: drag.isRaised(row.id),
                        menu: menu
                    ) {
                        go(.thread(row.thread))
                    }
                    if hasArtifacts {
                        Button {
                            gateway.tell(["ask": "toggle_thread_artifacts", "thread": row.thread])
                        } label: {
                            Icon(name: isExpanded ? "chevron-down" : "chevron-right", size: 13)
                                .foregroundStyle(look.faint)
                                .frame(width: 44, height: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(Press())
                        .accessibilityLabel("\(isExpanded ? "Collapse" : "Expand") \(row.title) artifacts")
                    }
                }
                if isExpanded {
                    VStack(alignment: .leading, spacing: 1) {
                        ForEach(rowArtifacts) { art in
                            let isArtOpen = selectedArtifact == art.id
                            HStack(spacing: 0) {
                                Button {
                                    go(.artifact(art.id, art.name))
                                } label: {
                                    HStack(spacing: 8) {
                                        Icon(name: art.icon, size: 14)
                                            .foregroundStyle(isArtOpen ? look.text : look.quiet)
                                            .frame(width: 16, height: 16)
                                        Text(art.name)
                                            .font(.control)
                                            .foregroundStyle(isArtOpen ? look.text : look.quiet)
                                            .lineLimit(1)
                                        Spacer(minLength: 4)
                                        if art.hasErrors {
                                            Circle()
                                                .fill(look.failed)
                                                .frame(width: 6, height: 6)
                                        }
                                    }
                                    .padding(.leading, 8)
                                    .padding(.trailing, 4)
                                    .frame(minHeight: 44)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(Press())
                                Menu {
                                    ArtifactMenu(menu: art.menu ?? []) { run($0, on: art.id, named: art.name) }
                                } label: {
                                    Icon(name: "ellipsis", size: 14)
                                        .foregroundStyle(look.faint)
                                        .frame(width: 44, height: 44)
                                        .contentShape(Rectangle())
                                }
                                .menuStyle(.button)
                                .buttonStyle(Press())
                                .accessibilityLabel("More for \(art.name)")
                            }
                            .background(
                                isArtOpen ? look.pick : Color.clear,
                                in: RoundedRectangle(cornerRadius: Rounded.control)
                            )
                        }
                        let extra = max(0, totalArtifacts - rowArtifacts.count)
                        if extra > 0 {
                            Button {
                                if let openThreadOverview {
                                    openThreadOverview(row.thread)
                                } else {
                                    go(.thread(row.thread))
                                }
                            } label: {
                                Text("\(extra) more…")
                                    .font(.note)
                                    .foregroundStyle(look.faint)
                                    .padding(.horizontal, 8)
                                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(Press())
                        }
                    }
                    .padding(.leading, 10)
                    .overlay(alignment: .leading) {
                        Rectangle()
                            .fill(look.line)
                            .frame(width: 1)
                    }
                    .padding(.leading, 17)
                    .padding(.vertical, 2)
                }
            }
            .modifier(DraggableRow(id: row.id, drag: drag))
        }
    }

    private func toggle(_ section: SidebarSection) {
        let isFolded = section.folded ?? false
        if section.group == "other" {
            otherThreadsOpen = isFolded
        } else {
            foldedSections.set(section.group, isFolded: !isFolded)
        }
    }

    private func rows(of group: FoundGroup, rings: [String]) -> some View {
        let turnCount = max(rings.count, 1)
        return Section {
            ForEach(group.found) { found in
                let key = foundKey(group.name, found.id)
                let turnIndex = rings.firstIndex(of: key) ?? 0
                FoundRow(found: found, turnIndex: turnIndex, turnCount: turnCount) { open(found) }
                    .onScrollVisibilityChange(threshold: 0.25) { visible in
                        if visible {
                            visibleFound.insert(key)
                        } else {
                            visibleFound.remove(key)
                        }
                    }
            }
        } header: {
            heading(group.name)
        }
    }

    private func heading(_ name: String) -> some View {
        Text(name)
            .font(.barTitle)
            .foregroundStyle(look.text)
            .lineLimit(1)
            .padding(.horizontal, Self.toIcon)
            .frame(maxWidth: .infinity, alignment: .leading)
            .holdsText(Size.project)
            .background(look.rail)
            .accessibilityAddTraits(.isHeader)
    }

    private func open(_ found: Found) {
        if found.opensNewSpace {
            stopLooking()
            Keyboard.dismiss()
            gateway.openSpaceForm()
            return
        }
        guard let place = found.place else { return }
        if let project = found.project {
            UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject)
            gateway.tell(["ask": "compose", "project": project])
        }
        go(place)
        if let message = found.message, let thread = place.thread { gateway.jump(to: thread, at: message) }
    }

    private func go(_ chosen: Place) {
        stopLooking()
        choose(chosen)
    }

    private func run(_ item: ArtifactMenuItem, on artifact: String, named name: String) {
        if let command = item.command { return gateway.artifact.send(command, for: artifact) }
        switch item.opens {
        case "artifact": go(.artifact(artifact, name))
        case "rename": renamingArtifact = RenamedArtifact(id: artifact, name: name)
        default: break
        }
    }

    private func stopLooking() {
        searching = false
        isLooking = false
        looking = ""
    }

    private struct Asks: Equatable {
        let typed: String
        let isOnline: Bool
    }

    private func search() async {
        if hasTyped { try? await Task.sleep(for: .milliseconds(120)) }
        guard !Task.isCancelled else { return }
        let typed = looking.trimmingCharacters(in: .whitespaces)
        guard !typed.isEmpty else {
            (found, nothingFound, foundNote, gateway.found) = ([], nil, nil, nil)
            gateway.tell(["ask": "jump", "typed": ""])
            return
        }
        gateway.tell(["ask": "jump", "typed": typed])
    }

    private func show(_ heard: HeardFound?) {
        let typed = looking.trimmingCharacters(in: .whitespaces)
        guard let heard, heard.typed == typed else { return }
        (found, nothingFound, foundNote) = (heard.groups, heard.empty, heard.note)
    }

    static func read(_ groups: [[String: Any]]) -> [FoundGroup] {
        groups.map { group in
            let its = group["found"] as? [[String: Any]] ?? []
            return FoundGroup(name: group["name"] as? String ?? "", found: its.enumerated().map(Self.read))
        }
    }

    private static func read(_ at: Int, _ one: [String: Any]) -> Found {
        let place = one["place"] as? [String: Any] ?? [:]
        let goes: Place? =
            if place["page"] != nil { .page(Where(place)) }
            else if let artifact = place["artifact"] as? String {
                .artifact(artifact, place["name"] as? String ?? (one["title"] as? String ?? "Artifact"))
            }
            else if let thread = place["thread"] as? String { .thread(thread) }
            else if place["new_thread"] != nil || place["project"] != nil { .newThread }
            else if let profile = place["profile"] as? String { .profile(profile) }
            else if let device = place["device"] as? String { .device(device) }
            else if let connector = place["connector"] as? String { .connector(connector) }
            else if let source = place["skill_source"] as? String { .skillSource(source) }
            else if let settings = place["settings"] as? String {
                switch settings {
                case "Devices": .devices
                case "Profiles": .profiles
                case "Connectors": .connectors
                case "Skills": .skills
                case "Extensions": .extensions
                default: .settings
                }
            }
            else if place["notifications"] != nil { .notifications }
            else { nil }
        let projectIcon: ProjectIconInfo? = (one["project_icon"] as? [String: Any]).flatMap { raw in
            guard let kind = raw["kind"] as? String else { return nil }
            return ProjectIconInfo(
                kind: kind,
                label: raw["label"] as? String,
                tint: raw["tint"] as? Int,
                glyph: raw["glyph"] as? String,
                imageSum: raw["image_sum"] as? String,
                fadesOnDark: raw["fades_on_dark"] as? Bool,
                fadesOnLight: raw["fades_on_light"] as? Bool
            )
        }
        return Found(
            id: at,
            title: one["title"] as? String ?? "",
            detail: one["detail"] as? String ?? "",
            age: one["age"] as? String ?? "",
            icon: one["icon"] as? String,
            projectIcon: projectIcon,
            isArchived: one["archived"] as? Bool ?? false,
            state: (one["state"] as? String).flatMap(RowState.init(rawValue:)) ?? .quiet,
            working: one["working"] as? Bool ?? false,
            place: goes,
            project: place["page"] == nil ? place["project"] as? String : nil,
            opensNewSpace: place["new_space"] != nil,
            message: (one["said"] as? [String: Any]).flatMap(FoundMessage.init)
        )
    }

    private var head: some View {
        let size = isPage ? Size.nameByCamera : Size.name
        let larger = size / Size.name
        let face = gateway.hasConnectionBox ? Icons.mehAsleep : Icons.meh
        return HStack(spacing: (Self.toWords - Self.toIcon - Self.face) * larger) {
            Icon(name: face, size: Self.face * larger).foregroundStyle(look.text)
            Text("meh")
                .font(.name(size, tight: 0.03))
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
                .named("Logo")
            if let note = gateway.syncNote, note.isUpdating { SyncNoteLabel(note: note).padding(.leading, 10) }
            Spacer(minLength: 0)
            if !isPage {
                HStack(spacing: 0) {
                    if gateway.hasPages {
                        IconButton(
                            icon: "layout-grid",
                            name: "Pages",
                            says: gateway.pagesLabel,
                            isOn: showsPages || isOnUnpinnedPage,
                            unreadTone: gateway.unpinnedPagesUnread,
                            cutout: look.rail
                        ) {
                            stopLooking()
                            showPages()
                        }
                    }
                    IconButton(icon: Icons.settings, name: "Settings", isOn: isInSettings) { go(.settings) }
                    if let hide { IconButton(icon: "panel-left", name: "Hide the sidebar", action: hide) }
                }
                .padding(.trailing, Self.markColumn)
            }
        }
        .padding(.leading, Self.toIcon)
        .onTopLine(height: Size.bar)
    }

    private var bottomBar: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                Icon(name: "search", size: Size.iconAlone).foregroundStyle(look.quiet)
                TextField(
                    "Jump to anything",
                    text: $looking,
                    prompt: Text("Jump to anything").foregroundStyle(look.quiet)
                )
                .font(.threadTitle)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit {
                    if let first = found.first?.found.first { open(first) }
                }
                .focused($searching)
                .named("Jump to anything")
                if isLooking || !looking.isEmpty {
                    IconButton(icon: "x", name: "Stop looking", action: stopLooking)
                }
            }
            .padding(.leading, 14)
            .padding(.trailing, isLooking || !looking.isEmpty ? 2 : 14)
            .frame(maxWidth: .infinity)
            .frame(minHeight: barHeight)
            .background(look.composer, in: Capsule())
            .outlined(Capsule())
            if !isLooking && !isPage {
                Bell(isOn: place == .notifications, size: barHeight) {
                    go(.notifications)
                }
            }
            if !isLooking && hasNewThread {
                Button {
                    go(.newThread)
                } label: {
                    Icon(name: "new-thread", size: Size.iconAlone)
                        .foregroundStyle(look.ink)
                        .frame(width: barHeight, height: barHeight)
                        .background(look.main, in: Circle())
                        .contentShape(Circle())
                }
                .buttonStyle(Press())
                .contentShape(.contextMenuPreview, Circle())
                .contextMenu {
                    if gateway.canCreateSpace {
                        Button {
                            go(.newThread)
                        } label: {
                            Text("New thread")
                            Drawings.shared.inMenu("new-thread")
                        }
                        .named("New thread")
                        Button {
                            stopLooking()
                            Keyboard.dismiss()
                            gateway.openSpaceForm()
                        } label: {
                            Text("New space")
                            Drawings.shared.inMenu(Icons.space)
                        }
                        .named("New space")
                    }
                }
                .accessibilityLabel("New thread")
                .accessibilityAddTraits(place == .newThread ? .isSelected : [])
                .named("New thread")
            }
        }
        .padding(.top, 8)
        .padding(.bottom, bottomLine ?? (isLooking ? 8 : 0))
    }
}

struct FoldedSections: RawRepresentable, Equatable {
    static let key = "folded_sections"

    private(set) var groups: Set<String> = []

    init() {}
    init(rawValue: String) { groups = Set(rawValue.split(separator: ",").map(String.init)) }

    var rawValue: String { groups.sorted().joined(separator: ",") }

    mutating func set(_ group: String, isFolded: Bool) {
        if isFolded { groups.insert(group) } else { groups.remove(group) }
    }
}

private struct SectionToggle: View {
    let section: SidebarSection
    let action: () -> Void
    @Environment(\.look) private var look

    private var isFolded: Bool { section.folded ?? false }

    private var says: String {
        let does = "\(isFolded ? "Expand" : "Collapse") \(section.name)"
        guard let hides = section.hides, !hides.says.isEmpty else { return does }
        return "\(does), \(hides.says)"
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Text(section.name)
                    .font(.sans(Size.label, .medium))
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                Icon(name: isFolded ? "chevron-right" : "chevron-down", size: 13)
                    .foregroundStyle(look.faint)
                if let hides = section.hides { StateMark(state: hides.state) }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, Sidebar.toIcon)
            .holdsText(Size.thread)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(says)
        .named(section.name)
    }
}

private struct PageRow: View {
    let page: SidebarPage
    let isOpen: Bool
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let ground = isOpen ? look.pick : look.rail
        Button(action: action) {
            HStack(spacing: 10) {
                Icon(name: page.icon, size: Size.markColumn)
                    .foregroundStyle(isOpen ? look.text : look.quiet)
                    .frame(width: Size.markColumn, height: Size.markColumn)
                    .overlay(alignment: .topTrailing) {
                        if let unread = page.unread, !unread.isEmpty {
                            Circle()
                                .fill(look.pageUnread(unread))
                                .frame(width: 6, height: 6)
                                .background { Circle().fill(ground).frame(width: 9, height: 9) }
                                .offset(x: 2, y: -2)
                                .allowsHitTesting(false)
                        }
                    }
                    .frame(width: Size.projectTile, height: Size.projectTile)
                Text(page.name)
                    .font(.threadTitle)
                    .foregroundStyle(isOpen ? look.text : look.thread)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, Sidebar.toIcon)
            .holdsText(Size.thread)
            .background {
                RoundedRectangle(cornerRadius: Rounded.control)
                    .fill(isOpen ? look.pick : .clear)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .contextMenu {
            Button {
                gateway.pinPage(extension: page.extensionId, page: page.page, pinned: false)
            } label: {
                Text("Unpin")
                Drawings.shared.inMenu("pin-off")
            }
            .named("Unpin")
        }
        .accessibilityAddTraits(isOpen ? .isSelected : [])
        .named(page.name)
    }
}

private let phoneUpdateURL = URL(string: "https://testflight.apple.com/join/mAKDsWTp")!

private struct ConnectionBox: View {
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.openURL) private var openURL

    private var isNoInternet: Bool {
        if case .offline = gateway.standing, !gateway.isNetworkSatisfied { return true }
        return false
    }

    private var isTooOld: Bool {
        if case .tooOld = gateway.standing { return true }
        return false
    }

    private var iconName: String {
        isTooOld ? Icons.updateAvailable : Icons.offline
    }

    private var iconColor: Color {
        isTooOld ? look.needsYou : look.failed
    }

    private var words: String {
        if isNoInternet { return "No internet" }
        return gateway.trouble ?? ""
    }

    @ViewBuilder
    private var mark: some View {
        if gateway.isUpdating && !isNoInternet {
            Spinner(size: Size.markColumn)
        } else {
            Icon(name: iconName, size: Size.markColumn).foregroundStyle(iconColor)
        }
    }

    private var unsent: String? {
        guard !isTooOld, gateway.outboxWaiting > 0 else { return nil }
        return "\(gateway.outboxWaiting) unsent"
    }

    private var accessibilityText: String {
        if let unsent { return "\(words), \(unsent)" }
        return words
    }

    var body: some View {
        HStack(spacing: 0) {
            Button(action: action) {
                HStack(spacing: 0) {
                    mark
                        .frame(width: Size.projectTile)
                        .padding(.leading, Sidebar.toIcon)
                        .padding(.trailing, 10)
                    Text(words)
                        .font(.reading)
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if let unsent {
                        Text(unsent)
                            .font(.label)
                            .monospacedDigit()
                            .foregroundStyle(look.quiet)
                            .fixedSize()
                            .padding(.leading, 8)
                    }
                    if !isTooOld && !isNoInternet {
                        Icon(name: "chevron-right", size: 16)
                            .foregroundStyle(look.quiet)
                            .padding(.leading, 6)
                            .padding(.trailing, 10)
                    } else if !isTooOld {
                        Spacer().frame(width: 14)
                    }
                }
                .holdsText(Size.row)
                .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .accessibilityLabel(accessibilityText)
            .named("Reachability")
            if isTooOld {
                Button {
                    openURL(phoneUpdateURL)
                } label: {
                    Text("Update")
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.ink)
                        .padding(.horizontal, 14)
                        .frame(minHeight: 32)
                        .background(look.main, in: RoundedRectangle(cornerRadius: Rounded.control))
                        .padding(.leading, 8)
                        .padding(.trailing, 6)
                        .frame(minHeight: Size.row)
                        .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .fixedSize()
                .named("Update")
            }
        }
        .outlined(RoundedRectangle(cornerRadius: Rounded.card))
    }
}

private struct ReachabilitySheet: View {
    @State private var retrying = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    private var isNoInternet: Bool {
        if case .offline = gateway.standing, !gateway.isNetworkSatisfied { return true }
        return false
    }

    private var headline: String {
        if isNoInternet { return "No internet connection" }
        return gateway.trouble ?? "Gateway offline"
    }

    private var detail: String {
        if isNoInternet {
            return "meh will reconnect automatically once this \(Platform.device) is back online."
        }
        switch gateway.standing {
        case .offline(_, _, let why):
            return why ?? ""
        case .tooOld(_, let why):
            return why
        default:
            return ""
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                if gateway.isUpdating && !isNoInternet {
                    Spinner(size: Size.markColumn)
                } else {
                    StateMark(state: .failed)
                }
                Text(headline)
                    .font(.barTitle)
                    .foregroundStyle(look.text)
            }
            .padding(.bottom, 6)

            if !detail.isEmpty {
                Text(detail)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, 14)
            }

            VStack(spacing: 0) {
                detailRow("This \(Platform.device)", value: gateway.networkLabel)
                if let address = gateway.gatewayAddress {
                    detailRow("Address", value: address, isMono: true)
                }
                if let lastHeard = gateway.lastHeardAt {
                    detailRow("Last heard", value: lastHeard.formatted(.relative(presentation: .named)))
                }
                if gateway.outboxWaiting > 0 {
                    let count = gateway.outboxWaiting
                    detailRow("Waiting", value: count == 1 ? "1 message" : "\(count) messages")
                }
            }
            .padding(.vertical, 6)
            .overlay(alignment: .top) { Rectangle().fill(look.line.opacity(0.6)).frame(height: 1) }
            .overlay(alignment: .bottom) { Rectangle().fill(look.line.opacity(0.6)).frame(height: 1) }

            Spacer(minLength: 14)

            if gateway.canLookAgain {
                Button {
                    retry()
                } label: {
                    Group {
                        if retrying {
                            ProgressView().controlSize(.small).tint(look.ink)
                        } else {
                            Text("Try again").font(.sans(Size.control, .semibold))
                        }
                    }
                    .foregroundStyle(look.ink)
                    .frame(maxWidth: .infinity)
                    .holdsText()
                    .background(look.main, in: RoundedRectangle(cornerRadius: Rounded.card))
                }
                .buttonStyle(Press())
                .disabled(retrying)
                .named("Try again")
            } else {
                Button {
                    openURL(phoneUpdateURL)
                } label: {
                    Text("Update")
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.ink)
                        .frame(maxWidth: .infinity)
                        .holdsText()
                        .background(look.main, in: RoundedRectangle(cornerRadius: Rounded.card))
                }
                .buttonStyle(Press())
                .named("Update")
            }
        }
        .padding(.horizontal, Layout.margin)
        .padding(.top, 20)
        .padding(.bottom, Layout.margin)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(look.ink)
        .onChange(of: gateway.standing) {
            if gateway.standing == .online { dismiss() }
        }
    }

    private func detailRow(_ name: String, value: String, isMono: Bool = false) -> some View {
        BesideOrBelow(alignment: .firstTextBaseline, spacing: 12) {
            Text(name)
                .font(.note)
                .foregroundStyle(look.quiet)
        } second: {
            Text(value)
                .font(isMono ? .mono(Size.note) : .note)
                .foregroundStyle(look.text)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.vertical, 5)
    }

    private func retry() {
        retrying = true
        gateway.lookAgain()
        Task {
            try? await Task.sleep(for: .milliseconds(1200))
            retrying = false
        }
    }
}

private struct ProjectTile: View {
    let icon: ProjectIconInfo?
    let state: RowState
    let working: Bool
    let isOpen: Bool
    let isRaised: Bool
    @Environment(\.look) private var look

    private var cutout: Color { isRaised ? look.raise3 : isOpen ? look.pick : look.rail }

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            ProjectIconView(icon: icon, size: Size.projectTile)
            if state != .quiet {
                let isRing = state == .working || state == .later
                let badgeSize: CGFloat = isRing ? 14 : 13
                let offset: CGFloat = isRing ? 3.5 : 3
                ZStack {
                    Circle()
                        .fill(cutout)
                        .frame(width: badgeSize, height: badgeSize)
                    if state == .working {
                        CornerSpinner(working: working, size: 9.5)
                    } else if state == .later {
                        Circle()
                            .stroke(look.quiet, style: StrokeStyle(lineWidth: 1.5, dash: [2.0, 2.0]))
                            .frame(width: 9, height: 9)
                            .opacity(0.85)
                    } else {
                        StateMark(
                            state: state,
                            working: working,
                            boxSize: 10
                        )
                        .scaleEffect(0.85)
                    }
                }
                .offset(x: offset, y: offset)
            }
        }
        .frame(width: Size.projectTile, height: Size.projectTile)
    }
}

private struct RowView: View {
    let row: SidebarRow
    let isOpen: Bool
    let isRaised: Bool
    let menu: RowMenu
    let action: () -> Void

    var body: some View {
        Button(action: action) { RowLabel(row: row, isOpen: isOpen, isRaised: isRaised) }
            .buttonStyle(Press())
            .opacity(menu.highlighted == row.id ? 0 : 1)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(RowDrag.space)) } action: { menu.frames[row.id] = $0 }
            .onAppear { menu.visible.insert(row.id) }
            .onDisappear { menu.visible.remove(row.id) }
            .accessibilityLabel(row.aloud)
            .accessibilityAddTraits(isOpen ? .isSelected : [])
            .accessibilityActions { ThreadActions(row: row) }
            .named(row.title)
            .padding(.top, Size.betweenThreads)
    }
}

struct RowLabel: View {
    let row: SidebarRow
    let isOpen: Bool
    var isRaised = false
    @Environment(\.look) private var look

    private var asks: String? {
        guard row.state == .needsYou, let text = row.asks, !text.isEmpty else { return nil }
        return text
    }

    private var isTwoLine: Bool { asks != nil }
    private var height: CGFloat { isTwoLine ? Size.needsYouThread : Size.thread }

    var body: some View {
        HStack(alignment: isTwoLine ? .top : .center, spacing: 10) {
            ProjectTile(
                icon: row.projectIcon,
                state: row.state,
                working: row.working,
                isOpen: isOpen,
                isRaised: isRaised
            )
            .padding(.top, isTwoLine ? 2 : 0)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(row.title)
                        .font(.sans(Size.threadTitle, row.forYou ? .semibold : .regular))
                        .foregroundStyle(isOpen || row.forYou ? look.text : look.thread)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if row.pr != nil || !row.detail.isEmpty {
                        HStack(spacing: 5) {
                            if let pr = row.pr { PullRequestIcon(pr: pr) }
                            if !row.detail.isEmpty { Beside(words: row.detail) }
                        }
                        .fixedSize()
                    }
                }
                if let asks {
                    Text(asks)
                        .font(.label)
                        .foregroundStyle(look.quiet)
                        .lineLimit(1)
                }
            }
        }
        .padding(.horizontal, Sidebar.toIcon)
        .padding(.vertical, isTwoLine ? 9 : 0)
        .holdsText(height)
        .background {
            RoundedRectangle(cornerRadius: Rounded.control)
                .fill(isOpen && !isRaised ? look.pick : .clear)
        }
        .contentShape(Rectangle())
    }
}

private struct Beside: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Text(words)
            .font(.label)
            .monospacedDigit()
            .foregroundStyle(look.faint)
            .lineLimit(1)
    }
}

private struct FoundRow: View {
    let found: Found
    let turnIndex: Int
    let turnCount: Int
    let action: () -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: Sidebar.markGap) {
                if let projectIcon = found.projectIcon {
                    ProjectIconView(icon: projectIcon, size: 18)
                        .frame(width: Size.markColumn)
                } else if let icon = found.icon {
                    Icon(name: icon).foregroundStyle(look.quiet)
                        .frame(width: Size.markColumn)
                } else {
                    StateMark(
                        state: found.state,
                        working: found.working,
                        turnIndex: turnIndex,
                        turnCount: turnCount,
                        boxSize: Size.markColumn
                    )
                }
                VStack(alignment: .leading, spacing: 2) {
                    BesideOrBelow(spacing: 8, isApart: false) {
                        Text(found.title)
                            .font(.threadTitle)
                            .foregroundStyle(found.isArchived ? look.quiet : look.text)
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } second: {
                        if !found.detail.isEmpty || !found.age.isEmpty { about }
                    }
                    if let message = found.message { line(of: message) }
                }
            }
            .padding(.horizontal, Sidebar.toIcon)
            .padding(.vertical, found.message == nil ? 0 : 9)
            .holdsText(found.message == nil ? Size.thread : Size.needsYouThread)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(found.said)
        .named(found.title)
    }

    private func line(of message: FoundMessage) -> some View {
        let words = message.parts.reduce(Text(verbatim: "")) { line, part in
            let text = Text(verbatim: part.text)
            return line + (part.isFound ? text.fontWeight(.medium).foregroundStyle(look.text) : text)
        }
        return HStack(spacing: 6) {
            if let icon = message.icon {
                Icon(name: icon, size: 12).foregroundStyle(look.quiet)
            }
            words
                .font(message.icon == nil ? .note : .mono(Size.note))
                .foregroundStyle(look.quiet)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var about: some View {
        HStack(spacing: 8) {
            if !found.detail.isEmpty {
                Beside(words: found.detail)
                    .frame(maxWidth: scale.isLarge ? nil : 96, alignment: .trailing)
                    .fixedSize(horizontal: !scale.isLarge, vertical: false)
            }
            if !found.age.isEmpty {
                Beside(words: found.age)
                    .frame(minWidth: scale.isLarge ? nil : 28, alignment: .trailing)
                    .layoutPriority(1)
            }
        }
    }
}
