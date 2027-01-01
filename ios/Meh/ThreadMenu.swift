import SwiftUI
import UIKit

struct ThreadActions: View {
    let row: SidebarRow
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts

    var body: some View {
        if let info = gateway.threads[row.thread] {
            if let all = info.pr?.each, all.count > 1 {
                ForEach(all, id: \.url) { one in Button("\(one.title), \(one.says)") { gateway.open(one) } }
            }
            ForEach(acts.on(row.thread, info.menu).flatMap { $0 }) { Button($0.name, action: $0.act) }
        }
        ForEach(row.moves, id: \.direction) { move in
            Button(move.words) {
                gateway.tell(["ask": "move_in_sidebar", "thread": row.thread, "direction": move.direction.rawValue])
            }
        }
    }
}

struct PullRequestChoices: View {
    let pr: PullRequests
    @Environment(Gateway.self) private var gateway

    var body: some View {
        ForEach(pr.each, id: \.url) { one in
            Button { gateway.open(one) } label: {
                Text(one.title)
                Text(one.about)
                Drawings.shared.inMenu(one.icon)
            }
            .named("\(one.title), \(one.says)")
        }
    }
}

extension PullRequest {
    var about: String { "#\(String(number)) · \(status)" }
}

struct PullRequestButton<Words: View>: View {
    let pr: PullRequests
    @ViewBuilder let label: () -> Words
    @Environment(Gateway.self) private var gateway

    var body: some View {
        if pr.each.count == 1, let one = pr.each.first {
            Button { gateway.open(one) } label: { label() }
                .buttonStyle(Press())
        } else {
            Menu { PullRequestChoices(pr: pr) } label: { label() }
                .menuIndicator(.hidden)
                .menuStyle(.button)
                .buttonStyle(Press())
        }
    }
}

@MainActor
@Observable
final class Acts {
    struct Act: Identifiable {
        let name: String
        let icon: String
        let act: () -> Void
        var id: String { name }
    }

    struct Archiving: Identifiable {
        let thread: String
        let asks: ArchiveQuestion
        var id: String { thread }
    }

    struct Renaming: Identifiable {
        let id: String
        let initialTitle: String
    }

    var archiving: Archiving?
    var renaming: Renaming?
    @ObservationIgnored private let gateway: Gateway

    init(gateway: Gateway) {
        self.gateway = gateway
    }

    func on(_ thread: String, _ menu: [[ThreadMenuItem]]) -> [[Act]] {
        menu.map { group in
            group.map { item in Act(name: item.name, icon: item.icon) { self.run(item.action, on: thread) } }
        }
    }

    func menu(for thread: String) -> UIMenu? {
        guard let info = gateway.threads[thread] else { return nil }
        var groups = on(thread, info.menu).map { UIMenu(options: .displayInline, children: $0.map(Self.line)) }
        if let all = info.pr, all.each.count > 1 {
            let lines = all.each.map { one in
                let line = Self.line(Act(name: "\(one.title), \(one.says)", icon: one.icon) { self.gateway.open(one) })
                (line.title, line.subtitle) = (one.title, one.about)
                return line
            }
            let submenu = UIMenu(title: all.says, image: Drawings.shared.menuImage(all.icon), children: lines)
            submenu.accessibilityIdentifier = "Pull requests"
            groups.insert(UIMenu(options: .displayInline, children: [submenu]), at: 0)
        }
        return groups.isEmpty ? nil : UIMenu(children: groups)
    }

    private static func line(_ act: Act) -> UIAction {
        let line = UIAction(title: act.name, image: Drawings.shared.menuImage(act.icon)) { _ in act.act() }
        line.accessibilityIdentifier = act.name
        return line
    }

    private func run(_ action: ThreadMenuAction, on thread: String) {
        switch action {
        case .stop: stop(thread)
        case .pin(let pinned): tell(thread, ["do": "pin", "pinned": pinned])
        case .markRead: tell(thread, ["do": "read"])
        case .markUnread: markUnread(thread)
        case .detach: tell(thread, ["do": "detach"])
        case .restore: restore(thread)
        case .archive: askToArchive(thread)
        case .rename: askToRename(thread)
        case .setGoal: gateway.setGoal(in: thread)
        case .promoteToSpace: gateway.openSpaceForm(promoting: thread)
        }
    }

    func stop(_ thread: String) {
        tell(thread, ["do": "stop"])
    }

    func restore(_ thread: String) {
        tell(thread, ["do": "restore"])
    }

    func markUnread(_ thread: String) {
        tell(thread, ["do": "unread"])
    }

    func askToRename(_ thread: String) {
        renaming = Renaming(id: thread, initialTitle: gateway.threads[thread]?.title ?? "")
    }

    func rename(_ thread: String, title: String) {
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, title != gateway.threads[thread]?.title else { return }
        tell(thread, ["do": "rename", "title": title])
    }

    func suggestTitle(_ thread: String, current: String?) async throws -> String {
        var what: [String: Any] = ["ask": "suggest_title", "thread": thread]
        if let current, !current.isEmpty { what["current"] = current }
        let reply = try await gateway.askObject(what)
        return reply["title"] as? String ?? ""
    }

    func askToArchive(_ thread: String) {
        guard let asks = gateway.threads[thread]?.asksToArchive else { return archive(thread) }
        archiving = Archiving(thread: thread, asks: asks)
    }

    func archive(_ thread: String) {
        tell(thread, ["do": "archive"])
    }

    private func tell(_ thread: String, _ command: [String: Any]) {
        gateway.tell(["ask": "tell", "thread": thread, "command": command])
    }
}

struct Asking: ViewModifier {
    @Bindable var acts: Acts
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .sheet(item: $acts.archiving) { one in
                ConfirmAction(title: one.asks.title, button: one.asks.button, says: one.asks.text) { acts.archive(one.thread) }
                    .environment(\.look, look)
            }
            .sheet(item: $acts.renaming) { item in
                RenameThreadSheet(acts: acts, thread: item.id, initialTitle: item.initialTitle)
                    .environment(\.look, look)
            }
    }
}

private struct RenameThreadSheet: View {
    @Bindable var acts: Acts
    let thread: String
    @Environment(\.look) private var look
    @FocusState private var focused: Bool
    @State private var title: String
    @State private var suggesting = false
    @State private var trouble: String?
    @State private var generation = 0
    @State private var suggestTask: Task<Void, Never>?

    init(acts: Acts, thread: String, initialTitle: String) {
        self.acts = acts
        self.thread = thread
        _title = State(initialValue: initialTitle)
    }

    var body: some View {
        ConfirmAction(title: "Rename this thread", button: "Rename", confirm: save) {
            Button(action: suggest) {
                HStack(spacing: 6) {
                    if suggesting { ProgressView().controlSize(.small) }
                    Text(suggesting ? "Suggesting" : "Suggest").lineLimit(1)
                }
                .font(.control)
                .padding(.horizontal, 12)
                .holdsText()
                .weighted(.plain)
            }
            .buttonStyle(Press())
            .disabled(suggesting)
            .named("Suggest")
        } content: {
            TextField("Title", text: $title)
                .named("Title")
                .font(.control)
                .foregroundStyle(look.text)
                .padding(12)
                .typingGround()
                .focused($focused)
                .submitLabel(.done)
                .onSubmit(save)
            if let trouble {
                Text(trouble)
                    .font(.note)
                    .foregroundStyle(look.failed)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .onAppear { focused = true }
        .onDisappear { suggestTask?.cancel() }
    }

    private func save() {
        suggestTask?.cancel()
        acts.rename(thread, title: title)
        acts.renaming = nil
    }

    private func suggest() {
        guard !suggesting else { return }
        let before = title
        let current = before.trimmingCharacters(in: .whitespacesAndNewlines)
        generation += 1
        let expected = generation
        suggesting = true
        trouble = nil
        suggestTask?.cancel()
        suggestTask = Task {
            defer { if !Task.isCancelled, generation == expected { suggesting = false } }
            do {
                let suggested = try await acts.suggestTitle(thread, current: current.isEmpty ? nil : current)
                if !Task.isCancelled, acts.renaming?.id == thread, generation == expected,
                   !suggested.isEmpty, title == before {
                    title = suggested
                }
            } catch is CancellationError {
            } catch {
                if !Task.isCancelled, acts.renaming?.id == thread, generation == expected {
                    trouble = error.localizedDescription
                }
            }
        }
    }
}
