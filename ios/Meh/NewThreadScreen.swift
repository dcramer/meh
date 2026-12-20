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
    @Environment(\.isSheet) private var isSheet
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            if !hasSideButtons { TopBar(title: "New thread", showSidebar: showSidebar) { EmptyView() } }
            GeometryReader { room in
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
                                .accessibilityAddTraits(.isHeader)
                            if let notice = choices?.notice, notice != trouble {
                                Text(notice)
                                    .font(.control)
                                    .foregroundStyle(look.quiet)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .named("Notice")
                            }
                            if let trouble = trouble ?? gateway.trouble ?? gateway.speech.trouble { FailedLine(words: trouble) }
                            composer
                        }
                    }
                    .padding(.horizontal, column.margin)
                    .padding(.top, isSheet ? column.besideGround : Layout.margin)
                    .padding(.bottom, column.besideGround)
                    .frame(maxWidth: Column.reading + column.margin * 2)
                    .frame(
                        maxWidth: .infinity, minHeight: room.size.height,
                        alignment: gateway.projects.isEmpty ? .top : isSheet && !hasSideButtons ? .center : .bottom)
                }
                .defaultScrollAnchor(.bottom)
                .scrollDismissesKeyboard(.interactively)
            }
            .offersSkills(skills, in: Gateway.newThread, of: chosen?.id)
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
            MessageField(draft: Gateway.newThread, prompt: "What should we work on?", lines: 3...12, skills: skills)
                .padding(.horizontal, column.bleed)
                .padding(.top, 12)
            Group {
                if hasSideButtons {
                    RowOrBelow {
                        picks
                        acts
                    }
                } else {
                    HStack(alignment: .bottom, spacing: 0) {
                        picks
                        Spacer(minLength: 8)
                        acts
                    }
                }
            }
            .padding(.leading, column.bleed - Choice.around)
        }
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.frame))
        .belowSkills(skills)
        .padding(.horizontal, -column.bleed)
    }

    private var acts: some View {
        HStack(alignment: .bottom, spacing: 0) {
            if !gateway.speech.talks(in: Gateway.newThread) { AttachButton(draft: Gateway.newThread) }
            TalkButton(draft: Gateway.newThread, skills: skills)
            send
        }
    }

    private var picks: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                projects
                device
                profile
                model
            }
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 0) {
                    projects
                    device
                }
                HStack(spacing: 0) {
                    profile
                    model
                }
            }
        }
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
                Button(one.name) {
                    trouble = nil
                    project = one.id
                }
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
                        pick(["ask": "run_on", "device": place.device ?? NSNull()])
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
                        pick(["ask": "run_as", "profile": profile.id])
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

    @ViewBuilder
    private var model: some View {
        if let models = choices?.model {
            Menu {
                ModelPicks(models: models) { pick(["ask": "use_model", "choice": $0.said]) }
            } label: {
                Choice(icon: nil, words: models.name, aside: models.effort)
            }
            .menuIndicator(.hidden)
            .menuStyle(.button)
            .buttonStyle(.plain)
            .accessibilityLabel("Model \(models.said)")
            .named("Model")
        }
    }

    private func pick(_ ask: [String: Any]) {
        trouble = nil
        gateway.tell(ask)
    }

    private var choices: StartChoices? {
        gateway.start.flatMap { $0.project == chosen?.id ? $0 : nil }
    }


    private var text: String { gateway.drafts[Gateway.newThread, default: ""] }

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

private struct RowOrBelow: SwiftUI.Layout {
    private static let between: CGFloat = 8
    private static let closer: CGFloat = 4

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let acts = subviews[1].sizeThatFits(.unspecified)
        let wanted = subviews[0].sizeThatFits(.unspecified)
        let width = proposal.width ?? wanted.width + Self.between + acts.width
        if isRow(width, subviews) { return CGSize(width: width, height: max(wanted.height, acts.height)) }
        let picks = subviews[0].sizeThatFits(ProposedViewSize(width: width, height: nil))
        return CGSize(width: width, height: picks.height - Self.closer + acts.height)
    }

    func placeSubviews(in room: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let isRow = isRow(room.width, subviews)
        subviews[0].place(
            at: CGPoint(x: room.minX, y: isRow ? room.maxY : room.minY), anchor: isRow ? .bottomLeading : .topLeading,
            proposal: ProposedViewSize(width: room.width, height: nil))
        subviews[1].place(at: CGPoint(x: room.maxX, y: room.maxY), anchor: .bottomTrailing, proposal: .unspecified)
    }

    private func isRow(_ width: CGFloat, _ subviews: Subviews) -> Bool {
        let both = subviews.map { $0.sizeThatFits(.unspecified).width }.reduce(0, +)
        return both + Self.between <= width
    }
}

private struct Choice: View {
    static let around: CGFloat = 8

    let icon: String?
    let words: String
    var aside: String?
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            if let icon { Icon(name: icon).foregroundStyle(look.quiet) }
            Text(words)
                .font(.control)
                .foregroundStyle(look.text)
                .lineLimit(1)
            if let aside {
                Text(aside)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                    .layoutPriority(1)
            }
            Icon(name: "chevron-down", size: 12).foregroundStyle(look.quiet)
        }
        .padding(.horizontal, Self.around)
        .frame(height: Size.row)
        .contentShape(Rectangle())
    }
}
