import XCTest

@MainActor
final class LiveTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    private func at(_ x: CGFloat, _ y: CGFloat, in screen: XCUIElement) -> XCUICoordinate {
        screen.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: x / 1280 * screen.frame.width, dy: y / 1280 * screen.frame.width))
    }

    func testAPageIsTappedTypedInAndPutInTheMessage() {
        let phone = Phone(paired: true)
        let screen = phone.openPage()
        XCTAssertEqual(screen.label, "Sign in")
        phone.shoot("live")
        at(640, 370, in: screen).tap()
        phone.tap("Type")
        let keyboard = phone.shown(phone.app.keyboards.firstMatch, "the keyboard")
        for key in ["a", "d", "a", "m", "delete"] { keyboard.keys[key].tap() }
        sleep(2)
        phone.shoot("live-typed")
        XCTAssertLessThan(at(640, 800, in: screen).screenPoint.y, keyboard.frame.minY, "the keyboard covers the picture")
        keyboard.buttons["Return"].tap()
        phone.see(phone.text(saying: "Hello ada"), "the page, signed in")
        phone.tap("Hide the keyboard")
        phone.gone(keyboard, "the keyboard")
        at(640, 700, in: screen).press(forDuration: 0.05, thenDragTo: at(640, 200, in: screen))
        sleep(2)
        phone.shoot("live-scrolled")
        screen.pinch(withScale: 2.5, velocity: 2)
        sleep(1)
        phone.shoot("live-zoomed")
        phone.tap("Add a picture to your message")
        phone.see(phone.named("Remove screen.jpg"), "the picture in the message").tap()
    }

    func testAPageThatClosesSaysSoAndKeepsItsPicture() {
        let phone = Phone(paired: true)
        phone.openPage("browser brief")
        phone.see(phone.text(saying: "Closed"), "that it closed")
        XCTAssertFalse(phone.named("Type").exists)
        phone.shoot("live-closed")
    }
}
