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

    func testTheLineYouTypeIsSeenOnceTheMessageIsFull() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        fill(in: phone, "thread")
        phone.showSidebar()
        phone.tap("New thread")
        fill(in: phone, "new-thread")
    }

    private func fill(in phone: Phone, _ name: String) {
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        phone.rests(phone.keyboard, "the keyboard")
        message.typeText("Line")
        var (line, height, sinceFull) = (1, message.frame.height, 0)
        while sinceFull < 3 {
            line += 1
            message.typeText("\n")
            lastLine(of: message, hasWords: false, "line \(line) in the \(name), once it's begun")
            message.typeText("Line")
            lastLine(of: message, hasWords: true, "line \(line) in the \(name), once it has a word")
            sinceFull = message.frame.height > height ? 0 : sinceFull + 1
            height = message.frame.height
        }
        phone.shoot("\(name)-full")
        phone.clear()
    }

    private func lastLine(of message: XCUIElement, hasWords: Bool, _ what: String) {
        if hasWordsInLastLine(message) == hasWords { return }
        Phone.comes("can't see \(what)") { self.hasWordsInLastLine(message) == hasWords }
    }

    private func hasWordsInLastLine(_ message: XCUIElement) -> Bool {
        let shot = message.screenshot().image
        guard let whole = shot.cgImage else { return false }
        let pastTheCursor = CGRect(x: 8, y: shot.size.height - 14, width: 24, height: 9)
            .applying(CGAffineTransform(scaleX: shot.scale, y: shot.scale)).integral
        guard let part = whole.cropping(to: pastTheCursor) else { return false }
        var grays = [UInt8](repeating: 0, count: part.width * part.height)
        grays.withUnsafeMutableBytes { bytes in
            let drawn = CGContext(
                data: bytes.baseAddress, width: part.width, height: part.height, bitsPerComponent: 8,
                bytesPerRow: part.width, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
            drawn?.draw(part, in: CGRect(x: 0, y: 0, width: part.width, height: part.height))
        }
        return (grays.max() ?? 0) - (grays.min() ?? 0) > 60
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
        phone.named("Message").tap()
        phone.rests(phone.keyboard, "the keyboard")
        phone.clear()
        Phone.comes(NSPredicate(format: "value ENDSWITH 'Claude'"), of: phone.named("Message"), "more than the prompt is in the composer")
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
