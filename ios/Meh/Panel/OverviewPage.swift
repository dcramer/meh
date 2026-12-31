import SwiftUI

private let aroundARow: CGFloat = 10

struct OverviewPage: View {
    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let openThread: (String) -> Void
    let openProject: (String) -> Void
    @State private var showArchivedArtifacts = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var shown: Overview? { gateway.looks.overview(of: open.thread) }

    var body: some View {
        let subRows = shown?.subthreads?.rows ?? []
        let workingSubs = subRows.filter { $0.state == .working && $0.working }.map(\.thread)
        let subTurnCount = max(workingSubs.count, 1)
        VStack(spacing: 0) {
            PanelHeader(title: "Overview") { buttons }
            RowsOfAList(says: shown?.says, isLoading: shown?.isLoading == true) {
                if let context = shown?.context { ContextCard(context: context) }
                if let space = shown?.space,
                    !(space.documents ?? []).isEmpty || !(space.projects ?? []).isEmpty
                {
                    SpaceOverviewCard(
                        documents: space.documents ?? [],
                        projects: space.projects ?? [],
                        openDocument: { doc in
                            Keyboard.dismiss()
                            open.looking = Looking(on: Where(thread: open.thread, panel: doc.panel), name: doc.name)
                        },
                        openProject: { project in
                            Keyboard.dismiss()
                            openProject(project)
                        }
                    )
                    .padding(.horizontal, aroundARow)
                    .padding(.top, 4)
                    .padding(.bottom, 6)
                }
                ForEach(shown?.panels ?? []) { its in
                    ListRow(
                        icon: its.icon, name: its.name, about: its.about, note: its.says, counts: its.counts,
                        hasFailed: its.failed
                    ) { open.looking = Looking(on: Where(thread: open.thread, panel: its.panel), name: its.name) }
                }
                if let allArtifacts = shown?.artifacts, !allArtifacts.isEmpty {
                    let archivedCount = shown?.archivedArtifactsCount ?? allArtifacts.filter { $0.archived == true }.count
                    let artifacts = showArchivedArtifacts ? allArtifacts : allArtifacts.filter { $0.archived != true }
                    HStack(alignment: .center, spacing: 8) {
                        Text("Artifacts")
                            .font(.besideTitle)
                            .foregroundStyle(look.quiet)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 8)
                        if archivedCount > 0 {
                            Button {
                                showArchivedArtifacts.toggle()
                            } label: {
                                Text(showArchivedArtifacts ? "Hide archived" : "Show archived (\(archivedCount))")
                                    .font(.besideTitle)
                                    .foregroundStyle(look.quiet)
                                    .padding(.horizontal, 4)
                                    .holdsText(Size.row)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(Press())
                        }
                    }
                    .padding(.horizontal, aroundARow)
                    .padding(.top, archivedCount > 0 ? 6 : 18)
                    .padding(.bottom, archivedCount > 0 ? 0 : 4)
                    if !artifacts.isEmpty {
                        VStack(spacing: 8) {
                            ForEach(artifacts) { item in
                                let isArchived = item.archived == true
                                let ver = item.version.map { "v\($0)" } ?? ""
                                let subtitle = [isArchived ? "Archived" : "", item.scope, ver, item.when]
                                    .filter { !$0.isEmpty }
                                    .joined(separator: " · ")
                                Button {
                                    open.path.append(.artifact(id: item.id, name: item.name))
                                } label: {
                                    HStack(spacing: 10) {
                                        Icon(name: item.icon, size: 16)
                                            .foregroundStyle(look.text)
                                            .frame(width: 34, height: 34)
                                            .background(look.panel, in: RoundedRectangle(cornerRadius: 8))
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(item.name)
                                                .font(.sans(Size.control, .medium))
                                                .foregroundStyle(look.text)
                                                .lineLimit(1)
                                            Text((item.hasErrors && !isArchived) ? "Error · \(subtitle)" : subtitle)
                                                .font(.besideTitle)
                                                .foregroundStyle((item.hasErrors && !isArchived) ? look.failed : look.quiet)
                                                .lineLimit(1)
                                        }
                                        Spacer(minLength: 0)
                                        Icon(name: "chevron-right", size: 14)
                                            .foregroundStyle(look.faint)
                                    }
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 9)
                                    .background(look.raise, in: RoundedRectangle(cornerRadius: 10))
                                    .opacity(isArchived ? 0.65 : 1)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, 12)
                        .padding(.bottom, 6)
                    }
                }
                if let subthreads = shown?.subthreads {
                    heading("Subthreads")
                    ForEach(subthreads.rows) { row in
                        let turnIndex = workingSubs.firstIndex(of: row.thread) ?? 0
                        SubthreadPanelRow(row: row, turnIndex: turnIndex, turnCount: subTurnCount) {
                            Keyboard.dismiss()
                            openThread(row.thread)
                        }
                    }
                    if let all = subthreads.all {
                        ListRow(icon: "list", name: all, isQuiet: true, hasChevron: true) {
                            open.typed = ""
                            open.path = [.subthreads]
                        }
                    }
                }
                if let shown, !shown.live.isEmpty || !shown.things.isEmpty {
                    heading(shown.from)
                    ForEach(shown.live + shown.things) { ThingRow(thing: $0, open: $open) }
                }
                if let all = shown?.all {
                    ListRow(icon: "list", name: all, isNew: shown?.allHasNews == true, isQuiet: true, hasChevron: true) {
                        open.typed = ""
                        open.path = [.all]
                    }
                }
                if let space = shown?.space {
                    heading("About this Space")
                    ForEach(space.facts) { SpaceFactRow(name: $0.name, says: $0.says) }
                    Text(space.note)
                        .font(.besideTitle)
                        .foregroundStyle(look.quiet)
                        .padding(.horizontal, aroundARow)
                        .padding(.top, 8)
                }
            }
        }
        .background(look.ink)
        .onChange(of: open.thread) { _, _ in showArchivedArtifacts = false }
    }

    private func heading(_ title: String) -> some View {
        Text(title)
            .font(.besideTitle)
            .foregroundStyle(look.quiet)
            .accessibilityAddTraits(.isHeader)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, aroundARow)
            .padding(.top, 18)
            .padding(.bottom, 4)
    }
}

private struct ContextCard: View {
    let context: Overview.Context
    @Environment(\.look) private var look

    var body: some View {
        let level = context.isHigh ? look.text : look.quiet
        VStack(alignment: .leading, spacing: 6) {
            BesideOrBelow(spacing: 8) {
                Text("Context").font(.control).foregroundStyle(look.text)
            } second: {
                Text(context.says).font(.control).foregroundStyle(level).fixedSize()
            }
            if let share = context.share {
                HatchMeter(percent: share * 100, colour: level)
                    .frame(height: 6)
                    .animation(Motion.usual, value: share)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 12)
        .padding(.bottom, 14)
        .background(look.raise, in: RoundedRectangle(cornerRadius: 14))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Context, \(context.says)")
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
                .padding(.horizontal, 10)
                .padding(.top, 10)
                .padding(.bottom, 4)
            RowsOfAList(says: shown?.says, isLoading: false) {
                ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                    HStack {
                        Text(group.name)
                            .font(.besideTitle)
                            .foregroundStyle(look.quiet)
                        Spacer()
                        Text("\(group.count)")
                            .font(.note)
                            .monospacedDigit()
                            .foregroundStyle(look.faint)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, aroundARow)
                    .padding(.top, index == 0 ? 10 : 18)
                    .padding(.bottom, 4)
                    ForEach(group.rows) { row in
                        let turnIndex = workingIds.firstIndex(of: row.thread) ?? 0
                        SubthreadPanelRow(row: row, turnIndex: turnIndex, turnCount: turnCount) {
                            Keyboard.dismiss()
                            openThread(row.thread)
                        }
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
                .padding(.horizontal, 10)
                .padding(.top, 10)
                .padding(.bottom, 4)
            RowsOfAList(says: shown?.says, isLoading: shown?.isLoading == true) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { at, thing in
                    ThingRow(thing: thing, open: $open)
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

private struct RowsOfAList<Rows: View>: View {
    let says: String?
    let isLoading: Bool
    @ViewBuilder let rows: Rows
    @Environment(\.look) private var look

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                rows
                if let says {
                    Text(says)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .padding(.horizontal, aroundARow)
                        .padding(.vertical, 14)
                }
                if isLoading { ProgressView().frame(maxWidth: .infinity, minHeight: ListRow.height) }
            }
            .padding(.horizontal, 8)
            .padding(.top, 8)
            .padding(.bottom, 20)
        }
        .scrollDismissesKeyboard(.interactively)
    }
}

private struct SpaceOverviewCard: View {
    let documents: [Overview.SpaceDocument]
    let projects: [Overview.SpaceProject]
    let openDocument: (Overview.SpaceDocument) -> Void
    let openProject: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(documents.enumerated()), id: \.element.id) { index, doc in
                if index > 0 {
                    Rectangle()
                        .fill(look.line)
                        .frame(height: 1)
                }
                Button { openDocument(doc) } label: {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 8) {
                            Icon(name: doc.icon, size: 15)
                                .foregroundStyle(look.quiet)
                            Text(doc.name)
                                .font(.sans(Size.control, .medium))
                                .foregroundStyle(look.text)
                                .lineLimit(1)
                            Spacer(minLength: 8)
                            Icon(name: "chevron-right", size: 14)
                                .foregroundStyle(look.faint)
                        }
                        if let blocks = doc.blocks, !blocks.isEmpty {
                            CompactMarkdownPreview(blocks: blocks, truncated: doc.truncated)
                        } else if let message = doc.message, !message.isEmpty {
                            Text(message)
                                .font(.besideTitle)
                                .foregroundStyle(look.faint)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 11)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .accessibilityElement(children: .combine)
                .named(doc.name)
            }
            if !projects.isEmpty {
                if !documents.isEmpty {
                    Rectangle()
                        .fill(look.line)
                        .frame(height: 1)
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text("Projects")
                        .font(.note)
                        .foregroundStyle(look.faint)
                        .accessibilityAddTraits(.isHeader)
                    Wrapping(gap: 8) {
                        ForEach(projects) { project in
                            Button { openProject(project.id) } label: {
                                HStack(spacing: 6) {
                                    ProjectIconView(icon: project.projectIcon, size: 16)
                                    Text(project.name)
                                        .font(.control)
                                        .foregroundStyle(look.text)
                                        .lineLimit(1)
                                }
                                .padding(.horizontal, 10)
                                .holdsText(38)
                                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(Press())
                            .accessibilityLabel("Project: \(project.name)")
                            .accessibilityHint("Starts a new thread in \(project.name)")
                            .named("Project: \(project.name)")
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            }
        }
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
        .clipShape(RoundedRectangle(cornerRadius: Rounded.card))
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
            Text(says).font(.reading).foregroundStyle(look.text).multilineTextAlignment(.trailing)
        }
        .padding(.horizontal, aroundARow)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

private struct ThingRow: View {
    let thing: ListedThing
    @Binding var open: OpenPanel
    @Environment(Gateway.self) private var gateway

    var body: some View {
        ListRow(icon: thing.icon, name: thing.name, about: thing.about, note: thing.when, isNew: thing.isNew) {
            Keyboard.dismiss()
            if let url = thing.opens?.url {
                gateway.tell(["ask": "open_page", "thread": open.thread, "url": url])
            } else if let page = thing.page {
                open.path.append(page)
            }
        }
    }
}

private struct SubthreadPanelRow: View {
    let row: SubthreadRowItem
    let turnIndex: Int
    let turnCount: Int
    let action: () -> Void
    @Environment(\.look) private var look

    private var asks: String? {
        guard row.group == "needs_you", let asks = row.asks, !asks.isEmpty else { return nil }
        return asks
    }

    private var isDone: Bool { row.group == "done" }

    private var said: String {
        [row.title, asks ?? "", row.says, row.age].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    var body: some View {
        Button(action: action) {
            HStack(alignment: asks != nil ? .top : .center, spacing: 10) {
                StateMark(
                    state: row.state,
                    working: row.working,
                    turnIndex: turnIndex,
                    turnCount: turnCount,
                    boxSize: Size.markColumn
                )
                .padding(.top, asks != nil ? 2 : 0)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title)
                        .font(.sans(Size.body, isDone ? .regular : .medium))
                        .foregroundStyle(isDone ? look.quiet : look.text)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if let asks {
                        Text(asks)
                            .font(.besideTitle)
                            .foregroundStyle(look.quiet)
                            .lineLimit(2)
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if row.pr != nil || !row.age.isEmpty {
                    HStack(spacing: 4) {
                        if let pr = row.pr { PullRequestIcon(pr: pr) }
                        if !row.age.isEmpty {
                            Text(row.age)
                                .font(.note)
                                .monospacedDigit()
                                .foregroundStyle(look.faint)
                                .lineLimit(1)
                        }
                    }
                    .fixedSize()
                    .padding(.top, asks != nil ? 3 : 0)
                }
            }
            .padding(.horizontal, aroundARow)
            .padding(.vertical, asks != nil ? 10 : 0)
            .holdsText(ListRow.height)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(said)
        .named(row.title)
    }
}

private struct ListRow: View {
    static let height: CGFloat = 48

    let icon: String
    let name: String
    var about = ""
    var note = ""
    var counts: [Int]?
    var isNew = false
    var hasFailed = false
    var isQuiet = false
    var hasChevron = false
    let action: () -> Void
    @Environment(\.look) private var look

    private var says: String {
        let changed = counts.map { "\($0[0]) added, \($0[1]) removed" }
        let all = [name, about, hasFailed ? "Failed" : "", isNew ? "New" : "", note, changed ?? ""]
        return all.filter { !$0.isEmpty }.joined(separator: ", ")
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Icon(name: icon, size: Size.iconAlone).foregroundStyle(look.quiet)
                BesideOrBelow(spacing: 12, isApart: false) {
                    Text(name).font(.reading).foregroundStyle(isQuiet ? look.quiet : look.text).lineLimitIfUsual()
                } second: {
                    if !about.isEmpty { Text(about).font(.besideTitle).foregroundStyle(look.quiet).lineLimitIfUsual() }
                }
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 12) {
                    if hasFailed { Circle().fill(look.failed).frame(width: 8, height: 8) }
                    if isNew { Circle().fill(look.news).frame(width: 8, height: 8) }
                    if !note.isEmpty { Text(note).font(.note).foregroundStyle(look.faint).lineLimit(1) }
                    if let counts { Counts(of: counts).font(.mono(Size.note)) }
                    if hasChevron { Icon(name: "chevron-right", size: 16).foregroundStyle(look.faint) }
                }
                .fixedSize()
            }
            .padding(.horizontal, aroundARow)
            .holdsText(Self.height)
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(says)
        .named(name)
    }
}
