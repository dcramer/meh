import Observation
import SwiftUI
import UserNotifications

@MainActor
@Observable
final class Notifications: NSObject, UNUserNotificationCenterDelegate {
    static let shared = Notifications()
    var wanted: String?
    @ObservationIgnored private weak var gateway: Gateway?
    @ObservationIgnored private var asked = false
    @ObservationIgnored private var kinds: [String: UNNotificationCategory] = [:]

    private static let own = "own words"

    func watch(_ gateway: Gateway) {
        self.gateway = gateway
        gateway.alerted = { [weak self] alert in self?.post(alert) }
        withObservationTracking {
            _ = gateway.waiting
            _ = gateway.standing
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                self?.badge()
                self?.watch(gateway)
            }
        }
    }

    private func badge() {
        guard let gateway else { return }
        if gateway.standing == .online, !asked, Shot.asked == nil, Drive.folder == nil {
            asked = true
            UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
        }
        UNUserNotificationCenter.current().setBadgeCount(gateway.needsYou.count)
    }

    private func post(_ alert: Alert) {
        guard UIApplication.shared.applicationState != .active || gateway?.open != alert.thread else { return }
        let center = UNUserNotificationCenter.current()
        let content = UNMutableNotificationContent()
        content.title = alert.title ?? "meh"
        content.body = alert.text
        content.threadIdentifier = alert.thread
        content.userInfo = ["thread": alert.thread]
        content.sound = .default
        if alert.why == "needs_you" {
            let kind = "question-\(alert.thread)"
            var actions: [UNNotificationAction] = alert.choices.prefix(3).enumerated().map { at, choice in
                UNNotificationAction(identifier: "choice \(at)", title: choice, options: [])
            }
            actions.append(
                UNTextInputNotificationAction(
                    identifier: Self.own, title: "Answer in your own words", options: [],
                    textInputButtonTitle: "Answer", textInputPlaceholder: "Your answer"))
            kinds[kind] = UNNotificationCategory(
                identifier: kind, actions: actions, intentIdentifiers: [],
                hiddenPreviewsBodyPlaceholder: "A thread needs you", options: [.hiddenPreviewsShowTitle])
            center.setNotificationCategories(Set(kinds.values))
            content.categoryIdentifier = kind
            content.userInfo["choices"] = alert.choices
            content.userInfo["question"] = alert.question
        }
        let id = "\(alert.thread) \(alert.why) \(alert.text.hashValue)"
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        let info = response.notification.request.content.userInfo
        guard let thread = info["thread"] as? String else { return }
        let choices = info["choices"] as? [String] ?? []
        let question = info["question"] as? String
        let action = response.actionIdentifier
        let typed = (response as? UNTextInputNotificationResponse)?.userText
        await MainActor.run {
            var answer: String?
            if action == Self.own { answer = typed }
            if action.hasPrefix("choice "), let at = Int(action.dropFirst("choice ".count)), at < choices.count {
                answer = choices[at]
            }
            if let answer, !answer.isEmpty {
                var ask: [String: Any] = ["ask": "answer", "thread": thread, "text": answer]
                ask["question"] = question
                gateway?.tell(ask)
            } else {
                wanted = thread
            }
        }
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }
}
