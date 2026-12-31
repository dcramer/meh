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

struct PanelQuestion: Identifiable {
    let id = UUID()
    let words: String
    let button: String
    let danger: Bool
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
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.openURL) private var openURL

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
        case .status(let label, let tone, let detail):
            statusView(label: label, tone: tone, detail: detail)
        case .notice(let text, let tone, let title):
            noticeView(text: text, tone: tone, title: title)
        case .copyField(let value, let label, let open, let primary):
            copyFieldView(value: value, label: label, open: open, primary: primary)
        case .markdown(let text, let blocks):
            PanelMarkdownView(text: text, blocks: blocks)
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
                        HStack(alignment: .bottom, spacing: 2) {
                            ForEach(Array(values.enumerated()), id: \.offset) { _, val in
                                HatchBar(colour: look.ring, vertical: true)
                                    .frame(height: max(48 * val / most, 2))
                                    .frame(maxWidth: .infinity)
                            }
                        }
                        .overlay(alignment: .bottom) { look.ring.frame(height: 1) }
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
                    HatchMeter(percent: percent, colour: look.text)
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

    private func toneColor(_ tone: PanelTone?) -> Color? {
        switch tone {
        case .good: look.added
        case .warn: look.needsYou
        case .bad: look.failed
        case .unknown, nil: nil
        }
    }

    @ViewBuilder
    private func statusView(label: String, tone: PanelTone?, detail: String?) -> some View {
        let shownDetail = detail?.isEmpty == false ? detail : nil
        if !label.isEmpty || shownDetail != nil {
            Wrapping(gap: 8) {
                if !label.isEmpty {
                    let accent = toneColor(tone)
                    HStack(spacing: 6) {
                        if let accent {
                            Circle().fill(accent).frame(width: 6, height: 6)
                        }
                        Text(label)
                            .font(.sans(Size.note, .medium))
                            .foregroundStyle(accent != nil ? look.text : look.quiet)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 4)
                    .background((accent?.opacity(0.14) ?? look.raise), in: Capsule())
                }
                if let shownDetail {
                    Text(shownDetail)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.vertical, 3)
                }
            }
        }
    }

    @ViewBuilder
    private func noticeView(text: String, tone: PanelTone?, title: String?) -> some View {
        let shownTitle = title?.isEmpty == false ? title : nil
        if !text.isEmpty || shownTitle != nil {
            let (bg, iconName, iconColor): (Color, String, Color) = switch tone {
            case .warn: (look.needsYou.opacity(0.12), Icons.warning, look.needsYou)
            case .bad: (look.failed.opacity(0.12), "circle-alert", look.failed)
            case .good: (look.added.opacity(0.12), "circle-check", look.added)
            case .unknown, nil: (look.raise, "info", look.quiet)
            }
            HStack(alignment: .top, spacing: 10) {
                Icon(name: iconName, size: 15)
                    .foregroundStyle(iconColor)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    if let shownTitle {
                        Text(shownTitle)
                            .font(.sans(Size.note, .semibold))
                            .foregroundStyle(look.text)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if !text.isEmpty {
                        Text(text)
                            .font(.note)
                            .foregroundStyle(shownTitle != nil ? look.quiet : look.text)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(bg, in: RoundedRectangle(cornerRadius: Rounded.card))
        }
    }

    @ViewBuilder
    private func copyFieldView(value: String, label: String?, open: String?, primary: Bool) -> some View {
        let shownLabel = label?.isEmpty == false ? label : nil
        let shownOpen = open?.isEmpty == false ? open : nil
        VStack(alignment: .leading, spacing: 6) {
            if let shownLabel {
                Text(shownLabel)
                    .font(.sans(Size.note, .semibold))
                    .foregroundStyle(look.quiet)
            }
            HStack(spacing: 6) {
                Text(value)
                    .font(.code)
                    .foregroundStyle(value.isEmpty ? look.quiet : look.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.leading, 8)
                Button {
                    guard !value.isEmpty else { return }
                    UIPasteboard.general.string = value
                    gateway.toast(.done, "Copied")
                } label: {
                    HStack(spacing: 5) {
                        Icon(name: "copy", size: 13)
                        Text("Copy")
                            .font(.sans(Size.note, primary ? .semibold : .medium))
                    }
                    .foregroundStyle(primary ? look.ink : look.text)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 34)
                    .background(primary ? look.text : look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                }
                .buttonStyle(Press(whenOff: 0.5))
                .disabled(value.isEmpty)
                .named("Copy")
                if let shownOpen,
                   let url = URL(string: shownOpen),
                   let scheme = url.scheme?.lowercased(),
                   scheme == "https" || scheme == "http" {
                    Button {
                        openURL(url)
                    } label: {
                        Icon(name: "external-link", size: 15)
                            .foregroundStyle(look.quiet)
                            .frame(width: 34, height: 34)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(Press(whenOff: 0.5))
                    .accessibilityLabel("Open")
                    .named("Open")
                }
            }
            .padding(6)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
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
