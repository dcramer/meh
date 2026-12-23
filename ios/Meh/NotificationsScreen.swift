import SwiftUI

struct NotificationLine: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let thread: String?
    let title: String
    let within: String?
    let what: String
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
}

struct NotificationDay: Codable, Identifiable, Equatable, Sendable {
    let name: String
    let lines: [NotificationLine]
    var id: String { name }
}

struct NotificationHistory: Codable, Equatable, Sendable {
    let days: [NotificationDay]
    let complete: Bool
    let canClear: Bool
    let endsWith: String?
}

struct Bell: View {
    let isOn: Bool
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        IconButton(icon: "bell", name: gateway.newsName, isOn: isOn, action: action)
            .overlay {
                if let news = gateway.news {
                    StateMark(state: news)
                        .background { Circle().fill(isOn ? look.pick : look.rail).frame(width: 11, height: 11) }
                        .offset(x: 8, y: -8)
                        .allowsHitTesting(false)
                } else if let updating = gateway.updating {
                    BellUpdate(mark: updating)
                        .background { Circle().fill(isOn ? look.pick : look.rail).frame(width: 12, height: 12) }
                        .offset(x: 8, y: -8)
                        .allowsHitTesting(false)
                }
            }
    }
}

struct NotificationsScreen: View {
    let go: (String) -> Void
    @State private var showsAll = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.isCovered) private var isCovered
    @Environment(\.scenePhase) private var phase

    private var newsYouSee: RowState? { isCovered || phase != .active ? nil : gateway.news }

    private var readable: [String] {
        let shown = showsAll ? gateway.history?.days.flatMap(\.lines) ?? [] : gateway.unread
        return shown.filter(\.canRead).map(\.id)
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(
                title: "Notifications", back: showsAll ? { showsAll = false } : nil
            ) {
                if !readable.isEmpty {
                    IconButton(icon: "check-check", name: "Mark all as read") { gateway.read(readable) }
                }
                if showsAll, gateway.history?.canClear == true {
                    IconButton(icon: "brush-cleaning", name: "Clear all") {
                        gateway.tell(["ask": "clear_notifications", "ids": readable])
                    }
                }
            }
            List {
                if showsAll { all } else { unread }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .environment(\.defaultMinListRowHeight, 0)
            .frame(maxWidth: Layout.form)
        }
        .frame(maxWidth: .infinity)
        .background(look.ink)
        .onChange(of: showsAll) { gateway.tell(["ask": "history", "on": showsAll]) }
        .onChange(of: newsYouSee, initial: true) { _, news in
            if news != nil { gateway.tell(["ask": "see_notifications"]) }
        }
        .onDisappear { gateway.tell(["ask": "history", "on": false]) }
    }

    @ViewBuilder
    private var unread: some View {
        let todos = gateway.todos
        ForEach(todos) { row in
            TodoRow(row: row, isFirst: row.id == todos.first?.id, isLast: row.id == todos.last?.id)
        }
        if !todos.isEmpty { Color.clear.frame(height: 8).accessibilityHidden(true).modifier(InList()) }
        ForEach(gateway.updates) { UpdateRow(update: $0) }
        ForEach(gateway.unread) { line in
            NotificationRow(line: line, go: go)
        }
        if gateway.unread.isEmpty, todos.isEmpty, gateway.updates.isEmpty { Words(text: gateway.nothingNew) }
        Button {
            showsAll = true
        } label: {
            Text("Show all")
                .font(.control)
                .foregroundStyle(look.quiet)
                .frame(maxWidth: .infinity, minHeight: Size.row)
                .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .named("Show all")
        .modifier(InList())
    }

    @ViewBuilder
    private var all: some View {
        ForEach(gateway.history?.days ?? []) { day in
            Text(day.name)
                .font(.heading)
                .foregroundStyle(look.text)
                .padding(.top, 14)
                .padding(.bottom, 2)
                .frame(minHeight: Size.row)
                .accessibilityAddTraits(.isHeader)
                .modifier(InList())
            ForEach(day.lines) { line in
                NotificationRow(line: line, go: go)
            }
        }
        if let history = gateway.history {
            if !history.complete {
                Color.clear
                    .frame(height: 1)
                    .id(history.days.reduce(0) { $0 + $1.lines.count })
                    .onAppear { gateway.tell(["ask": "older_history"]) }
                    .modifier(InList())
            }
            if let words = history.endsWith { Words(text: words) }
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

    var body: some View {
        if let thread = line.thread {
            Button { go(thread) } label: { content }
                .buttonStyle(Press())
                .accessibilityLabel(line.aloud)
                .named(line.title)
                .swipeActions(edge: .trailing) { actions(thread).tint(look.underWhite) }
                .contextMenu { actions(thread) }
                .modifier(InList())
        } else {
            content
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(line.aloud)
                .named(line.title)
                .modifier(InList())
        }
    }

    private var content: some View {
        HStack(spacing: 10) {
            Icon(name: line.icon)
                .foregroundStyle(line.tone.map(look.colour) ?? (line.isUnread ? look.text : look.faint))
            VStack(alignment: .leading, spacing: 2) {
                Text(line.title)
                    .font(.sans(Size.control, line.isUnread ? .semibold : .regular))
                    .foregroundStyle(line.isUnread ? look.text : look.thread)
                if line.within != nil || line.words != nil { below }
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                if !line.detail.isEmpty { Text(line.detail) }
                Text(line.when)
            }
            .font(.note)
            .foregroundStyle(look.faint)
            .fixedSize()
            StateMark(state: line.state)
        }
        .frame(minHeight: line.within != nil || line.words != nil ? 56 : 44)
        .contentShape(Rectangle())
    }

    private var below: some View {
        HStack(spacing: 10) {
            if let within = line.within {
                Within(title: within)
            }
            if let words = line.words {
                Text(words).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .font(.note)
        .foregroundStyle(look.quiet)
    }

    @ViewBuilder
    private func actions(_ thread: String) -> some View {
        if line.canRead {
            Button("Mark as read") { gateway.read([line.id]) }
        }
        if line.canPutBack {
            Button("Mark as unread") {
                acts.markUnread(thread)
            }
        }
        if line.canRestore {
            Button("Restore") {
                gateway.read([line.id])
                acts.restore(thread)
            }
        }
    }
}
