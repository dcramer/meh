import SwiftUI

struct Sidebar: View {
    let sections: [Section]
    let open: String?
    let choose: (String) -> Void
    @State private var looking = ""
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            head
            jump
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Line(symbol: "plus", words: "New thread", action: {})
                    ForEach(shown) { section in
                        Text(section.name)
                            .font(.sans(Size.note, .semibold))
                            .foregroundStyle(look.quiet)
                            .padding(.leading, 12)
                            .padding(.top, 18)
                            .padding(.bottom, 4)
                            .accessibilityAddTraits(.isHeader)
                        ForEach(section.rows) { row in
                            RowView(row: row, isOpen: row.id == open) { choose(row.id) }
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
            }
            .scrollIndicators(.hidden)
            Line(symbol: "gearshape", words: "Settings", action: {})
                .padding(.horizontal, 8)
                .padding(.bottom, 4)
        }
        .background(look.rail)
        .named("Threads")
    }

    private var shown: [Section] {
        let words = looking.trimmingCharacters(in: .whitespaces).lowercased()
        guard !words.isEmpty else { return sections }
        return sections.compactMap { section in
            let rows = section.rows.filter { $0.title.lowercased().contains(words) }
            return rows.isEmpty ? nil : Section(id: section.id, name: section.name, rows: rows)
        }
    }

    private var head: some View {
        HStack {
            Text("meh")
                .font(.name)
                .kerning(-0.03 * Size.name)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
            Spacer()
        }
        .padding(.leading, 20)
        .frame(height: Size.row)
    }

    private var jump: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 13))
                .foregroundStyle(look.quiet)
            TextField(
                "",
                text: $looking,
                prompt: Text("Jump to anything").foregroundStyle(look.quiet)
            )
            .font(.control)
            .foregroundStyle(look.text)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .named("Jump to anything")
        }
        .padding(.horizontal, 12)
        .frame(height: 36)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.popup))
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
    }
}

private struct Line: View {
    let symbol: String
    let words: String
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: symbol)
                    .font(.system(size: 13))
                    .foregroundStyle(look.quiet)
                    .frame(width: 16)
                Text(words)
                    .font(.control)
                    .foregroundStyle(look.text)
                Spacer()
            }
            .padding(.horizontal, 6)
            .frame(height: Size.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .named(words)
    }
}

private struct RowView: View {
    let row: ThreadRow
    let isOpen: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(alignment: row.news == nil ? .center : .firstTextBaseline, spacing: 8) {
                MarkView(mark: row.mark)
                    .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(row.title)
                            .font(.sans(Size.control, isOpen ? .semibold : .regular))
                            .foregroundStyle(row.mark == .done && !isOpen ? look.quiet : look.text)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        Text(row.detail)
                            .font(.note)
                            .foregroundStyle(look.faint)
                            .lineLimit(1)
                    }
                    if let news = row.news {
                        Text(news)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                }
            }
            .padding(.horizontal, 6)
            .padding(.vertical, row.news == nil ? 0 : 6)
            .frame(minHeight: Size.row)
            .background(isOpen ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .named(row.title + row.mark.said)
    }
}
