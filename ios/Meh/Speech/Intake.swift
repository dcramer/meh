import AVFAudio

protocol Following: Sendable {
    func end()
    func throwAway()
}

protocol Listening: Following {
    var heardOnlySilence: Bool { get }
    func pickUp(_ buffer: AVAudioPCMBuffer)
    func follow(soFar: @escaping @Sendable (String) -> Void) async throws -> String
}

private enum Loudness {
    static let quietest = -62.0
    static let widest = 50.0
}

final class Intake<Piece: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private let format: AVAudioFormat
    private let feed: AsyncStream<Piece>.Continuation
    private let level: @Sendable (Double) -> Void
    private let piece: @Sendable (AVAudioPCMBuffer) -> Piece
    private var converter: AVAudioConverter?
    private var picked = 0
    private var loudest: Float = 0

    init(
        format: AVAudioFormat, feed: AsyncStream<Piece>.Continuation,
        level: @escaping @Sendable (Double) -> Void,
        piece: @escaping @Sendable (AVAudioPCMBuffer) -> Piece
    ) {
        self.format = format
        self.feed = feed
        self.level = level
        self.piece = piece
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
        level(min(1, max(0, (decibels - Loudness.quietest) / Loudness.widest)))
        lock.withLock {
            picked += all.count
            loudest = max(loudest, power)
            if let converted = convert(buffer) { feed.yield(piece(converted)) }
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
