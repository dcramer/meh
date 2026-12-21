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

    nonisolated private static let toIcon: CGFloat = 7
    nonisolated fileprivate static let middleOfIcon = toIcon + Size.icon / 2
    fileprivate static let toWords = toIcon + Size.icon + 8
    private static let face: CGFloat = 18

    let place: Place
    let form: Form
    @Binding var isLooking: Bool
    let choose: (Place) -> Void
    @State private var looking = ""
    @FocusState private var searching: Bool
    @State private var found: [FoundGroup] = []
    @State private var showsReachability = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.topLine) private var topLine
    @Environment(\.bottomLine) private var bottomLine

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
        case .settings, .usage, .profiles, .profile, .devices, .device, .speech: true
        default: false
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if isLooking { jump } else if !isPage { head }
            if !hasTyped, hasNewThread {
                Line(icon: "plus", words: "New thread", isOn: place == .newThread) { go(.newThread) }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if !hasTyped {
                        ForEach(gateway.sections) { rows(of: $0) }
                        if gateway.hasView && gateway.sections.isEmpty {
                            if gateway.isSynced {
                                Text("No threads yet. Start one, and it shows up here.")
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
                                Text("Threads will show up once \(gateway.gatewayName ?? "your gateway") is back.")
                                    .font(.threadTitle)
                                    .foregroundStyle(look.quiet)
                                    .padding(Self.toIcon)
                            }
                        }
                    } else {
                        ForEach(found) { rows(of: $0) }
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
            .padding(.top, isPage && !isLooking ? topLine - Size.thread / 2 : 0)
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
            if !isLooking, !isPage {
                if let signIns = gateway.signIns, let line = signIns.line {
                    Line(
                        icon: signIns.rows.count == 1 ? signIns.rows[0].icon : "log-in", words: line, isOn: false,
                        needsYou: true, action: gateway.showSignIns
                    )
                    .padding(.top, 8)
                }
                HStack(spacing: 2) {
                    Line(icon: "settings", words: "Settings", isOn: isInSettings) {
                        go(.settings)
                    }
                    if gateway.hasReachabilityIssue {
                        ReachabilityButton(waiting: gateway.outboxWaiting, isOn: showsReachability) {
                            showsReachability = true
                        }
                    }
                    Bell(isOn: place == .notifications) { go(.notifications) }
                        .padding(.trailing, Self.markColumn)
                }
                .padding(.top, gateway.signIns?.line == nil ? 8 : 0)
                .padding(.bottom, bottomLine ?? 0)
                .sheet(isPresented: $showsReachability) {
                    ReachabilitySheet()
                        .environment(gateway)
                        .environment(\.look, look)
                        .presentationDetents([.height(290), .medium])
                        .presentationDragIndicator(.visible)
                }
            }
        }
        .padding(gutter)
        .ignoresSafeArea(isLooking ? [] : .keyboard, edges: .bottom)
        .task(id: Asks(typed: looking, isOnline: gateway.standing == .online)) { await search() }
        .onChange(of: gateway.found) { _, heard in show(heard) }
        .onChange(of: isLooking) { if !isLooking { stopLooking() } }
        .onAppear {
            if let typed = Shot.asked?.typed { (looking, isLooking) = (typed, true) }
        }
    }

    private func rows(of section: SidebarSection) -> some View {
        let isPinned = section.project == nil
        return VStack(alignment: .leading, spacing: Size.betweenThreads) {
            if !isPinned {
                heading(section.name)
            }
            ForEach(section.rows) { row in
                RowView(row: row, isPin: isPinned && row.depth == 0, isOpen: place == .thread(row.thread)) {
                    go(.thread(row.thread))
                } fold: {
                    gateway.tell(["ask": "fold", "thread": row.thread])
                }
            }
        }
        .padding(.top, above(section))
    }

    private func above(_ section: SidebarSection) -> CGFloat {
        let isPinned = section.project == nil
        let isOnTop = !hasNewThread && !isLooking && section.id == gateway.sections.first?.id
        if !isOnTop { return isPinned ? Size.abovePins : Size.aboveProject }
        return isPage && !isPinned ? (Size.thread - Size.project) / 2 : 0
    }

    private func rows(of group: FoundGroup) -> some View {
        VStack(alignment: .leading, spacing: Size.betweenThreads) {
            heading(group.name)
            ForEach(group.found) { found in
                FoundRow(found: found) {
                    if let place = found.place { go(place) }
                }
            }
        }
        .padding(.top, Size.aboveProject)
    }

    private func heading(_ name: String) -> some View {
        Text(name)
            .font(.sans(Size.besideTitle, .semibold))
            .foregroundStyle(look.quiet)
            .lineLimit(1)
            .padding(.leading, Self.toWords)
            .padding(.trailing, Self.toIcon)
            .frame(height: Size.project)
            .accessibilityAddTraits(.isHeader)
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
            if let thread = place["thread"] as? String { .thread(thread) }
            else if place["new_thread"] != nil { .newThread }
            else if place["usage"] != nil { .usage }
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
            place: goes
        )
    }

    private var head: some View {
        HStack(spacing: 7) {
            Icon(name: "meh-face", size: Self.face).foregroundStyle(look.text)
            Text("meh")
                .font(.name)
                .kerning(-0.03 * Size.name)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            HStack(spacing: 0) {
                IconButton(icon: "search", name: "Jump to anything") { isLooking = true }
                if let hide { IconButton(icon: "panel-left", name: "Hide the sidebar", action: hide) }
            }
            .padding(.trailing, Self.markColumn)
        }
        .padding(.leading, Self.middleOfIcon - Self.face / 2)
        .onTopLine(height: Size.bar)
    }

    private static let markColumn = 15 - Size.row / 2

    private var jump: some View {
        HStack(spacing: 8) {
            Icon(name: "search").foregroundStyle(look.quiet)
            TextField("Jump to anything", text: $looking, prompt: Text("Jump to anything").foregroundStyle(look.quiet))
                .font(.threadTitle)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit {
                    if let first = found.first?.found.first?.place { go(first) }
                }
                .focused($searching)
                .named("Jump to anything")
            IconButton(icon: "x", name: "Stop looking", action: stopLooking)
                .padding(.trailing, Self.markColumn)
        }
        .padding(.leading, Self.toIcon)
        .frame(height: Size.row)
        .background(look.isDark ? look.raise : look.ink, in: RoundedRectangle(cornerRadius: Rounded.card))
        .onTopLine(height: Size.bar)
        .onAppear { searching = Shot.asked == nil }
        .onChange(of: searching) {
            if !searching && looking.isEmpty { isLooking = false }
        }
    }
}

private struct ReachabilityButton: View {
    let waiting: Int
    let isOn: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    private var label: String {
        waiting > 0 ? "Gateway unreachable, \(waiting) waiting" : "Gateway unreachable"
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Icon(name: "unplug")
                    .foregroundStyle(isOn ? look.text : look.quiet)
                    .overlay {
                        StateMark(state: .failed)
                            .background { Circle().fill(isOn ? look.pick : look.rail).frame(width: 11, height: 11) }
                            .offset(x: 7, y: -7)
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
            .frame(minWidth: Size.row, minHeight: Size.row)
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

    private var headline: String {
        if !gateway.isNetworkSatisfied { return "No internet connection" }
        switch gateway.standing {
        case .tooOld: return "Update meh"
        default: return gateway.unreachable ?? "Gateway offline"
        }
    }

    private var detail: String {
        if !gateway.isNetworkSatisfied {
            return "meh will reconnect automatically once this \(Platform.device) is back online."
        }
        switch gateway.standing {
        case .offline(let why), .tooOld(let why):
            return why.isEmpty ? "It may be off, asleep or on another network." : why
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
                    .frame(height: Size.row)
                    .background(look.text, in: RoundedRectangle(cornerRadius: Rounded.card))
                }
                .buttonStyle(Press())
                .disabled(retrying)
                .named("Try again")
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
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(name)
                .font(.note)
                .foregroundStyle(look.quiet)
            Spacer(minLength: 0)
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

private struct Line: View {
    let icon: String
    let words: String
    let isOn: Bool
    var needsYou = false
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Icon(name: icon).foregroundStyle(look.quiet)
                Text(words)
                    .font(.threadTitle)
                    .foregroundStyle(isOn ? look.text : look.quiet)
                Spacer(minLength: 0)
                if needsYou {
                    StateMark(state: .needsYou)
                }
            }
            .padding(.horizontal, 7)
            .frame(height: Size.thread)
            .background(isOn ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(words)
    }
}

private struct RowView: View {
    private static let aroundWords: CGFloat = 7
    private static let indent: CGFloat = 14

    let row: SidebarRow
    let isPin: Bool
    let isOpen: Bool
    let action: () -> Void
    let fold: () -> Void
    @Environment(\.look) private var look

    private var isTop: Bool { row.depth == 0 }
    private var isLast: Bool { !isTop && !row.goesOn }
    private var height: CGFloat { isTop ? Size.thread : Size.subthread }
    private var around: CGFloat { isTop ? 4 : 1 }
    private var below: CGFloat { isTop && row.goesOn ? 0 : around }
    private var toWords: CGFloat { Sidebar.toWords + Self.indent * CGFloat(max(row.depth - 1, 0)) }

    var body: some View {
        let rest = isTop ? look.thread : look.quiet
        Button(action: action) {
            HStack(spacing: 6) {
                Text(row.title)
                    .font(.sans(Size.threadTitle, row.forYou ? .semibold : .regular))
                    .foregroundStyle(isOpen || row.forYou ? look.text : rest)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let project = row.beside {
                    Beside(words: project).frame(maxWidth: 96, alignment: .trailing).fixedSize(horizontal: true, vertical: false)
                }
                if !row.detail.isEmpty {
                    HStack(spacing: 4) {
                        if let pr = row.pr { PullRequestIcon(pr: pr) }
                        Beside(words: row.detail)
                    }
                    .fixedSize()
                }
                if isPin && row.state == .quiet {
                    Icon(name: "pin", size: 12)
                        .foregroundStyle(look.faint)
                        .frame(width: 16)
                } else if row.state != .quiet {
                    StateMark(state: row.state, working: row.working)
                }
            }
            .padding(.leading, toWords)
            .padding(.trailing, 7)
            .frame(height: height - around * 2)
            .background {
                RoundedRectangle(cornerRadius: Rounded.control)
                    .fill(isOpen ? look.pick : .clear)
                    .padding(.leading, isTop ? 0 : toWords - Self.aroundWords)
            }
            .padding(.top, around)
            .padding(.bottom, below)
            .background { FamilyLine(isTop: isTop, goesOn: row.goesOn, middle: height / 2).stroke(look.branch, lineWidth: 1) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { ThreadMenu(thread: row.thread) }
        .accessibilityLabel(row.said)
        .named(row.title)
        .overlay(alignment: .topLeading) {
            if row.canFold { FoldButton(row: row, action: fold) }
        }
        .padding(.bottom, isLast ? Size.belowFamily : 0)
    }
}

private struct FoldButton: View {
    let row: SidebarRow
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Icon(name: "chevron-down", size: FamilyLine.arrow)
                .rotationEffect(.degrees(row.folded ? -90 : 0))
                .animation(Motion.quick, value: row.folded)
                .foregroundStyle(look.faint)
                .frame(width: Sidebar.middleOfIcon * 2, height: Size.thread)
                .padding(.trailing, 6)
                .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel("Subthreads of \(row.title)")
        .accessibilityValue(row.folded ? "Folded" : "Unfolded")
        .named("Fold \(row.title)")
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

private struct FamilyLine: Shape {
    static let arrow: CGFloat = 14
    private static let below: CGFloat = 3

    let isTop: Bool
    let goesOn: Bool
    let middle: CGFloat

    func path(in row: CGRect) -> Path {
        var path = Path()
        guard goesOn || !isTop else { return path }
        let x = row.minX + Sidebar.middleOfIcon
        path.move(to: CGPoint(x: x, y: isTop ? row.minY + middle + Self.arrow / 2 + Self.below : row.minY))
        path.addLine(to: CGPoint(x: x, y: goesOn ? row.maxY + Size.betweenThreads : row.minY + middle + Self.arrow / 2))
        return path
    }
}

private struct FoundRow: View {
    let found: Found
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let icon = found.icon {
                    Icon(name: icon).foregroundStyle(look.quiet)
                } else {
                    StateMark(state: found.state, working: found.working)
                }
                Text(found.title)
                    .font(.threadTitle)
                    .foregroundStyle(found.isArchived ? look.quiet : look.text)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !found.detail.isEmpty {
                    Beside(words: found.detail)
                        .frame(maxWidth: 96, alignment: .trailing)
                        .fixedSize(horizontal: true, vertical: false)
                }
                if !found.age.isEmpty { Beside(words: found.age).frame(minWidth: 28, alignment: .trailing) }
            }
            .padding(.horizontal, 7)
            .frame(height: Size.thread)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(found.place == nil)
        .accessibilityLabel(found.said)
        .named(found.title)
    }
}
