import AVFAudio
import Speech

struct AppleModel: Sendable {
    let locale: Locale
    let format: AVAudioFormat

    static func find() async -> AppleModel? {
        guard SpeechTranscriber.isAvailable else { return nil }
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
        let modules = [Self.transcriber(for: locale)]
        if await AssetInventory.status(forModules: modules) == .installed { return true }
        guard await SpeechTranscriber.installedLocales.contains(where: { $0.identifier == locale.identifier }) else {
            return false
        }
        try? await AssetInventory.assetInstallationRequest(supporting: modules)?.downloadAndInstall()
        return await AssetInventory.status(forModules: modules) == .installed
    }

    func get(tells: @escaping @Sendable (Int) -> Void) async throws {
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
        let (_, analyzer) = analyzer()
        try? await analyzer.prepareToAnalyze(in: format)
        await analyzer.cancelAndFinishNow()
    }

    func analyzer() -> (SpeechTranscriber, SpeechAnalyzer) {
        let transcriber = Self.transcriber(for: locale)
        let options = SpeechAnalyzer.Options(priority: .userInitiated, modelRetention: .processLifetime)
        return (transcriber, SpeechAnalyzer(modules: [transcriber], options: options))
    }

    private static func transcriber(for locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(
            locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults],
            attributeOptions: [])
    }
}

protocol Following: Sendable {
    func end()
    func throwAway()
}

final class AppleTalk: Following {
    private let transcriber: SpeechTranscriber
    private let analyzer: SpeechAnalyzer
    private let inputs: AsyncStream<AnalyzerInput>
    private let intake: Intake

    var heardOnlySilence: Bool { intake.heardOnlySilence }

    init(_ model: AppleModel, level: @escaping @Sendable (Double) -> Void) {
        (transcriber, analyzer) = model.analyzer()
        let (inputs, feed) = AsyncStream<AnalyzerInput>.makeStream()
        self.inputs = inputs
        intake = Intake(format: model.format, feed: feed, level: level)
    }

    func pickUp(_ buffer: AVAudioPCMBuffer) { intake.pickUp(buffer) }

    func follow(soFar: @escaping @Sendable (String) -> Void) async throws -> String {
        try await withThrowingTaskGroup(of: String?.self) { both in
            both.addTask { try await self.read(soFar) }
            both.addTask {
                _ = try await self.analyzer.analyzeSequence(self.inputs)
                guard self.intake.heardWords else {
                    await self.analyzer.cancelAndFinishNow()
                    return ""
                }
                try await self.analyzer.finalizeAndFinishThroughEndOfInput()
                return nil
            }
            defer { both.cancelAll() }
            while let text = try await both.next() {
                if let text { return text }
            }
            return ""
        }
    }

    private func read(_ soFar: @Sendable (String) -> Void) async throws -> String {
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

private final class Intake: @unchecked Sendable {
    private let lock = NSLock()
    private let format: AVAudioFormat
    private let feed: AsyncStream<AnalyzerInput>.Continuation
    private let level: @Sendable (Double) -> Void
    private var converter: AVAudioConverter?
    private var picked = 0
    private var loudest: Float = 0

    private static let quietest = -62.0
    private static let widest = 50.0

    init(
        format: AVAudioFormat, feed: AsyncStream<AnalyzerInput>.Continuation,
        level: @escaping @Sendable (Double) -> Void
    ) {
        self.format = format
        self.feed = feed
        self.level = level
    }

    var heardOnlySilence: Bool { lock.withLock { picked > 0 && loudest == 0 } }

    var heardWords: Bool { lock.withLock { loudest > 0 } }

    func forget() { lock.withLock { (picked, loudest) = (0, 0) } }

    func end() { feed.finish() }

    func pickUp(_ buffer: AVAudioPCMBuffer) {
        guard buffer.frameLength > 0, let samples = buffer.floatChannelData?[0] else { return }
        let all = UnsafeBufferPointer(start: samples, count: Int(buffer.frameLength))
        let power = all.reduce(0) { $0 + $1 * $1 } / Float(all.count)
        let decibels = 10 * log10(Double(max(power, .leastNormalMagnitude)))
        level(min(1, max(0, (decibels - Self.quietest) / Self.widest)))
        lock.withLock {
            picked += all.count
            loudest = max(loudest, power)
            if let converted = convert(buffer) { feed.yield(AnalyzerInput(buffer: converted)) }
        }
    }

    private func convert(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        if converter?.inputFormat != buffer.format {
            converter = AVAudioConverter(from: buffer.format, to: format)
            converter?.primeMethod = .none
        }
        let room = Double(buffer.frameLength) * format.sampleRate / buffer.format.sampleRate + 32
        guard let converter,
            let converted = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(room))
        else {
            return nil
        }
        nonisolated(unsafe) var left: AVAudioPCMBuffer? = buffer
        converter.convert(to: converted, error: nil) { _, status in
            defer { left = nil }
            status.pointee = left == nil ? .noDataNow : .haveData
            return left
        }
        return converted.frameLength > 0 ? converted : nil
    }
}
