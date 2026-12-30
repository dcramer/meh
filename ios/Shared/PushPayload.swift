import Foundation
import UserNotifications

struct PushAlertPayload: Codable, Sendable {
    let thread: String
    let title: String?
    let text: String
    let threads: [String]?
    let question: String?
    let choices: [String]?
    let badge: Int?
    let signIn: String?
    let device: String?
}

enum PushCategories {
    static let ownWords = "own words"

    static func question(identifier: String, choices: [String], opensToAnswer: Bool) -> UNNotificationCategory {
        let options: UNNotificationActionOptions = opensToAnswer
            ? [.authenticationRequired, .foreground]
            : .authenticationRequired
        var actions: [UNNotificationAction] = choices.prefix(3).enumerated().map { at, choice in
            UNNotificationAction(identifier: "choice \(at)", title: choice, options: options)
        }
        actions.append(
            UNTextInputNotificationAction(
                identifier: ownWords,
                title: "Answer in your own words",
                options: options,
                textInputButtonTitle: "Answer",
                textInputPlaceholder: "Your answer"
            )
        )
        return UNNotificationCategory(
            identifier: identifier,
            actions: actions,
            intentIdentifiers: [],
            hiddenPreviewsBodyPlaceholder: "A thread needs you",
            options: [.hiddenPreviewsShowTitle]
        )
    }
}
