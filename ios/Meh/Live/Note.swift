import SwiftUI

struct Note: View {
    private static let asks = "What should change?"
    private static let mostLines = 4

    let line: NoteLine
    let picture: LivePicture
    let sends: (String) async -> Void
    @State private var typed: String
    @State private var isSending = false
    @FocusState private var isWriting: Bool
    @Environment(\.look) private var look

    init(line: NoteLine, picture: LivePicture, sends: @escaping (String) async -> Void) {
        self.line = line
        self.picture = picture
        self.sends = sends
        _typed = State(initialValue: picture.glass.unsaid)
    }

    private var isEmpty: Bool { typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                if !line.role.isEmpty { Text(line.role).foregroundStyle(look.quiet) }
                Text(line.name).foregroundStyle(look.text).truncationMode(.tail)
            }
            .font(.besideTitle)
            .lineLimit(1)
            .padding(.horizontal, 4)
            HStack(alignment: .bottom, spacing: 0) {
                TextField(Self.asks, text: $typed, prompt: Text(Self.asks).foregroundStyle(look.quiet), axis: .vertical)
                    .font(.reading)
                    .foregroundStyle(look.text)
                    .lineLimit(1...Self.mostLines)
                    .focused($isWriting)
                    .padding(.vertical, 12)
                    .named(Self.asks)
                SendButton(isWithin: true, isOff: isEmpty || isSending) {
                    isSending = true
                    Task {
                        await sends(typed)
                        isSending = false
                    }
                }
            }
            .padding(.leading, 12)
            .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.control))
        }
        .padding(8)
        .background(look.pop, in: RoundedRectangle(cornerRadius: Rounded.card))
        .padding(8)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { picture.covered = $0 }
        .accessibilityAction(.escape) { picture.does("closes") }
        .onAppear { isWriting = true }
        .onDisappear { picture.covered = 0 }
        .onChange(of: typed) { picture.does("writes", ["text": typed]) }
    }
}
