import SwiftUI

struct NewThreadScreen: View {
    static let lastProject = "lastProject"
    let showSidebar: () -> Void
    let started: (String) -> Void
    @AppStorage(Self.lastProject) private var lastProject = ""
    @State private var project: String?
    @State private var starting = false
    @State private var trouble: String?
    @State private var skills = SkillPicker()
    @Environment(\.column) private var column
    @FocusState private var typing: Bool
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "New thread", showSidebar: showSidebar) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    if gateway.projects.isEmpty {
                        Text("There are no projects yet. Add one on your computer, under Settings, then Projects.")
                            .font(.reading)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        Text(gateway.greeting)
                            .font(.greeting)
                            .foregroundStyle(look.text)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 24)
                            .accessibilityAddTraits(.isHeader)
                        composer
                        if let notice = choices?.notice {
                            Text(notice)
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .fixedSize(horizontal: false, vertical: true)
                                .named("Notice")
                        }
                        if let trouble = trouble ?? gateway.trouble ?? gateway.speech.trouble { FailedLine(words: trouble) }
                    }
                }
                .padding(Layout.margin)
                .frame(maxWidth: Layout.form)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .offersSkills(skills, in: Gateway.newThread, of: chosen?.id, while: typing)
        }
        .background(look.ink)
        .onChange(of: chosen?.id, initial: true) {
            if let project = chosen?.id { gateway.tell(["ask": "compose", "project": project]) }
        }
        .onAppear {
            if let words = Shot.asked?.typed { gateway.type(words, in: Gateway.newThread) }
        }
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 4) {
            AttachedRow(draft: Gateway.newThread)
            TextField(
                "Message", text: typed, selection: $skills.selection,
                prompt: Text("What should we work on?").foregroundStyle(look.quiet),
                axis: .vertical
            )
            .font(.reading)
            .foregroundStyle(look.text)
            .lineLimit(3...12)
            .focused($typing)
            .picksSkills(skills, of: gateway, typing: $typing)
            .padding(.horizontal, column.bleed)
            .padding(.top, 12)
            .named("Message")
            HStack(alignment: .bottom, spacing: 0) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 0) {
                        projects
                        device
                        profile
                    }
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 0) {
                            projects
                            device
                        }
                        profile
                    }
                }
                Spacer(minLength: 8)
                if !gateway.speech.talks(in: Gateway.newThread) { AttachButton(draft: Gateway.newThread) }
                TalkButton(draft: Gateway.newThread, selection: $skills.selection) { typing = true }
                send
            }
            .padding(.leading, 2)
        }
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.frame))
        .belowSkills(skills)
        .padding(.horizontal, -column.bleed)
    }

    private var send: some View {
        SendButton(isOff: chosen == nil || !gateway.canSend(Gateway.newThread) || starting) {
            guard let project = chosen?.id else { return }
            gateway.speech.send(Gateway.newThread) { start(in: project) }
        }
    }

    private var projects: some View {
        Menu {
            ForEach(gateway.projects) { one in
                Button(one.name) { project = one.id }
            }
        } label: {
            Choice(icon: "folder", words: chosen?.name ?? "Choose a project")
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
        .named("Project")
    }

    @ViewBuilder
    private var device: some View {
        let places = choices?.places ?? []
        let on = places.first(where: \.chosen)
        if places.count > 1 {
            Menu {
                ForEach(places) { place in
                    Pick(name: place.name, about: place.about, isOn: place.chosen) {
                        gateway.tell(["ask": "run_on", "device": place.device ?? NSNull()])
                    }
                    .disabled(place.refused)
                }
            } label: {
                Choice(icon: on?.icon ?? "globe", words: on?.name ?? "Choose a device")
            }
            .menuIndicator(.hidden)
            .menuStyle(.button)
            .buttonStyle(.plain)
            .accessibilityLabel("Runs on \(on?.name ?? "no device")")
            .named("Runs on")
        }
    }

    @ViewBuilder
    private var profile: some View {
        let profiles = choices?.profiles ?? []
        let asked = profiles.first(where: \.chosen)
        if profiles.count > 1 {
            Menu {
                ForEach(profiles) { profile in
                    Pick(name: profile.name, about: profile.about, isOn: profile.chosen) {
                        gateway.tell(["ask": "run_as", "profile": profile.id])
                    }
                    .disabled(profile.refused)
                }
            } label: {
                Choice(icon: nil, words: asked?.name ?? "Choose a profile")
            }
            .menuIndicator(.hidden)
            .menuStyle(.button)
            .buttonStyle(.plain)
            .accessibilityLabel("Profile \(asked?.name ?? "none")")
            .named("Profile")
        }
    }

    private var choices: StartChoices? {
        gateway.start.flatMap { $0.project == chosen?.id ? $0 : nil }
    }


    private var text: String { gateway.drafts[Gateway.newThread, default: ""] }

    private var typed: Binding<String> {
        Binding(get: { text }, set: { gateway.type($0, in: Gateway.newThread) })
    }

    private var chosen: ProjectInfo? {
        gateway.projects.first { $0.id == project }
            ?? gateway.projects.first { $0.id == lastProject }
            ?? gateway.projects.first
    }

    private func start(in project: String) {
        starting = true
        trouble = nil
        gateway.keepDrafts()
        let said = text
        let files = gateway.attached[Gateway.newThread, default: []]
        Task {
            do {
                let data = try await gateway.ask(["ask": "start", "project": project, "text": said, "attached": files.map(\.said)])
                if let thread = (try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)) as? String {
                    lastProject = project
                    gateway.went(files, from: Gateway.newThread)
                    if gateway.drafts[Gateway.newThread] == said { gateway.drafts[Gateway.newThread] = "" }
                    started(thread)
                }
            } catch {
                trouble = error.localizedDescription
            }
            starting = false
        }
    }
}

private struct Choice: View {
    let icon: String?
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            if let icon { Icon(name: icon).foregroundStyle(look.quiet) }
            Text(words)
                .font(.control)
                .foregroundStyle(look.text)
                .lineLimit(1)
            Icon(name: "chevron-down", size: 12).foregroundStyle(look.quiet)
        }
        .padding(.horizontal, 8)
        .frame(height: Size.row)
        .contentShape(Rectangle())
    }
}

private struct Pick: View {
    let name: String
    let about: String
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Toggle(isOn: Binding(get: { isOn }, set: { _ in action() })) {
            Text(name)
            if !about.isEmpty { Text(about) }
        }
        .named(name)
    }
}
