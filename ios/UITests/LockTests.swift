import XCTest

@MainActor
final class LockTests: PhoneTests {
    private let home = UUID().uuidString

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
        Phone.comes(NSPredicate(format: "value == 'Off'"), of: lock, "it's still on")
        yours.app.terminate()

        Phone(paired: true, home: home, owner: "someone_else").shoot("not-locked")
    }

    func testTheAppSwitcherShowsNoThread() {
        let phone = Phone(paired: true, home: home, owner: "you", sees: "Use Face ID")
        phone.tap("Use Face ID")
        phone.openThread("Add a subtract function")
        let words = phone.see(phone.page(saying: "Nothing has changed yet"), "the conversation")

        phone.tabStaysInTheMenu(opened: "More", with: "Archive") {
            let middle = showAppSwitcher()
            phone.see(phone.named("Unlock"), "the cover, over the menu")
            middle.tap()
            phone.choice("Archive")
        }

        let middle = showAppSwitcher()
        phone.see(phone.named("Unlock"), "the cover in the app switcher")
        XCTAssertFalse(words.exists, "nothing under the cover can be read out")
        phone.shoot("app-switcher", of: Phone.system)

        middle.tap()
        phone.see(words, "the conversation again")
        phone.shoot("back-from-the-app-switcher")
    }

    private func showAppSwitcher() -> XCUICoordinate {
        let edge = Phone.system.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.998))
        let middle = Phone.system.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        edge.press(forDuration: 0.05, thenDragTo: middle, withVelocity: .slow, thenHoldForDuration: 1.5)
        return middle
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
