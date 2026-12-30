import SwiftUI

struct SyncNote: Equatable {
    let words: String
    let isUpdating: Bool

    init?(_ said: [String: Any]) {
        guard let words = said["words"] as? String else { return nil }
        self.words = words
        isUpdating = said["is_updating"] as? Bool ?? false
    }
}

struct SyncNoteLabel: View {
    let note: SyncNote
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            if note.isUpdating { Spinner(size: 12).accessibilityHidden(true) }
            Text(note.words).lineLimit(1)
        }
        .font(.besideTitle)
        .foregroundStyle(look.quiet)
        .fixedSize()
    }
}
