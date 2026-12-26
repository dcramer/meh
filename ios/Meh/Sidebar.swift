import SwiftUI

struct HeardFound: Equatable, Sendable {
    let typed: String
    let groups: [FoundGroup]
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
    let isArchived: Bool
    let state: RowState
    let working: Bool
    let place: Place?
    let project: String?

    var said: String {
        [title, isArchived ? "Archived" : "", detail, age].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

struct Sidebar: View {
    enum Form {
        case drawer
        case column(hide: () -> Void)
        case beside
        case page
    }

    fileprivate static let toIcon: CGFloat = 7
    fileprivate static let indent: CGFloat = 20
    fileprivate static let face: CGFloat = 18
    fileprivate static let markGap: CGFloat = 8
    fileprivate static let toWords: CGFloat = 33
    private static let markColumn = 15 - Size.row / 2

    let place: Place
    let form: Form
    @Binding var isLooking: Bool
    let choose: (Place) -> Void
    @State private var looking = ""
    @FocusState private var searching: Bool
    @State private var found: [FoundGroup] = []
    @State private var showsReachability = false
    @State private var visibleRows: Set<String> = []
    @State private var visibleFound: Set<String> = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.textScale) private var scale

    private var whenThreadsShow: String {
        if case .suspended = gateway.standing { return "Threads will show up once this \(Platform.device) is resumed." }
        return "Threads will show up once \(gateway.gatewayName ?? "your gateway") is back."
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
        switch form {
        case .drawer, .column: true
        case .beside, .page: false
        }
    }
    private var hasTyped: Bool { !looking.trimmingCharacters(in: .whitespaces).isEmpty }
    private var isInSettings: Bool {
        switch place {
        case .settings, .profiles, .profile, .devices, .device, .speech, .words, .about, .credits, .licenses: true
        default: false
        }
    }
    private var fieldGround: Color { look.isDark ? look.raise : look.ink }
    private var barHeight: CGFloat { TalkSize.besideOthers.holding(scale).height }

    private var activeRings: [String] {
        var ids: [String] = []
        for section in gateway.sections {
            for row in section.rows where row.state == .working && row.working && visibleRows.contains(row.thread) {
                if !ids.contains(row.thread) { ids.append(row.thread) }
            }
        }
        return ids
    }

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
        let rings = activeRings
        let foundRings = activeFoundRings
        VStack(spacing: 0) {
            head
            if gateway.hasConnectionBox {
                ConnectionBox { showsReachability = true }
                    .padding(.bottom, 4)
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                    if !hasTyped {
                        if !gateway.pinnedPages.isEmpty {
                            VStack(alignment: .leading, spacing: Size.betweenThreads) {
                                ForEach(gateway.pinnedPages) { page in
                                    PageRow(page: page, isOpen: place == .page(page.place)) {
                                        go(.page(page.place))
                                    }
                                }
                            }
                            .padding(.top, 4)
                        }
                        ForEach(Array(gateway.sections.enumerated()), id: \.element.id) { index, section in
                            if index > 0 || !gateway.pinnedPages.isEmpty {
                                Color.clear.frame(height: Size.aboveProject)
                            }
                            rows(of: section, rings: rings)
                        }
                        if gateway.hasView && gateway.sections.isEmpty && gateway.pinnedPages.isEmpty {
                            emptyState
                        }
                    } else {
                        ForEach(Array(found.enumerated()), id: \.element.id) { index, group in
                            if index > 0 {
                                Color.clear.frame(height: Size.aboveProject)
                            }
                            rows(of: group, rings: foundRings)
                        }
                        if found.isEmpty {
                            Text("No matches.")
                                .font(.threadTitle)
                                .foregroundStyle(look.quiet)
                                .padding(Self.toIcon)
                        }
                    }
                }
                .padding(.bottom, Self.toIcon)
            }
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
            bottomBar
        }
        .padding(gutter)
        .ignoresSafeArea(isLooking ? [] : .keyboard, edges: .bottom)
        .task(id: Asks(typed: looking, isOnline: gateway.standing == .online)) { await search() }
        .onChange(of: gateway.found) { _, heard in show(heard) }
        .onChange(of: gateway.sections) { _, sections in pruneVisible(in: sections) }
        .onChange(of: found) { _, groups in pruneVisibleFound(in: groups) }
        .onChange(of: isLooking) {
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
                .environment(gateway)
                .environment(\.look, look)
                .presentationDetents([.height(scale.holds(290)), .medium])
                .presentationDragIndicator(.visible)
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

    private func pruneVisible(in sections: [SidebarSection]) {
        let alive = Set(sections.flatMap(\.rows).map(\.thread))
        visibleRows.formIntersection(alive)
    }

    private func pruneVisibleFound(in groups: [FoundGroup]) {
        let alive = Set(groups.flatMap { group in group.found.map { foundKey(group.name, $0.id) } })
        visibleFound.formIntersection(alive)
    }

    private func rows(of section: SidebarSection, rings: [String]) -> some View {
        let isPinned = section.group == "pinned"
        let turnCount = max(rings.count, 1)
        return Section {
            ForEach(section.rows) { row in
                let turnIndex = rings.firstIndex(of: row.thread) ?? 0
                RowView(
                    row: row,
                    isPin: isPinned && row.depth == 0,
                    isOpen: place == .thread(row.thread),
                    turnIndex: turnIndex,
                    turnCount: turnCount
                ) {
                    go(.thread(row.thread))
                }
                .onScrollVisibilityChange(threshold: 0.25) { visible in
                    if visible {
                        visibleRows.insert(row.thread)
                    } else {
                        visibleRows.remove(row.thread)
                    }
                }
            }
        } header: {
            heading(section.name)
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
        guard let place = found.place else { return }
        if let project = found.project {
            UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject)
            gateway.tell(["ask": "compose", "project": project])
        }
        go(place)
    }

    private func go(_ chosen: Place) {
        stopLooking()
        choose(chosen)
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
            (found, gateway.found) = ([], nil)
            return
        }
        gateway.tell(["ask": "jump", "typed": typed])
    }

    private func show(_ heard: HeardFound?) {
        let typed = looking.trimmingCharacters(in: .whitespaces)
        guard let heard, heard.typed == typed else { return }
        found = heard.groups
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
            else if let thread = place["thread"] as? String { .thread(thread) }
            else if place["new_thread"] != nil || place["project"] != nil { .newThread }
            else if let profile = place["profile"] as? String { .profile(profile) }
            else if let settings = place["settings"] as? String {
                switch settings {
                case "Devices": .devices
                case "Profiles": .profiles
                default: .settings
                }
            }
            else if place["notifications"] != nil { .notifications }
            else { nil }
        return Found(
            id: at,
            title: one["title"] as? String ?? "",
            detail: one["detail"] as? String ?? "",
            age: one["age"] as? String ?? "",
            icon: one["icon"] as? String,
            isArchived: one["archived"] as? Bool ?? false,
            state: (one["state"] as? String).flatMap(RowState.init(rawValue:)) ?? .quiet,
            working: one["working"] as? Bool ?? false,
            place: goes,
            project: place["page"] == nil ? place["project"] as? String : nil
        )
    }

    private var head: some View {
        let size = isPage ? Size.nameByCamera : Size.name
        let larger = size / Size.name
        let face = gateway.hasConnectionBox ? "meh-face-asleep" : "meh-face"
        return HStack(spacing: (Self.toWords - Self.toIcon - Self.face) * larger) {
            Icon(name: face, size: Self.face * larger).foregroundStyle(look.text)
            Text("meh")
                .font(.name(size, tight: 0.03))
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
                .named("Logo")
            Spacer(minLength: 0)
            if !isPage {
                HStack(spacing: 0) {
                    if gateway.isSuspended, let cutOff = gateway.cutOff {
                        ReachabilityButton(name: cutOff, waiting: gateway.outboxWaiting, isOn: showsReachability) {
                            showsReachability = true
                        }
                    }
                    IconButton(icon: "settings", name: "Settings", isOn: isInSettings) { go(.settings) }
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
            .background(fieldGround, in: Capsule())
            if !isLooking && !isPage {
                Bell(isOn: place == .notifications, size: barHeight, ground: fieldGround) {
                    go(.notifications)
                }
            }
            if !isLooking && hasNewThread {
                Button {
                    go(.newThread)
                } label: {
                    Icon(name: "square-pen", size: Size.iconAlone)
                        .foregroundStyle(look.ink)
                        .frame(width: barHeight, height: barHeight)
                        .background(look.text, in: Circle())
                        .contentShape(Circle())
                }
                .buttonStyle(Press())
                .accessibilityLabel("New thread")
                .accessibilityAddTraits(place == .newThread ? .isSelected : [])
                .named("New thread")
            }
        }
        .padding(.top, 8)
        .padding(.bottom, bottomLine ?? (isLooking ? 8 : 0))
    }
}

private struct PageRow: View {
    let page: SidebarPage
    let isOpen: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: Sidebar.markGap) {
                Icon(name: page.icon, size: Size.markColumn)
                    .foregroundStyle(isOpen ? look.text : look.quiet)
                    .frame(width: Size.markColumn)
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
        .buttonStyle(.plain)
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
        isTooOld ? "download" : "unplug"
    }

    private var iconColor: Color {
        isTooOld ? look.needsYou : look.failed
    }

    private var words: String {
        if isNoInternet { return "No internet" }
        return gateway.cutOff ?? "Can't reach \(gateway.gatewayName ?? "your gateway")"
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
                    Icon(name: iconName, size: Size.markColumn)
                        .foregroundStyle(iconColor)
                        .frame(width: Size.markColumn)
                        .padding(.leading, Sidebar.toIcon)
                        .padding(.trailing, Sidebar.markGap)
                    Text(words)
                        .font(.reading)
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if let unsent {
                        Text(unsent)
                            .font(.besideTitle)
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
                        .background(look.text, in: RoundedRectangle(cornerRadius: 10))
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
        .background(look.isDark ? look.raise : look.raise2, in: RoundedRectangle(cornerRadius: 14))
    }
}

private struct ReachabilityButton: View {
    let name: String
    let waiting: Int
    let isOn: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    private var label: String {
        waiting > 0 ? "\(name), \(waiting) waiting" : name
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Icon(name: "unplug", size: Size.iconAlone)
                    .foregroundStyle(isOn ? look.text : look.quiet)
                    .overlay {
                        StateMark(state: .failed)
                            .background { Circle().fill(isOn ? look.pick : look.rail).frame(width: 11, height: 11) }
                            .offset(x: 8, y: -8)
                            .allowsHitTesting(false)
                    }
                if waiting > 0 {
                    Text("\(waiting)")
                        .font(.besideTitle)
                        .monospacedDigit()
                        .foregroundStyle(look.quiet)
                }
            }
            .padding(.horizontal, waiting > 0 ? 8 : 0)
            .frame(minWidth: Size.row)
            .holdsText()
            .background(isOn ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(label)
        .named("Reachability")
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
        return gateway.cutOff ?? "Gateway offline"
    }

    private var detail: String {
        if isNoInternet {
            return "meh will reconnect automatically once this \(Platform.device) is back online."
        }
        switch gateway.standing {
        case .offline(let why), .suspended(let why), .tooOld(let why):
            return why
        default:
            return ""
        }
    }

    private var canRetry: Bool {
        if case .tooOld = gateway.standing { return false }
        return true
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                StateMark(state: .failed)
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

            if canRetry {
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
                    .background(look.text, in: RoundedRectangle(cornerRadius: Rounded.card))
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
                        .background(look.text, in: RoundedRectangle(cornerRadius: Rounded.card))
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

private struct RowView: View {
    let row: SidebarRow
    let isPin: Bool
    let isOpen: Bool
    let turnIndex: Int
    let turnCount: Int
    let action: () -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var isTop: Bool { row.depth == 0 }
    private var isLast: Bool { !isTop && !row.goesOn }
    private var toMark: CGFloat { Sidebar.toIcon + Sidebar.indent * CGFloat(row.depth) }
    private var height: CGFloat { isPin ? Size.pinnedThread : isTop ? Size.thread : Size.subthread }

    var body: some View {
        let rest = isTop ? look.thread : look.quiet
        let titleSize = isTop ? Size.threadTitle : Size.body
        Button(action: action) {
            HStack(alignment: isPin ? .top : .center, spacing: Sidebar.markGap) {
                StateMark(
                    state: row.state,
                    working: row.working,
                    turnIndex: turnIndex,
                    turnCount: turnCount,
                    boxSize: Size.markColumn
                )
                .padding(.top, isPin ? 2 : 0)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(row.title)
                            .font(.sans(titleSize, row.forYou ? .semibold : .regular))
                            .foregroundStyle(isOpen || row.forYou ? look.text : rest)
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !isTop, let project = row.project {
                            Beside(words: project)
                                .frame(maxWidth: scale.holds(96), alignment: .trailing)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        if row.pr != nil || !row.detail.isEmpty {
                            HStack(spacing: 4) {
                                if let pr = row.pr { PullRequestIcon(pr: pr) }
                                if !row.detail.isEmpty { Beside(words: row.detail) }
                            }
                            .fixedSize()
                        }
                    }
                    if isPin, let project = row.project {
                        Text(project)
                            .font(.besideTitle)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                }
            }
            .padding(.leading, toMark)
            .padding(.trailing, Sidebar.toIcon)
            .padding(.vertical, isPin ? 9 : 0)
            .holdsText(height)
            .background {
                RoundedRectangle(cornerRadius: Rounded.control)
                    .fill(isOpen ? look.pick : .clear)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { ThreadMenu(thread: row.thread) }
        .accessibilityLabel(row.said)
        .named(row.title)
        .padding(.top, Size.betweenThreads)
        .padding(.bottom, isLast ? Size.belowFamily : 0)
    }
}

private struct Beside: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Text(words)
            .font(.besideTitle)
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
                if let icon = found.icon {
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
                BesideOrBelow(spacing: 8, isApart: false) {
                    Text(found.title)
                        .font(.threadTitle)
                        .foregroundStyle(found.isArchived ? look.quiet : look.text)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } second: {
                    if !found.detail.isEmpty || !found.age.isEmpty { about }
                }
            }
            .padding(.horizontal, Sidebar.toIcon)
            .holdsText(Size.thread)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(found.place == nil)
        .accessibilityLabel(found.said)
        .named(found.title)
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
