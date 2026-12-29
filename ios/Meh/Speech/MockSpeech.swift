import Foundation

@MainActor
final class PretendTalk: Following {
    static let says: String? = {
        #if DEBUG
            UserDefaults.standard.string(forKey: "MehSays")
        #else
            nil
        #endif
    }()

    private static let aWord = Duration.milliseconds(120)

    private let words: [Substring]
    private let hear: ([String: Any]) -> Void
    private var said = 0
    private var beats = 0
    private var speaking: Task<Void, Never>?

    init(_ words: String, hear: @escaping ([String: Any]) -> Void) {
        self.words = words.split(separator: " ")
        self.hear = hear
        speaking = Task { [weak self] in
            while !Task.isCancelled, let self { await speak() }
        }
    }

    nonisolated func end() {
        Task { @MainActor in
            guard let speaking else { return }
            speaking.cancel()
            self.speaking = nil
            try? await Task.sleep(for: .milliseconds(500))
            hear(["text": soFar])
        }
    }

    nonisolated func throwAway() {
        Task { @MainActor in
            speaking?.cancel()
            speaking = nil
        }
    }

    private var soFar: String { words.prefix(said).joined(separator: " ") }

    private func speak() async {
        try? await Task.sleep(for: Self.aWord)
        guard speaking != nil else { return }
        beats += 1
        hear(["level": words.isEmpty ? 0 : 0.2 + 0.7 * abs(sin(Double(beats) * 2.3))])
        guard said < words.count else { return }
        said += 1
        hear(["so_far": soFar])
    }
}
