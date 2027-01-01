import SwiftUI

struct AllChoices: View {
    private struct Looking: Equatable {
        let typed: String
        let rows: [Choice]
    }

    let list: String
    let all: AllOfThem
    var thread: String?
    let pick: (Choice) -> Void
    let back: () -> Void
    @State private var typed = ""
    @State private var found: [Choice]?
    @FocusState private var isSearching: Bool
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.look) private var look
    @Environment(\.talkSize) private var talkSize
    @Environment(Gateway.self) private var gateway

    private var isBlank: Bool { typed.trimmingCharacters(in: .whitespaces).isEmpty }
    private var rows: [Choice] { isBlank ? all.rows : found ?? all.rows }

    var body: some View {
        VStack(spacing: 0) {
            Text(all.title)
                .font(.barTitle)
                .foregroundStyle(look.text)
                .accessibilityAddTraits(.isHeader)
                .onTopLine(height: Size.row)
                .padding(.horizontal, column.margin)
                .frame(maxWidth: .infinity, alignment: .leading)
            VStack(spacing: 8) {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(rows) { choice in
                            ChoiceRow(choice: choice, ground: look.button, inset: column.padding) { pick(choice) }
                        }
                        if rows.isEmpty {
                            Text("No matches.")
                                .font(.threadTitle)
                                .foregroundStyle(look.quiet)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .holdsText()
                                .padding(.horizontal, column.padding)
                        }
                    }
                }
                .scrollDismissesKeyboard(.immediately)
                .padding(.horizontal, -column.padding)
                HStack(spacing: 8) {
                    RoundButton(icon: "x", name: "Back", action: back)
                    search
                }
            }
            .padding(.horizontal, column.margin)
            .padding(.bottom, bottomLine ?? column.bottomGap)
            .frame(maxWidth: Column.reading + column.margin * 2)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(look.ink.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityAction(.escape, back)
        .task(id: Looking(typed: typed, rows: all.rows)) { await find() }
    }

    private var search: some View {
        HStack(spacing: 10) {
            Icon(name: "search", size: 18).foregroundStyle(look.quiet)
            TextField(all.search, text: $typed, prompt: Text(all.search).foregroundStyle(look.quiet))
                .font(.threadTitle)
                .foregroundStyle(look.text)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.search)
                .focused($isSearching)
                .accessibilityLabel(all.search)
                .named(all.search)
        }
        .padding(.horizontal, 18)
        .frame(height: talkSize.height)
        .background(look.composer, in: Capsule())
        .outlined(Capsule())
        .contentShape(Capsule())
        .onTapGesture { isSearching = true }
    }

    private func find() async {
        guard !isBlank else { return found = nil }
        var asks: [String: Any] = ["ask": "find_choices", "list": list, "typed": typed]
        asks["thread"] = thread
        let answer = try? await gateway.ask(asks)
        guard !Task.isCancelled, let answer else { return }
        found = Gateway.read([Choice].self, from: answer)
    }
}
