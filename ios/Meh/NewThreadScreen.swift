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
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.hasKeyboard) private var hasKeyboard
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            title
            VStack(spacing: 0) {
                if gateway.projects.isEmpty {
                    Text("There are no projects yet. Add one on your computer, under Settings, then Projects.")
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(column.margin)
                    Spacer(minLength: 0)
                } else {
                    greeting
                    said
                    composer.layoutPriority(1)
                }
            }
            .frame(maxWidth: Column.reading + column.margin * 2)
            .offersSkills(skills, in: Gateway.newThread, of: chosen?.id)
        }
        .frame(maxWidth: .infinity)
        .background(look.ink)
        .onChange(of: chosen?.id, initial: true) {
            if let project = chosen?.id { gateway.tell(["ask": "compose", "project": project]) }
        }
        .onAppear {
            if let words = Shot.asked?.typed { gateway.type(words, in: Gateway.newThread) }
        }
    }

    @ViewBuilder
    private var title: some View {
        if hasSideButtons {
            HStack(spacing: 0) {
                place
                Spacer(minLength: 0)
            }
            .padding(.horizontal, column.margin)
        } else {
            Bar(showSidebar: showSidebar) {
                place
                Spacer(minLength: 0)
            }
        }
    }

    @ViewBuilder
    private var place: some View {
        if !gateway.projects.isEmpty {
            PlaceMenu(project: chosen, choices: choices) {
                trouble = nil
                project = $0
            } pickDevice: {
                pick(["ask": "run_on", "device": $0 ?? NSNull()])
            }
        }
    }

    private var greeting: some View {
        ZStack {
            Color.clear
            if !hasKeyboard {
                ViewThatFits(in: .vertical) {
                    VStack(spacing: 14) {
                        Icon(name: "meh-face", size: 46).foregroundStyle(look.quiet)
                        Text(gateway.greeting)
                            .font(.greeting)
                            .foregroundStyle(look.text)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                            .named("Greeting")
                    }
                    .padding(column.margin)
                    Color.clear
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(Rectangle())
        .onTapGesture { Keyboard.dismiss() }
        .gesture(DragGesture(minimumDistance: 12).onChanged { if $0.translation.height > 0 { Keyboard.dismiss() } })
    }

    @ViewBuilder
    private var said: some View {
        let trouble = trouble ?? gateway.trouble ?? gateway.speech.trouble
        VStack(alignment: .leading, spacing: 8) {
            if let notice = choices?.notice, notice != trouble {
                Text(notice)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                    .named("Notice")
            }
            if let trouble { FailedLine(words: trouble) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, column.margin)
    }

    private var composer: some View {
        MessageBox(
            draft: Gateway.newThread, prompt: "What should we work on?", skills: skills, models: choices?.models,
            choose: { pick(["ask": "use_model", "profile": $0, "choice": $1.said]) }
        ) {
            SendButton(isOff: chosen == nil || !gateway.canSend(Gateway.newThread) || starting) {
                guard let project = chosen?.id else { return }
                gateway.speech.send(Gateway.newThread) { start(in: project) }
            }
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
