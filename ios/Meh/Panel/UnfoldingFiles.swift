import SwiftUI

struct UnfoldingFiles: View {
    private struct File: Identifiable {
        let at: String
        let path: String
        let counts: [Int]?
        var id: String { at }
        var folder: String { String(path.dropLast(name.count)) }
        var name: String { path.split(separator: "/").last.map(String.init) ?? path }
    }

    private struct Part: Identifiable {
        let id: Int
        let node: PanelNode
    }

    let on: OnPanel
    let asked: String?
    let unfolds: ([String]) -> Void
    private let above: [Part]
    private let below: [Part]
    private let files: [File]
    private let find: String?
    @State private var query = ""
    @State private var opened: Set<String>
    @State private var diffs: [String: Diff] = [:]
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    init(on: OnPanel, parts: [PanelNode], asked: String?, unfolds: @escaping ([String]) -> Void) {
        (self.on, self.asked, self.unfolds) = (on, asked, unfolds)
        let all = parts.enumerated().map { Part(id: $0.offset, node: $0.element) }
        let at = parts.firstIndex(where: \.unfolds) ?? 0
        (above, below) = (Array(all.prefix(at)), Array(all.dropFirst(at + 1)))
        var files: [File] = []
        var find: String?
        if case .unfolds(let rows, let words) = parts[at] {
            var had: Set<String> = []
            files = rows.compactMap { row in
                guard let open = row.open, had.insert(open).inserted else { return nil }
                return File(at: open, path: row.title, counts: row.counts)
            }
            find = words
        }
        (self.files, self.find) = (files, find)
        _opened = State(initialValue: Set([asked ?? files.first?.at].compactMap { $0 }))
    }

    private var shown: [File] {
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return query.isEmpty ? files : files.filter { $0.path.localizedCaseInsensitiveContains(query) }
    }

    private var seen: [String] { shown.map(\.at).filter(opened.contains) }

    private var texts: [String: String] {
        seen.reduce(into: [:]) { texts, at in
            if case .diff(_, let text) = gateway.looks.look(on.panel, at)?.view { texts[at] = text }
        }
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(above) { around($0.node) }
                    if let find { FilterField(words: find, typed: $query).padding(.bottom, 6) }
                    ForEach(shown) { file in
                        head(of: file).id(file.at)
                        if opened.contains(file.at) { lines(of: file) }
                    }
                    ForEach(below) { around($0.node) }
                }
                .padding(.horizontal, 8)
                .padding(.top, 6)
                .padding(.bottom, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            .onAppear {
                if let asked { proxy.scrollTo(asked, anchor: .top) }
            }
        }
        .onChange(of: seen, initial: true) { _, seen in unfolds(seen) }
        .onChange(of: texts, initial: true) { had, now in
            for (at, text) in now where diffs[at] == nil || had[at] != text { diffs[at] = Diff(text) }
        }
    }

    private func around(_ node: PanelNode) -> some View {
        PanelNodeView(on: on, node: node)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func head(of file: File) -> some View {
        let isUnfolded = opened.contains(file.at)
        return Button {
            if isUnfolded { opened.remove(file.at) } else { opened.insert(file.at) }
        } label: {
            HStack(spacing: 9) {
                Icon(name: "chevron-down", size: 13)
                    .foregroundStyle(look.quiet)
                    .rotationEffect(.degrees(isUnfolded ? 0 : -90))
                    .animation(Motion.quick, value: isUnfolded)
                Text("\(Text(file.folder).foregroundStyle(look.quiet))\(Text(file.name).foregroundStyle(look.text))")
                    .font(.mono(13))
                    .lineLimit(1)
                    .truncationMode(.head)
                Spacer(minLength: 0)
                if let counts = file.counts { Counts(of: [counts]).font(.mono(Size.note)) }
            }
            .padding(.horizontal, 12)
            .frame(minHeight: Size.row)
            .background(look.raise, in: shape(top: true, bottom: !isUnfolded))
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityLabel(file.path)
        .accessibilityValue(isUnfolded ? "Unfolded" : "Folded")
        .accessibilityAddTraits(.isHeader)
        .named(file.path)
        .padding(.bottom, isUnfolded ? 0 : 4)
    }

    @ViewBuilder
    private func lines(of file: File) -> some View {
        cap(6, isBottom: false)
        Group {
            let its = gateway.looks.look(on.panel, file.at)
            switch its?.view {
            case .diff?:
                if let diff = diffs[file.at] { DiffLines(diff: diff) }
            case .some(let view):
                PanelNodeView(
                    on: OnPanel(
                        thread: on.thread, panel: on.panel, at: file.at, from: its?.from, again: on.again, push: on.push),
                    node: view
                )
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
            case nil:
                if let trouble = its?.trouble {
                    HStack(alignment: .firstTextBaseline) {
                        FailedLine(words: trouble)
                        Spacer(minLength: 8)
                        PlainButton(words: "Try again", action: on.again)
                    }
                    .padding(.horizontal, 12)
                } else {
                    ProgressView().frame(maxWidth: .infinity, minHeight: Size.row)
                }
            }
        }
        .background(look.panel)
        cap(8, isBottom: true).padding(.bottom, 4)
    }

    private func cap(_ height: CGFloat, isBottom: Bool) -> some View {
        shape(top: false, bottom: isBottom).fill(look.panel).frame(height: height)
    }

    private func shape(top: Bool, bottom: Bool) -> UnevenRoundedRectangle {
        let (top, bottom) = (top ? Rounded.card : 0, bottom ? Rounded.card : 0)
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top)
    }
}

struct FilterField: View {
    let words: String
    @Binding var typed: String
    @Environment(\.look) private var look

    var body: some View {
        TextField(words, text: $typed, prompt: Text(words).foregroundStyle(look.quiet))
            .font(.control)
            .foregroundStyle(look.text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .padding(.horizontal, 12)
            .frame(height: Size.row)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
    }
}
