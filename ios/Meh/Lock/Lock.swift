import Observation
import UIKit

@MainActor
@Observable
final class Lock {
    private(set) var way = Owner.way()
    private(set) var isOn = false
    private(set) var isChecking = false
    private(set) var hasOpened = false
    var trouble: String?
    private var isLocked = false
    private var isAway = false
    private var isUnasked = false
    private var isKnown = false
    @ObservationIgnored private var checksBySelf = false
    @ObservationIgnored private var waiting: [CheckedContinuation<Bool, Never>] = []
    @ObservationIgnored private weak var gateway: Gateway?

    var isUp: Bool { isOn && (isLocked || isAway) }
    var isOffered: Bool { isUnasked && way != nil }
    var canChange: Bool { isOn || way != nil }
    var mayBeOn: Bool { !isKnown || isOn }
    private var isOpen: Bool { isKnown && !isUp }
    var name: String { (way ?? .passcode).name }

    func start(gateway: Gateway) {
        self.gateway = gateway
        NotificationCenter.default.addObserver(
            forName: UIApplication.protectedDataWillBecomeUnavailableNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.gateway?.tell(["ask": "lock"]) }
        }
    }

    func hear(_ said: [String: Any]) {
        let wasLocked = isLocked
        isOn = said["is_on"] as? Bool ?? false
        isLocked = said["is_locked"] as? Bool ?? false
        isUnasked = said["is_unasked"] as? Bool ?? false
        if isLocked, !wasLocked { checksBySelf = true }
        isKnown = true
        PushStore.saveLock(isOn: isOn)
        settle()
    }

    func leaves() {
        isAway = true
        checksBySelf = true
        answer(false)
    }

    func isBack() async {
        guard let gateway else { return }
        _ = try? await gateway.ask(["ask": "in_front"])
        guard UIApplication.shared.applicationState == .active || Shot.asked != nil else { return }
        isAway = false
        if !isChecking { way = Owner.way() }
        settle()
        if isLocked, checksBySelf { await open() }
    }

    func open() async {
        guard isLocked, !isChecking else { return }
        checksBySelf = false
        switch await check(to: "Open meh") {
        case .you, .noPasscode: _ = try? await gateway?.ask(["ask": "unlock"])
        case .someoneElse: answer(false)
        }
    }

    func choose(_ on: Bool) async {
        guard !isChecking else { return }
        trouble = nil
        guard await check(to: on ? "Lock meh" : "Stop locking meh") == .you else { return }
        await keep(on)
    }

    func decline() async {
        trouble = nil
        await keep(false)
    }

    func opens() async -> Bool {
        if isOpen { return true }
        checksBySelf = true
        if !isAway, UIApplication.shared.applicationState == .active { Task { await open() } }
        return await withCheckedContinuation { waiting.append($0) }
    }

    private func keep(_ on: Bool) async {
        do {
            try await gateway?.ask(["ask": "choose_lock", "on": on])
        } catch {
            trouble = error.localizedDescription
        }
    }

    private func check(to why: String) async -> Owner.Found {
        isChecking = true
        defer { isChecking = false }
        return await Owner.check(to: why)
    }

    private func settle() {
        guard isOpen else { return }
        hasOpened = true
        answer(true)
    }

    private func answer(_ isYou: Bool) {
        let asked = waiting
        waiting = []
        for one in asked { one.resume(returning: isYou) }
    }
}
