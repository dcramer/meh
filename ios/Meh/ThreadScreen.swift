import SwiftUI

struct ThreadScreen: View {
    let thread: String
    let host: PageHost
    let showSidebar: () -> Void
    let showPanel: () -> Void
    let go: (String) -> Void
    @State private var drafts: [String: String] = [:]
    @State private var answered: Set<String> = []
    @State private var sending = false
    @FocusState private var typing: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var info: ThreadInfo? { gateway.threads[thread] }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: info?.title ?? "", note: note, showSidebar: showSidebar) {
                IconButton(symbol: "sidebar.right", name: "Show the side panel", action: showPanel)
            }
            ZStack {
                PageView(host: host)
                cover
            }
            if let trouble = gateway.trouble {
                TroubleBar(words: trouble) { gateway.trouble = nil }
            }
            if answered.contains(thread), let next = gateway.nextAfter(thread), let title = gateway.threads[next]?.title {
                NextBar(title: title) {
                    answered.remove(thread)
                    go(next)
                }
            }
            composer
        }
        .background(look.ink)
        .onAppear { host.setGround(look) }
        .task(id: thread) { await sayForShot() }
        .onChange(of: look.isDark) { host.setGround(look) }
    }

    private var note: String? {
        guard let info else { return nil }
        let place = info.online ? "on \(info.workerName)" : "on \(info.workerName), offline"
        return info.projectName.isEmpty ? place : "\(info.projectName), \(place)"
    }

    @ViewBuilder
    private var cover: some View {
        switch gateway.pageWaiting[thread] ?? "loading" {
        case "loading":
            Cover(words: nil)
        case "gone":
            Cover(words: "This thread was deleted.")
        default:
            EmptyView()
        }
    }

    private var placeholder: String {
        guard let info else { return "Reply" }
        let agent = info.agent ?? "the agent"
        if let until = info.pausedUntilMs {
            let at = Date(timeIntervalSince1970: Double(until) / 1000).formatted(date: .omitted, time: .shortened)
            return "Reply, sent at \(at)"
        }
        if info.question { return "Answer \(agent)" }
        return "Reply to \(agent)"
    }

    private var draft: Binding<String> {
        Binding(get: { drafts[thread, default: ""] }, set: { drafts[thread] = $0 })
    }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: 8) {
            TextField("", text: draft, prompt: Text(placeholder).foregroundStyle(look.quiet), axis: .vertical)
                .font(.reading)
                .foregroundStyle(look.text)
                .lineLimit(1...6)
                .focused($typing)
                .padding(.vertical, 11)
                .padding(.leading, 14)
                .named("Message")
            let empty = draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            Button(action: send) {
                Image(systemName: "arrow.up")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(look.ink)
                    .frame(width: 32, height: 32)
                    .background(empty ? look.bar : look.text, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(empty || sending)
            .accessibilityLabel("Send")
            .named("Send")
            .padding(6)
        }
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.frame))
        .overlay(RoundedRectangle(cornerRadius: Rounded.frame).stroke(look.line))
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .padding(.bottom, 10)
    }

    private func sayForShot() async {
        guard let words = Shot.asked?.say, !ShotMarks.answered else { return }
        while gateway.pageWaiting[thread] != "no" || !host.loaded {
            try? await Task.sleep(for: .milliseconds(200))
        }
        try? await Task.sleep(for: .seconds(1))
        drafts[thread] = words
        send()
        while sending { try? await Task.sleep(for: .milliseconds(100)) }
        try? await Task.sleep(for: .seconds(3))
        ShotMarks.answered = true
    }

    private func send() {
        let text = draft.wrappedValue
        let here = thread
        drafts[here] = ""
        sending = true
        Task {
            do {
                let said = try await gateway.askObject(["ask": "say", "thread": here, "text": text])
                if said["answered"] as? Bool == true { answered.insert(here) }
            } catch {
                drafts[here] = text
                gateway.trouble = error.localizedDescription
            }
            sending = false
        }
    }
}

private struct Cover: View {
    let words: String?
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            look.ink
            if let words {
                Text(words)
                    .font(.reading)
                    .foregroundStyle(look.quiet)
            }
        }
        .allowsHitTesting(words != nil)
        .transition(.opacity)
    }
}

private struct NextBar: View {
    let title: String
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                MarkView(mark: .needsYou)
                Text("Next")
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                Text(title)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "arrow.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(look.quiet)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: Size.row)
            .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .named("Next")
    }
}

private struct TroubleBar: View {
    let words: String
    let dismiss: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            MarkView(mark: .failed)
            Text(words)
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Button("Hide", action: dismiss)
                .font(.control)
                .foregroundStyle(look.quiet)
                .buttonStyle(.plain)
                .named("Hide")
        }
        .padding(12)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .named("Trouble")
    }
}
