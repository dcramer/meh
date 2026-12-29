import SwiftUI

struct OnPanel {
    let place: Where
    var at: String
    var from: String?
    let menu: PickMenu
    var waits: Bool
    var hasFailed: Bool
    let asks: (PanelQuestion) -> Void
    let again: () -> Void
    let pick: (String) -> Void
    let push: (String) -> Void
    var navigate: (String) -> Void = { _ in }
    let open: (String) -> Void

    func with(at: String, from: String?) -> Self {
        var its = self
        (its.at, its.from, its.waits, its.hasFailed) = (at, from, false, false)
        return its
    }

    func click(_ action: String, typed: String? = nil) -> PanelClick {
        PanelClick(place: place, at: at, from: from ?? "", action: action, typed: typed)
    }

    @MainActor func chooses(_ line: PickLine, through gateway: Gateway) {
        if let does = line.does {
            click(does).goes(through: gateway)
        } else if hasFailed || !line.isChosen {
            pick(line.opens ?? "")
        }
    }

    func follows(_ row: PanelRow) -> (() -> Void)? {
        if let thread = row.thread { return { open(thread) } }
        if let destination = row.destination { return { navigate(destination) } }
        guard let at = row.open else { return nil }
        return row.isAPick ? { pick(at) } : { push(at) }
    }
}

struct PanelClick {
    let place: Where
    let at: String
    let from: String
    let action: String
    let typed: String?

    @MainActor func goes(
        through gateway: Gateway,
        taken: @escaping @MainActor () -> Void = {},
        failed: (@MainActor (String) -> Void)? = nil
    ) {
        let click = place.asks("click", ["at": at, "from": from, "action": action, "typed": typed ?? NSNull()])
        Task {
            do {
                _ = try await gateway.ask(click)
                taken()
            } catch {
                if let failed {
                    failed(error.localizedDescription)
                } else {
                    gateway.toast(.failed, error.localizedDescription)
                }
            }
        }
    }
}

struct PanelQuestion {
    let words: String
    let button: String
    let click: PanelClick
    let taken: @MainActor () -> Void
    var failed: (@MainActor (String) -> Void)? = nil
}

struct PanelContent: View {
    let on: OnPanel
    let node: PanelNode
    let step: LookStep
    var refresh: (@Sendable () async -> Void)? = nil
    var unfolds: ([String]) -> Void = { _ in }

    var body: some View {
        switch node {
        case .column(let parts) where parts.contains(where: \.unfolds):
            UnfoldingFiles(on: on, parts: parts, asked: step.asked, had: step.unfolded, unfolds: unfolds)
        case .diff(let diff):
            ScrollView { LazyVStack(spacing: 0) { DiffLines(diff: diff) }.padding(.vertical, 8) }
                .refreshableIf(refresh)
        case .code(let lines, let line):
            CodeView(lines: lines, targetLine: line, refresh: refresh)
        case .picture(let path, let name, let mark):
            PanelPicture(on: on, path: path, name: name, mark: mark, isAlone: true).id([on.place.thread, path])
        case .file(let thing, _):
            PanelFile(thread: on.place.thread ?? "", thing: thing, again: on.again).id([on.place.thread, thing])
        default:
            ScrollView {
                PanelNodeView(on: on, node: node)
                    .padding(Layout.margin)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollDismissesKeyboard(.interactively)
            .refreshableIf(refresh)
        }
    }
}

private extension View {
    @ViewBuilder
    func refreshableIf(_ refresh: (@Sendable () async -> Void)?) -> some View {
        if let refresh {
            self.refreshable { await refresh() }
        } else {
            self
        }
    }
}

struct PanelNodeView: View {
    let on: OnPanel
    let node: PanelNode
    @Environment(\.look) private var look

    var body: some View {
        switch node {
        case .column(let children):
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(children.enumerated()), id: \.offset) { at, child in
                    PanelNodeView(on: on, node: child)
                        .padding(.top, at == 0 ? 0 : Self.between(children[at - 1], child))
                }
            }
        case .heading(let text):
            Text(text).font(.heading).foregroundStyle(look.text).accessibilityAddTraits(.isHeader)
        case .text(let text):
            Text(text).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .quiet(let text):
            Text(text).font(.besideTitle).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
        case .markdown(let text):
            Text(LocalizedStringKey(text)).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .facts(let rows, let code):
            VStack(spacing: 2) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, pair in
                    Panel {
                        BesideOrBelow(spacing: 12, least: 8) {
                            Text(pair[0]).font(.control).foregroundStyle(look.quiet)
                        } second: {
                            Text(pair[1])
                                .font(code.contains(pair[0]) ? .code : .control)
                                .foregroundStyle(look.text)
                                .lineLimitIfUsual()
                                .truncationMode(.middle)
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .rows(let rows, let find, let totalMs, let timingTicks):
            RowsView(on: on, rows: rows, find: find, totalMs: totalMs, timingTicks: timingTicks)
        case .diff(let diff):
            LazyVStack(spacing: 0) { DiffLines(diff: diff) }
        case .code(let lines, let line):
            CodeLines(lines: lines, targetLine: line)
        case .buttons(let buttons):
            PanelButtonsView(on: on, buttons: buttons)
        case .bars(let label, let values, let first, let last):
            Panel {
                VStack(alignment: .leading, spacing: 10) {
                    Text(label).font(.control).foregroundStyle(look.text)
                    let most = values.max() ?? 0
                    if most > 0 {
                        HStack(alignment: .bottom, spacing: 3) {
                            ForEach(Array(values.enumerated()), id: \.offset) { _, val in
                                RoundedRectangle(cornerRadius: 2)
                                    .fill(look.bar)
                                    .frame(height: max(48 * val / most, 2))
                                    .frame(maxWidth: .infinity)
                            }
                        }
                        HStack {
                            Text(first)
                            Spacer()
                            Text(last)
                        }
                        .font(.note)
                        .foregroundStyle(look.quiet)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .meter(let label, let percent):
            Panel {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(label).font(.control).foregroundStyle(look.quiet)
                        Spacer()
                        Text("\(Int(percent.rounded()))%").font(.sans(Size.control, .semibold)).foregroundStyle(look.text)
                    }
                    GeometryReader { space in
                        Capsule().fill(look.raise3)
                            .overlay(alignment: .leading) {
                                Capsule().fill(look.text)
                                    .frame(width: space.size.width * min(max(percent / 100, 0), 1))
                            }
                    }
                    .frame(height: 6)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .nothing(let title, let text, let button):
            VStack(alignment: .leading, spacing: 6) {
                Text(title).font(.heading).foregroundStyle(look.text).accessibilityAddTraits(.isHeader)
                if !text.isEmpty {
                    Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
                }
                if let button { PanelButtonView(on: on, button: button).padding(.top, 8) }
            }
            .padding(.vertical, 24)
        case .picture(let path, let name, let mark):
            PanelPicture(on: on, path: path, name: name, mark: mark, isAlone: false).id([on.place.thread, path])
        case .file(let thing, _):
            PanelFile(thread: on.place.thread ?? "", thing: thing, again: on.again).id([on.place.thread, thing])
        case .pick(let pick):
            PanelPickView(on: on, pick: pick)
        case .shares(let shares):
            PanelShares(shares: shares)
        case .stats(let stats):
            PanelStats(stats: stats)
        case .chart(let chart):
            PanelChartView(chart: chart)
        case .table(let head, let rows):
            PanelTable(head: head, rows: rows)
        case .unfolds, .unsupported:
            Text("Open this in meh on your computer.")
                .font(.control)
                .foregroundStyle(look.quiet)
        }
    }

    private static func between(_ before: PanelNode, _ next: PanelNode) -> CGFloat {
        switch (before, next) {
        case (_, .heading): 24
        case (.heading, _): 12
        case (_, .quiet): 10
        default: 14
        }
    }
}

private struct PanelFile: View {
    let thread: String
    let thing: String
    let again: () -> Void
    @Environment(Gateway.self) private var gateway

    private var shown: ShownThing? { gateway.looks.thing(thing, in: thread) }

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let trouble = shown?.trouble {
                PanelFailure(words: trouble, again: again).padding(Layout.margin)
            } else {
                DrawnThing(at: thing)
            }
            if shown?.isLoading == true { ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity) }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear { gateway.tell(["ask": "open_thing", "thread": thread, "thing": thing]) }
        .onDisappear { gateway.tell(["ask": "close_thing"]) }
    }
}

private struct RowsView: View {
    let on: OnPanel
    let rows: [PanelRow]
    let find: String?
    let totalMs: Double?
    let timingTicks: [String]
    @State private var query = ""
    @Environment(\.look) private var look

    private var shown: [PanelRow] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return rows }
        return rows.filter {
            $0.title.localizedCaseInsensitiveContains(trimmed)
                || $0.detail.localizedCaseInsensitiveContains(trimmed)
        }
    }

    private var hasTiming: Bool {
        (totalMs ?? 0) > 0 && rows.contains { $0.timing != nil }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let find {
                FilterField(words: find, typed: $query)
            }
            if hasTiming, timingTicks.count == 5, !shown.isEmpty {
                HStack {
                    Text(timingTicks[0])
                    Spacer()
                    Text(timingTicks[2])
                    Spacer()
                    Text(timingTicks[4])
                }
                .font(.mono(Size.note))
                .foregroundStyle(look.quiet)
                .padding(.horizontal, 16)
            }
            LazyVStack(spacing: 2) {
                ForEach(Array(shown.enumerated()), id: \.offset) { _, row in
                    PanelRowView(on: on, row: row)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        }
        .onAppear(perform: tapsForShot)
    }

    private func tapsForShot() {
        for row in rows where !row.isAPick {
            if let opens = on.follows(row), ShotMarks.taps(row.thread == nil ? "step" : "thread") { return opens() }
        }
    }
}

private struct CodeView: View {
    let lines: [String]
    let targetLine: Int?
    var refresh: (@Sendable () async -> Void)? = nil

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                CodeLines(lines: lines, targetLine: targetLine)
                    .padding(.vertical, 8)
            }
            .refreshableIf(refresh)
            .onAppear {
                if let targetLine {
                    proxy.scrollTo(targetLine, anchor: .center)
                }
            }
        }
    }
}

private struct CodeLines: View {
    let lines: [String]
    let targetLine: Int?
    @Environment(\.look) private var look

    private var digits: Int { String(max(lines.count, 1)).count }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(1..<lines.count + 1, id: \.self) { number in
                CodeLine(number: number, sign: nil, text: lines[number - 1], colour: look.code, digits: digits)
                    .background(targetLine == number ? look.raise2 : .clear)
            }
        }
    }
}
