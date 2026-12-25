import AVFAudio
import Speech
import Synchronization

struct AppleModel: Sendable {
    let locale: Locale
    let format: AVAudioFormat

    private init(locale: Locale, format: AVAudioFormat) {
        self.locale = locale
        self.format = format
    }

    static func find() async -> AppleModel? {
        guard #available(iOS 26.0, *), SpeechTranscriber.isAvailable else { return nil }
        for wanted in [Locale.current] + Locale.preferredLanguages.map(Locale.init(identifier:)) {
            guard let locale = await SpeechTranscriber.supportedLocale(equivalentTo: wanted) else {
                continue
            }
            let transcriber = transcriber(for: locale)
            guard
                let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber])
            else { continue }
            return AppleModel(locale: locale, format: format)
        }
        return nil
    }

    func isHere() async -> Bool {
        guard #available(iOS 26.0, *) else { return false }
        let modules = [Self.transcriber(for: locale)]
        if await AssetInventory.status(forModules: modules) == .installed { return true }
        guard await SpeechTranscriber.installedLocales.contains(where: { $0.identifier == locale.identifier }) else {
            return false
        }
        try? await AssetInventory.assetInstallationRequest(supporting: modules)?.downloadAndInstall()
        return await AssetInventory.status(forModules: modules) == .installed
    }

    func get(tells: @escaping @Sendable (Int) -> Void) async throws {
        guard #available(iOS 26.0, *) else { return }
        let modules = [Self.transcriber(for: locale)]
        guard let request = try await AssetInventory.assetInstallationRequest(supporting: modules)
        else { return }
        let progress = request.progress
        let telling = Task {
            while !Task.isCancelled {
                tells(Int(progress.fractionCompleted * 100))
                try await Task.sleep(for: .milliseconds(200))
            }
        }
        defer { telling.cancel() }
        try await request.downloadAndInstall()
    }

    func warmUp() async {
        guard #available(iOS 26.0, *) else { return }
        let (_, analyzer) = analyzer()
        try? await analyzer.prepareToAnalyze(in: format)
        await analyzer.cancelAndFinishNow()
    }

    static func endRetention() async {
        guard #available(iOS 26.0, *) else { return }
        await SpeechModels.endRetention()
    }

    func listen(level: @escaping @Sendable (Double) -> Void) -> (any Listening)? {
        guard #available(iOS 26.0, *) else { return nil }
        return AppleTalk(self, level: level)
    }

    @available(iOS 26.0, *)
    func analyzer() -> (SpeechTranscriber, SpeechAnalyzer) {
        let transcriber = Self.transcriber(for: locale)
        let options = SpeechAnalyzer.Options(priority: .userInitiated, modelRetention: .processLifetime)
        return (transcriber, SpeechAnalyzer(modules: [transcriber], options: options))
    }

    @available(iOS 26.0, *)
    private static func transcriber(for locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(
            locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults],
            attributeOptions: [])
    }
}

@available(iOS 26.0, *)
final class AppleTalk: Listening {
    private static let patience = Duration.seconds(3)

    private let model: AppleModel
    private let intake: Intake<AnalyzerInput>

    var heardOnlySilence: Bool { intake.heardOnlySilence }

    init(_ model: AppleModel, level: @escaping @Sendable (Double) -> Void) {
        self.model = model
        intake = Intake(format: model.format, level: level) { AnalyzerInput(buffer: $0) }
    }

    func pickUp(_ buffer: AVAudioPCMBuffer) { intake.pickUp(buffer) }

    func follow(soFar: @escaping @Sendable (String) -> Void) async throws -> String {
        do {
            let text = try await write(isFirst: true, soFar)
            guard text.isEmpty, intake.loudFor > .zero else { return text }
            Timings.startsOver(.apple, because: "it wrote nothing")
        } catch is CancellationError {
        } catch {
            Timings.startsOver(.apple, because: error.localizedDescription)
        }
        return try await write(isFirst: false, soFar)
    }

    private func write(isFirst: Bool, _ soFar: @escaping @Sendable (String) -> Void) async throws -> String {
        let (transcriber, analyzer) = model.analyzer()
        try await analyzer.prepareToAnalyze(in: model.format)
        let hasWritten = Mutex(false)
        return try await withThrowingTaskGroup(of: String?.self) { all in
            all.addTask {
                try await Self.read(transcriber) { text in
                    if !text.isEmpty { hasWritten.withLock { $0 = true } }
                    soFar(text)
                }
            }
            all.addTask {
                _ = try await analyzer.analyzeSequence(self.intake.pieces())
                guard self.intake.heardWords else {
                    await analyzer.cancelAndFinishNow()
                    return ""
                }
                try await analyzer.finalizeAndFinishThroughEndOfInput()
                return nil
            }
            if isFirst {
                all.addTask {
                    try await Task.sleep(for: Self.patience)
                    while self.intake.loudFor < Self.patience { try await Task.sleep(for: .milliseconds(250)) }
                    guard !hasWritten.withLock({ $0 }) else { return nil }
                    Timings.startsOver(.apple, because: "no words after \(Self.patience) of speech")
                    await analyzer.cancelAndFinishNow()
                    return nil
                }
            }
            defer { all.cancelAll() }
            while let text = try await all.next() {
                if let text { return text }
            }
            return ""
        }
    }

    private static func read(
        _ transcriber: SpeechTranscriber, _ soFar: @Sendable (String) -> Void
    ) async throws -> String {
        var done = ""
        for try await result in transcriber.results {
            let text = String(result.text.characters)
            soFar((done + text).trimmingCharacters(in: .whitespacesAndNewlines))
            if result.isFinal { done += text }
        }
        return done.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func end() { intake.end() }

    func throwAway() {
        intake.forget()
        intake.end()
    }
}
