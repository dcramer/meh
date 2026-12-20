import SwiftUI

struct ChangedFiles: View {
    private enum Seen {
        case loading
        case failed(String)
        case diff(Diff)
    }

    private struct File: Identifiable {
        let path: String
        let counts: [Int]?
        var id: String { path }
        var folder: String { String(path.dropLast(name.count)) }
        var name: String { path.split(separator: "/").last.map(String.init) ?? path }
    }

    let thread: String
    let rows: [PanelRow]
    let find: String?
    let asked: String?
    @State private var query = ""
    @State private var unfolded: Set<String> = []
    @State private var seen: [String: Seen] = [:]
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var files: [File] {
        let all = rows.map { File(path: $0.title, counts: $0.counts) }
        let extra = asked.flatMap { asked in all.contains { $0.path == asked } ? nil : File(path: asked, counts: nil) }
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return ((extra.map { [$0] } ?? []) + all).filter {
            query.isEmpty || $0.path.localizedCaseInsensitiveContains(query)
        }
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    if let find { FilterField(words: find, typed: $query).padding(.bottom, 6) }
                    ForEach(files) { file in
                        head(of: file).id(file.path)
                        if unfolded.contains(file.path) { lines(of: file) }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.top, 6)
                .padding(.bottom, 12)
            }
            .scrollDismissesKeyboard(.interactively)
            .onChange(of: asked, initial: true) {
                guard let first = asked ?? (unfolded.isEmpty ? rows.first?.title : nil) else { return }
                unfold(first)
                if asked != nil { proxy.scrollTo(first, anchor: .top) }
            }
        }
    }

    private func head(of file: File) -> some View {
        let isUnfolded = unfolded.contains(file.path)
        return Button {
            if isUnfolded { unfolded.remove(file.path) } else { unfold(file.path) }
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
            switch seen[file.path] ?? .loading {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, minHeight: Size.row)
            case .failed(let why):
                HStack(alignment: .firstTextBaseline) {
                    FailedLine(words: why)
                    Spacer(minLength: 8)
                    PlainButton(words: "Try again") { load(file.path) }
                }
                .padding(.horizontal, 12)
            case .diff(let diff):
                DiffLines(diff: diff)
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

    private func unfold(_ path: String) {
        unfolded.insert(path)
        if case .diff = seen[path] { return }
        load(path)
    }

    private func load(_ path: String) {
        seen[path] = .loading
        Task {
            do {
                let answer = try await gateway.askObject([
                    "ask": "panel", "thread": thread, "panel": "changes", "at": ["change": path],
                ])
                let view = answer["view"] as? [String: Any]
                seen[path] = .diff(Diff(view?["text"] as? String ?? ""))
            } catch {
                seen[path] = .failed(error.localizedDescription)
            }
        }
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
