import SwiftUI

struct WordsScreen: View {
    let back: () -> Void
    @State private var typed = ""
    @State private var trouble: String?
    @State private var heardTrouble: (word: String, message: String)?
    @State private var replacingWord: String?
    @State private var heard = ""
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var replacing: Binding<Bool> {
        Binding(
            get: { replacingWord != nil },
            set: { if !$0 { replacingWord = nil } }
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Names and words", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Text("Speech to text writes these when it hears something like them, on all your devices.")
                        .font(.besideTitle)
                        .foregroundStyle(look.quiet)
                        .fixedSize(horizontal: false, vertical: true)
                    if let error = gateway.trouble {
                        FailedLine(words: error)
                    }
                    if gateway.manages || !gateway.words.isEmpty {
                        VStack(spacing: 2) {
                            if gateway.manages {
                                addRow
                            }
                            ForEach(gateway.words) { item in
                                WordRow(
                                    item: item,
                                    canEdit: gateway.manages,
                                    trouble: heardTrouble?.word == item.word ? heardTrouble?.message : nil
                                ) {
                                    heardTrouble = nil
                                    replacingWord = item.word
                                    heard = ""
                                } onRemoveWord: {
                                    removeWord(item.word)
                                } onRemoveHeard: { wrong in
                                    removeHeard(wrong, for: item.word)
                                }
                            }
                        }
                        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
                    } else {
                        Text("Add words in the desktop app.")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
                }
                .padding(.horizontal, column.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
        .onAppear { gateway.trouble = nil }
        .onDisappear { gateway.trouble = nil }
        .alert(
            replacingWord.map { "What does it write instead of \($0)?" } ?? "",
            isPresented: replacing
        ) {
            TextField("Wrong word", text: $heard)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
            Button("Cancel", role: .cancel) {}
            Button("Replace") {
                if let word = replacingWord { addHeard(heard, for: word) }
            }
        }
    }

    private var addRow: some View {
        Panel {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    TextField(
                        "",
                        text: $typed,
                        prompt: Text("A name or word you use").foregroundStyle(look.quiet)
                    )
                    .font(.control)
                    .foregroundStyle(look.text)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                    .submitLabel(.done)
                    .onSubmit { addWord() }
                    .onChange(of: typed) { trouble = nil }
                    .padding(.horizontal, 12)
                    .frame(minHeight: Size.row)
                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    .named("A name or word you use")
                    PlainButton(words: "Add") { addWord() }
                }
                if let trouble {
                    FailedLine(words: trouble)
                }
            }
        }
    }

    private func addWord() {
        let word = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !word.isEmpty else { return }
        trouble = nil
        heardTrouble = nil
        gateway.trouble = nil
        Task {
            do {
                _ = try await gateway.ask(["ask": "set_word", "word": word, "on": true])
                if typed.trimmingCharacters(in: .whitespacesAndNewlines) == word {
                    typed = ""
                }
            } catch {
                trouble = error.localizedDescription
            }
        }
    }

    private func removeWord(_ word: String) {
        trouble = nil
        heardTrouble = nil
        gateway.trouble = nil
        gateway.tell(["ask": "set_word", "word": word, "on": false])
    }

    private func addHeard(_ value: String, for word: String) {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        trouble = nil
        heardTrouble = nil
        gateway.trouble = nil
        Task {
            do {
                _ = try await gateway.ask(["ask": "set_heard_as", "word": word, "heard": trimmed, "on": true])
            } catch {
                heardTrouble = (word, error.localizedDescription)
            }
        }
    }

    private func removeHeard(_ wrong: String, for word: String) {
        trouble = nil
        heardTrouble = nil
        gateway.trouble = nil
        gateway.tell(["ask": "set_heard_as", "word": word, "heard": wrong, "on": false])
    }
}

private struct WordRow: View {
    let item: SpeechWord
    let canEdit: Bool
    let trouble: String?
    let onAddHeard: () -> Void
    let onRemoveWord: () -> Void
    let onRemoveHeard: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Text(item.word)
                        .font(.sans(Size.control, .semibold))
                        .foregroundStyle(look.text)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                    if canEdit {
                        Button(action: onRemoveWord) {
                            Icon(name: "x", size: Size.icon)
                                .foregroundStyle(look.quiet)
                                .frame(width: Size.row, height: Size.row)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(Press())
                        .accessibilityLabel("Remove \(item.word)")
                        .named("Remove \(item.word)")
                        .padding(.trailing, -(Size.row - Size.icon) / 2)
                    }
                }
                if canEdit || !item.heardAs.isEmpty {
                    Wrapping(gap: 6, between: 4) {
                        Text("Replaces")
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .frame(minHeight: Size.row)
                            .padding(.trailing, 2)
                        ForEach(item.heardAs, id: \.self) { wrong in
                            if canEdit {
                                Button { onRemoveHeard(wrong) } label: {
                                    HStack(spacing: 5) {
                                        Text(wrong)
                                            .font(.note)
                                            .foregroundStyle(look.text)
                                        Icon(name: "x", size: 11)
                                            .foregroundStyle(look.quiet)
                                    }
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 5)
                                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                                    .frame(minWidth: Size.row, minHeight: Size.row)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(Press())
                                .accessibilityLabel("Stop replacing \(wrong) with \(item.word)")
                                .named("Stop replacing \(wrong) with \(item.word)")
                            } else {
                                Text(wrong)
                                    .font(.note)
                                    .foregroundStyle(look.text)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 5)
                                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                                    .frame(minHeight: Size.row)
                            }
                        }
                        if canEdit {
                            Button(action: onAddHeard) {
                                Icon(name: "plus", size: 13)
                                    .foregroundStyle(look.quiet)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 6)
                                    .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                                    .frame(minWidth: Size.row, minHeight: Size.row)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(Press())
                            .accessibilityLabel("Replace something with \(item.word)")
                            .named("Replace something with \(item.word)")
                        }
                    }
                }
                if let trouble {
                    FailedLine(words: trouble)
                        .padding(.top, 4)
                }
            }
        }
    }
}
