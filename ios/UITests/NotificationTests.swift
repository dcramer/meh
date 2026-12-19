import XCTest

@MainActor
final class NotificationTests: XCTestCase {
    private let home = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    private let asks = "Fix what add gets wrong"

    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testTappingOneShowsItsThread() {
        let phone = startOneThatAsks()
        goHome(from: phone)
        waitForNotification(asks).tap()
        XCTAssertTrue(phone.app.wait(for: .runningForeground, timeout: 20), "the app came to the front")
        phone.shown(phone.page(saying: "I can fix it in place"), "the thread that asks")
        phone.shoot("opened-from-a-notification")
    }

    func testOneIsGoneOnceItsThreadIsAnswered() {
        let phone = startOneThatAsks()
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

    private func notification(_ words: String) -> XCUIElement {
        let its = NSPredicate(format: "identifier == 'ShortLook.Platter.Content.Seamless' AND label CONTAINS %@", words)
        return home.buttons.matching(its).firstMatch
    }

    private func letItNotify() {
        let allow = home.buttons["Allow"]
        if allow.waitForExistence(timeout: 5) { allow.tap() }
    }

    private func startOneThatAsks() -> Phone {
        let phone = Phone(paired: true)
        letItNotify()
        phone.tap("New thread")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText(asks)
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
