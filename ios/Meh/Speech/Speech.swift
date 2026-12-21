import AVFAudio
import MehPhone
import Network
import Observation
import Speech
import UIKit

@MainActor
@Observable
final class Speech {
    enum Engine: String {
        case apple
        case nemotron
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
        let selected: Range<Int>?
        var written: Any?
        var isOver = false
        var sends: (() -> Void)?
        var sendsOnlyWords = false
    }

    var model: Model { PretendTalk.says != nil ? .here : engine == .apple ? apples : ours }
    var progress: Int? {
        if case .getting(let percent) = model { percent } else { nil }
    }
    var engine: Engine { apple == nil ? .nemotron : picked }
    var canPick: Bool { apple != nil }
    private var apple: AppleModel?
    private var picked =
        UserDefaults.standard.string(forKey: "listener").flatMap(Engine.init) ?? .apple
    private var apples = Model.off
    private var ours = Model.off
    private(set) var size = ""
    private(set) var talk: Talk?
    private(set) var cursor: Spot?
    private(set) var levels = Speech.silence
    private(set) var networkCosts = false
    var trouble: String?

    @ObservationIgnored private weak var gateway: Gateway?
    @ObservationIgnored private var phone: OpaquePointer?
    @ObservationIgnored private var microphone: Microphone?
    @ObservationIgnored private var following: (any Following)?
    @ObservationIgnored private var getsApple: Task<Void, Never>?
    @ObservationIgnored private var isHeld = false
    @ObservationIgnored private var talks = 0
    @ObservationIgnored private let network = NWPathMonitor()

    static let silence = [Double](repeating: 0, count: 23)
    private static let aTap: TimeInterval = 0.7
    private static let longest = Duration.seconds(5 * 60)
    private static let lastWord = Duration.milliseconds(200)

    func start(phone: OpaquePointer?, gateway: Gateway) {
        guard let phone else { return }
        self.phone = phone
        self.gateway = gateway
        microphone = Microphone()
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
            Task { await SpeechModels.endRetention() }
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

    func pick(_ engine: Engine) {
        stop()
        picked = engine
        UserDefaults.standard.set(engine.rawValue, forKey: "listener")
        dropHalfADownload()
        warmUp()
    }

    private func findApple() async {
        guard let found = await AppleModel.find() else { return }
        apples = await found.isHere() ? .here : .off
        apple = found
        dropHalfADownload()
        warmUp()
    }

    private func dropHalfADownload() {
        guard engine == .apple else { return }
        switch ours {
        case .waits, .getting: does(["does": "remove"])
        case .off, .here, .failed: break
        }
    }

    private func warmUp() {
        guard engine == .apple, apples == .here, let apple else { return }
        Task { await apple.warmUp() }
    }

    private func getApple() {
        guard let apple, getsApple == nil else { return }
        apples = .getting(0)
        getsApple = Task {
            do {
                try await apple.get { percent in
                    Task { @MainActor in
                        if case .getting = self.apples { self.apples = .getting(percent) }
                    }
                }
                apples = .here
                warmUp()
            } catch {
                apples = Task.isCancelled ? .off : .failed(error.localizedDescription)
            }
            getsApple = nil
        }
    }

    func download(anyway: Bool = false) {
        guard engine == .nemotron else { return getApple() }
        does(["does": "download", "anyway": anyway])
    }

    func remove() {
        giveUp()
        guard engine == .nemotron else { return getsApple?.cancel() ?? () }
        does(["does": "remove"])
    }

    func front() {
        does(["does": "front"])
        warmUp()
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
        size = said["size"] as? String ?? ""
        switch said["state"] as? String {
        case "waits": ours = .waits
        case "getting": ours = .getting(said["percent"] as? Int ?? 0)
        case "here": ours = .here
        case "failed": ours = .failed(said["why"] as? String ?? "")
        default: ours = .off
        }
        dropHalfADownload()
    }

    func hear(_ said: [String: Any]) {
        guard let talk, said["talk"] as? Int == talk.number else { return }
        if let level = said["level"] as? Double {
            if !talk.isOver { levels = levels.dropFirst() + [level] }
        } else if let soFar = said["so_far"] as? String {
            write(soFar)
        } else if let text = said["text"] as? String {
            if !text.isEmpty || talk.written != nil { write(text) }
            finish()
            if text.isEmpty { does(["does": "no_words", "listener": engine.rawValue]) }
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
        talk = Talk(number: number, draft: draft, selected: selected)
        cursor = Spot(draft: draft, at: selected?.upperBound ?? typed.utf8.count)
        UIApplication.shared.isIdleTimerDisabled = true
        if let words = PretendTalk.says {
            following = PretendTalk(words) { said in self.hear(said.merging(["talk": number]) { $1 }) }
            return
        }
        let hears: Microphone.Hears
        if engine == .apple, let apple {
            let appleTalk = listen(with: apple, number)
            hears = { appleTalk.pickUp($0) }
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

    private func listen(with apple: AppleModel, _ number: Int) -> AppleTalk {
        let tell: @Sendable ([String: any Sendable]) -> Void = { said in
            Task { @MainActor in self.hear(said.merging(["talk": number]) { $1 }) }
        }
        let talk = AppleTalk(apple) { level in tell(["level": level]) }
        following = talk
        Task {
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
        self.talk?.isOver = true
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
        guard let talk, let gateway else { return }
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
                asked,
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
