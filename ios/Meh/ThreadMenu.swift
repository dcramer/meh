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
                    if let icon = info.profileIcon { Image(icon) }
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
                Button("Archive") { acts.askToArchive(thread) }
                    .named("Archive")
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
        let title: String
        let text: String
        let button: String
        let leaves: String?
    }

    var archiving: Archiving?
    var renaming: String?
    var title = ""
    private(set) var left = 0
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
        Task {
            let said = (try? await gateway.askObject(["ask": "before_archiving", "thread": thread])) ?? [:]
            let leaves = said["leaves"] as? String
            guard let asks = said["asks"] as? [String: String] else { return archive(thread, leaves: leaves) }
            archiving = Archiving(
                thread: thread, title: asks["title"] ?? "", text: asks["text"] ?? "",
                button: asks["button"] ?? "Archive", leaves: leaves)
        }
    }

    func archive(_ thread: String, leaves project: String?) {
        tell(thread, ["do": "archive"])
        guard let project else { return }
        UserDefaults.standard.set(project, forKey: NewThreadScreen.lastProject)
        left += 1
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
            .alert(acts.archiving?.title ?? "", isPresented: isThere($acts.archiving), presenting: acts.archiving) { one in
                Button(one.button, role: .destructive) { acts.archive(one.thread, leaves: one.leaves) }
                Button("Cancel", role: .cancel) {}
            } message: { one in
                Text(one.text)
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
