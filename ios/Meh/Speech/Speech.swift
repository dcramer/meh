import AVFAudio
import MehPhone
import Network
import Observation
import UIKit

@MainActor
@Observable
final class Speech {
    enum Engine: String {
        case off
        case apple
        case nemotron
        case nemotronNeural = "nemotron_neural"
    }

    struct Listed: Identifiable, Equatable {
        enum Fetch: Equatable {
            case waits
            case getting(Int)
            case preparing
            case failed
        }

        let id: Engine
        let name: String
        let line: String
        let size: String?
        let isUsed: Bool
        let fetch: Fetch?

        init?(_ said: [String: Any]) {
            guard let id = (said["engine"] as? String).flatMap(Engine.init) else { return nil }
            self.id = id
            name = said["name"] as? String ?? ""
            line = said["line"] as? String ?? ""
            size = said["size"] as? String
            isUsed = said["is_used"] as? Bool ?? false
            fetch =
                switch said["state"] as? String {
                case "waits": .waits
                case "getting": .getting(said["percent"] as? Int ?? 0)
                case "preparing": .preparing
                case "failed": .failed
                default: nil
                }
        }
    }

    enum Model: Equatable {
        case off
        case waits
        case getting(Int)
        case here
        case failed(String)
    }

    struct Spot: Equatable {
        let draft: String
        let at: Int
    }

    struct Talk {
        let number: Int
        let draft: String
        let engine: Engine
        let selected: Range<Int>?
        var written: Any?
        let began = ContinuousClock.now
        var ended: ContinuousClock.Instant?
        var isOver: Bool { ended != nil }
        var sends: (() -> Void)?
        var sendsOnlyWords = false
    }

    private(set) var engines: [Listed] = []
    private(set) var used: Engine?
    private(set) var summary = ""
    private var offered: Engine?

    var isOff: Bool { used == .off }
    var model: Model {
        if let used, used != .off { return .here }
        guard let fetched else { return .off }
        return switch fetched.fetch {
        case .waits: .waits
        case .getting(let percent): .getting(percent)
        case .preparing: .getting(100)
        case .failed: .failed(fetched.line)
        case nil: .off
        }
    }
    var progress: Int? {
        if case .getting(let percent) = model { percent } else { nil }
    }
    var size: String? { (fetched ?? engines.first { $0.id == offered })?.size }
    private var fetched: Listed? { engines.first { $0.fetch != nil } }
    private(set) var talk: Talk?
    private(set) var cursor: Spot?
    private(set) var levels = Speech.silence
    private(set) var networkCosts = false
    var trouble: String?

    @ObservationIgnored private weak var gateway: Gateway?
    @ObservationIgnored private var phone: OpaquePointer?
    @ObservationIgnored private var microphone: Microphone?
    @ObservationIgnored private var following: (any Following)?
    @ObservationIgnored private var apple: AppleModel?
    @ObservationIgnored private var isWarmingUp = false
    @ObservationIgnored private var getsApple: Task<Void, Never>?
    @ObservationIgnored private var wantsApple = false
    @ObservationIgnored private var neural: NeuralModel?
    @ObservationIgnored private var neuralFolder: URL?
    @ObservationIgnored private var loadsNeural = false
    @ObservationIgnored private var isNeuralLoaded = false
    @ObservationIgnored private var isInFront = false
    @ObservationIgnored private var isHeld = false
    @ObservationIgnored private var talks = 0
    @ObservationIgnored private let network = NWPathMonitor()

    static let silence = [Double](repeating: 0, count: 23)
    private static let aTap: TimeInterval = 0.7
    private static let longest = Duration.seconds(5 * 60)
    private static let lastWord = Duration.milliseconds(200)
    private static let warmsUpFor = Duration.seconds(3)

    func start(phone: OpaquePointer?, gateway: Gateway) {
        guard let phone else { return }
        self.phone = phone
        self.gateway = gateway
        microphone = Microphone()
        tellWhatWasPickedBefore()
        does(["does": "neural", "state": "on", "model": Platform.model])
        Task { await findApple() }
        network.pathUpdateHandler = { [weak self] path in
            let costs = path.isExpensive || path.isConstrained
            let isOnline = path.status == .satisfied
            MainActor.assumeIsolated {
                guard isOnline else { return }
                self?.networkCosts = costs
                self?.does(["does": "network", "costs": costs])
            }
        }
        network.start(queue: .main)
        watch(UIApplication.didReceiveMemoryWarningNotification) { speech, _ in
            speech.does(["does": "tight"])
            if speech.isNeuralLoaded { speech.neural = nil }
            Task { await AppleModel.endRetention() }
        }
        watch(AVAudioSession.mediaServicesWereResetNotification) { speech, _ in speech.stop() }
        watch(AVAudioSession.interruptionNotification) { speech, type in
            if type == AVAudioSession.InterruptionType.began.rawValue { speech.stop() }
        }
    }

    private func watch(
        _ name: Notification.Name, then act: @escaping @MainActor (Speech, UInt?) -> Void
    ) {
        NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) {
            [weak self] note in
            let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            MainActor.assumeIsolated {
                if let self { act(self, type) }
            }
        }
    }

    func pick(_ engine: Engine, anyway: Bool = false) {
        stop()
        does(["does": "pick", "engine": engine.rawValue, "anyway": anyway])
    }

    func download(anyway: Bool = false) {
        guard let engine = fetched?.id ?? offered else { return }
        pick(engine, anyway: anyway)
    }

    func dontGet() { does(["does": "dont_get"]) }

    private func tellWhatWasPickedBefore() {
        guard let before = UserDefaults.standard.string(forKey: "listener") else { return }
        does(["does": "picked_before", "engine": before])
        UserDefaults.standard.removeObject(forKey: "listener")
    }

    private func findApple() async {
        if PretendTalk.says != nil { return tellApple(is: "here") }
        guard let found = await AppleModel.find() else { return }
        let isHere = await found.isHere()
        apple = found
        tellApple(is: isHere ? "here" : "missing")
    }

    private func tellApple(is state: String, _ more: [String: Any] = [:]) {
        does(["does": "apple", "state": state].merging(more) { $1 })
    }

    private func warmUp() {
        guard used == .apple, let apple, talk == nil, !isWarmingUp else { return }
        isWarmingUp = true
        Task {
            let began = ContinuousClock.now
            await apple.warmUp()
            Timings.loaded(.apple, in: .now - began)
            isWarmingUp = false
        }
    }

    private func warmedUp() async {
        let latest = ContinuousClock.now + Self.warmsUpFor
        while isWarmingUp, .now < latest { try? await Task.sleep(for: .milliseconds(50)) }
        isWarmingUp = false
    }

    private func keepNeural(wanted: Bool) {
        guard wanted, let neuralFolder else { return neural = nil }
        guard isInFront, neural == nil else { return }
        let model = NeuralModel(folder: neuralFolder)
        neural = model
        isNeuralLoaded = false
        does(["does": "neural", "state": "loading"])
        Task {
            do {
                try await model.load()
                guard neural === model else { return }
                guard isInFront else { return neural = nil }
                isNeuralLoaded = true
                does(["does": "neural", "state": "here"])
            } catch {
                guard neural === model else { return }
                neural = nil
                Timings.failed(.nemotronNeural, error)
                does(["does": "neural", "state": "failed", "why": error.localizedDescription])
            }
        }
    }

    private func getApple() {
        guard wantsApple else { return getsApple?.cancel() ?? () }
        guard let apple, getsApple == nil else { return }
        getsApple = Task {
            do {
                try await apple.get { percent in
                    Task { @MainActor in self.tellApple(is: "getting", ["percent": percent]) }
                }
                self.tellApple(is: "here")
            } catch {
                if !Task.isCancelled { self.tellApple(is: "failed", ["why": error.localizedDescription]) }
            }
            getsApple = nil
            if Task.isCancelled, wantsApple { getApple() }
        }
    }

    func front() {
        isInFront = true
        does(["does": "front"])
        warmUp()
        keepNeural(wanted: loadsNeural)
    }

    func back() {
        end()
        if let microphone, let following {
            Task {
                await microphone.stopped()
                following.end()
            }
        } else {
            microphone?.stop()
        }
        isInFront = false
        if isNeuralLoaded { neural = nil }
        does(["does": "back"])
    }

    func talks(in draft: String) -> Bool { talk?.draft == draft }

    func press(in draft: String) {
        if talk != nil { return stop() }
        guard model == .here else { return }
        trouble = nil
        guard Microphone.pretended == nil, PretendTalk.says == nil else { return listen(in: draft, isHeld: true) }
        switch AVAudioApplication.shared.recordPermission {
        case .granted: listen(in: draft, isHeld: true)
        case .undetermined:
            Task {
                if await AVAudioApplication.requestRecordPermission() { listen(in: draft, isHeld: false) }
            }
        default: trouble = "meh can't hear you. Check Microphone in Settings, under Privacy & Security."
        }
    }

    func letGo(after held: TimeInterval, _ sends: (() -> Void)?) {
        guard isHeld, let draft = talk?.draft else { return }
        isHeld = false
        guard held >= Self.aTap else { return }
        if let sends {
            talk?.sendsOnlyWords = true
            send(draft, sends)
        } else {
            stop()
        }
    }

    func tap(in draft: String) {
        press(in: draft)
        isHeld = false
    }

    func losesTouch() {
        if isHeld { stop() }
    }

    func stop() {
        guard let number = talk?.number, end() else { return }
        Task {
            try? await Task.sleep(for: Self.lastWord)
            guard talk?.number == number else { return }
            await microphone?.stopped()
            guard talk?.number == number else { return }
            if let following { following.end() } else { does(["does": "stop"]) }
        }
    }

    func leave(_ draft: String) {
        if talks(in: draft) { stop() }
    }

    func send(_ draft: String, _ sends: @escaping () -> Void) {
        guard talks(in: draft) else { return sends() }
        talk?.sends = sends
        stop()
    }

    func keep(_ draft: String) {
        guard talks(in: draft) else { return }
        talk?.sends = nil
        stop()
    }

    func throwAway() {
        if talk?.written != nil { write("") }
        giveUp()
    }

    func hear(model said: [String: Any]) {
        let before = used
        engines = (said["engines"] as? [[String: Any]] ?? []).compactMap(Listed.init)
        used = (said["used"] as? String).flatMap(Engine.init)
        offered = (said["offers"] as? String).flatMap(Engine.init)
        summary = said["summary"] as? String ?? ""
        wantsApple = said["gets_apple"] as? Bool ?? false
        getApple()
        if used != before { warmUp() }
        neuralFolder = (said["neural_folder"] as? String).map { URL(fileURLWithPath: $0) }
        loadsNeural = used == .nemotronNeural || said["loads_neural"] as? Bool ?? false
        keepNeural(wanted: loadsNeural)
    }

    func hear(_ said: [String: Any]) {
        guard let talk, said["talk"] as? Int == talk.number else { return }
        if let level = said["level"] as? Double {
            if !talk.isOver { levels = levels.dropFirst() + [level] }
        } else if let took = said["loaded_ms"] as? Int {
            Timings.loaded(.nemotron, in: .milliseconds(took))
        } else if let soFar = said["so_far"] as? String {
            write(soFar)
        } else if let text = said["text"] as? String {
            let ended = talk.ended ?? .now
            Timings.wrote(talk.engine, in: .now - ended, of: ended - talk.began)
            if !text.isEmpty || talk.written != nil { write(text) }
            finish()
            if text.isEmpty { does(["does": "no_words", "listener": talk.engine.rawValue]) }
            let hasWhatToSend = talk.sendsOnlyWords ? !text.isEmpty : gateway?.isEmpty(talk.draft) == false
            if hasWhatToSend { talk.sends?() }
        } else if let why = said["failed"] as? String {
            trouble = why
            finish()
        }
    }

    private func listen(in draft: String, isHeld: Bool) {
        guard talk == nil, let microphone, let gateway, let phone else { return }
        talks += 1
        let number = talks
        self.isHeld = isHeld
        levels = Self.silence
        let typed = gateway.drafts[draft, default: ""]
        let selected = Cursor.selected(in: typed)
        talk = Talk(number: number, draft: draft, engine: used ?? .off, selected: selected)
        cursor = Spot(draft: draft, at: selected?.upperBound ?? typed.utf8.count)
        UIApplication.shared.isIdleTimerDisabled = true
        if let words = PretendTalk.says {
            following = PretendTalk(words) { said in self.hear(said.merging(["talk": number]) { $1 }) }
            return
        }
        let hears: Microphone.Hears
        if let listening = listening(number) {
            hears = { listening.pickUp($0) }
        } else {
            does(["does": "start", "talk": number])
            let hearer = Hearer(phone: phone)
            hears = { hearer.pickUp($0) }
        }
        microphone.start(hears: hears) { [weak self] why in
            Task { @MainActor in
                guard let self, self.talk?.number == number else { return }
                self.trouble = why
                self.giveUp()
            }
        }
    }

    private func listening(_ number: Int) -> (any Listening)? {
        let tell: @Sendable ([String: any Sendable]) -> Void = { said in
            Task { @MainActor in self.hear(said.merging(["talk": number]) { $1 }) }
        }
        let level: @Sendable (Double) -> Void = { level in tell(["level": level]) }
        let talk: any Listening
        if used == .apple, let listening = apple?.listen(level: level) {
            talk = listening
        } else if used == .nemotronNeural {
            keepNeural(wanted: true)
            guard let neural else { return nil }
            talk = NeuralTalk(neural, level: level)
        } else {
            return nil
        }
        following = talk
        Task {
            if used == .apple { await warmedUp() }
            do {
                let text = try await talk.follow { soFar in tell(["so_far": soFar]) }
                if talk.heardOnlySilence {
                    tell(["failed": "meh can't hear you. Another app or a call may be using the microphone."])
                } else {
                    tell(["text": text])
                }
            } catch {
                tell(["failed": "Couldn't turn speech into text: \(error.localizedDescription)"])
            }
        }
        Task {
            try? await Task.sleep(for: Self.longest)
            if self.talk?.number == number { stop() }
        }
        return talk
    }

    @discardableResult
    private func end() -> Bool {
        guard let talk, !talk.isOver else { return false }
        self.talk?.ended = .now
        isHeld = false
        UIApplication.shared.isIdleTimerDisabled = false
        return true
    }

    private func finish() {
        end()
        microphone?.stop()
        talk = nil
        following = nil
    }

    private func giveUp() {
        guard talk != nil else { return }
        following?.throwAway()
        finish()
        does(["does": "cancel"])
    }

    private func write(_ said: String) {
        guard let talk, let gateway, let phone else { return }
        let typed = gateway.drafts[talk.draft, default: ""]
        let told = { (range: Range<Int>) in ["start": range.lowerBound, "end": range.upperBound] }
        var asked: [String: Any] = ["said": said, "field": typed]
        if let written = talk.written {
            asked["written"] = written
        } else if let selected = talk.selected {
            asked["selected"] = told(selected)
        }
        if let now = Cursor.selected(in: typed) { asked["cursor"] = told(now) }
        guard let asked = Self.json(asked) else { return }
        var wrote = ""
        withUnsafeMutablePointer(to: &wrote) { wrote in
            meh_phone_write(
                phone, asked,
                { context, said in
                    guard let context, let said else { return }
                    context.assumingMemoryBound(to: String.self).pointee = String(cString: said)
                }, wrote)
        }
        guard let wrote = (try? JSONSerialization.jsonObject(with: Data(wrote.utf8))) as? [String: Any],
            let field = wrote["field"] as? String
        else { return }
        self.talk?.written = wrote["written"]
        gateway.type(field, in: talk.draft)
        if let at = wrote["cursor"] as? Int { cursor = Spot(draft: talk.draft, at: at) }
    }

    private func does(_ what: [String: Any]) {
        guard let phone, let asked = Self.json(what) else { return }
        meh_phone_speech(phone, asked)
    }

    private static func json(_ what: [String: Any]) -> String? {
        (try? JSONSerialization.data(withJSONObject: what)).map { String(decoding: $0, as: UTF8.self) }
    }
}

@MainActor
private enum Cursor {
    static func selected(in text: String) -> Range<Int>? {
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(
            \.windows)
        guard let field = windows.lazy.compactMap({ typed(in: $0) }).first, field.text == text,
            let range = Range(field.selectedRange, in: text)
        else { return nil }
        let at = { text.utf8.distance(from: text.startIndex, to: $0) }
        return at(range.lowerBound)..<at(range.upperBound)
    }

    private static func typed(in view: UIView) -> UITextView? {
        if let field = view as? UITextView, field.isFirstResponder { return field }
        return view.subviews.lazy.compactMap { typed(in: $0) }.first
    }
}
