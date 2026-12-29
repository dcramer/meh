import SwiftUI

struct ThreadMenu: View {
    let thread: String
    @Environment(Gateway.self) private var gateway

    var body: some View {
        if let info = gateway.threads[thread] {
            ThreadChoices(thread: thread, pulls: info.pr.flatMap { $0.each.count > 1 ? $0 : nil }, its: Acts.About(info))
                .equatable()
        }
    }
}

private struct ThreadChoices: View, Equatable {
    let thread: String
    let pulls: PullRequests?
    let its: Acts.About
    @Environment(Acts.self) private var acts

    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.thread == other.thread && one.pulls == other.pulls && one.its == other.its
    }

    var body: some View {
        if let pulls {
            Menu {
                PullRequestChoices(pr: pulls)
            } label: {
                Text(pulls.says)
                Drawings.shared.inMenu(pulls.icon)
            }
            .named("Pull requests")
            Divider()
        }
        let groups = acts.on(thread, its)
        ForEach(Array(groups.enumerated()), id: \.offset) { at, group in
            if at > 0 { Divider() }
            ForEach(group) { one in
                Button(action: one.act) {
                    Text(one.name)
                    Drawings.shared.inMenu(one.icon)
                }
                .named(one.name)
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
                .buttonStyle(.plain)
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

    struct About: Equatable, Sendable {
        let canStop: Bool
        let canSetGoal: Bool
        let pinned: Bool
        let marks: Marks?
        let archived: Bool
        let expired: Bool
        let asksToArchive: Bool
        let isBelow: Bool
        let isSpace: Bool
        let hasBegun: Bool
        let project: String?
        let projectName: String?

        init(_ info: ThreadInfo) {
            (canStop, canSetGoal, pinned, marks) = (info.stoppable, info.canSetGoal, info.pinned, info.marks)
            (archived, expired, asksToArchive) = (info.archived, info.expired, info.asksToArchive != nil)
            isBelow = info.parentTitle != nil
            (isSpace, hasBegun) = (info.space != nil, info.space?.hasBegun ?? true)
            let hasProject = info.projectIcon != "message-circle" && !info.project.isEmpty
            project = hasProject ? info.project : nil
            projectName = hasProject ? info.projectName : nil
        }
    }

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

    func on(_ thread: String, _ its: About) -> [[Act]] {
        var often: [Act] = []
        if its.canStop { often.append(Act(name: "Stop", icon: "stop") { self.stop(thread) }) }
        if !its.isSpace { often.append(Act(name: its.pinned ? "Unpin" : "Pin", icon: "pin") { self.pin(thread, !its.pinned) }) }
        if let marks = its.marks { often.append(Act(name: marks.words, icon: marks.icon) { self.mark(thread, marks) }) }
        if !its.isSpace { often.append(Act(name: "Rename", icon: "pencil") { self.askToRename(thread) }) }
        if its.canSetGoal { often.append(Act(name: "Set a goal", icon: "target") { self.gateway.setGoal(in: thread) }) }
        var groups: [[Act]] = []
        if its.expired {
            groups.append(often)
        } else {
            if its.isBelow { often.append(Act(name: "Make top-level", icon: "corner-left-up") { self.detach(thread) }) }
            groups.append(often)
        }
        if let project = its.project, let name = its.projectName, !name.isEmpty {
            groups.append([
                Act(name: "New thread in \(name)", icon: "square-pen") {
                    self.gateway.tell(["ask": "compose", "project": project])
                    self.gateway.startOver = project
                }
            ])
        }
        if !its.expired, its.hasBegun {
            if its.archived {
                groups.append([Act(name: "Restore", icon: "archive-restore") { self.restore(thread) }])
            } else {
                let archive = its.asksToArchive ? "Archive…" : "Archive"
                groups.append([Act(name: archive, icon: "archive") { self.askToArchive(thread) }])
            }
        }
        return groups.filter { !$0.isEmpty }
    }

    func stop(_ thread: String) {
        tell(thread, ["do": "stop"])
    }

    func pin(_ thread: String, _ pinned: Bool) {
        tell(thread, ["do": "pin", "pinned": pinned])
    }

    func detach(_ thread: String) {
        tell(thread, ["do": "detach"])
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
