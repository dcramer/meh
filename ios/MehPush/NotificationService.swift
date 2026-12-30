import Foundation
import UserNotifications

private struct Delivery: @unchecked Sendable {
    let content: UNMutableNotificationContent
    let finish: (UNNotificationContent) -> Void
}

final class NotificationService: UNNotificationServiceExtension {
    private var contentHandler: ((UNNotificationContent) -> Void)?
    private var bestAttemptContent: UNMutableNotificationContent?

    override func didReceive(
        _ request: UNNotificationRequest,
        withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
    ) {
        self.contentHandler = contentHandler
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else {
            contentHandler(request.content)
            return
        }
        self.bestAttemptContent = content

        guard let sealed = content.userInfo["sealed"] as? String,
              !sealed.isEmpty,
              let secret = PushStore.loadSecret(),
              let gatewayKey = PushStore.loadGatewayKey(),
              let plain = PushCrypto.open(sealed: sealed, secret: secret, gateway: gatewayKey)
        else {
            contentHandler(content)
            return
        }

        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        guard let alert = try? decoder.decode(PushAlertPayload.self, from: plain) else {
            contentHandler(content)
            return
        }

        content.title = alert.title ?? "meh"
        content.body = alert.text
        content.sound = .default
        if let badge = alert.badge {
            content.badge = NSNumber(value: badge)
        }
        if let signIn = alert.signIn {
            content.userInfo = ["sign_in": signIn]
            contentHandler(content)
            return
        }
        if let device = alert.device {
            content.userInfo = ["device": device]
            contentHandler(content)
            return
        }

        let threads = (alert.threads?.isEmpty == false ? alert.threads : nil) ?? [alert.thread]
        content.threadIdentifier = alert.thread
        var info: [AnyHashable: Any] = ["threads": threads]
        if let question = alert.question {
            let choices = alert.choices ?? []
            let categoryID = "question-\(alert.thread)"
            info["choices"] = choices
            info["question"] = question
            content.categoryIdentifier = categoryID
            content.userInfo = info
            let delivery = Delivery(content: content, finish: contentHandler)
            UNUserNotificationCenter.current().getNotificationCategories { existing in
                let category = PushCategories.question(
                    identifier: categoryID, choices: choices, opensToAnswer: PushStore.lockMayBeOn)
                var merged = existing.filter { $0.identifier != categoryID }
                merged.insert(category)
                UNUserNotificationCenter.current().setNotificationCategories(merged)
                delivery.finish(delivery.content)
            }
            return
        }

        content.userInfo = info
        contentHandler(content)
    }

    override func serviceExtensionTimeWillExpire() {
        if let contentHandler, let bestAttemptContent {
            contentHandler(bestAttemptContent)
        }
    }
}
