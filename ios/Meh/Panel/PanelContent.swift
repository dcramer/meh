import SwiftUI

struct OnPanel {
    let thread: String
    let panel: String
    let at: String
    let from: String?
    var again: () -> Void = {}
    var push: (String) -> Void = { _ in }
}

struct PanelContent: View {
    let on: OnPanel
    let node: PanelNode
    var asked: String?
    var unfolds: ([String]) -> Void = { _ in }

    var body: some View {
        switch node {
        case .column(let parts) where parts.contains(where: \.unfolds):
            UnfoldingFiles(on: on, parts: parts, asked: asked, unfolds: unfolds)
        case .diff(_, let text):
            ScrollView { LazyVStack(spacing: 0) { ParsedDiff(text: text) }.padding(.vertical, 8) }
        case .code(_, let text, let line):
            CodeView(text: text, targetLine: line)
        case .picture(let path, _, let mark):
            PanelPicture(thread: on.thread, path: path, mark: mark, isAlone: true)
        default:
            ScrollView {
                PanelNodeView(on: on, node: node)
                    .padding(Layout.margin)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollDismissesKeyboard(.interactively)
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
            VStack(alignment: .leading, spacing: 14) {
                ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                    PanelNodeView(on: on, node: child)
                }
            }
        case .heading(let text):
            Text(text).font(.heading).foregroundStyle(look.text)
        case .text(let text):
            Text(text).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .quiet(let text):
            Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
        case .markdown(let text):
            Text(LocalizedStringKey(text)).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .facts(let rows, let code):
            VStack(spacing: 2) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, pair in
                    if pair.count >= 2 {
                        Panel {
                            HStack(spacing: 12) {
                                Text(pair[0]).font(.control).foregroundStyle(look.quiet)
                                Spacer(minLength: 8)
                                Text(pair[1])
                                    .font(code.contains(pair[0]) ? .code : .control)
                                    .foregroundStyle(look.text)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .rows(let rows, let find):
            RowsView(rows: rows, find: find, openAt: on.push)
        case .diff(_, let text):
            LazyVStack(spacing: 0) { ParsedDiff(text: text) }
        case .code(_, let text, let line):
            CodeLines(text: text, targetLine: line)
        case .buttons(let buttons):
            HStack(spacing: 10) {
                ForEach(Array(buttons.enumerated()), id: \.offset) { _, button in
                    PanelButtonView(on: on, button: button)
                }
            }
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
                Text(title).font(.heading).foregroundStyle(look.text)
                Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
                if let button { PanelButtonView(on: on, button: button).padding(.top, 8) }
            }
            .padding(.vertical, 24)
        case .picture(let path, _, let mark):
            PanelPicture(thread: on.thread, path: path, mark: mark, isAlone: false)
        case .unfolds, .unsupported:
            Text("Open this in meh on your computer.")
                .font(.control)
                .foregroundStyle(look.quiet)
        }
    }
}

private struct PanelButtonView: View {
    let on: OnPanel
    let button: PanelButton
    @State private var isAsking = false
    @State private var typed = ""
    @Environment(Gateway.self) private var gateway
    @Environment(\.openURL) private var openURL

    var body: some View {
        Group {
            if button.primary {
                MainButton(words: button.label, action: press)
            } else {
                PlainButton(words: button.label, action: press)
            }
        }
        .disabled(button.link == nil && gateway.looks.clicking == on.panel)
        .alert(button.confirm ?? button.label, isPresented: $isAsking) {
            if let ask = button.ask { TextField(ask.label, text: $typed).named(ask.label) }
            Button(button.label) { click(button.ask == nil ? nil : typed) }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func press() {
        if let link = button.link {
            if let url = URL(string: link) { openURL(url) }
        } else if button.ask == nil, button.confirm == nil {
            click(nil)
        } else {
            typed = button.ask?.initial ?? ""
            isAsking = true
        }
    }

    private func click(_ typed: String?) {
        guard let action = button.action, let from = on.from else { return }
        gateway.tell([
            "ask": "click", "thread": on.thread, "panel": on.panel, "at": on.at, "from": from, "action": action,
            "typed": typed ?? NSNull(),
        ])
    }
}

private struct RowsView: View {
    let rows: [PanelRow]
    let find: String?
    let openAt: (String) -> Void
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

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let find {
                FilterField(words: find, typed: $query)
            }
            VStack(spacing: 2) {
                ForEach(shown) { row in
                    rowView(row)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        }
    }

    @ViewBuilder
    private func rowView(_ row: PanelRow) -> some View {
        let body = Panel {
            HStack(spacing: 10) {
                if let icon = row.icon {
                    Icon(name: icon.asset, size: 15)
                        .foregroundStyle(iconColour(icon))
                        .frame(width: 18)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title)
                        .font(row.mono ? .code : .sans(Size.control, .medium))
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if !row.detail.isEmpty {
                        Text(row.detail)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    if let text = row.body, !text.isEmpty {
                        Text(text)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 8)
                if let counts = row.counts { Counts(of: [counts]).font(.mono(Size.note)) }
                if row.open != nil {
                    Icon(name: "chevron-left", size: 13)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
            .padding(.leading, CGFloat(row.indent) * 14)
        }
        if let target = row.open {
            Button { openAt(target) } label: { body }
                .buttonStyle(Press())
                .named(row.title)
        } else {
            body
        }
    }

    private func iconColour(_ icon: PanelIcon) -> Color {
        switch icon {
        case .passed: look.open
        case .failed: look.failed
        default: look.quiet
        }
    }
}

private struct CodeView: View {
    let text: String
    let targetLine: Int?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                CodeLines(text: text, targetLine: targetLine)
                    .padding(.vertical, 8)
            }
            .onAppear {
                if let targetLine {
                    proxy.scrollTo(targetLine, anchor: .center)
                }
            }
        }
    }
}

private struct ParsedDiff: View {
    let diff: Diff

    init(text: String) {
        diff = Diff(text)
    }

    var body: some View {
        DiffLines(diff: diff)
    }
}

private struct CodeLines: View {
    let lines: [(Int, String)]
    let targetLine: Int?
    @Environment(\.look) private var look

    init(text: String, targetLine: Int?) {
        self.lines = text.split(separator: "\n", omittingEmptySubsequences: false)
            .enumerated()
            .map { ($0.offset + 1, String($0.element)) }
        self.targetLine = targetLine
    }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(lines, id: \.0) { number, line in
                CodeLine(number: number, sign: nil, text: line, colour: look.code)
                    .background(targetLine == number ? look.raise2 : .clear)
                    .id(number)
            }
        }
    }
}
