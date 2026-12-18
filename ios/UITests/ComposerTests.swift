import XCTest

@MainActor
final class ComposerTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testDraggingTheConversationPutsTheKeyboardAway() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        phone.see(phone.named("Message"), "the composer").tap()
        let keyboard = phone.app.keyboards.firstMatch
        phone.shown(keyboard, "the keyboard, while typing")
        let page = phone.see(phone.named("Conversation"), "the conversation")
        let from = page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        from.press(forDuration: 0.05, thenDragTo: page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)))
        phone.gone(keyboard, "the keyboard, once the conversation is dragged")
        phone.shoot("keyboard-dragged-away")
    }

    func testAPictureGoesWithAMessage() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        phone.tap("Attach files")
        phone.see(phone.app.buttons["Photos"], "where to attach from").tap()
        let photo = phone.app.images.matching(NSPredicate(format: "label BEGINSWITH 'Photo'")).firstMatch
        phone.see(photo, "a photo to pick").tap()
        phone.see(phone.app.buttons["Add"], "the button that adds it").tap()
        phone.see(phone.named("Remove photo.jpg"), "the photo in the composer")
        phone.shoot("picture-attached")
        phone.tap("Send")
        phone.gone(phone.named("Remove photo.jpg"), "the photo in the composer")
        phone.see(phone.app.webViews.images.firstMatch, "the photo in the conversation")
        phone.shoot("picture-sent")
    }

    func testWhatYouTypedSurvivesTheAppBeingKilled() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText("Half a thought")
        sleep(1)
        phone.app.terminate()
        phone.app.launch()
        phone.see(phone.named("Jump to anything"), "the sidebar, after the app came back")
        phone.openThread("Explain what calc does")
        XCTAssertEqual(phone.named("Message").value as? String, "Half a thought", "the draft survives a kill")
        phone.shoot("draft-after-kill")
    }
}
