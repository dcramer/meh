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

    private static let toWords: CGFloat = 9
    private static let toIcon: CGFloat = 7

    let place: Place
    let form: Form
    @Binding var isLooking: Bool
    let choose: (Place) -> Void
    @State private var looking = ""
    @FocusState private var searching: Bool
    @State private var found: [FoundGroup] = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.topLine) private var topLine

    private var gutter: EdgeInsets {
        switch form {
        case .drawer: EdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)
        case .column: EdgeInsets()
        case .beside: EdgeInsets(top: 0, leading: 20, bottom: 0, trailing: 8)
        case .page: EdgeInsets(top: 0, leading: 14, bottom: 0, trailing: 8)
        }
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
        case .settings, .usage, .profiles, .profile, .devices: true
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
                                    .padding(Self.toWords)
                            } else if gateway.standing == .connecting {
                                HStack(spacing: 8) {
                                    ProgressView().controlSize(.small)
                                    Text("Loading threads…")
                                        .font(.threadTitle)
                                        .foregroundStyle(look.quiet)
                                }
                                .padding(Self.toWords)
                            } else {
                                Text("Threads will show up once \(gateway.gatewayName ?? "your gateway") is back.")
                                    .font(.threadTitle)
                                    .foregroundStyle(look.quiet)
                                    .padding(Self.toWords)
                            }
                        }
                    } else {
                        ForEach(found) { rows(of: $0) }
                        if found.isEmpty {
                            Text("No matches.")
                                .font(.threadTitle)
                                .foregroundStyle(look.quiet)
                                .padding(Self.toWords)
                        }
                    }
                }
                .padding(.bottom, Self.toWords)
            }
            .padding(.top, isPage && !isLooking ? topLine - Size.thread / 2 : 0)
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
            trouble
            if !isLooking, !isPage {
                HStack(spacing: 2) {
                    Line(icon: "settings", words: "Settings", isOn: isInSettings, needsYou: gateway.settingsNeedYou) {
                        go(.settings)
                    }
                    Bell(isOn: place == .notifications) { go(.notifications) }
                        .padding(.trailing, Self.markColumn)
                }
                .padding(.top, 8)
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
            .padding(.horizontal, Self.toWords)
            .frame(height: Size.project)
            .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder
    private var trouble: some View {
        let name = gateway.gatewayName ?? "your gateway"
        switch gateway.standing {
        case .offline(let why):
            TroubleLine(words: gateway.unreachable ?? "", why: why)
        case .connecting:
            TroubleLine(words: "Connecting to \(name)", why: nil, isConnecting: true)
        case .tooOld(let why):
            TroubleLine(words: why, why: nil)
        default:
            EmptyView()
        }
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
            Icon(name: "meh-face", size: 18).foregroundStyle(look.text)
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
        .padding(.leading, Self.toWords)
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
        .background(look.isDark ? look.raise : look.ink, in: RoundedRectangle(cornerRadius: Rounded.thread))
        .onTopLine(height: Size.bar)
        .onAppear { searching = Shot.asked == nil }
        .onChange(of: searching) {
            if !searching && looking.isEmpty { isLooking = false }
        }
    }
}

private struct TroubleLine: View {
    let words: String
    let why: String?
    var isConnecting = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if isConnecting {
                ProgressView()
                    .controlSize(.small)
                    .tint(look.quiet)
            } else {
                Icon(name: "unplug")
                    .foregroundStyle(look.quiet)
                    .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(words)
                    .font(.control)
                    .foregroundStyle(look.text)
                if let why, !why.isEmpty {
                    Text(why)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .named("Trouble")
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
            .background(isOn ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.thread))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(words)
    }
}

private struct RowView: View {
    let row: SidebarRow
    let isPin: Bool
    let isOpen: Bool
    let action: () -> Void
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var isLit: Bool { row.state == .working && row.working && !reduceMotion }

    var body: some View {
        let isForYou = row.forYou
        let rest = row.depth == 0 ? look.thread : look.quiet
        Button(action: action) {
            HStack(spacing: 6) {
                WorkingWords(words: row.title, isWorking: isLit, colour: isOpen || isForYou ? look.text : rest)
                    .font(.sans(Size.threadTitle, isForYou ? .semibold : .regular))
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
                } else if row.state != .quiet, !isLit {
                    StateMark(state: row.state, working: row.working)
                }
            }
            .padding(.leading, 9 + Branches.indent * CGFloat(row.depth))
            .padding(.trailing, 7)
            .frame(height: row.depth == 0 ? Size.thread : Size.subthread)
            .background { Branches(goOn: row.branchesGoOn).stroke(look.branch, lineWidth: 1) }
            .background(isOpen ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.thread))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { ThreadMenu(thread: row.thread) }
        .accessibilityLabel(row.said)
        .named(row.title)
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

private struct Branches: Shape {
    static let indent: CGFloat = 20
    private static let start: CGFloat = 14
    private static let reach: CGFloat = 10
    private static let corner: CGFloat = 5

    let goOn: [Bool]

    func path(in row: CGRect) -> Path {
        var path = Path()
        let top = row.minY - Size.betweenThreads
        for (level, goesOn) in goOn.enumerated() {
            let x = row.minX + Self.start + Self.indent * CGFloat(level) + 0.5
            if goesOn {
                path.move(to: CGPoint(x: x, y: top))
                path.addLine(to: CGPoint(x: x, y: row.maxY))
            }
            if level == goOn.count - 1 {
                path.move(to: CGPoint(x: x, y: top))
                path.addLine(to: CGPoint(x: x, y: row.midY - Self.corner))
                path.addQuadCurve(
                    to: CGPoint(x: x + Self.corner, y: row.midY), control: CGPoint(x: x, y: row.midY))
                path.addLine(to: CGPoint(x: x + Self.reach, y: row.midY))
            }
        }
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
