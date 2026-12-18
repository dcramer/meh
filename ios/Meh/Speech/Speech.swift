import AVFAudio
import MehPhone
import Network
import Observation
import UIKit

@MainActor
@Observable
final class Speech {
    enum Model: Equatable {
        case off
        case waits
        case getting(Int)
        case here
        case failed(String)
    }

    struct Talk {
        let number: Int
        let draft: String
        let selected: Range<Int>?
        var written: Any?
        var isOver = false
    }

    private(set) var model = Model.off
    private(set) var size = ""
    private(set) var talk: Talk?
    private(set) var levels = Speech.silence
    private(set) var networkCosts = false
    var trouble: String?

    @ObservationIgnored private weak var gateway: Gateway?
    @ObservationIgnored private var phone: OpaquePointer?
    @ObservationIgnored private var microphone: Microphone?
    @ObservationIgnored private var heldSince: ContinuousClock.Instant?
    @ObservationIgnored private var talks = 0
    @ObservationIgnored private let network = NWPathMonitor()

    static let silence: [Double] = [0, 0, 0, 0]
    private static let aTap = Duration.milliseconds(300)
    private static let lastWord = Duration.milliseconds(200)

    func start(phone: OpaquePointer?, gateway: Gateway) {
        guard let phone else { return }
        self.phone = phone
        self.gateway = gateway
        microphone = Microphone(hearer: Hearer(phone: phone))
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
        watch(UIApplication.didReceiveMemoryWarningNotification) { speech, _ in speech.does(["does": "tight"]) }
        watch(AVAudioSession.mediaServicesWereResetNotification) { speech, _ in speech.stop() }
        watch(AVAudioSession.interruptionNotification) { speech, type in
            if type == AVAudioSession.InterruptionType.began.rawValue { speech.stop() }
        }
    }

    private func watch(_ name: Notification.Name, then act: @escaping @MainActor (Speech, UInt?) -> Void) {
        NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
            let type = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
            MainActor.assumeIsolated {
                if let self { act(self, type) }
            }
        }
    }

    func download(anyway: Bool = false) { does(["does": "download", "anyway": anyway]) }

    func remove() {
        giveUp()
        does(["does": "remove"])
    }

    func front() { does(["does": "front"]) }

    func back() {
        end()
        microphone?.stop()
        does(["does": "back"])
    }

    func talks(in draft: String) -> Bool { talk?.draft == draft }

    func press(in draft: String) {
        if talk != nil { return stop() }
        guard model == .here else { return }
        trouble = nil
        guard Microphone.pretended == nil else { return listen(in: draft, isHeld: true) }
        switch AVAudioApplication.shared.recordPermission {
        case .granted: listen(in: draft, isHeld: true)
        case .undetermined:
            Task {
                if await AVAudioApplication.requestRecordPermission() { listen(in: draft, isHeld: false) }
            }
        default: trouble = "meh can't hear you. Check Microphone in Settings, under Privacy & Security."
        }
    }

    func letGo() {
        guard let since = heldSince else { return }
        heldSince = nil
        if ContinuousClock.now - since >= Self.aTap { stop() }
    }

    func stop() {
        guard let number = talk?.number, end() else { return }
        Task {
            try? await Task.sleep(for: Self.lastWord)
            guard talk?.number == number else { return }
            await microphone?.stopped()
            if talk?.number == number { does(["does": "stop"]) }
        }
    }

    func leave(_ draft: String) {
        if talks(in: draft) { stop() }
    }

    func throwAway() {
        if talk?.written != nil { write("") }
        giveUp()
    }

    func hear(model said: [String: Any]) {
        size = said["size"] as? String ?? ""
        switch said["state"] as? String {
        case "waits": model = .waits
        case "getting": model = .getting(said["percent"] as? Int ?? 0)
        case "here": model = .here
        case "failed": model = .failed(said["why"] as? String ?? "")
        default: model = .off
        }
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
        } else if let why = said["failed"] as? String {
            trouble = why
            finish()
        }
    }

    private func listen(in draft: String, isHeld: Bool) {
        guard talk == nil, let microphone, let gateway else { return }
        talks += 1
        let number = talks
        heldSince = isHeld ? .now : nil
        levels = Self.silence
        talk = Talk(number: number, draft: draft, selected: Cursor.selected(in: gateway.drafts[draft, default: ""]))
        UIApplication.shared.isIdleTimerDisabled = true
        does(["does": "start", "talk": number])
        microphone.start { [weak self] why in
            Task { @MainActor in
                guard let self, self.talk?.number == number else { return }
                self.trouble = why
                self.giveUp()
            }
        }
    }

    @discardableResult
    private func end() -> Bool {
        guard let talk, !talk.isOver else { return false }
        self.talk?.isOver = true
        heldSince = nil
        UIApplication.shared.isIdleTimerDisabled = false
        return true
    }

    private func finish() {
        end()
        microphone?.stop()
        talk = nil
    }

    private func giveUp() {
        guard talk != nil else { return }
        finish()
        does(["does": "cancel"])
    }

    private func write(_ said: String) {
        guard let talk, let gateway else { return }
        var asked: [String: Any] = ["said": said, "field": gateway.drafts[talk.draft, default: ""]]
        if let written = talk.written {
            asked["written"] = written
        } else if let selected = talk.selected {
            asked["selected"] = ["start": selected.lowerBound, "end": selected.upperBound]
        }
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
        let windows = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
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
