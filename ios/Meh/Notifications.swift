import Observation
import SwiftUI
import UserNotifications

@MainActor
@Observable
final class Notifications: NSObject, @preconcurrency UNUserNotificationCenterDelegate {
    static let shared = Notifications()
    var wanted: Place?
    var wantedSignIn: String?
    var isDenied = false
    @ObservationIgnored private weak var gateway: Gateway?
    @ObservationIgnored private var asked = false
    @ObservationIgnored private var kinds: [String: (at: Date, choices: [String])] = [:]
    @ObservationIgnored private var opensToAnswer = true
    @ObservationIgnored private var reconciling: Task<Void, Never>?

    func start(gateway: Gateway) {
        self.gateway = gateway
        watch(gateway)
        Task { await offerAnswers() }
    }

    private func watch(_ gateway: Gateway) {
        gateway.alerted = { [weak self] alert in self?.post(alert) }
        gateway.signInAlerted = { [weak self] to, title in self?.post(signIn: to, title: title) }
        gateway.deviceAlerted = { [weak self] device, title, text in
            self?.post(device: device, title: title, text: text)
        }
        withObservationTracking {
            _ = gateway.waiting
            _ = gateway.standing
            _ = gateway.unread
            _ = gateway.signIns
            _ = gateway.lock.isOffered
            _ = gateway.lock.mayBeOn
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                self?.badge()
                self?.takeAwayRead()
                self?.followLock()
                self?.watch(gateway)
            }
        }
    }

    func clearAll() {
        wanted = nil
        wantedSignIn = nil
        let center = UNUserNotificationCenter.current()
        center.removeAllDeliveredNotifications()
        center.setBadgeCount(0)
    }

    private func badge() {
        guard let gateway else { return }
        if gateway.isShutOut {
            UNUserNotificationCenter.current().setBadgeCount(0)
            return
        }
        let isPretend = Shot.asked != nil || Drive.folder != nil || Gateway.scenario != nil
        if gateway.standing == .online, !gateway.lock.isOffered, !asked, !isPretend {
            asked = true
            UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { @Sendable [weak self] _, _ in
                Task { @MainActor [weak self] in self?.sayIfAllowed() }
            }
        }
        UNUserNotificationCenter.current().setBadgeCount(gateway.needsYou.count)
    }

    func sayIfAllowed() {
        UNUserNotificationCenter.current().getNotificationSettings { @Sendable [weak self] settings in
            let isAllowed = [.authorized, .provisional, .ephemeral].contains(settings.authorizationStatus)
            let isDenied = settings.authorizationStatus == .denied
            Task { @MainActor [weak self] in
                self?.isDenied = isDenied
                self?.gateway?.tell(["ask": "may_notify", "on": isAllowed])
                PushRegistration.shared.authorizationChanged(isAllowed)
            }
        }
    }

    private func followLock() {
        guard let gateway, gateway.lock.mayBeOn != opensToAnswer else { return }
        opensToAnswer = gateway.lock.mayBeOn
        Task { await offerAnswers() }
    }

    private func offerAnswers() async {
        for one in await UNUserNotificationCenter.current().deliveredNotifications() {
            let content = one.request.content
            let kind = content.categoryIdentifier
            guard !kind.isEmpty, one.date > kinds[kind]?.at ?? .distantPast else { continue }
            kinds[kind] = (at: one.date, choices: content.userInfo["choices"] as? [String] ?? [])
        }
        guard !kinds.isEmpty else { return }
        let all = kinds.map { kind, asked in
            PushCategories.question(identifier: kind, choices: asked.choices, opensToAnswer: opensToAnswer)
        }
        UNUserNotificationCenter.current().setNotificationCategories(Set(all))
    }

    func takeAwayRead() {
        reconciling?.cancel()
        reconciling = Task { @MainActor [weak self] in
            guard let self, let gateway = self.gateway, gateway.hasView else { return }
            let delivered = await UNUserNotificationCenter.current().deliveredNotifications()
            guard !Task.isCancelled, let gateway = self.gateway, gateway.hasView else { return }
            let unread = Set(gateway.unread.map(\.thread))
            let signIns = Set(gateway.signIns)
            let markedDevices = Set(gateway.devices.filter { $0.mark != nil }.map(\.id))
            let read = delivered.map(\.request).filter { request in
                if let to = request.content.userInfo["sign_in"] as? String { return !signIns.contains(to) }
                if let device = request.content.userInfo["device"] as? String {
                    return !markedDevices.contains(device)
                }
                guard let threads = request.content.userInfo["threads"] as? [String] else { return false }
                return unread.isDisjoint(with: threads)
            }
            if !read.isEmpty {
                UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: read.map(\.identifier))
            }
        }
    }

    private func post(signIn to: String, title: String) {
        guard UIApplication.shared.applicationState != .active else { return }
        reconciling?.cancel()
        let content = UNMutableNotificationContent()
        content.title = title
        content.userInfo = ["sign_in": to]
        content.sound = .default
        UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: "sign-in \(to)", content: content, trigger: nil))
    }

    private func post(device: String, title: String, text: String) {
        guard UIApplication.shared.applicationState != .active else { return }
        reconciling?.cancel()
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = text
        content.userInfo = ["device": device]
        content.sound = .default
        UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: "device \(device) \(title.hashValue)", content: content, trigger: nil))
    }

    private func post(unsentAnswerIn thread: String, title: String) async {
        guard UIApplication.shared.applicationState != .active else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = "Your answer hasn’t been sent yet. Open meh to send it."
        content.threadIdentifier = thread
        content.userInfo = ["threads": [thread]]
        content.sound = .default
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: "unsent answer \(thread)", content: content, trigger: nil))
    }

    private func post(_ alert: Alert) {
        guard let thread = alert.threads.first else { return }
        let isOpen = alert.threads.count == 1 && gateway?.open == thread
        guard UIApplication.shared.applicationState != .active || !isOpen else { return }
        reconciling?.cancel()
        let center = UNUserNotificationCenter.current()
        let content = UNMutableNotificationContent()
        content.title = alert.title ?? "meh"
        content.body = alert.text
        content.threadIdentifier = thread
        content.userInfo = ["threads": alert.threads]
        content.sound = .default
        if let question = alert.question {
            let kind = "question-\(thread)"
            kinds[kind] = (at: .now, choices: alert.choices)
            content.categoryIdentifier = kind
            content.userInfo["choices"] = alert.choices
            content.userInfo["question"] = question
        }
        let id = "\(thread) \(alert.why) \(alert.text.hashValue)"
        let request = UNNotificationRequest(identifier: id, content: content, trigger: nil)
        Task {
            await offerAnswers()
            try? await center.add(request)
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        guard let gateway, !gateway.isShutOut else { return }
        let info = response.notification.request.content.userInfo
        if let to = info["sign_in"] as? String {
            wantedSignIn = to
            return
        }
        if info["device"] is String {
            wanted = .notifications
            return
        }
        guard let threads = info["threads"] as? [String], let thread = threads.first else { return }
        let choices = info["choices"] as? [String] ?? []
        let question = info["question"] as? String
        let action = response.actionIdentifier
        let typed = (response as? UNTextInputNotificationResponse)?.userText
        var answer: String?
        if action == PushCategories.ownWords { answer = typed }
        if action.hasPrefix("choice "), let at = Int(action.dropFirst("choice ".count)), at < choices.count {
            answer = choices[at]
        }
        if let question, let answer, !answer.isEmpty {
            if gateway.lock.mayBeOn { wanted = .thread(thread) }
            guard await gateway.lock.opens() else { return }
            guard !gateway.isShutOut else { return }
            let inBack = UIApplication.shared.applicationState == .background
            if inBack { gateway.awake.stays(for: gateway) }
            let left = UIApplication.shared.backgroundTimeRemaining
            let limit = inBack && left.isFinite ? min(15, max(5, left - 5)) : 15
            let ask = ["ask": "answer", "thread": thread, "question": question, "text": answer]
            do {
                _ = try await gateway.ask(ask, within: .seconds(limit))
            } catch is CancellationError {
                await post(unsentAnswerIn: thread, title: response.notification.request.content.title)
            } catch {}
        } else {
            gateway.chose(threads.count == 1 ? thread : nil)
            wanted = threads.count == 1 ? .thread(thread) : .notifications
        }
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        guard gateway?.isShutOut != true else { return [] }
        return [.banner, .sound]
    }
}
