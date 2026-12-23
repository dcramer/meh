import SwiftUI

struct ThreadScreen: View {
    let thread: String
    let host: PageHost
    let go: (String) -> Void
    let turnPanel: () -> Void
    let showsLook: Bool
    @State private var sending = false
    @State private var justSent = false
    @State private var stopping = false
    @State private var skills = SkillPicker()
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(Choosing.self) private var choosing
    @Environment(\.column) private var column
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    private var info: ThreadInfo? { gateway.threads[thread] }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(
                title: info?.title ?? "", note: info?.projectName, noteIcon: info?.projectIcon, parent: parent,
                profile: profile, device: device, pr: info?.pr
            ) { if !hasSideButtons { menu } }
            VStack(spacing: 0) {
                ZStack {
                    PageView(host: host)
                    cover
                }
                VStack(spacing: 0) {
                    ThreadNews()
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
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { choosing.pane = $0 }
        .onDisappear { choosing.pane = nil }
        .onAppear { host.setGround(look) }
        .task(id: thread) {
            await sayForShot()
            await openForShot()
        }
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

    private var away: String? {
        guard gateway.pageWaiting[thread] != "offline", let livesOn = info?.livesAway else { return nil }
        return "\(livesOn)."
    }

    @ViewBuilder
    private var menu: some View {
        if info != nil {
            HStack(spacing: 0) {
                if gateway.looks.panels.hasSomethingToSay || showsLook {
                    IconButton(
                        icon: "file", name: gateway.looks.panels.says, isOn: showsLook, action: turnPanel)
                }
                Menu {
                    ThreadMenu(thread: thread)
                } label: {
                    Icon(name: "ellipsis", size: Size.iconAlone)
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

    private var profile: TopBarProfile? {
        guard let info, let name = info.profileName, let icon = info.profileIcon else { return nil }
        return TopBarProfile(icon: icon, name: name)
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
            Cover(words: info?.livesAway.map { "\($0). It'll open once \(info?.workerName ?? "it") is back." })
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
        Composer(
            draft: thread, prompt: placeholder, most: 6, skills: skills, canSend: !sending,
            stop: info?.stoppable == true && !sending
                ? .init(hasQueue: gateway.hasQueue, isOff: justSent || stopping, act: stop) : nil,
            send: send)
    }

    private func openForShot() async {
        var shows: OpenPanel.Shows? {
            switch Shot.asked?.screen {
            case .live:
                return gateway.screens(of: thread)?.first.map { .screen($0.ref) }
            case .panel:
                let all = gateway.looks.panels.all
                let panel = all.first { $0.id == Shot.asked?.panel } ?? all.first
                return panel.map { .look(panel: $0.id, at: nil, asked: nil) }
            default: return nil
            }
        }
        guard [.live, .panel].contains(Shot.asked?.screen) else { return }
        while shows == nil { try? await Task.sleep(for: .milliseconds(100)) }
        gateway.panelOpen = shows.map { OpenPanel(thread: thread, shows: $0) }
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
        let here = thread
        sending = true
        justSent = true
        Task {
            try? await Task.sleep(for: .milliseconds(500))
            justSent = false
        }
        Task {
            do {
                _ = try await gateway.send(["ask": "say", "thread": here], from: here)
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
