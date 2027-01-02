import SwiftUI

struct OverviewPage: View {
    private static let mostArtifacts = 4

    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let openThread: (String) -> Void
    let openProject: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: Overview? { gateway.looks.overview(of: open.thread) }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader(title: "Overview") { buttons }
            OverviewScroll(spacing: OverviewLayout.betweenSections, says: shown?.says, isLoading: shown?.isLoading == true) {
                if let shown {
                    if let all = shown.subthreads { subthreads(all) }
                    if let all = shown.artifacts, !all.isEmpty {
                        ArtifactsSection(all: all, most: Self.mostArtifacts, open: $open)
                    }
                    if !shown.panels.isEmpty { tools(shown.panels) }
                    if let space = shown.space { documents(of: space) }
                    if !shown.live.isEmpty || !shown.things.isEmpty || shown.all != nil { things(shown) }
                    if let context = shown.context { ContextCard(context: context) }
                    if let space = shown.space { about(space) }
                }
            }
        }
        .background(look.ink)
    }

    private func subthreads(_ all: SubthreadsSection) -> some View {
        let working = all.rows.filter { $0.state == .working && $0.working }.map(\.thread)
        return OverviewSection(title: "Subthreads", count: all.total) {
            ForEach(all.rows) { row in
                SubthreadPanelRow(
                    row: row, turnIndex: working.firstIndex(of: row.thread) ?? 0, turnCount: max(working.count, 1)
                ) {
                    Keyboard.dismiss()
                    openThread(row.thread)
                }
            }
            if let name = all.all {
                OverviewRow(icon: "list", name: name, isQuiet: true) {
                    open.typed = ""
                    open.path = [.subthreads]
                }
            }
        }
    }

    private func tools(_ panels: [Overview.Place]) -> some View {
        OverviewSection(title: "Tools") {
            ForEach(panels) { its in
                OverviewRow(
                    icon: its.icon, name: its.name, about: its.about, note: its.says, counts: its.counts,
                    hasFailed: its.failed
                ) { looks(at: its.panel, name: its.name) }
            }
        }
    }

    @ViewBuilder
    private func documents(of space: Overview.Space) -> some View {
        let label = gateway.canOperate ? space.newThread : nil
        if !(space.documents ?? []).isEmpty || label != nil {
            OverviewSection(title: "Space") {
                ForEach(space.documents ?? []) { document in
                    SpaceDocumentRow(document: document) { looks(at: document.panel, name: document.name) }
                }
                if let label {
                    NewThreadRow(
                        label: label,
                        projects: space.projects ?? [],
                        showsSearch: space.searchProjects ?? false,
                        open: starts
                    )
                }
            }
        }
    }

    private func things(_ shown: Overview) -> some View {
        OverviewSection(title: shown.from) {
            ForEach(shown.live + shown.things) { ThingRow(thing: $0, open: $open) }
            if let all = shown.all {
                OverviewRow(icon: "list", name: all, isNew: shown.allHasNews, isQuiet: true) {
                    open.typed = ""
                    open.path = [.all]
                }
            }
        }
    }

    private func about(_ space: Overview.Space) -> some View {
        OverviewSection(title: "About this Space") {
            ForEach(space.facts) { SpaceFactRow(name: $0.name, says: $0.says) }
            Text(space.note)
                .font(.label)
                .foregroundStyle(look.quiet)
                .padding(OverviewLayout.inset)
        }
    }

    private func looks(at panel: String, name: String) {
        Keyboard.dismiss()
        open.looking = Looking(on: Where(thread: open.thread, panel: panel), name: name)
    }

    private func starts(_ project: String) {
        Keyboard.dismiss()
        openProject(project)
    }
}

private struct ArtifactsSection: View {
    let all: [Overview.ListedArtifact]
    let most: Int
    @Binding var open: OpenPanel

    var body: some View {
        let listed = open.showsArchived ? all : all.filter { $0.archived != true }
        VStack(alignment: .leading, spacing: OverviewLayout.underHeading) {
            ArtifactsTitle(all: all, listed: listed, showsArchived: $open.showsArchived)
            if !listed.isEmpty {
                OverviewCard {
                    ForEach(listed.prefix(most)) { artifact in
                        ArtifactRow(artifact: artifact) { open.path.append(.artifact(id: artifact.id, name: artifact.name)) }
                    }
                    if listed.count > most {
                        OverviewRow(icon: "list", name: "All \(listed.count)", isQuiet: true) { open.path = [.artifacts] }
                    }
                }
            }
        }
    }
}

private struct ArtifactsTitle: View {
    let all: [Overview.ListedArtifact]
    let listed: [Overview.ListedArtifact]
    @Binding var showsArchived: Bool

    var body: some View {
        let archived = all.filter { $0.archived == true }.count
        if archived == 0 {
            OverviewHeading(title: "Artifacts", count: listed.count)
        } else {
            HStack(alignment: .bottom, spacing: 8) {
                OverviewHeading(title: "Artifacts", count: listed.isEmpty ? nil : listed.count)
                    .padding(.bottom, OverviewLayout.underHeading)
                ArchivedToggle(count: archived, isOn: $showsArchived)
            }
            .padding(.top, -OverviewLayout.top)
            .padding(.bottom, -OverviewLayout.underHeading)
        }
    }
}

private struct ContextCard: View {
    let context: Overview.Context
    @Environment(\.look) private var look

    var body: some View {
        let level = context.isHigh ? look.text : look.quiet
        VStack(alignment: .leading, spacing: 6) {
            let name = Text("Context").font(.control).foregroundStyle(look.text)
            let says = Text(context.says).font(.control).monospacedDigit().foregroundStyle(level)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    name
                    Spacer(minLength: 0)
                    says
                }
                VStack(alignment: .leading, spacing: 6) {
                    name
                    says
                }
            }
            if let share = context.share {
                HatchMeter(percent: share * 100, colour: level)
                    .frame(height: 6)
                    .animation(Motion.usual, value: share)
            }
        }
        .padding(OverviewLayout.inset)
        .listedRow(isFirst: true, isLast: true)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Context, \(context.says)")
    }
}

struct AllArtifactsPage: View {
    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let back: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let all = gateway.looks.overview(of: open.thread)?.artifacts ?? []
        let listed = open.showsArchived ? all : all.filter { $0.archived != true }
        VStack(spacing: 0) {
            PanelHeader(title: "Artifacts", back: back) { buttons }
            OverviewScroll(says: nil, isLoading: false) {
                ArtifactsTitle(all: all, listed: listed, showsArchived: $open.showsArchived)
                    .padding(.bottom, OverviewLayout.underHeading)
                ForEach(listed) { artifact in
                    ArtifactRow(artifact: artifact) { open.path.append(.artifact(id: artifact.id, name: artifact.name)) }
                        .listedRow(isFirst: artifact.id == listed.first?.id, isLast: artifact.id == listed.last?.id)
                }
            }
        }
        .background(look.ink)
    }
}

struct AllSubthreadsPage: View {
    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let back: () -> Void
    let openThread: (String) -> Void
    @State private var visibleRows: Set<String> = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: AllSubthreads? { gateway.looks.subthreads(of: open.thread) }

    var body: some View {
        let groups = shown?.groups ?? []
        let workingIds = groups
            .flatMap(\.rows)
            .filter { $0.state == .working && $0.working && visibleRows.contains($0.thread) }
            .map(\.thread)
        let turnCount = max(workingIds.count, 1)
        VStack(spacing: 0) {
            PanelHeader(title: "Subthreads", back: back) { buttons }
            FilterField(words: shown?.search ?? "Search subthreads", typed: $open.typed, hasIcon: true)
                .inOverviewColumn()
            OverviewScroll(says: shown?.says, isLoading: false) {
                ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                    OverviewHeading(title: group.name, count: group.count)
                        .padding(.top, index == 0 ? 0 : OverviewLayout.betweenSections)
                        .padding(.bottom, OverviewLayout.underHeading)
                    ForEach(group.rows) { row in
                        let turnIndex = workingIds.firstIndex(of: row.thread) ?? 0
                        SubthreadPanelRow(row: row, turnIndex: turnIndex, turnCount: turnCount) {
                            Keyboard.dismiss()
                            openThread(row.thread)
                        }
                        .listedRow(
                            isFirst: row.thread == group.rows.first?.thread, isLast: row.thread == group.rows.last?.thread
                        )
                        .onScrollVisibilityChange(threshold: 0.25) { visible in
                            if visible {
                                visibleRows.insert(row.thread)
                            } else {
                                visibleRows.remove(row.thread)
                            }
                        }
                    }
                }
            }
        }
        .background(look.ink)
        .onChange(of: groups) { _, next in
            let alive = Set(next.flatMap(\.rows).map(\.thread))
            visibleRows.formIntersection(alive)
        }
    }
}

struct AllThingsPage: View {
    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let back: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: AllThings? { gateway.looks.things(of: open.thread) }

    var body: some View {
        let rows = shown?.rows ?? []
        VStack(spacing: 0) {
            PanelHeader(title: shown?.from ?? gateway.looks.overview(of: open.thread)?.from ?? "", back: back) { buttons }
            FilterField(words: shown?.search ?? "Search", typed: $open.typed, hasIcon: true)
                .inOverviewColumn()
            OverviewScroll(says: shown?.says, isLoading: shown?.isLoading == true) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { at, thing in
                    ThingRow(thing: thing, open: $open)
                        .listedRow(isFirst: at == 0, isLast: at == rows.count - 1)
                        .onAppear { if at >= shown?.asksFrom ?? 0 { reachesOlder() } }
                }
            }
        }
        .background(look.ink)
    }

    private func reachesOlder() {
        if let more = shown?.atLeast { open.atLeast = more }
    }
}

struct ThingPage: View {
    let thread: String
    let thing: PanelPage.Thing
    let buttons: PanelButtons
    let back: () -> Void
    let again: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: ShownThing? { gateway.looks.thing(thing.at, in: thread) }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader(title: thing.title, subtitle: thing.about, back: back) {
                if shown?.saves == true {
                    IconButton(icon: "download", name: "Save \(thing.title)") {
                        gateway.tell(["ask": "save_thing", "thread": thread, "thing": thing.at])
                    }
                }
                buttons
            }
            ZStack(alignment: .topLeading) {
                if let trouble = shown?.trouble {
                    PanelFailure(words: trouble, again: again).padding(Layout.margin)
                } else {
                    DrawnThing(at: thing.at)
                }
                if shown?.isLoading == true { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .background(look.ink)
    }
}

struct DrawnThing: View {
    let at: String
    @State private var host: PageHost?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            if let host { PageView(host: host) }
        }
        .onAppear {
            guard host == nil else { return }
            host = PageHost(gateway: gateway, of: at)
            host?.setGround(look)
        }
        .onChange(of: look) { host?.setGround(look) }
        .onDisappear {
            host?.close()
            host = nil
        }
    }
}

private struct SpaceDocumentRow: View {
    let document: Overview.SpaceDocument
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: OverviewLayout.iconGap) {
                    Icon(name: document.icon).foregroundStyle(look.quiet).frame(width: Size.markColumn)
                    Text(document.name)
                        .font(.sans(Size.body, .medium))
                        .foregroundStyle(look.text)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    OverviewChevron()
                }
                VStack(alignment: .leading, spacing: 4) {
                    if let blocks = document.blocks, !blocks.isEmpty {
                        CompactMarkdownPreview(blocks: blocks, truncated: document.truncated)
                    }
                    if let message = document.message { words(message, .label, look.quiet) }
                    if let note = document.note { words(note, .note, look.faint) }
                }
                .padding(.leading, Size.markColumn + OverviewLayout.iconGap)
            }
            .padding(.horizontal, OverviewLayout.inset)
            .padding(.vertical, 10)
            .holdsText(OverviewLayout.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .combine)
        .named(document.name)
    }

    private func words(_ words: String, _ lettering: Lettering, _ colour: Color) -> some View {
        Text(words)
            .font(lettering)
            .foregroundStyle(colour)
            .lineLimitIfUsual(2)
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct NewThreadRow: View {
    let label: String
    let projects: [Overview.SpaceProject]
    let showsSearch: Bool
    let open: (String) -> Void
    @State private var picking = false

    var body: some View {
        Group {
            if projects.count == 1, let project = projects.first {
                OverviewRow(icon: "plus", name: label) { open(project.id) }
            } else if showsSearch {
                OverviewRow(icon: "plus", name: label) { picking = true }
            } else {
                Menu {
                    ForEach(projects) { project in
                        Button(project.name) { open(project.id) }
                    }
                } label: {
                    OverviewRowLabel(icon: "plus", name: label)
                }
                .buttonStyle(Press())
                .accessibilityLabel(label)
                .named(label)
            }
        }
        .onChange(of: showsSearch) { _, isSearch in
            if !isSearch { picking = false }
        }
        .onChange(of: projects.count) { _, count in
            if count <= 1 { picking = false }
        }
        .sheet(isPresented: $picking) {
            PickerSheet(
                title: "New thread in",
                searchPlaceholder: "Search projects",
                items: projects.map {
                    PickerItem(id: $0.id, name: $0.name, projectIcon: $0.projectIcon)
                },
                showsSearch: true,
                multiSelect: false,
                onSelect: open,
                done: { picking = false }
            )
            .coversToasts()
        }
    }
}

private struct SpaceFactRow: View {
    let name: String
    let says: String
    @Environment(\.look) private var look

    var body: some View {
        BesideOrBelow(alignment: .firstTextBaseline, spacing: 12) {
            Text(name).font(.reading).foregroundStyle(look.quiet)
        } second: {
            Text(says).font(.reading).foregroundStyle(look.text)
        }
        .padding(OverviewLayout.inset)
        .accessibilityElement(children: .combine)
    }
}

private struct ThingRow: View {
    let thing: ListedThing
    @Binding var open: OpenPanel
    @Environment(Gateway.self) private var gateway

    var body: some View {
        OverviewRow(icon: thing.icon, name: thing.name, about: thing.about, note: thing.when, isNew: thing.isNew) {
            Keyboard.dismiss()
            if let url = thing.opens?.url {
                gateway.tell(["ask": "open_page", "thread": open.thread, "url": url])
            } else if let path = thing.opens?.file {
                gateway.tell(["ask": "open_file", "thread": open.thread, "path": path])
            } else if let page = thing.page {
                open.path.append(page)
            }
        }
    }
}
