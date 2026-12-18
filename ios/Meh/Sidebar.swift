import SwiftUI

struct Found: Identifiable, Sendable {
    let id: Int
    let title: String
    let detail: String
    let mark: Mark?
    let place: Place?
}

struct Sidebar: View {
    let place: Place
    let choose: (Place) -> Void
    @State private var looking = ""
    @FocusState private var searching: Bool
    @State private var found: [Found] = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            head
            jump
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if looking.trimmingCharacters(in: .whitespaces).isEmpty {
                        Line(symbol: "plus", words: "New thread", isOn: place == .newThread) { go(.newThread) }
                        ForEach(gateway.sections) { section in
                            Text(section.name)
                                .font(.sans(Size.note, .semibold))
                                .foregroundStyle(look.quiet)
                                .lineLimit(1)
                                .padding(.leading, 12)
                                .padding(.top, 18)
                                .padding(.bottom, 4)
                                .accessibilityAddTraits(.isHeader)
                            ForEach(section.rows) { row in
                                RowView(row: row, isOpen: place == .thread(row.thread)) {
                                    go(.thread(row.thread))
                                }
                            }
                        }
                        if gateway.hasView && gateway.sections.isEmpty {
                            Text("No threads yet. Start one, and it shows up here.")
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .padding(12)
                        }
                    } else {
                        ForEach(found) { found in
                            FoundRow(found: found) {
                                if let place = found.place { go(place) }
                            }
                        }
                        if found.isEmpty {
                            Text("Nothing called that.")
                                .font(.control)
                                .foregroundStyle(look.quiet)
                                .padding(12)
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.bottom, 12)
            }
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
            trouble
            Line(symbol: "gearshape", words: "Settings", isOn: place == .settings) { go(.settings) }
                .padding(.horizontal, 8)
                .padding(.bottom, 4)
        }
        .background(look.rail)
        .task(id: looking) { await search() }
    }

    @ViewBuilder
    private var trouble: some View {
        let name = gateway.gatewayName ?? "your gateway"
        switch gateway.standing {
        case .offline(let why):
            TroubleLine(words: "Can't reach \(name)", why: why)
        case .connecting:
            TroubleLine(words: "Connecting to \(name)", why: nil)
        case .tooOld(let why):
            TroubleLine(words: why, why: nil)
        default:
            EmptyView()
        }
    }

    private func go(_ chosen: Place) {
        searching = false
        looking = ""
        choose(chosen)
    }

    private func search() async {
        let typed = looking.trimmingCharacters(in: .whitespaces)
        guard !typed.isEmpty else {
            found = []
            return
        }
        try? await Task.sleep(for: .milliseconds(120))
        guard !Task.isCancelled,
            let data = try? await gateway.ask(["ask": "jump", "typed": typed]),
            let all = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]]
        else { return }
        found = all.enumerated().map { at, one in
            let place = one["place"] as? [String: Any] ?? [:]
            let goes: Place? =
                if let thread = place["thread"] as? String { .thread(thread) }
                else if place["new_thread"] != nil { .newThread }
                else if place["settings"] != nil { .settings }
                else { nil }
            return Found(
                id: at,
                title: one["title"] as? String ?? "",
                detail: one["detail"] as? String ?? "",
                mark: (one["mark"] as? String).flatMap(Mark.init(rawValue:)),
                place: goes
            )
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
                .accessibilityHidden(true)
            TextField("Jump to anything", text: $looking, prompt: Text("Jump to anything").foregroundStyle(look.quiet))
                .font(.control)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit {
                    if let first = found.first?.place { go(first) }
                }
                .focused($searching)
                .named("Jump to anything")
            if !looking.isEmpty {
                Button {
                    looking = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 13))
                        .foregroundStyle(look.faint)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear")
                .named("Clear")
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 36)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.popup))
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
        .onAppear {
            if let typed = Shot.asked?.typed { looking = typed }
        }
    }
}

private struct TroubleLine: View {
    let words: String
    let why: String?
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "bolt.horizontal")
                .font(.system(size: 12))
                .foregroundStyle(look.quiet)
                .frame(width: 16)
            VStack(alignment: .leading, spacing: 2) {
                Text(words)
                    .font(.control)
                    .foregroundStyle(look.text)
                if let why, !why.isEmpty {
                    Text(why)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
        .named("Trouble")
    }
}

private struct Line: View {
    let symbol: String
    let words: String
    let isOn: Bool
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
                    .font(.sans(Size.control, isOn ? .semibold : .regular))
                    .foregroundStyle(look.text)
                Spacer()
            }
            .padding(.horizontal, 6)
            .frame(height: Size.row)
            .background(isOn ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .named(words)
    }
}

private struct RowView: View {
    let row: SidebarRow
    let isOpen: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        let strong = isOpen || row.state.isForYou
        Button(action: action) {
            HStack(alignment: row.project == nil ? .center : .firstTextBaseline, spacing: 8) {
                StateMark(state: row.state)
                    .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        Text(row.title)
                            .font(.sans(Size.control, strong ? .semibold : .regular))
                            .foregroundStyle(strong ? look.text : look.quiet)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        ForEach([row.detail, row.lasted ?? ""].filter { !$0.isEmpty }, id: \.self) { words in
                            Text(words)
                                .font(.note)
                                .foregroundStyle(look.faint)
                                .lineLimit(1)
                        }
                    }
                    if let project = row.project {
                        Text(project)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                }
            }
            .padding(.leading, 6 + 19 * CGFloat(row.depth))
            .padding(.trailing, 6)
            .padding(.vertical, row.project == nil ? 0 : 6)
            .frame(minHeight: Size.row)
            .background(isOpen ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(row.said)
        .named(row.title)
    }
}

private struct FoundRow: View {
    let found: Found
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                MarkView(mark: found.mark ?? .idle)
                Text(found.title)
                    .font(.control)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Text(found.detail)
                    .font(.note)
                    .foregroundStyle(look.faint)
                    .lineLimit(1)
            }
            .padding(.horizontal, 6)
            .frame(minHeight: Size.row)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(found.place == nil)
        .named(found.title)
    }
}
