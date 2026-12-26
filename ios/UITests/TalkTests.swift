import XCTest

@MainActor
final class TalkTests: PhoneTests {
    private static let thread = "Explain what calc does"
    private static let said = "quick: say hello to everyone"

    private func opened() -> Phone {
        let phone = Phone(paired: true, types: false, says: Self.said)
        phone.see(phone.row(Self.thread), Self.thread).tap()
        phone.see(phone.named("Message box"), "the composer")
        if phone.named("Message").exists { phone.tap("Talk") } else { phone.see(phone.named("Talk"), "Talk").tap() }
        phone.tap("Throw away")
        phone.see(phone.named("Type"), "that it rests at Talk")
        return phone
    }

    private func words(_ phone: Phone, end words: String, line: UInt = #line) {
        let its = NSPredicate(format: "identifier == 'Your words' AND label ENDSWITH %@", ": \(words)")
        phone.see(phone.app.buttons.matching(its).firstMatch, "“\(words)”, in grey", line: line)
    }

    private func type(_ words: String, in phone: Phone) {
        phone.tap("Type")
        phone.shown(phone.keyboard, "the keyboard")
        phone.named("Message").typeText(words)
    }

    private func clear(_ phone: Phone) {
        if phone.named("Type").exists { phone.tap("Type") }
        phone.shown(phone.keyboard, "the keyboard")
        phone.clear()
    }

    func testTalkingLeavesTheKeyboardAwayAndXKeepsWhatWasThere() {
        let phone = opened()
        let rest = phone.named("Message box").frame
        type("Before", in: phone)
        phone.tap("Talk")
        words(phone, end: "Before \(Self.said)")
        XCTAssertFalse(phone.keyboard.exists, "talking put the keyboard away, or left it")
        XCTAssertEqual(phone.named("Message box").frame, rest, "the row keeps its size")
        phone.shoot("talking")
        phone.tap("Throw away")
        words(phone, end: "Before")
        XCTAssertFalse(phone.keyboard.exists, "throwing away opened the keyboard")
        phone.tap("Your words")
        phone.shown(phone.keyboard, "the keyboard, to correct the words")
        XCTAssertEqual(phone.named("Message").value as? String, "Before")
        clear(phone)
    }

    func testSwitchingKeepsTheTextAndWhatYouLeftItAt() {
        let phone = opened()
        phone.tap("Talk")
        words(phone, end: Self.said)
        phone.tap("Stop listening")
        phone.see(phone.named("Send"), "Send, beside Talk")
        phone.shoot("said")
        phone.tap("Type")
        phone.shown(phone.keyboard, "the keyboard")
        XCTAssertEqual(phone.named("Message").value as? String, Self.said)
        phone.named("Message").typeText("!")
        phone.keeps("\(Self.said)!")
        phone.restart()
        phone.see(phone.row(Self.thread), Self.thread).tap()
        XCTAssertEqual(phone.see(phone.named("Message"), "the text field again").value as? String, "\(Self.said)!")
        XCTAssertFalse(phone.keyboard.exists, "coming back opened the keyboard")
        phone.named("Message").tap()
        clear(phone)
    }

    func testLettingGoSendsAndSlidingOntoXThrowsItAway() {
        let phone = opened()
        let talk = phone.named("Talk")
        let x = phone.named("Type").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        let middle = talk.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        middle.press(forDuration: 1.5, thenDragTo: x)
        phone.see(phone.named("Type"), "that it stopped")
        phone.leaves(phone.named("Your words"), "the words, once you slide onto the X,")
        Phone.never("the words you threw away came back") { phone.named("Your words").exists }
        middle.press(forDuration: 2)
        phone.see(phone.page(saying: "say hello to everyone"), "what you said, sent")
        phone.leaves(phone.named("Your words"), "the grey words, once sent,")
        XCTAssertFalse(phone.keyboard.exists, "holding opened the keyboard")
        phone.shoot("sent-by-letting-go")
    }

    private func pickEngine(_ name: String, in phone: Phone) {
        phone.showSidebar()
        phone.tap("Settings")
        phone.tap("Speech to text")
        phone.tap(name)
        let picked = NSPredicate(format: "identifier == %@ AND isSelected == true", name)
        phone.see(phone.app.buttons.matching(picked).firstMatch, "that \(name) is in use")
        phone.shoot("speech-\(name.lowercased())")
        phone.tap("Back")
        phone.see(phone.named("Devices"), "settings")
    }

    private func openThread(_ phone: Phone) {
        phone.showSidebar()
        phone.see(phone.row(Self.thread), Self.thread).tap()
        phone.see(phone.named("Message box"), "the composer")
    }

    func testOffTakesTalkAwayUntilAnEngineIsPickedAgain() {
        let phone = opened()
        pickEngine("Off", in: phone)
        openThread(phone)
        phone.see(phone.named("Message"), "only the text field")
        XCTAssertFalse(phone.named("Talk").exists, "Talk is still there")
        phone.shoot("off")
        phone.restart()
        phone.see(phone.row(Self.thread), Self.thread).tap()
        phone.see(phone.named("Message"), "the text field, after a restart")
        XCTAssertFalse(phone.named("Talk").exists, "Talk came back by itself")
        pickEngine("Apple", in: phone)
        openThread(phone)
        phone.see(phone.named("Talk"), "Talk again")
        phone.shoot("on-again")
    }

    func testNamesAndWordsCanBeAddedReplacedAndRemoved() {
        let phone = Phone(paired: true)
        phone.showSidebar()
        phone.tap("Settings")
        phone.tap("Speech to text")
        phone.tap("Names and words")
        let field = phone.see(phone.named("A name or word you use"), "the word field")
        field.tap()
        field.typeText("Cramer")
        phone.tap("Add")
        phone.see(phone.named("Remove Cramer"), "Cramer in the list")
        field.tap()
        field.typeText("Sentry")
        phone.tap("Add")
        phone.see(phone.named("Remove Sentry"), "Sentry in the list")
        phone.tap("Replace something with Cramer")
        let wrong = phone.see(phone.app.alerts.textFields.firstMatch, "the replacement field")
        wrong.typeText("Kramer")
        phone.see(phone.app.alerts.buttons["Replace"], "Replace button").tap()
        phone.see(phone.named("Stop replacing Kramer with Cramer"), "Kramer tag under Cramer")
        phone.shoot("words-populated")
        phone.tap("Stop replacing Kramer with Cramer")
        phone.leaves(phone.named("Stop replacing Kramer with Cramer"), "Kramer tag once removed")
        phone.tap("Remove Cramer")
        phone.leaves(phone.named("Remove Cramer"), "Cramer once removed")
        phone.tap("Remove Sentry")
        phone.leaves(phone.named("Remove Sentry"), "Sentry once removed")
    }
}
