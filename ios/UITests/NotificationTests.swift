import XCTest

@MainActor
final class NotificationTests: XCTestCase {
    private let home = XCUIApplication(bundleIdentifier: "com.apple.springboard")

    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    override func tearDown() async throws {
        XCUIDevice.shared.press(.home)
    }

    func testTappingOneShowsItsThread() {
        let asks = "Fix what add gets wrong"
        let phone = startOneThatAsks(asks)
        goHome(from: phone)
        waitForNotification(asks).tap()
        XCTAssertTrue(phone.app.wait(for: .runningForeground, timeout: 20), "the app came to the front")
        phone.shown(phone.page(saying: "I can fix it in place"), "the thread that asks")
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
        XCTAssertFalse(notification(asks).waitForExistence(timeout: 3), "what was answered isn't in Notification Center")
    }

    func testAChoiceOnOneAnswersTheQuestion() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "holding a banner in an iPad's simulator doesn't open it")
        let words = "Fix add from a notification"
        let phone = startOneThatAsks(words)
        goHome(from: phone)
        choose("Fix it in place", on: waitForNotification(words), of: phone)
        phone.app.activate()
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        phone.shoot("answered-on-a-notification")
    }

    func testAChoiceOnOneOfALockedPhoneOpensItAndAnswersOnceItsYou() throws {
        try XCTSkipIf(UIDevice.current.userInterfaceIdiom == .pad, "holding a banner in an iPad's simulator doesn't open it")
        let words = "Fix add once it's me"
        let phone = startOneThatAsks(words, on: Phone(paired: true, home: UUID().uuidString, owner: "you", sees: "Use Face ID"))
        goHome(from: phone)
        hold(waitForNotification(words), for: "Fix it in place", of: phone).tap()
        XCTAssertTrue(phone.app.wait(for: .runningForeground, timeout: 20), "the app came to the front")
        phone.see(phone.page(saying: "adds now"), "the answer was taken")
        phone.shoot("answered-on-a-locked-phone")
    }

    func testARowOffersWhatItCanDoWhenSwipedOrHeld() {
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look)
            letItNotify()
            let bell = phone.app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'Notifications'")).firstMatch
            phone.see(bell, "the bell").tap()
            phone.tap("Show all")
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
            let its = NSPredicate(format: "label CONTAINS 'unread'")
            let isUnread = XCTNSPredicateExpectation(predicate: its, object: row)
            XCTAssertEqual(XCTWaiter.wait(for: [isUnread], timeout: 20), .completed, "the row is unread again")
        }
    }

    func testWhatComesWhileAPanelHidesTheConversationStaysUnread() {
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        if isPad { XCUIDevice.shared.orientation = .landscapeLeft }
        var phone = Phone(paired: true)
        letItNotify()
        phone.start("background short: run every test")
        phone.see(phone.page(saying: "The tests are running"), "that it goes on by itself")
        phone.tap("Changes and files")
        if isPad {
            phone.tap("Expand")
            phone.shown(phone.named("Split"), "the panel, over the conversation")
        } else {
            phone.see(phone.page(saying: "All the tests pass"), "what it said under the panel")
            phone.shoot("said-under-a-panel")
            phone = Phone(paired: true)
        }
        let unread = NSPredicate(format: "identifier BEGINSWITH 'Background short' AND label CONTAINS 'unread'")
        let row = phone.app.buttons.matching(unread).firstMatch
        phone.see(row, "its row, unread")
        phone.shoot("unread-after-a-panel")
        guard isPad else { return }
        phone.tap("Split")
        XCTAssertTrue(row.waitForNonExistence(timeout: 10), "it's read once the conversation is back")
    }

    private func choose(_ words: String, on notification: XCUIElement, of phone: Phone) {
        hold(notification, for: words, of: phone).tap()
        XCTAssertNotEqual(phone.app.state, .runningForeground, "answering doesn't open the app")
    }

    private func hold(_ notification: XCUIElement, for words: String, of phone: Phone) -> XCUIElement {
        notification.press(forDuration: 1.5)
        let choice = home.buttons[words].firstMatch
        XCTAssertTrue(choice.waitForExistence(timeout: 10), "never saw \(words) on the notification")
        phone.shoot("choices-on-a-notification", of: home)
        return choice
    }

    private func notification(_ words: String) -> XCUIElement {
        let its = NSPredicate(format: "identifier == 'ShortLook.Platter.Content.Seamless' AND label CONTAINS %@", words)
        return home.buttons.matching(its).firstMatch
    }

    private func letItNotify() {
        let allow = home.buttons["Allow"]
        if allow.waitForExistence(timeout: 5) { allow.tap() }
    }

    private func startOneThatAsks(_ words: String, on given: Phone? = nil) -> Phone {
        let phone = given ?? Phone(paired: true)
        if given != nil { phone.tap("Use Face ID") }
        letItNotify()
        phone.tap("New thread")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText(words)
        phone.tap("Send")
        return phone
    }

    @discardableResult
    private func waitForNotification(_ words: String) -> XCUIElement {
        let its = notification(words)
        XCTAssertTrue(its.waitForExistence(timeout: 30), "never saw the notification \(words)")
        return its
    }

    private func goHome(from phone: Phone) {
        XCUIDevice.shared.press(.home)
        let left = NSPredicate { app, _ in (app as? XCUIApplication)?.state != .runningForeground }
        let away = XCTNSPredicateExpectation(predicate: left, object: phone.app)
        XCTAssertEqual(XCTWaiter.wait(for: [away], timeout: 10), .completed, "the app left the screen")
    }

    private func openNotificationCenter() {
        let top = home.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.001))
        top.press(forDuration: 0.05, thenDragTo: home.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.8)))
    }
}
