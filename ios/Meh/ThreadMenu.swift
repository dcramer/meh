import SwiftUI

struct ThreadMenu: View {
    let thread: String
    var hasOnlyPull = false
    @Environment(Gateway.self) private var gateway

    var body: some View {
        if let info = gateway.threads[thread] {
            let canOpen = gateway.profiles.contains { $0.id == info.profile }
            ThreadChoices(
                thread: thread,
                shows: ThreadChoices.Shown(
                    info, hasOnlyPull: hasOnlyPull, model: gateway.models[thread], canOpenProfile: canOpen)
            )
            .equatable()
        }
    }
}

private struct ThreadChoices: View, Equatable {
    struct Model: Equatable, Sendable {
        let name: String
        let says: String
    }

    struct Shown: Equatable, Sendable {
        let onlyPull: PullRequest?
        let pulls: PullRequests?
        let canStop: Bool
        let pinned: Bool
        let marks: Marks?
        let profile: String
        let profileSays: String?
        let profileIcon: String?
        let canOpenProfile: Bool
        let model: Model?
        let modelName: String
        let archived: Bool
        let expired: Bool
        let asksToArchive: Bool

        init(_ info: ThreadInfo, hasOnlyPull: Bool, model: ChoiceList?, canOpenProfile: Bool) {
            let each = info.pr?.each ?? []
            onlyPull = hasOnlyPull && each.count == 1 ? each.first : nil
            pulls = each.count > 1 ? info.pr : nil
            canStop = info.stoppable
            pinned = info.pinned
            marks = info.marks
            profile = info.profile
            profileSays = info.profileSays
            profileIcon = info.profileIcon
            self.canOpenProfile = canOpenProfile
            self.model = model.map { Model(name: $0.name, says: $0.says) }
            modelName = info.modelName
            archived = info.archived
            expired = info.expired
            asksToArchive = info.asksToArchive != nil
        }
    }

    let thread: String
    let shows: Shown
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(Choosing.self) private var choosing

    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.thread == other.thread && one.shows == other.shows
    }

    var body: some View {
        if let pull = shows.onlyPull {
            Button { gateway.open(pull) } label: { Label(pull.says, image: pull.icon) }
            Divider()
        }
        if let pulls = shows.pulls {
            if pulls.isMany {
                Menu {
                    PullRequestChoices(pr: pulls)
                } label: {
                    Text(pulls.says)
                    Image(pulls.icon)
                }
                .named("Pull requests")
            } else {
                PullRequestChoices(pr: pulls)
            }
            Divider()
        }
        if shows.canStop {
            Button("Stop") { acts.stop(thread) }
                .named("Stop")
        }
        Button(shows.pinned ? "Unpin" : "Pin") { acts.pin(thread, !shows.pinned) }
            .named(shows.pinned ? "Unpin" : "Pin")
        if let marks = shows.marks {
            Button(marks.words) { acts.mark(thread, marks) }
                .named(marks.words)
        }
        Button("Rename") { acts.askToRename(thread) }
            .named("Rename")
        if shows.profileSays != nil || shows.model != nil || !shows.modelName.isEmpty {
            Divider()
        }
        if let says = shows.profileSays {
            Button {
                gateway.showsUsage = shows.profile
            } label: {
                Text("Profile")
                Text(says)
                if let icon = shows.profileIcon { Drawings.shared.image(icon) }
            }
            .disabled(!shows.canOpenProfile)
            .named("Profile")
        }
        if let model = shows.model {
            Button {
                if let its = gateway.models[thread] { choosing.open(its, of: thread) }
            } label: {
                Text(model.name)
                Text(model.says)
            }
            .named(model.name)
        } else if !shows.modelName.isEmpty {
            Button {} label: {
                Text("Model")
                Text(shows.modelName)
            }
            .disabled(true)
            .named("Model")
        }
        if !shows.expired {
            Divider()
            putAway
        }
    }

    @ViewBuilder
    private var putAway: some View {
        if shows.archived {
            Button("Restore") { acts.restore(thread) }
                .named("Restore")
        } else {
            let archive = shows.asksToArchive ? "Archive…" : "Archive"
            Button(archive) { acts.askToArchive(thread) }
                .named(archive)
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
                Text("#\(String(one.number)) · \(one.status)")
                Image(one.icon)
            }
            .named("\(one.title), \(one.says)")
        }
    }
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
                .buttonStyle(.plain)
        }
    }
}

@MainActor
@Observable
final class Acts {
    struct Archiving {
        let thread: String
        let asks: Question
    }

    var archiving: Archiving?
    var renaming: String?
    var title = ""
    @ObservationIgnored private let gateway: Gateway

    init(gateway: Gateway) {
        self.gateway = gateway
    }

    func stop(_ thread: String) {
        tell(thread, ["do": "stop"])
    }

    func pin(_ thread: String, _ pinned: Bool) {
        tell(thread, ["do": "pin", "pinned": pinned])
    }

    func choose(_ choice: ModelChoice, in thread: String) {
        tell(thread, ["do": "choose", "choice": choice.said])
    }

    func restore(_ thread: String) {
        tell(thread, ["do": "restore"])
    }

    func mark(_ thread: String, _ marks: Marks) {
        tell(thread, ["do": marks.do])
    }

    func markUnread(_ thread: String) {
        tell(thread, ["do": "unread"])
    }

    func askToRename(_ thread: String) {
        title = gateway.threads[thread]?.title ?? ""
        renaming = thread
    }

    func rename(_ thread: String) {
        let title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, title != gateway.threads[thread]?.title else { return }
        tell(thread, ["do": "rename", "title": title])
    }

    func askToArchive(_ thread: String) {
        guard let asks = gateway.threads[thread]?.asksToArchive else { return archive(thread) }
        archiving = Archiving(thread: thread, asks: asks)
    }

    func archive(_ thread: String) {
        tell(thread, ["do": "archive"])
    }

    private func tell(_ thread: String, _ command: [String: Any]) {
        gateway.trouble = nil
        gateway.tell(["ask": "tell", "thread": thread, "command": command])
    }
}

struct Asking: ViewModifier {
    @Bindable var acts: Acts

    func body(content: Content) -> some View {
        content
            .alert(acts.archiving?.asks.title ?? "", isPresented: isThere($acts.archiving), presenting: acts.archiving) { one in
                Button(one.asks.button, role: .destructive) { acts.archive(one.thread) }
                Button("Cancel", role: .cancel) {}
            } message: { one in
                Text(one.asks.text)
            }
            .alert("Rename this thread", isPresented: isThere($acts.renaming), presenting: acts.renaming) { thread in
                TextField("Title", text: $acts.title).named("Title")
                Button("Rename") { acts.rename(thread) }
                Button("Cancel", role: .cancel) {}
            }
    }

    private func isThere<T>(_ what: Binding<T?>) -> Binding<Bool> {
        Binding(get: { what.wrappedValue != nil }, set: { if !$0 { what.wrappedValue = nil } })
    }
}
