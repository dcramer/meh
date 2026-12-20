import SwiftUI

struct ThreadScreen: View {
    let thread: String
    let host: PageHost
    let showSidebar: () -> Void
    let go: (String) -> Void
    let openPanel: (String) -> Void
    let panelIsOpen: Bool
    let showsFiles: Bool
    @State private var sending = false
    @State private var justSent = false
    @State private var stopping = false
    @State private var skills = SkillPicker()
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(\.column) private var column
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    private var info: ThreadInfo? { gateway.threads[thread] }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(
                title: info?.title ?? "", note: info?.projectName, noteIcon: info?.projectIcon, parent: parent,
                device: device, pr: hasSideButtons && panelIsOpen ? nil : info?.pr, showSidebar: showSidebar
            ) { if !hasSideButtons { menu } }
            VStack(spacing: 0) {
                ZStack {
                    PageView(host: host)
                    cover
                }
                VStack(spacing: 0) {
                    if let trouble = gateway.trouble ?? gateway.speech.trouble {
                        TroubleBar(words: trouble) { (gateway.trouble, gateway.speech.trouble) = (nil, nil) }
                    }
                    if let next {
                        NextBar(title: next.title) {
                            gateway.answered.remove(thread)
                            go(next.thread)
                        }
                    }
                    if let away { AwayLine(words: away) }
                    composer
                }
                .frame(maxWidth: Column.reading + column.margin * 2)
            }
            .offersSkills(skills, in: thread)
        }
        .background(look.ink)
        .onAppear { host.setGround(look) }
        .task(id: thread) {
            await sayForShot()
            await openForShot()
        }
        .onChange(of: isJoined, initial: true) { gateway.tell(["ask": "join", "on": isJoined]) }
        .onChange(of: look) { host.setGround(look) }
        .onChange(of: gateway.dragged) { Keyboard.dismiss() }
        .onChange(of: thread) { stopping = false }
        .onChange(of: info?.stoppable) { _, canStop in
            if canStop != true { stopping = false }
        }
    }

    private var next: (thread: String, title: String)? {
        guard gateway.answered.contains(thread), let next = gateway.nextAfter(thread),
            let title = gateway.threads[next]?.title
        else { return nil }
        return (next, title)
    }

    private var isJoined: Bool {
        let isAsking = info?.question == true || gateway.hasQueue
        return isAsking && gateway.pageWaiting[thread] == "no" && gateway.trouble == nil && next == nil
            && gateway.speech.trouble == nil && gateway.unreachable == nil
    }

    private var ground: UnevenRoundedRectangle {
        let top = isJoined ? 0 : Rounded.frame
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: Rounded.frame,
            bottomTrailingRadius: Rounded.frame, topTrailingRadius: top)
    }

    private var away: String? {
        if let unreachable = gateway.unreachable { return unreachable }
        guard gateway.pageWaiting[thread] != "offline", let livesOn = info?.livesOnOffline else { return nil }
        return "\(livesOn)."
    }

    @ViewBuilder
    private var menu: some View {
        if info != nil {
            HStack(spacing: 0) {
                IconButton(icon: "file", name: "Changes and files", isOn: showsFiles) {
                    openPanel("changes")
                }
                Menu {
                    ThreadMenu(thread: thread)
                } label: {
                    Icon(name: "ellipsis")
                        .foregroundStyle(look.quiet)
                        .frame(width: Size.row, height: Size.row)
                        .contentShape(Rectangle())
                }
                .menuIndicator(.hidden)
                .menuStyle(.button)
                .buttonStyle(.plain)
                .accessibilityLabel("More")
                .named("More")
            }
        }
    }

    private var parent: TopBarParent? {
        guard let parent = info?.parent, let title = info?.parentTitle else { return nil }
        return TopBarParent(title: title) { go(parent) }
    }

    private var device: TopBarDevice? {
        guard let info, gateway.workers > 1 || !info.online else { return nil }
        return TopBarDevice(icon: info.workerIcon, name: info.online ? info.workerName : "\(info.workerName), \(info.workerState.lowercased())")
    }

    @ViewBuilder
    private var cover: some View {
        switch gateway.pageWaiting[thread] ?? "loading" {
        case "loading":
            Cover(words: nil)
        case "gone":
            Cover(words: "This thread was deleted.")
        case "offline":
            Cover(words: info?.livesOnOffline.map { "\($0). It'll open once \(info?.workerName ?? "it") is back." })
        default:
            EmptyView()
        }
    }

    private var placeholder: String {
        guard let info else { return "Reply" }
        let agent = info.agent ?? "the agent"
        if let until = info.goesOutAtMs {
            let at = Date(timeIntervalSince1970: Double(until) / 1000).formatted(date: .omitted, time: .shortened)
            return "Reply. It'll go out at \(at)"
        }
        if info.question { return "Answer \(agent)" }
        return "Reply to \(agent)"
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 0) {
            AttachedRow(draft: thread)
            field
        }
        .background(look.raise, in: ground)
        .overlay(alignment: .top) {
            if isJoined { Rectangle().fill(look.line).frame(height: 1) }
        }
        .belowSkills(skills)
        .padding(.horizontal, column.besideGround)
        .padding(.top, isJoined ? 0 : 6)
        .padding(.bottom, column.besideGround)
    }

    private var field: some View {
        HStack(alignment: .bottom, spacing: 8) {
            MessageField(draft: thread, prompt: placeholder, lines: 1...6, skills: skills)
                .padding(.vertical, 11)
                .padding(.leading, column.bleed)
            HStack(spacing: 0) {
                if !gateway.speech.talks(in: thread) { AttachButton(draft: thread) }
                TalkButton(draft: thread, skills: skills)
                if info?.stoppable == true && !gateway.canSend(thread) && !sending {
                    StopButton(hasQueue: gateway.hasQueue, isOff: justSent || stopping) {
                        stop()
                    }
                } else {
                    SendButton(isOff: !gateway.canSend(thread) || sending) {
                        gateway.speech.send(thread, send)
                    }
                }
            }
        }
    }

    private func openForShot() async {
        guard Shot.asked?.screen == .live else { return }
        while gateway.screens(of: thread)?.first == nil { try? await Task.sleep(for: .milliseconds(100)) }
        gateway.panelOpen = gateway.screens(of: thread)?.first.map { OpenPanel(thread: thread, screen: $0.ref) }
    }

    private func sayForShot() async {
        guard let words = Shot.asked?.say, !ShotMarks.answered else { return }
        while gateway.pageWaiting[thread] != "no" || !host.loaded {
            try? await Task.sleep(for: .milliseconds(200))
        }
        try? await Task.sleep(for: .seconds(1))
        gateway.type(words, in: thread)
        send()
        while sending { try? await Task.sleep(for: .milliseconds(100)) }
        try? await Task.sleep(for: .seconds(3))
        ShotMarks.answered = true
    }

    private func stop() {
        let here = thread
        stopping = true
        acts.stop(here)
        Task {
            try? await Task.sleep(for: .seconds(5))
            if thread == here { stopping = false }
        }
    }

    private func send() {
        let text = gateway.drafts[thread, default: ""]
        let here = thread
        let files = gateway.attached[here, default: []]
        gateway.keepDrafts()
        sending = true
        justSent = true
        Task {
            try? await Task.sleep(for: .milliseconds(500))
            justSent = false
        }
        Task {
            do {
                _ = try await gateway.askObject(["ask": "say", "thread": here, "text": text, "attached": files.map(\.said)])
                gateway.went(files, from: here)
            } catch {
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
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, Layout.margin * 2)
                    .frame(maxWidth: Layout.narrow)
                    .named("Cover")
            }
        }
        .allowsHitTesting(words != nil)
        .transition(.opacity)
    }
}

private struct AwayLine: View {
    let words: String
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Icon(name: "unplug")
            Text(words).font(.control)
            Spacer(minLength: 0)
        }
        .foregroundStyle(look.quiet)
        .padding(.horizontal, column.margin)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .named("Unreachable")
    }
}

private struct NextBar: View {
    let title: String
    let action: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                StateMark(state: .needsYou)
                Text("Next")
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                Text(title)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Icon(name: "arrow-right").foregroundStyle(look.quiet)
            }
            .padding(.horizontal, column.bleed)
            .frame(minHeight: Size.row)
            .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .named("Next")
    }
}

private struct TroubleBar: View {
    let words: String
    let dismiss: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            FailedLine(words: words)
            Spacer(minLength: 0)
            Button("Hide", action: dismiss)
                .font(.control)
                .foregroundStyle(look.quiet)
                .buttonStyle(.plain)
                .named("Hide")
        }
        .padding(column.bleed)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .named("Trouble")
    }
}
