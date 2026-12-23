import SwiftUI

struct OnPanel {
    let thread: String
    let panel: String
    let at: String
    let from: String?
    var asks: (PanelQuestion) -> Void = { _ in }
    var again: () -> Void = {}
    var push: (String) -> Void = { _ in }

    func with(at: String, from: String?) -> Self {
        Self(thread: thread, panel: panel, at: at, from: from, asks: asks, again: again, push: push)
    }
}

struct PanelClick {
    let on: OnPanel
    let from: String
    let action: String

    @MainActor func goes(through gateway: Gateway, typed: String? = nil) {
        gateway.tell([
            "ask": "click", "thread": on.thread, "panel": on.panel, "at": on.at, "from": from, "action": action,
            "typed": typed ?? NSNull(),
        ])
    }
}

struct PanelQuestion {
    let button: PanelButton
    let click: PanelClick

    var words: String { button.confirm ?? button.label }
}

struct PanelContent: View {
    let on: OnPanel
    let node: PanelNode
    var asked: String?
    var opened: [String]?
    var unfolds: ([String]) -> Void = { _ in }

    var body: some View {
        switch node {
        case .column(let parts) where parts.contains(where: \.unfolds):
            UnfoldingFiles(on: on, parts: parts, asked: asked, had: opened, unfolds: unfolds)
        case .diff(let diff):
            ScrollView { LazyVStack(spacing: 0) { DiffLines(diff: diff) }.padding(.vertical, 8) }
        case .code(let lines, let line):
            CodeView(lines: lines, targetLine: line)
        case .picture(let path, let name, let mark):
            PanelPicture(on: on, path: path, name: name, mark: mark, isAlone: true).id([on.thread, path])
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
            Text(text).font(.heading).foregroundStyle(look.text).accessibilityAddTraits(.isHeader)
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
        case .diff(let diff):
            LazyVStack(spacing: 0) { DiffLines(diff: diff) }
        case .code(let lines, let line):
            CodeLines(lines: lines, targetLine: line)
        case .buttons(let buttons):
            Wrapping(gap: 10) {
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
                Text(title).font(.heading).foregroundStyle(look.text).accessibilityAddTraits(.isHeader)
                Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
                if let button { PanelButtonView(on: on, button: button).padding(.top, 8) }
            }
            .padding(.vertical, 24)
        case .picture(let path, let name, let mark):
            PanelPicture(on: on, path: path, name: name, mark: mark, isAlone: false).id([on.thread, path])
        case .unfolds, .unsupported:
            Text("Open this in meh on your computer.")
                .font(.control)
                .foregroundStyle(look.quiet)
        }
    }
}

private struct Wrapping: SwiftUI.Layout {
    let gap: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let all = places(subviews, within: proposal.width ?? .infinity)
        return CGSize(width: all.map(\.maxX).max() ?? 0, height: all.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, its) in zip(subviews, places(subviews, within: bounds.width)) {
            view.place(at: CGPoint(x: bounds.minX + its.minX, y: bounds.minY + its.minY), proposal: .init(its.size))
        }
    }

    private func places(_ subviews: Subviews, within width: CGFloat) -> [CGRect] {
        var (x, y, tallest) = (CGFloat.zero, CGFloat.zero, CGFloat.zero)
        return subviews.map { view in
            let ideal = view.sizeThatFits(.unspecified)
            let size = ideal.width > width ? view.sizeThatFits(.init(width: width, height: nil)) : ideal
            if x > 0, x + size.width > width { (x, y, tallest) = (0, y + tallest + gap, 0) }
            defer { (x, tallest) = (x + size.width + gap, max(tallest, size.height)) }
            return CGRect(origin: CGPoint(x: x, y: y), size: size)
        }
    }
}

private struct PanelButtonView: View {
    let on: OnPanel
    let button: PanelButton
    @Environment(Gateway.self) private var gateway
    @Environment(\.openURL) private var openURL

    var body: some View {
        PlainButton(words: button.label, isMain: button.primary, action: press)
            .disabled(button.link == nil && gateway.looks.clicking == on.panel)
    }

    private func press() {
        if let link = button.link {
            if let url = URL(string: link) { openURL(url) }
            return
        }
        guard let action = button.action, let from = on.from else { return }
        let click = PanelClick(on: on, from: from, action: action)
        if button.ask == nil, button.confirm == nil {
            click.goes(through: gateway)
        } else {
            on.asks(PanelQuestion(button: button, click: click))
        }
    }
}

struct AsksPanelQuestion: ViewModifier {
    @Binding var question: PanelQuestion?
    @State private var typed = ""
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        let isAsking = Binding(get: { question != nil }, set: { if !$0 { question = nil } })
        content
            .alert(question?.words ?? "", isPresented: isAsking, presenting: question) { asked in
                if let ask = asked.button.ask { TextField(ask.label, text: $typed).named(ask.label) }
                Button(asked.button.label) {
                    asked.click.goes(through: gateway, typed: asked.button.ask == nil ? nil : typed)
                }
                Button("Cancel", role: .cancel) {}
            }
            .onChange(of: question?.button.ask) { _, ask in typed = ask?.initial ?? "" }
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
            LazyVStack(spacing: 2) {
                ForEach(Array(shown.enumerated()), id: \.offset) { _, row in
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
                        .accessibilityHidden(icon.says == nil)
                        .accessibilityLabel(icon.says ?? "")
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
    let lines: [String]
    let targetLine: Int?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                CodeLines(lines: lines, targetLine: targetLine)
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

private struct CodeLines: View {
    let lines: [String]
    let targetLine: Int?
    @Environment(\.look) private var look

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(1..<lines.count + 1, id: \.self) { number in
                CodeLine(number: number, sign: nil, text: lines[number - 1], colour: look.code)
                    .background(targetLine == number ? look.raise2 : .clear)
            }
        }
    }
}
