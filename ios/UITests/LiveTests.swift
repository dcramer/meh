import XCTest

@MainActor
final class LiveTests: PhoneTests {
    private func at(_ x: CGFloat, _ y: CGFloat, in screen: XCUIElement) -> XCUICoordinate {
        screen.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: x / 1280 * screen.frame.width, dy: y / 1280 * screen.frame.width))
    }

    func testAPageIsTappedTypedInAndPutInTheMessage() {
        let phone = Phone(paired: true)
        let screen = phone.openPage()
        XCTAssertEqual(screen.label, "Sign in")
        phone.shoot("live")
        phone.tap("See it all")
        phone.rests(screen, "all of the page")
        phone.tap("Interact")
        at(640, 370, in: screen).tap()
        phone.tap("Type")
        let keyboard = phone.shown(phone.keyboard, "the keyboard")
        for key in ["a", "d", "a", "m", "delete"] { keyboard.keys[key].tap() }
        phone.rests(screen, "the page above the keyboard")
        phone.shoot("live-typed")
        XCTAssertLessThan(at(640, 800, in: screen).screenPoint.y, keyboard.frame.minY, "the keyboard covers the picture")
        keyboard.buttons["Return"].tap()
        phone.see(phone.text(saying: "Hello ada"), "the page, signed in")
        phone.tap("Hide the keyboard")
        phone.gone(keyboard, "the keyboard")
        phone.tap("Observe")
        phone.rests(screen, "all of the page again")
        phone.pictureChanges(screen, "the page, scrolled") {
            at(640, 700, in: screen).press(forDuration: 0.05, thenDragTo: at(640, 200, in: screen))
        }
        phone.shoot("live-scrolled")
        phone.pictureChanges(screen, "the page, zoomed") { screen.pinch(withScale: 2.5, velocity: 2) }
        phone.shoot("live-zoomed")
        phone.tap("Add a picture to your message")
        phone.see(phone.named("Remove screen.jpg"), "the picture in the message").tap()
    }

    func testWhatYouTapGetsANoteThatGoesToTheAgent() {
        let phone = Phone(paired: true)
        let screen = phone.openPage()
        phone.tap("See it all")
        phone.rests(screen, "all of the page")
        phone.tap("Annotate")
        at(640, 370, in: screen).tap()
        let note = phone.see(phone.named("What should change?"), "the note")
        phone.shown(phone.keyboard, "the keyboard")
        note.typeText("Make it bigger")
        phone.shoot("live-note")
        phone.choice("Send").tap()
        phone.gone(note, "the note")
        phone.shoot("live-noted")
        phone.closePanel()
        phone.see(phone.text(saying: "Make it bigger"), "the note in the thread")
    }

    func testAPageThatClosesSaysSoAndKeepsItsPicture() {
        let phone = Phone(paired: true)
        phone.openPage("browser brief")
        phone.see(phone.text(saying: "Closed"), "that it closed")
        XCTAssertFalse(phone.keyboard.exists)
        phone.shoot("live-closed")
    }
}
