import SwiftUI

struct NotificationLine: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let thread: String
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

    var isUnread: Bool { state != .quiet }

    var aloud: String {
        let mark =
            switch state {
            case .needsYou: ", needs you"
            case .failed: ", failed, unread"
            case .unread: ", unread"
            default: ""
            }
        let place = within.map { ", in \($0)" } ?? ""
        return "\(title)\(mark), \(words ?? what)\(place), \(when)"
    }
}

struct NotificationDay: Codable, Identifiable, Sendable {
    let name: String
    let lines: [NotificationLine]
    var id: String { name }
}

struct NotificationHistory: Codable, Sendable {
    let days: [NotificationDay]
    let complete: Bool
    let canClear: Bool
}

struct Bell: View {
    let isOn: Bool
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        IconButton(icon: "bell", name: name, isOn: isOn, action: action)
            .overlay {
                if let news = gateway.news {
                    StateMark(state: news)
                        .background { Circle().fill(isOn ? look.pick : look.rail).frame(width: 11, height: 11) }
                        .offset(x: 7, y: -7)
                        .allowsHitTesting(false)
                }
            }
    }

    private var name: String {
        switch gateway.news {
        case .needsYou: "Notifications, needs you"
        case nil: "Notifications"
        default: "Notifications, new"
        }
    }
}

struct NotificationsScreen: View {
    let showSidebar: () -> Void
    let go: (String) -> Void
    @State private var showsAll = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.sidebarIsOver) private var sidebarIsOver
    @Environment(\.scenePhase) private var phase

    private var newsYouSee: RowState? { sidebarIsOver || phase != .active ? nil : gateway.news }

    private var readable: [String] {
        let shown = showsAll ? gateway.history?.days.flatMap(\.lines) ?? [] : gateway.unread
        return shown.filter(\.canRead).map(\.id)
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(
                title: "Notifications", back: showsAll ? { showsAll = false } : nil, showSidebar: showSidebar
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
            .environment(\.defaultMinListRowHeight, Size.row)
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
        ForEach(gateway.unread) { line in
            NotificationRow(line: line) { go(line.thread) }
        }
        if gateway.unread.isEmpty { Words(text: "Nothing new.") }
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
                .accessibilityAddTraits(.isHeader)
                .modifier(InList())
            ForEach(day.lines) { line in
                NotificationRow(line: line) { go(line.thread) }
            }
        }
        if let history = gateway.history {
            if !history.complete {
                Color.clear
                    .frame(height: 1)
                    .id(history.days.reduce(0) { $0 + $1.lines.count })
                    .onAppear { gateway.tell(["ask": "older_history"]) }
                    .modifier(InList())
            } else if history.days.isEmpty {
                Words(text: "No notifications.")
            }
        }
    }
}

private struct InList: ViewModifier {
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
            .modifier(InList())
    }
}

private struct NotificationRow: View {
    let line: NotificationLine
    let action: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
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
        .buttonStyle(Press())
        .accessibilityLabel(line.aloud)
        .named(line.title)
        .swipeActions(edge: .trailing) { actions.tint(look.underWhite) }
        .contextMenu { actions }
        .modifier(InList())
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
    private var actions: some View {
        if line.canRead {
            Button("Mark as read") { gateway.read([line.id]) }
        }
        if line.canPutBack {
            Button("Mark as unread") {
                acts.markUnread(line.thread)
            }
        }
        if line.canRestore {
            Button("Restore") {
                gateway.read([line.id])
                acts.restore(line.thread)
            }
        }
    }
}
