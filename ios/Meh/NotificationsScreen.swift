import SwiftUI

struct NotificationLine: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let thread: String?
    let title: String
    let version: String?
    let logo: String?
    let within: String?
    let words: String?
    let detail: String
    let icon: String
    let tone: Tone?
    let when: String
    let state: RowState
    let canRead: Bool
    let canPutBack: Bool
    let canRestore: Bool
    let isUnread: Bool
    let aloud: String
    let takesAClick: Bool
    let inShort: String?
    let security: SecurityEntry?
}

struct SecurityEntry: Codable, Hashable, Sendable {
    let thread: String?
    let proof: [Proof]
    let hasMore: Bool
}

struct Proof: Codable, Hashable, Sendable {
    let name: String
    let word: String
    let text: [ProofText]
}

struct ProofText: Codable, Hashable, Sendable {
    enum Mark: String, Codable, Sendable { case added, removed, same }

    let mark: Mark
    let text: String
}

struct NotificationDay: Codable, Identifiable, Equatable, Sendable {
    let name: String
    let lines: [NotificationLine]
    var id: String { name }
}

struct NotificationHistory: Codable, Equatable, Sendable {
    let isSecurity: Bool
    let days: [NotificationDay]
    let complete: Bool
    let canClear: Bool
    let endsWith: String?
}

struct AutomationFindingLine: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let automationId: String
    let automationName: String
    let ownerName: String
    let thread: String?
    let isError: Bool
    let statusLabel: String
    let summary: String
    let when: String
    let canDismiss: Bool
    let aloud: String
}

struct Bell: View {
    let isOn: Bool
    var size: CGFloat = TalkSize.besideOthers.height
    var ground: Color? = nil
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let fill = isOn ? look.pick : (ground ?? (look.isDark ? look.raise : look.ink))
        Button(action: action) {
            Icon(name: Icons.notifications, size: Size.iconAlone)
                .foregroundStyle(isOn ? look.text : look.quiet)
                .frame(width: size, height: size)
                .background(fill, in: Circle())
                .overlay {
                    if let news = gateway.news {
                        StateMark(state: news)
                            .background { Circle().fill(fill).frame(width: 11, height: 11) }
                            .offset(x: 8, y: -8)
                            .allowsHitTesting(false)
                    } else if let updating = gateway.updating {
                        BellUpdate(mark: updating)
                            .background { Circle().fill(fill).frame(width: 12, height: 12) }
                            .offset(x: 8, y: -8)
                            .allowsHitTesting(false)
                    }
                }
                .contentShape(Circle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(gateway.newsName)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .named(gateway.newsName)
    }
}

struct NotificationsScreen: View {
    private static let all = "All"
    private static let security = "Security"

    let go: (String) -> Void
    @State private var shows = Self.all
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.column) private var column
    @Environment(\.isCovered) private var isCovered
    @Environment(\.scenePhase) private var phase

    private var newsYouSee: RowState? { isCovered || phase != .active ? nil : gateway.news }

    private var isSecurity: Bool { shows == Self.security }

    private var shown: [NotificationLine] {
        gateway.history?.days.flatMap(\.lines) ?? []
    }

    var body: some View {
        let readable = shown.filter(\.canRead).map(\.id)
        VStack(spacing: 0) {
            TopBar(title: "Inbox", backToThreads: true) {
                if !isSecurity, !readable.isEmpty {
                    IconButton(icon: "check-check", name: "Mark all as read") { gateway.read(readable) }
                }
                if !isSecurity, gateway.history?.canClear == true {
                    IconButton(icon: "brush-cleaning", name: "Clear all") {
                        gateway.tell(["ask": "clear_notifications", "ids": readable])
                    }
                }
            }
            WordSegments(choices: [Self.all, Self.security], chosen: $shows)
                .padding(.top, 2)
                .padding(.bottom, 10)
                .padding(.horizontal, column.margin)
                .frame(maxWidth: Layout.form)
            List {
                if let history = gateway.history { rows(of: history) }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .environment(\.defaultMinListRowHeight, 0)
            .frame(maxWidth: Layout.form)
        }
        .frame(maxWidth: .infinity)
        .background(look.ink)
        .onChange(of: isSecurity, initial: true) {
            gateway.tell(["ask": "history", "on": true, "security": isSecurity])
        }
        .onChange(of: newsYouSee, initial: true) { _, news in
            if news != nil { gateway.tell(["ask": "see_notifications"]) }
        }
        .onDisappear { gateway.tell(["ask": "history", "on": false]) }
    }

    @ViewBuilder
    private func rows(of history: NotificationHistory) -> some View {
        let todos = gateway.todos
        ForEach(todos) { row in
            TodoRow(row: row, isFirst: row.id == todos.first?.id, isLast: row.id == todos.last?.id)
        }
        if !todos.isEmpty { Color.clear.frame(height: 8).accessibilityHidden(true).modifier(InList()) }
        if !history.isSecurity { ForEach(gateway.updates) { UpdateRow(update: $0) } }
        if !history.isSecurity, !gateway.automationFindings.isEmpty {
            Text("Automations")
                .font(.heading)
                .foregroundStyle(look.text)
                .padding(.top, 14)
                .padding(.bottom, 2)
                .frame(minHeight: Size.row)
                .accessibilityAddTraits(.isHeader)
                .modifier(InList())
            ForEach(gateway.automationFindings) { finding in
                AutomationFindingRowView(finding: finding, go: go)
            }
        }
        ForEach(history.days) { day in
            Text(day.name)
                .font(.heading)
                .foregroundStyle(look.text)
                .padding(.top, 14)
                .padding(.bottom, 2)
                .frame(minHeight: Size.row)
                .accessibilityAddTraits(.isHeader)
                .modifier(InList())
            ForEach(day.lines) { NotificationRow(line: $0, go: go) }
        }
        if !history.complete {
            Color.clear
                .frame(height: 1)
                .id(shown.count)
                .onAppear { gateway.tell(["ask": "older_history"]) }
                .modifier(InList())
        }
        if let words = history.endsWith { Words(text: words) }
    }
}

struct ProofRows<Ground: Shape>: View {
    let proof: [Proof]
    let hasMore: Bool
    let shape: Ground
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 2) {
            ForEach(proof, id: \.self) { its in
                VStack(spacing: 0) {
                    HStack(spacing: 10) {
                        Text(its.name)
                            .font(.mono(Size.note))
                            .foregroundStyle(look.text)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Text(its.word).font(.note).foregroundStyle(look.quiet)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(look.raise)
                    if !its.text.isEmpty { changed(its.text) }
                }
            }
            if hasMore {
                Text("And more files")
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
                    .background(look.raise)
            }
        }
        .clipShape(shape)
    }

    private func changed(_ text: [ProofText]) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(text.enumerated()), id: \.offset) { _, line in
                Text(line.text)
                    .font(.mono(Size.note))
                    .foregroundStyle(look.text)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 2)
                    .background(ground(of: line.mark))
            }
        }
        .padding(.vertical, 6)
        .background(look.isDark ? look.deep : look.raise)
    }

    private func ground(of mark: ProofText.Mark) -> Color {
        switch mark {
        case .added: look.addedRow
        case .removed: look.removedRow
        case .same: .clear
        }
    }
}

struct InList: ViewModifier {
    @Environment(\.column) private var column

    func body(content: Content) -> some View {
        content
            .listRowInsets(EdgeInsets(top: 0, leading: column.margin, bottom: 0, trailing: column.margin))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
    }
}

private struct Words: View {
    let text: String
    @Environment(\.look) private var look

    var body: some View {
        Text(text)
            .font(.control)
            .foregroundStyle(look.quiet)
            .padding(.vertical, 12)
            .frame(minHeight: Size.row)
            .modifier(InList())
    }
}

private struct NotificationRow: View {
    let line: NotificationLine
    let go: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(\.look) private var look

    private var open: (() -> Void)? {
        if let thread = line.thread { return { go(thread) } }
        if line.takesAClick { return { gateway.tell(["ask": "turn_security", "entry": line.id]) } }
        return nil
    }

    private var hasBelow: Bool {
        line.security == nil ? line.within != nil || line.words != nil : line.inShort != nil
    }

    var body: some View {
        if let open {
            Button(action: open) { content }
                .buttonStyle(Press())
                .accessibilityLabel(line.aloud)
                .named(line.title)
                .swipeActions(edge: .trailing) { actions.tint(look.underWhite) }
                .contextMenu { actions }
                .modifier(InList())
        } else {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(line.aloud)
                .named(line.title)
                .swipeActions(edge: .trailing) { actions.tint(look.underWhite) }
                .contextMenu { actions }
                .modifier(InList())
        }
        if let security = line.security, !security.proof.isEmpty {
            ProofRows(
                proof: security.proof, hasMore: security.hasMore,
                shape: RoundedRectangle(cornerRadius: Rounded.card)
            )
            .padding(.top, 4)
            .padding(.bottom, 12)
            .modifier(InList())
        }
    }

    private var content: some View {
        HStack(spacing: 10) {
            if let logo = line.logo {
                Icon(name: logo).foregroundStyle(look.quiet)
            } else {
                Icon(name: line.icon)
                    .foregroundStyle(line.tone.map(look.colour) ?? (line.isUnread ? look.text : look.faint))
            }
            BesideOrBelow(spacing: 10, isApart: false) {
                VStack(alignment: .leading, spacing: 2) {
                    NameAndVersion(name: line.title, version: line.version)
                        .font(.sans(Size.control, line.isUnread ? .semibold : .regular))
                        .foregroundStyle(line.isUnread ? look.text : look.thread)
                        .lineLimitIfUsual(line.security == nil ? 1 : 2)
                    if hasBelow { below.lineLimitIfUsual() }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            } second: {
                HStack(spacing: 8) {
                    if line.security == nil, !line.detail.isEmpty { Text(line.detail) }
                    Text(line.when)
                }
                .font(.note)
                .foregroundStyle(look.faint)
                .fixedSize()
            }
            if line.logo == nil {
                StateMark(state: line.state)
            } else {
                Icon(name: line.icon).foregroundStyle(look.faint)
            }
        }
        .holdsText(hasBelow ? 56 : Size.row)
        .contentShape(Rectangle())
    }

    private var below: some View {
        HStack(spacing: 10) {
            if let short = line.inShort {
                Text(short)
            } else {
                if let within = line.within { Within(title: within) }
                if let words = line.words {
                    Text(words).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .font(.note)
        .foregroundStyle(look.quiet)
    }

    @ViewBuilder
    private var actions: some View {
        if line.canRead {
            Button("Mark as read") { gateway.read([line.id]) }
        }
        if let thread = line.thread, line.canPutBack {
            Button("Mark as unread") {
                acts.markUnread(thread)
            }
        }
        if let thread = line.thread, line.canRestore {
            Button("Restore") {
                gateway.read([line.id])
                acts.restore(thread)
            }
        }
        if let within = line.security?.thread {
            Button("Open thread") { go(within) }
        }
    }
}

private struct AutomationFindingRowView: View {
    let finding: AutomationFindingLine
    let go: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var open: (() -> Void)? {
        finding.thread.map { thread in { go(thread) } }
    }

    var body: some View {
        if let open {
            Button(action: open) { content }
                .buttonStyle(Press())
                .accessibilityLabel(finding.aloud)
                .named(finding.automationName)
                .swipeActions(edge: .trailing) { actions.tint(look.underWhite) }
                .contextMenu { actions }
                .modifier(InList())
        } else {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(finding.aloud)
                .named(finding.automationName)
                .swipeActions(edge: .trailing) { actions.tint(look.underWhite) }
                .contextMenu { actions }
                .modifier(InList())
        }
    }

    private var content: some View {
        HStack(spacing: 10) {
            Icon(name: Icons.automations)
                .foregroundStyle(finding.isError ? look.failed : look.text)
            BesideOrBelow(spacing: 10, isApart: false) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(finding.automationName)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .lineLimitIfUsual()
                    HStack(spacing: 10) {
                        if !finding.ownerName.isEmpty { Within(title: finding.ownerName) }
                        if !finding.summary.isEmpty {
                            Text(finding.summary).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .lineLimitIfUsual()
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            } second: {
                Text(finding.when)
                    .font(.note)
                    .foregroundStyle(look.faint)
                    .fixedSize()
            }
            StateMark(state: finding.isError ? .failed : .unread)
        }
        .holdsText(56)
        .contentShape(Rectangle())
    }

    @ViewBuilder
    private var actions: some View {
        if finding.canDismiss {
            Button("Dismiss") { gateway.dismissAutomationFindings([finding.id]) }
        }
        if let thread = finding.thread {
            Button("Open run") { go(thread) }
        }
    }
}
