import SwiftUI

struct UnfoldingFiles: View {
    private struct File: Identifiable {
        let at: String
        let path: String
        let counts: [Int]?
        var id: String { at }
        var says: String {
            guard let counts, counts.count == 2 else { return path }
            return "\(path), \(counts[0]) added, \(counts[1]) removed"
        }
        var folder: String { String(path.dropLast(name.count)) }
        var name: String { path.split(separator: "/").last.map(String.init) ?? path }
    }

    private struct Part: Identifiable {
        let id: Int
        let node: PanelNode
        var files: [File] = []
        var find: String?

        func shown(_ typed: String) -> [File] {
            let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
            return typed.isEmpty ? files : files.filter { $0.path.localizedCaseInsensitiveContains(typed) }
        }
    }

    let on: OnPanel
    let asked: String?
    let had: [String]?
    let unfolds: ([String]) -> Void
    private let parts: [Part]
    private let opened: [String]
    private let most: Int
    @State private var typed: [Int: String] = [:]
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    init(on: OnPanel, parts: [PanelNode], asked: String?, had: [String]?, unfolds: @escaping ([String]) -> Void) {
        (self.on, self.asked, self.had, self.unfolds) = (on, asked, had, unfolds)
        var most = 0
        let all = parts.enumerated().map { id, node in
            guard case .unfolds(let rows, let find, let its) = node else { return Part(id: id, node: node) }
            most = its
            let files = rows.compactMap { row in row.open.map { File(at: $0, path: row.title, counts: row.counts) } }
            return Part(id: id, node: node, files: files, find: find)
        }
        let there = all.flatMap(\.files).map(\.at)
        let opened = had ?? [asked ?? there.first].compactMap { $0 }
        (self.parts, self.most, self.opened) = (all, most, opened.filter(Set(there).contains))
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(parts) { part in
                        if part.node.unfolds { list(part) } else { around(part.node) }
                    }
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
        .onChange(of: opened, initial: true) { _, opened in
            if opened != had { unfolds(opened) }
        }
    }

    @ViewBuilder
    private func list(_ part: Part) -> some View {
        if let find = part.find {
            FilterField(words: find, typed: Binding(get: { typed[part.id] ?? "" }, set: { typed[part.id] = $0 }))
                .padding(.bottom, 6)
        }
        ForEach(part.shown(typed[part.id] ?? "")) { file in
            head(of: file).id(file.at)
            if opened.contains(file.at) { lines(of: file) }
        }
    }

    @ViewBuilder
    private func around(_ node: PanelNode) -> some View {
        if case .buttons(let buttons) = node {
            VStack(spacing: 8) {
                ForEach(Array(buttons.enumerated()), id: \.offset) { _, button in
                    PanelButtonView(on: on, button: button, isWide: true)
                }
            }
            .padding(.top, 6)
            .padding(.bottom, 12)
        } else {
            PanelNodeView(on: on, node: node)
                .padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func head(of file: File) -> some View {
        let isUnfolded = opened.contains(file.at)
        return Button {
            unfolds(isUnfolded ? opened.filter { $0 != file.at } : (opened + [file.at]).suffix(most))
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
        .accessibilityLabel(file.says)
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
            case .diff(let diff)?:
                DiffLines(diff: diff)
            case .some(let view):
                PanelNodeView(on: on.with(at: file.at, from: its?.from), node: view)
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
                    ProgressView().opacity(its?.isLoading == true ? 1 : 0)
                        .frame(maxWidth: .infinity, minHeight: Size.row)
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
    var hasIcon = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            if hasIcon { Icon(name: "search").foregroundStyle(look.quiet) }
            TextField(words, text: $typed, prompt: Text(words).foregroundStyle(look.quiet))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .frame(height: Size.row)
        }
        .padding(.horizontal, 12)
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
    }
}
