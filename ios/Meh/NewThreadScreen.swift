import SwiftUI

struct NewThreadScreen: View {
    static let lastProject = "lastProject"
    let started: (String) -> Void
    @AppStorage(Self.lastProject) private var lastProject = ""
    @State private var project: String?
    @State private var hasComposed = false
    @State private var starting = false
    @State private var trouble: String?
    @State private var skills = SkillPicker()
    @Environment(\.column) private var column
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.hasKeyboard) private var hasKeyboard
    @Environment(Gateway.self) private var gateway
    @Environment(Choosing.self) private var choosing
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            page
            if choosing.showsAll, let list = choosing.current(from: gateway), let all = list.all {
                AllChoices(list: list.name, all: all, pick: { choosing.pick($0, gateway) }, back: choosing.back)
                    .transition(.move(edge: .bottom))
            }
        }
        .follows(choosing.showsAll)
        .onChange(of: choosing.picked) { trouble = nil }
        .onDisappear {
            choosing.close()
            gateway.keepDrafts()
        }
    }

    private var page: some View {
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
                    if gateway.canOperate {
                        composer.layoutPriority(1)
                    } else {
                        UnavailableBar(words: "This \(Platform.device) can only read threads.", icon: nil)
                    }
                }
            }
            .frame(maxWidth: Column.reading + column.margin * 2)
            .offersSkills(skills, in: Gateway.newThread, of: chosen?.id)
        }
        .frame(maxWidth: .infinity)
        .background(look.ink)
        .onChange(of: gateway.html.openPrompt, initial: true) { _, incoming in
            guard let incoming else { return }
            gateway.html.clearOpenPrompt()
            trouble = nil
            if incoming.needsProject {
                project = nil
                hasComposed = true
                if gateway.start == nil || gateway.start?.project != nil {
                    gateway.tell(["ask": "compose"])
                }
            } else {
                project = incoming.project
                hasComposed = true
                if let id = incoming.project, gateway.start?.project != id {
                    gateway.tell(["ask": "compose", "project": id])
                }
            }
        }
        .onChange(of: needsProject, initial: true) {
            guard needsProject else { return }
            project = nil
            hasComposed = true
            if gateway.start == nil || gateway.start?.project != nil {
                gateway.tell(["ask": "compose"])
            }
        }
        .onChange(of: chosen?.id, initial: true) {
            guard gateway.html.openPrompt == nil, !needsProject,
                let its = chosen?.id, !hasComposed || gateway.start?.project != its
            else { return }
            hasComposed = true
            gateway.tell(["ask": "compose", "project": its])
        }
        .onChange(of: gateway.start?.project) {
            if gateway.html.openPrompt == nil, !needsProject, let its = gateway.start?.project {
                project = its
            }
        }
        .onAppear {
            if let words = Shot.asked?.typed { gateway.type(words, in: Gateway.newThread) }
        }
    }

    @ViewBuilder
    private var title: some View {
        if hasSideButtons {
            HStack(alignment: .top, spacing: 0) {
                place
                Spacer(minLength: 0)
                newSpaceButton.onTopLine(height: Size.row)
            }
            .padding(.horizontal, column.margin)
        } else {
            Bar {
                place
                Spacer(minLength: 0)
                newSpaceButton
            }
        }
    }

    @ViewBuilder
    private var newSpaceButton: some View {
        if gateway.canCreateSpace {
            IconButton(icon: Icons.space, name: "New space") {
                Keyboard.dismiss()
                gateway.openSpaceForm()
            }
        }
    }

    @ViewBuilder
    private var place: some View {
        if !gateway.projects.isEmpty {
            StartingAt(name: chosen?.name ?? "Choose a project", title: choices?.title, hasChoices: hasChoices)
        }
    }

    private var hasChoices: Bool { choices?.lists.isEmpty == false }

    private var showsGreeting: Bool {
        !hasKeyboard && text.isBlank && !gateway.speech.talks(in: Gateway.newThread) && !choosing.isOpen
    }

    private var greeting: some View {
        ZStack {
            Color.clear
            if showsGreeting {
                ViewThatFits(in: .vertical) {
                    VStack(spacing: 14) {
                        let name = gateway.illustration + (look.isDark ? "-dark" : "-light")
                        if !gateway.illustration.isEmpty, let drawing = UIImage(named: name) {
                            Image(uiImage: drawing)
                                .renderingMode(.template)
                                .resizable()
                                .scaledToFit()
                                .frame(width: 228, height: 93)
                                .foregroundStyle(look.text)
                                .accessibilityHidden(true)
                        }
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
        .follows(showsGreeting)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(Rectangle())
        .onTapGesture { Keyboard.dismiss() }
        .gesture(DragGesture(minimumDistance: 12).onChanged { if $0.translation.height > 0 { Keyboard.dismiss() } })
    }

    @ViewBuilder
    private var said: some View {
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
        Composer(
            draft: Gateway.newThread, prompt: "What should we work on?", skills: skills,
            canSend: chosen != nil && !starting
        ) {
            if let project = chosen?.id { start(in: project) }
        }
    }

    private var choices: StartChoices? {
        gateway.start.flatMap { $0.project == chosen?.id ? $0 : nil }
    }

    private var text: String { gateway.drafts[Gateway.newThread, default: ""] }

    private var needsProject: Bool {
        gateway.newNeedsProject || gateway.html.openPrompt?.needsProject == true
    }

    private var chosen: ProjectInfo? {
        if needsProject {
            return nil
        }
        return gateway.projects.first { $0.id == project }
            ?? gateway.projects.first { $0.id == gateway.start?.project }
            ?? gateway.projects.first { $0.id == lastProject }
            ?? gateway.projects.first
    }

    private func start(in project: String) {
        starting = true
        trouble = nil
        Task {
            do {
                let data = try await gateway.send(["ask": "start", "project": project], from: Gateway.newThread)
                if let thread = (try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)) as? String {
                    lastProject = project
                    started(thread)
                }
            } catch {
                trouble = error.localizedDescription
            }
            starting = false
        }
    }
}

private struct StartingAt: View {
    private static let top: CGFloat = 26
    private static let under: CGFloat = 19

    let name: String
    let title: StartTitle?
    let hasChoices: Bool
    @Environment(Choosing.self) private var choosing
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var under: [StartUnder] { title?.under ?? [] }

    var body: some View {
        Button(action: choosing.open) {
            VStack(alignment: .leading, spacing: hasSideButtons ? 0 : 1) {
                if hasSideButtons {
                    heading.onTopLine(height: under.isEmpty ? Size.row : Self.top)
                } else {
                    heading
                }
                if !under.isEmpty {
                    InALine(spacing: 10) {
                        ForEach(Array(under.enumerated()), id: \.offset) { at, one in
                            HStack(spacing: 5) {
                                if let mark = one.mark { ChoiceMarkView(mark: mark, size: 12) }
                                Text(one.name)
                            }
                            .layoutPriority(-Double(at))
                        }
                    }
                    .font(.label)
                    .foregroundStyle(look.quiet)
                    .frame(height: hasSideButtons && !scale.isLarge ? Self.under : nil)
                }
            }
            .lineLimit(1)
            .frame(minHeight: hasSideButtons ? nil : scale.holds(Size.bar))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .disabled(!hasChoices)
        .accessibilityLabel(title?.said ?? name)
        .accessibilityAddTraits(.isHeader)
        .named("Project")
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { choosing.title = $0 }
    }

    private var heading: some View {
        HStack(spacing: 7) {
            if let mark = title?.mark { ChoiceMarkView(mark: mark, size: 18) }
            Text(title?.name ?? name).font(.barTitle).foregroundStyle(look.text)
            if hasChoices { Icon(name: "chevron-down", size: 13).foregroundStyle(look.quiet) }
        }
    }
}
