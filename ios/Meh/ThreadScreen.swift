import SwiftUI

struct ThreadScreen: View {
    let conversation: Conversation
    let showSidebar: () -> Void
    @State private var draft = ""
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            bar
            Rectangle().fill(look.line).frame(height: 1)
            ScrollView {
                ConversationPlaceholder(events: conversation.events)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 20)
            }
            .defaultScrollAnchor(.bottom)
            composer
        }
        .background(look.ink)
    }

    private var bar: some View {
        HStack(spacing: 0) {
            IconButton(symbol: "sidebar.left", name: "Show the sidebar", action: showSidebar)
            VStack(alignment: .leading, spacing: 1) {
                Text(conversation.thread.title)
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                Text("\(conversation.project), on \(conversation.worker)")
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            IconButton(symbol: "sidebar.right", name: "Show the side panel", action: {})
        }
        .padding(.horizontal, 4)
        .frame(height: 52)
    }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: 8) {
            TextField(
                "",
                text: $draft,
                prompt: Text("Or answer in your own words").foregroundStyle(look.quiet),
                axis: .vertical
            )
            .font(.reading)
            .foregroundStyle(look.text)
            .lineLimit(1...6)
            .padding(.vertical, 11)
            .padding(.leading, 14)
            .named("Message")
            Button {} label: {
                Image(systemName: "arrow.up")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(look.ink)
                    .frame(width: 32, height: 32)
                    .background(draft.isEmpty ? look.bar : look.text, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(draft.isEmpty)
            .accessibilityLabel("Send")
            .named("Send")
            .padding(6)
        }
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.frame))
        .overlay(RoundedRectangle(cornerRadius: Rounded.frame).stroke(look.line))
        .padding(.horizontal, 12)
        .padding(.top, 6)
        .padding(.bottom, 10)
    }
}

private struct ConversationPlaceholder: View {
    let events: [Said]
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(Array(events.enumerated()), id: \.offset) { _, said in
                switch said {
                case .you(let words):
                    HStack {
                        Spacer(minLength: 48)
                        Text(words)
                            .font(.reading)
                            .foregroundStyle(look.text)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 9)
                            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.frame))
                    }
                case .step(let words):
                    HStack(spacing: 8) {
                        Circle().fill(look.bar).frame(width: 5, height: 5)
                        Text(words)
                            .font(.code)
                            .foregroundStyle(look.quiet)
                    }
                case .agent(let words):
                    Text(words)
                        .font(.reading)
                        .lineSpacing(Size.body * 0.6 - 4)
                        .foregroundStyle(look.text)
                case .question(let words, let choices):
                    Question(words: words, choices: choices)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct Question: View {
    let words: String
    let choices: [String]
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                MarkView(mark: .needsYou)
                Text("Claude Code asks")
                    .font(.sans(Size.note, .semibold))
                    .foregroundStyle(look.quiet)
            }
            Text(words)
                .font(.reading)
                .foregroundStyle(look.text)
            VStack(spacing: 6) {
                ForEach(choices, id: \.self) { choice in
                    Button {} label: {
                        Text(choice)
                            .font(.control)
                            .foregroundStyle(look.text)
                            .frame(maxWidth: .infinity, minHeight: Size.row, alignment: .leading)
                            .padding(.horizontal, 12)
                            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
                    }
                    .buttonStyle(.plain)
                    .named(choice)
                }
            }
        }
        .padding(14)
        .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}
