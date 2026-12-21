import AVFAudio
import CoreML
import FluidAudio
import Foundation

actor NeuralModel {
    private static let context = (left: 70, chunk: 7, right: 7)
    private static let rate = 16_000.0
    nonisolated static let format = AVAudioFormat(
        commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false)!

    private let folder: URL
    private let language: NemotronUnifiedLanguage
    private var loading: Task<StreamingUnifiedAsrManager, any Error>?
    private var last: Task<String, any Error>?

    init(folder: URL) {
        AppLogger.minimumLevel = .warning
        AppLogger.mirrorsToConsole = false
        self.folder = folder
        let first = Locale.preferredLanguages.first.map(Locale.init(identifier:))
        language = first?.language.languageCode.flatMap { .init(rawValue: $0.identifier) } ?? .auto
    }

    func load() async throws { _ = try await loaded() }

    func follow(
        _ samples: AsyncStream<[Float]>, soFar: @escaping @Sendable (String) -> Void
    ) async throws -> String {
        let before = last
        let mine = Task {
            _ = await before?.result
            return try await write(samples, soFar: soFar)
        }
        last = mine
        return try await mine.value
    }

    private func write(
        _ samples: AsyncStream<[Float]>, soFar: @Sendable (String) -> Void
    ) async throws -> String {
        var stream = try await start()
        var all: [Float] = []
        var said = ""
        var failedBefore = false
        for await some in samples {
            all += some
            do {
                try await Self.feed(some, to: stream)
            } catch {
                guard !failedBefore else { throw error }
                failedBefore = true
                stream = try await startOver(with: all)
            }
            let now = await stream.getPartialTranscript()
            if now != said {
                said = now
                soFar(now)
            }
        }
        do {
            return try await stream.finish()
        } catch {
            guard !failedBefore else { throw error }
            return try await startOver(with: all).finish()
        }
    }

    private func start() async throws -> StreamingUnifiedAsrManager {
        let stream = try await loaded()
        try await stream.reset()
        return stream
    }

    private func startOver(with all: [Float]) async throws -> StreamingUnifiedAsrManager {
        loading = nil
        let stream = try await start()
        try await Self.feed(all, to: stream)
        return stream
    }

    private static func feed(_ samples: [Float], to stream: StreamingUnifiedAsrManager) async throws {
        guard !samples.isEmpty,
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(samples.count)),
            let channel = buffer.floatChannelData?[0]
        else { return }
        channel.update(from: samples, count: samples.count)
        buffer.frameLength = AVAudioFrameCount(samples.count)
        try await stream.appendAudio(buffer)
        try await stream.processBufferedAudio()
    }

    private func loaded() async throws -> StreamingUnifiedAsrManager {
        if let loading { return try await loading.value }
        let loading = Task.detached(priority: .userInitiated) { [folder, language] in
            let units = MLModelConfiguration()
            units.computeUnits = .cpuAndNeuralEngine
            let context = Self.context
            let stream = StreamingUnifiedAsrManager(
                configuration: units,
                config: UnifiedConfig(
                    leftFrames: context.left, chunkFrames: context.chunk, rightFrames: context.right,
                    family: .nemotronMultilingual(language)),
                encoderPrecision: .int8)
            let began = ContinuousClock.now
            try await stream.loadModels(from: folder)
            Timings.loaded(.nemotronNeural, in: .now - began)
            return stream
        }
        self.loading = loading
        do { return try await loading.value } catch {
            if self.loading == loading { self.loading = nil }
            throw error
        }
    }
}

final class NeuralTalk: Listening {
    private let model: NeuralModel
    private let samples: AsyncStream<[Float]>
    private let intake: Intake<[Float]>

    var heardOnlySilence: Bool { intake.heardOnlySilence }

    init(_ model: NeuralModel, level: @escaping @Sendable (Double) -> Void) {
        self.model = model
        let (samples, feed) = AsyncStream<[Float]>.makeStream()
        self.samples = samples
        intake = Intake(format: NeuralModel.format, feed: feed, level: level) { buffer in
            guard let channel = buffer.floatChannelData?[0] else { return [] }
            return Array(UnsafeBufferPointer(start: channel, count: Int(buffer.frameLength)))
        }
    }

    func pickUp(_ buffer: AVAudioPCMBuffer) { intake.pickUp(buffer) }

    func follow(soFar: @escaping @Sendable (String) -> Void) async throws -> String {
        let text = try await model.follow(samples, soFar: soFar)
        return intake.heardWords ? text : ""
    }

    func end() { intake.end() }

    func throwAway() {
        intake.forget()
        intake.end()
    }
}
