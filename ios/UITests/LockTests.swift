import XCTest

@MainActor
final class LockTests: XCTestCase {
    private let home = UUID().uuidString

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func testALockedPhoneOpensOnlyForYou() {
        let first = Phone(paired: true, home: home, owner: "you", sees: "Use Face ID")
        first.shoot("lock-offered")
        first.tap("Use Face ID")
        first.see(first.named("Jump to anything"), "the sidebar, once chosen")
        first.app.terminate()

        let theirs = Phone(paired: true, home: home, owner: "someone_else", sees: "Unlock")
        theirs.tap("Unlock")
        theirs.see(theirs.named("Unlock"), "that it's still locked")
        XCTAssertFalse(theirs.named("Jump to anything").exists, "nothing of it shows")
        theirs.shoot("locked")
        theirs.app.terminate()

        let yours = Phone(paired: true, home: home, owner: "you")
        yours.tap("Settings")
        let lock = yours.see(yours.named("Lock"), "the switch")
        XCTAssertEqual(lock.value as? String, "On")
        yours.shoot("lock-in-settings")
        lock.tap()
        let isOff = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == 'Off'"), object: lock)
        XCTAssertEqual(XCTWaiter.wait(for: [isOff], timeout: 20), .completed, "it's off")
        yours.app.terminate()

        Phone(paired: true, home: home, owner: "someone_else").shoot("not-locked")
    }

    func testTheAppSwitcherShowsNoThread() {
        let phone = Phone(paired: true, home: home, owner: "you", sees: "Use Face ID")
        phone.tap("Use Face ID")
        phone.openThread("Add a subtract function")
        let words = phone.see(phone.page(saying: "Nothing has changed yet"), "the conversation")

        let system = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let edge = system.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.998))
        let middle = system.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        edge.press(forDuration: 0.05, thenDragTo: middle, withVelocity: .slow, thenHoldForDuration: 1.5)
        phone.see(phone.named("Unlock"), "the cover in the app switcher")
        XCTAssertFalse(words.exists, "nothing under the cover can be read out")
        phone.shoot("app-switcher", of: system)

        middle.tap()
        phone.see(words, "the conversation again")
        phone.shoot("back-from-the-app-switcher")
    }

    func testNotNowIsAskedOnlyOnce() {
        let first = Phone(paired: true, home: home, owner: "you", sees: "Not now")
        first.tap("Not now")
        first.see(first.named("Jump to anything"), "the sidebar")
        first.app.terminate()
        let again = Phone(paired: true, home: home, owner: "you")
        XCTAssertFalse(again.named("Use Face ID").exists)
    }
}
