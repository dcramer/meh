import AVFAudio
import MehPhone

struct Hearer: @unchecked Sendable {
    let phone: OpaquePointer

    func pickUp(_ buffer: AVAudioPCMBuffer) {
        guard let samples = buffer.floatChannelData?[0] else { return }
        meh_phone_hear(phone, samples, Int(buffer.frameLength), UInt32(buffer.format.sampleRate))
    }
}

struct NoMicrophone: Error, LocalizedError {
    var errorDescription: String? { "There's no microphone." }
}

final class Microphone: @unchecked Sendable {
    typealias Hears = @Sendable (AVAudioPCMBuffer) -> Void

    private let queue = DispatchQueue(label: "meh-microphone", qos: .userInitiated)
    private var engine: AVAudioEngine?
    private var changes: (any NSObjectProtocol)?

    static let pretended: URL? = {
        #if DEBUG
            UserDefaults.standard.string(forKey: "MehHears").map { URL(fileURLWithPath: $0) }
        #else
            nil
        #endif
    }()

    func start(hears: @escaping Hears, failed: @escaping @Sendable (String) -> Void) {
        queue.async { [self] in
            do {
                if let recording = Self.pretended { return try play(recording, hears: hears) }
                let session = AVAudioSession.sharedInstance()
                try session.setCategory(.record, mode: .default, options: .allowBluetoothHFP)
                try session.setActive(true)
                try listen(hears: hears, failed: failed)
            } catch {
                letGo()
                failed(
                    error is NoMicrophone
                        ? error.localizedDescription
                        : "Couldn't use the microphone: \(error.localizedDescription)")
            }
        }
    }

    func stop() {
        queue.async { [self] in letGo() }
    }

    func stopped() async {
        await withCheckedContinuation { done in
            queue.async { [self] in
                letGo()
                done.resume()
            }
        }
    }

    private func listen(hears: @escaping Hears, failed: @escaping @Sendable (String) -> Void) throws {
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw NoMicrophone() }
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in hears(buffer) }
        engine.prepare()
        try engine.start()
        self.engine = engine
        changes = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in self?.listenAgain(hears: hears, failed: failed) }
    }

    private func listenAgain(hears: @escaping Hears, failed: @escaping @Sendable (String) -> Void) {
        queue.async { [self] in
            guard engine != nil else { return }
            forget()
            do { try listen(hears: hears, failed: failed) } catch {
                letGo()
                failed(error.localizedDescription)
            }
        }
    }

    private func letGo() {
        guard Self.pretended == nil else {
            playing += 1
            return
        }
        forget()
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    private func forget() {
        if let changes { NotificationCenter.default.removeObserver(changes) }
        changes = nil
        engine?.inputNode.removeTap(onBus: 0)
        engine?.stop()
        engine = nil
    }

    private var playing = 0

    private func play(_ recording: URL, hears: @escaping Hears) throws {
        let file = try AVAudioFile(forReading: recording)
        playing += 1
        playNext(of: file, playing, hears: hears)
    }

    private func playNext(of file: AVAudioFile, _ which: Int, hears: @escaping Hears) {
        let aTenth = AVAudioFrameCount(file.processingFormat.sampleRate / 10)
        guard which == playing,
            let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: aTenth),
            (try? file.read(into: buffer, frameCount: aTenth)) != nil, buffer.frameLength > 0
        else { return }
        hears(buffer)
        queue.asyncAfter(deadline: .now() + .milliseconds(100)) { [self] in
            playNext(of: file, which, hears: hears)
        }
    }
}
