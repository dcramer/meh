import XCTest

@MainActor
final class NotificationTests: PhoneTests {
    private static let unsent = "Your answer hasn’t been sent yet. Open meh to send it."
    private let home = Phone.system

    override func tearDown() async throws {
        pressHome()
    }

    func testTappingOneShowsItsThread() {
        let asks = "Fix what add gets wrong"
        let phone = startOneThatAsks(asks)
        goHome(from: phone)
        waitForNotification(asks).tap()
        phone.isInFront()
        phone.shown(phone.page(saying: "fix it in place, since"), "the thread that asks")
        phone.shoot("opened-from-a-notification")
    }

    func testOneIsGoneOnceItsThreadIsAnswered() {
        let asks = "Fix add, then clear this"
        let phone = startOneThatAsks(asks)
        goHome(from: phone)
        waitForNotification(asks)
        openNotificationCenter()
        waitForNotification(asks)
        phone.app.activate()
        phone.see(phone.page(saying: "Fix it in place"), "the choice").tap()
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        goHome(from: phone)
        openNotificationCenter()
        XCTAssertFalse(Phone.mayCome(notification(asks)), "what was answered isn't in Notification Center")
    }

    func testAChoiceOnOneAnswersTheQuestion() throws {
        try XCTSkipIf(Phone.isPad, "holding a banner in an iPad's simulator doesn't open it")
        let words = "Fix add from a notification"
        let phone = startOneThatAsks(words)
        goHome(from: phone)
        choose("Fix it in place", on: waitForNotification(words), of: phone)
        phone.app.activate()
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        phone.shoot("answered-on-a-notification")
    }

    func testAnAnswerThatCantBeSentSaysSoAndIsSentOnceTheGatewayIsBack() throws {
        let words = "Fix add without a network"
        let (phone, unsent) = try answerWithoutTheGateway(words)
        XCTAssertTrue(unsent.label.contains(words), "it has the thread's title: \(unsent.label)")
        phone.shoot("answer-not-sent", of: home)
        unsent.tap()
        phone.isInFront()
        phone.shown(phone.page(saying: "Nothing has changed yet"), "the thread that asks")
        phone.shoot("answer-not-sent-opened")
        Phone.gateway(isPaused: false)
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        phone.shoot("answer-sent-once-back")
    }

    func testOneAboutAnUnsentAnswerIsGoneOnceItsSent() throws {
        let (phone, _) = try answerWithoutTheGateway("Fix add once it's back")
        phone.app.activate()
        Phone.gateway(isPaused: false)
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        goHome(from: phone)
        openNotificationCenter()
        XCTAssertFalse(Phone.mayCome(notification(Self.unsent)), "what was sent isn't in Notification Center")
        phone.shoot("answer-sent-notification-gone", of: home)
    }

    func testAChoiceOnOneOfALockedPhoneOpensItAndAnswersOnceItsYou() throws {
        try XCTSkipIf(Phone.isPad, "holding a banner in an iPad's simulator doesn't open it")
        let words = "Fix add once it's me"
        let phone = startOneThatAsks(words, on: Phone(paired: true, home: UUID().uuidString, owner: "you", sees: "Use Face ID"))
        goHome(from: phone)
        hold(waitForNotification(words), for: "Fix it in place", of: phone).tap()
        phone.isInFront()
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        phone.shoot("answered-on-a-locked-phone")
    }

    func testARowOffersWhatItCanDoWhenSwipedOrHeld() {
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look)
            Phone.letItNotify()
            phone.see(phone.bell, "the bell").tap()
            if !phone.hasColumns { phone.shown(phone.named("Threads"), "the button back to the threads on inbox") }
            let row = phone.app.collectionViews.buttons["Deploy the docs"].firstMatch
            let read = phone.app.buttons["Mark as read"].firstMatch
            phone.see(row, "what failed").swipeLeft(velocity: .slow)
            phone.see(read, "what a swipe offers")
            phone.shoot("row-swiped-\(look)")
            read.tap()
            phone.gone(read, "what the swipe offered")
            phone.see(row, "what failed, read").press(forDuration: 1)
            let unread = phone.see(phone.app.buttons["Mark as unread"].firstMatch, "what holding it offers")
            phone.shoot("row-held-\(look)")
            unread.tap()
            Phone.comes(NSPredicate(format: "label CONTAINS 'unread'"), of: row, "the row isn't unread again")
        }
    }

    func testWhatComesWhileAPanelHidesTheConversationStaysUnread() {
        if Phone.isPad { XCUIDevice.shared.orientation = .landscapeLeft }
        var phone = Phone(paired: true)
        Phone.letItNotify()
        phone.tap("New thread")
        let sign = String(Int.random(in: 1000...9999))
        phone.send("background until \(sign)")
        phone.tap("Overview")
        phone.shown(phone.named("Files"), "the panel")
        if Phone.isPad {
            phone.tap("Expand")
            phone.shown(phone.named("Split"), "the panel, over the conversation")
        }
        XCTAssertTrue(FileManager.default.createFile(atPath: Phone.homes.appendingPathComponent(sign).path, contents: nil))
        if !Phone.isPad {
            phone.see(phone.page(saying: "All the tests pass"), "what it said under the panel")
            phone.shoot("said-under-a-panel")
            phone = Phone(paired: true)
        }
        let unread = NSPredicate(format: "identifier BEGINSWITH 'Background until' AND label CONTAINS 'unread'")
        let row = phone.app.buttons.matching(unread).firstMatch
        phone.see(row, "its row, unread")
        phone.shoot("unread-after-a-panel")
        guard Phone.isPad else { return }
        phone.tap("Split")
        Phone.comes(NSPredicate(format: "exists == false"), of: row, "it's still unread once the conversation is back")
    }

    private func answerWithoutTheGateway(_ words: String) throws -> (phone: Phone, unsent: XCUIElement) {
        try XCTSkipIf(Phone.isPad, "holding a banner in an iPad's simulator doesn't open it")
        let phone = startOneThatAsks(words)
        goHome(from: phone)
        let asks = waitForNotification(words)
        addTeardownBlock { @MainActor in Phone.gateway(isPaused: false) }
        Phone.gateway(isPaused: true)
        choose("Fix it in place", on: asks, of: phone)
        return (phone, waitForNotification(Self.unsent))
    }

    private func choose(_ words: String, on notification: XCUIElement, of phone: Phone) {
        hold(notification, for: words, of: phone).tap()
        XCTAssertNotEqual(phone.app.state, .runningForeground, "answering doesn't open the app")
    }

    private func hold(_ notification: XCUIElement, for words: String, of phone: Phone) -> XCUIElement {
        notification.press(forDuration: 1.5)
        let choice = phone.see(home.buttons[words].firstMatch, "\(words) on the notification")
        phone.shoot("choices-on-a-notification", of: home)
        return choice
    }

    private func notification(_ words: String) -> XCUIElement {
        let its = NSPredicate(format: "identifier == 'ShortLook.Platter.Content.Seamless' AND label CONTAINS %@", words)
        return home.buttons.matching(its).firstMatch
    }

    private func startOneThatAsks(_ words: String, on given: Phone? = nil) -> Phone {
        let phone = given ?? Phone(paired: true)
        if given != nil { phone.tap("Use Face ID") }
        Phone.letItNotify()
        phone.tap("New thread")
        phone.send(words)
        return phone
    }

    @discardableResult
    private func waitForNotification(_ words: String) -> XCUIElement {
        let its = notification(words)
        Phone.comes(NSPredicate(format: "exists == true"), of: its, "never saw the notification \(words)")
        return its
    }

    private func pressHome() {
        if XCUIDevice.shared.hinge == nil { XCUIDevice.shared.press(.home) } else { home.activate() }
    }

    private func goHome(from phone: Phone) {
        pressHome()
        Phone.comes("the app never left the screen") { phone.app.state != .runningForeground }
    }

    private func openNotificationCenter() {
        let top = home.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.001))
        top.press(forDuration: 0.05, thenDragTo: home.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.8)))
    }
}
