import SwiftUI

struct ThreadScreen: View {
    let thread: String
    let host: PageHost
    let go: (String) -> Void
    let turnPanel: () -> Void
    let showsPanel: Bool
    var back: (() -> Void)?
    @State private var sending = false
    @State private var justSent = false
    @State private var stopping = false
    @State private var skills = SkillPicker()
    @Environment(Gateway.self) private var gateway
    @Environment(Acts.self) private var acts
    @Environment(ThreadCard.self) private var card
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.talkSize) private var talkSize
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    private var info: ThreadInfo? { gateway.threads[thread] }
    private var space: SpaceInfo? { info?.space }

    var body: some View {
        ZStack {
            page
            if card.showsAll, let list = card.list(from: gateway), let all = list.all {
                AllChoices(list: list.name, all: all, thread: thread, pick: { card.pick($0, gateway) }, back: card.back)
                    .transition(.move(edge: .bottom))
            }
        }
        .follows(card.showsAll)
    }

    private var page: some View {
        VStack(spacing: 0) {
            TopBar(
                title: info?.title ?? "", titleIcon: space == nil ? nil : info?.projectTile,
                note: note, noteIcon: noteIcon,
                noteProjectIcon: space == nil ? info?.projectTile : nil, parent: parent,
                profile: profile, compactProfileIfTight: space != nil, syncNote: gateway.syncNote, device: device, pr: info?.pr, back: back, backToThreads: true
            ) { if !hasSideButtons { menu } }
            VStack(spacing: 0) {
                ZStack {
                    PageView(host: host)
                    cover
                }
                VStack(spacing: 0) {
                    if let next {
                        NextBar(title: next.title) {
                            gateway.answered.remove(thread)
                            go(next.thread)
                        }
                    }
                    if let info, let says = info.usageSays {
                        UsageLine(words: says) { gateway.showsUsage = info.profile }
                    }
                    if let why = space?.unavailable {
                        UnavailableBar(words: why)
                    } else if !gateway.canOperate {
                        UnavailableBar(words: "This \(Platform.device) can only read threads.", icon: nil)
                    } else {
                        if let space, let info, space.picksItsModel { startsWith(info, space) }
                        if info?.expired == true { goesOn } else { composer }
                    }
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

    @ViewBuilder
    private var menu: some View {
        if info != nil {
            HStack(spacing: 0) {
                if let view = space?.view {
                    let isTranscript = view == "transcript"
                    IconButton(
                        icon: isTranscript ? "view-transcript" : "view-summary",
                        name: "Transcript",
                        isOn: isTranscript
                    ) {
                        gateway.setConversationView(isTranscript ? "summary" : "transcript")
                    }
                }
                let isNew = gateway.looks.hasSomethingNew(in: thread)
                IconButton(
                    icon: "layout-grid", name: "Overview", says: isNew ? "Overview, something new" : nil, isOn: showsPanel,
                    hasNews: isNew, action: turnPanel)
                IconButton(icon: "ellipsis", name: "More", isOn: card.isOpen) { card.open(thread) }
                    .opensCard(card, isBeside: false)
            }
        }
    }

    private var parent: TopBarParent? {
        guard let info, let parent = info.parent, let title = info.parentTitle else { return nil }
        let project = info.inAnotherProject
            ? TopBarProject(icon: info.projectIcon, tile: info.projectTile, name: info.projectName) : nil
        return TopBarParent(title: title, project: project) { go(parent) }
    }

    private var note: String? {
        guard let info else { return nil }
        if let space = info.space {
            let name = space.deviceName ?? info.workerName
            let online = space.online ?? info.online
            let state = space.deviceState ?? info.workerState
            return online ? name : "\(name), \(state.lowercased())"
        }
        return info.projectName
    }

    private var noteIcon: String? {
        guard let info else { return nil }
        if let space = info.space { return space.deviceIcon ?? info.workerIcon }
        return info.projectIcon
    }

    private var profile: TopBarItem? {
        guard let info, let name = info.profileName, let icon = info.profileIcon else { return nil }
        if let space = info.space, !space.hasBegun { return nil }
        return TopBarItem(icon: icon, name: name)
    }

    private var device: TopBarItem? {
        guard let info, info.space == nil, gateway.workers > 1 || !info.online else { return nil }
        return TopBarItem(icon: info.workerIcon, name: info.online ? info.workerName : "\(info.workerName), \(info.workerState.lowercased())")
    }

    @ViewBuilder
    private var cover: some View {
        switch gateway.pageWaiting[thread] ?? "loading" {
        case "loading":
            Cover(words: nil)
        case "gone":
            Cover(words: "This thread was deleted.")
        case "crashed":
            Cover(words: "This conversation keeps crashing. Open another thread and come back to try again.")
        case "offline":
            Cover(words: info?.livesAway.map { "\($0). It'll open once \(info?.workerName ?? "it") is back." })
        default:
            EmptyView()
        }
    }

    @ViewBuilder
    private func startsWith(_ info: ThreadInfo, _ space: SpaceInfo) -> some View {
        if let notice = space.notice {
            Text(notice)
                .font(.control)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, column.margin)
                .padding(.vertical, 6)
                .named("Notice")
        }
        if let profile = info.profileName {
            let models = gateway.models[thread]
            StartsWithLine(icon: info.profileIcon ?? "cpu", profile: profile, model: models?.says ?? info.modelName) {
                card.open(thread)
                guard let models else { return }
                if let its = models.turnsOn { card.turnsOn = its } else { card.go(to: models.name) }
            }
        }
    }

    private var composer: some View {
        Composer(
            draft: thread, prompt: info?.prompt ?? "Reply", most: 6, skills: skills, canSend: !sending,
            stop: info?.stoppable == true && !sending
                ? .init(isOff: justSent || stopping, act: stop) : nil,
            send: send)
    }

    private var goesOn: some View {
        PlainButton(words: "Continue in a new thread") {
            gateway.keepDrafts()
            gateway.tell(["ask": "continue", "thread": thread])
        }
        .frame(maxWidth: .infinity, minHeight: talkSize.height, alignment: .leading)
        .padding(.horizontal, column.margin)
        .padding(.top, 6)
        .padding(.bottom, bottomLine ?? column.besideGround)
    }

    private func openForShot() async {
        if Shot.asked?.screen == .limits { gateway.showsUsage = info?.profile }
        if let pages = Shot.asked?.opens {
            while gateway.models[thread] == nil || card.button == nil { try? await Task.sleep(for: .milliseconds(100)) }
            card.openForShot(thread, pages)
        }
        guard let shot = Shot.asked, [.live, .panel].contains(shot.screen) else { return }
        if shot.screen == .panel, !showsPanel { turnPanel() }
        var shown: Overview? { gateway.looks.overview(of: thread) }
        var open: OpenPanel? {
            switch shot.panel {
            case nil: gateway.screens(of: thread)?.first.map { OpenPanel(thread: thread, page: .screen($0.ref, title: $0.title)) }
            case "things": shown?.all.map { _ in OpenPanel(thread: thread, page: .all) }
            case "subthreads": shown?.subthreads.map { _ in OpenPanel(thread: thread, page: .subthreads) }
            case "thing": shown?.things.first { $0.opens?.thing != nil }?.page.map { OpenPanel(thread: thread, page: $0) }
            case let panel:
                shown?.panels.first { $0.panel == panel }.map { its in
                    OpenPanel(thread: thread, looking: Looking(on: Where(thread: thread, panel: its.panel), name: its.name))
                } ?? shown?.space?.documents?.first { $0.panel == panel }.map { its in
                    OpenPanel(thread: thread, looking: Looking(on: Where(thread: thread, panel: its.panel), name: its.name))
                }
            }
        }
        guard shot.panel != "overview" else { return }
        while open == nil { try? await Task.sleep(for: .milliseconds(100)) }
        gateway.panelOpen = open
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
        stopping = true
        acts.stop(thread)
        Task {
            try? await Task.sleep(for: .seconds(5))
            stopping = false
        }
    }

    private func send() {
        sending = true
        justSent = true
        Task {
            try? await Task.sleep(for: .milliseconds(500))
            justSent = false
        }
        Task {
            do {
                if let origin = gateway.artifactOrigin[thread] {
                    if !(gateway.attached[thread] ?? []).isEmpty {
                        gateway.toast(.cant, "Artifact messages can't include attachments.")
                    } else {
                        let text = gateway.drafts[thread, default: ""]
                        _ = try await gateway.askObject([
                            "ask": "send_artifact_message",
                            "thread": thread,
                            "artifact": origin.artifact,
                            "name": origin.name,
                            "text": text,
                        ])
                    }
                } else {
                    _ = try await gateway.send(["ask": "say", "thread": thread], from: thread)
                }
            } catch {
                gateway.toast(.failed, error.localizedDescription)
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

private struct UsageLine: View {
    let words: String
    let action: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Icon(name: "gauge")
                Text(words)
                    .font(.control)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .foregroundStyle(look.quiet)
            .padding(.horizontal, column.margin)
            .holdsText()
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityHint("Opens its limits")
        .named("Usage")
    }
}

private struct StartsWithLine: View {
    let icon: String
    let profile: String
    let model: String
    let action: () -> Void
    @Environment(\.column) private var column
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Icon(name: icon)
                Text([profile, model].filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(.control)
                    .lineLimit(1)
                Icon(name: "chevron-down", size: 14).foregroundStyle(look.faint)
                Spacer(minLength: 0)
            }
            .foregroundStyle(look.quiet)
            .padding(.horizontal, column.margin)
            .holdsText()
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityHint("Changes its profile and model")
        .named("Profile and model")
    }
}

struct UnavailableBar: View {
    let words: String
    var icon: String? = Icons.offline
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            if let icon { Icon(name: icon).foregroundStyle(look.quiet) }
            Text(words)
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(column.bleed)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .padding(.bottom, bottomLine ?? column.besideGround)
        .accessibilityElement(children: .combine)
        .named("Unavailable")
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
            .holdsText()
            .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, column.besideGround)
        .padding(.top, 6)
        .named("Next")
    }
}
