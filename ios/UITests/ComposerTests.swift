import XCTest

@MainActor
final class ComposerTests: PhoneTests {
    override var fold: CGFloat { .pi }

    func testDraggingTheConversationPutsTheKeyboardAway() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        phone.see(phone.named("Message"), "the composer").tap()
        let keyboard = phone.keyboard
        phone.shown(keyboard, "the keyboard, while typing")
        phone.dragTheConversationDown()
        phone.gone(keyboard, "the keyboard, once the conversation is dragged")
        phone.shoot("keyboard-dragged-away")
    }

    func testAPictureGoesWithAMessage() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        attachAPhoto(in: phone)
        phone.shoot("picture-attached")
        phone.tap("Send")
        phone.gone(phone.named("Remove photo.jpg"), "the photo in the composer")
        phone.see(phone.app.webViews.images.firstMatch, "the photo in the conversation")
        phone.shoot("picture-sent")
    }

    func testAPictureYouCopiedIsPastedIntoANewThread() {
        copyAPicture()
        let phone = Phone(paired: true)
        phone.tap("New thread")
        paste(into: phone)
        seeOnePicture(in: phone)
        phone.shoot("picture-pasted-new-thread")
        phone.tap("Remove photo.jpg")
        phone.gone(phone.named("Remove photo.jpg"), "the picture, once removed")
    }

    func testAPictureYouCopiedIsPastedIntoAThreadAndSent() {
        copyAPicture()
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        paste(into: phone)
        seeOnePicture(in: phone)
        phone.shoot("picture-pasted-thread")
        phone.tap("Send")
        phone.gone(phone.named("Remove photo.jpg"), "the picture in the composer")
        phone.see(phone.app.webViews.images.firstMatch, "the picture in the conversation")
        phone.shoot("picture-pasted-sent")
    }

    func testAPictureYouCopiedIsPastedWithTheKeys() {
        copyAPicture()
        let phone = Phone(paired: true)
        phone.tap("New thread")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        phone.shown(phone.keyboard, "the keyboard, while typing")
        pressPaste(in: phone, until: phone.named("Remove photo.jpg"))
        seeOnePicture(in: phone)
        phone.tap("Remove photo.jpg")
    }

    func testWordsYouCopiedArePastedAsWords() {
        UIPasteboard.general.string = "Copied words"
        let phone = Phone(paired: true)
        phone.tap("New thread")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText("Before ")
        paste(into: phone)
        Phone.comes(NSPredicate(format: "value CONTAINS 'Copied words'"), of: message, "the words aren't in the composer")
        let said = message.value as? String ?? ""
        XCTAssertEqual(said.components(separatedBy: "Copied words").count, 2, "the words are there once, not twice: \(said)")
        XCTAssertFalse(phone.named("Remove photo.jpg").exists, "words aren't attached as a picture")
        phone.shoot("words-pasted")
        phone.clear()
    }

    private func pressPaste(in phone: Phone, until arrived: XCUIElement) {
        let firstPressesGetLost = 3
        for _ in 0..<firstPressesGetLost {
            phone.app.typeKey("v", modifierFlags: .command)
            if Phone.mayCome(arrived) { return }
        }
    }

    private func attachAPhoto(in phone: Phone) {
        phone.tap("Attach files")
        phone.see(phone.app.buttons["Photos"], "where to attach from").tap()
        let photo = phone.app.images.matching(NSPredicate(format: "label BEGINSWITH 'Photo'")).firstMatch
        phone.see(photo, "a photo to pick").tap()
        phone.see(phone.app.buttons["Add"], "the button that adds it").tap()
        phone.see(phone.named("Remove photo.jpg"), "the photo in the composer")
    }

    private func copyAPicture() {
        let size = CGSize(width: 60, height: 60)
        UIPasteboard.general.image = UIGraphicsImageRenderer(size: size).image { drawn in
            UIColor.systemTeal.setFill()
            drawn.fill(CGRect(origin: .zero, size: size))
        }
    }

    private func seeOnePicture(in phone: Phone) {
        phone.see(phone.named("Remove photo.jpg"), "the pasted picture in the composer")
        phone.rests(phone.named("Message box"), "the box with the picture")
        let all = phone.app.buttons.matching(identifier: "Remove photo.jpg")
        Phone.never("the picture isn't attached once") { all.count != 1 }
        let said = phone.named("Message").value as? String ?? ""
        XCTAssertFalse(said.contains("\u{FFFC}"), "the picture isn't in the words too")
    }

    private func paste(into phone: Phone) {
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.press(forDuration: 1.2)
        phone.see(phone.app.menuItems["Paste"], "Paste, in the menu").tap()
    }

    func testWhatYouTypedSurvivesTheAppBeingKilled() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText("Half a thought")
        phone.keeps("Half a thought")
        phone.restart()
        phone.see(phone.named("Jump to anything"), "the sidebar, after the app came back")
        phone.openThread("Explain what calc does")
        XCTAssertEqual(phone.named("Message").value as? String, "Half a thought", "the draft survives a kill")
        phone.shoot("draft-after-kill")
        phone.named("Message").tap(withNumberOfTaps: 3, numberOfTouches: 1)
        phone.named("Message").typeText(XCUIKeyboardKey.delete.rawValue)
        Phone.comes(NSPredicate(format: "value ENDSWITH 'Claude'"), of: phone.named("Message"), "more than the prompt is in the composer")
        XCUIDevice.shared.press(.home)
        Phone.comes("the app wasn't left, which saves the empty draft") { phone.app.state == .runningBackground }
    }

    func testAPictureYouAttachedSurvivesTheAppBeingKilled() {
        let phone = Phone(paired: true)
        phone.tap("New thread")
        attachAPhoto(in: phone)
        phone.shoot("picture-before-kill")
        phone.restart()
        phone.tap("New thread")
        phone.see(phone.named("Remove photo.jpg"), "the photo, after the app came back")
        phone.shoot("picture-after-kill")
        phone.tap("Send")
        phone.gone(phone.named("Remove photo.jpg"), "the photo in the composer")
        phone.see(phone.app.webViews.images.firstMatch, "the photo in the thread it started")
        phone.shoot("picture-sent-after-kill")
    }
}
