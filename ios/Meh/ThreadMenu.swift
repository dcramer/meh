import SwiftUI

struct ThreadMenu: View {
    let thread: String
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(Choosing.self) private var choosing
    @Environment(\.openProfile) private var openProfile

    var body: some View {
        if let info = gateway.threads[thread] {
            if let pr = info.pr, pr.each.count > 1 {
                PullRequestChoices(pr: pr)
                Divider()
            }
            if info.stoppable {
                Button("Stop") { acts.stop(thread) }
                    .named("Stop")
            }
            Button(info.pinned ? "Unpin" : "Pin") { acts.pin(thread, !info.pinned) }
                .named(info.pinned ? "Unpin" : "Pin")
            if let marks = info.marks {
                Button(marks.words) { acts.mark(thread, marks) }
                    .named(marks.words)
            }
            Button("Rename") { acts.askToRename(thread) }
                .named("Rename")
            if info.profileName != nil || gateway.models[thread] != nil || !info.modelName.isEmpty {
                Divider()
            }
            if let name = info.profileName {
                let canOpen = openProfile != nil && gateway.profiles.contains { $0.id == info.profile }
                Button {
                    openProfile?(info.profile)
                } label: {
                    Text("Profile")
                    Text(name)
                    if let icon = info.profileIcon { Drawings.shared.image(icon) }
                }
                .disabled(!canOpen)
                .named("Profile")
            }
            if let model = gateway.models[thread] {
                Button {
                    choosing.openModel(of: thread)
                } label: {
                    Text(model.name)
                    Text(model.says)
                }
                .named(model.name)
            } else if !info.modelName.isEmpty {
                Button {} label: {
                    Text("Model")
                    Text(info.modelName)
                }
                .disabled(true)
                .named("Model")
            }
            Divider()
            if info.archived {
                Button("Restore") { acts.restore(thread) }
                    .named("Restore")
            } else {
                let archive = info.asksToArchive == nil ? "Archive" : "Archive…"
                Button(archive) { acts.askToArchive(thread) }
                    .named(archive)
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
                Text("#\(String(one.number))")
                Text(one.status)
                Image(one.icon)
            }
            .named(one.says)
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
