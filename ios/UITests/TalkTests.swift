import XCTest

@MainActor
final class TalkTests: XCTestCase {
    private static let thread = "Explain what calc does"
    private static let said = "quick: say hello to everyone"

    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
        XCUIDevice.shared.hinge?.angle = 0
    }

    private func opened() -> Phone {
        let phone = Phone(paired: true, types: false, says: Self.said)
        phone.see(phone.row(Self.thread), Self.thread).tap()
        phone.see(phone.named("Message box"), "the composer")
        if phone.named("Message").exists { phone.tap("Talk") } else { phone.see(phone.named("Talk"), "Talk").tap() }
        phone.tap("Throw away")
        phone.see(phone.named("Type"), "that it rests at Talk")
        if phone.named("Your words").exists {
            clear(phone)
            phone.tap("Talk")
            phone.tap("Throw away")
        }
        return phone
    }

    private var keyboard: (Phone) -> XCUIElement { { $0.app.keyboards.firstMatch } }

    private func words(_ phone: Phone, end words: String, line: UInt = #line) {
        let its = NSPredicate(format: "identifier == 'Your words' AND label ENDSWITH %@", ": \(words)")
        phone.see(phone.app.buttons.matching(its).firstMatch, "“\(words)”, in grey", line: line)
    }

    private func type(_ words: String, in phone: Phone) {
        phone.tap("Type")
        phone.shown(keyboard(phone), "the keyboard")
        phone.named("Message").typeText(words)
    }

    private func clear(_ phone: Phone) {
        if phone.named("Type").exists { phone.tap("Type") }
        phone.shown(keyboard(phone), "the keyboard")
        let message = phone.named("Message")
        let count = (message.value as? String ?? "").count
        message.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: count))
    }

    func testTalkingLeavesTheKeyboardAwayAndXKeepsWhatWasThere() {
        let phone = opened()
        let rest = phone.named("Message box").frame
        type("Before", in: phone)
        phone.tap("Talk")
        words(phone, end: "Before \(Self.said)")
        XCTAssertFalse(keyboard(phone).exists, "talking put the keyboard away, or left it")
        XCTAssertEqual(phone.named("Message box").frame, rest, "the row keeps its size")
        phone.shoot("talking")
        phone.tap("Throw away")
        words(phone, end: "Before")
        XCTAssertFalse(keyboard(phone).exists, "throwing away opened the keyboard")
        phone.tap("Your words")
        phone.shown(keyboard(phone), "the keyboard, to correct the words")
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
        phone.shown(keyboard(phone), "the keyboard")
        XCTAssertEqual(phone.named("Message").value as? String, Self.said)
        phone.named("Message").typeText("!")
        sleep(1)
        phone.app.terminate()
        phone.app.launch()
        phone.see(phone.row(Self.thread), Self.thread).tap()
        XCTAssertEqual(phone.see(phone.named("Message"), "the text field again").value as? String, "\(Self.said)!")
        XCTAssertFalse(keyboard(phone).exists, "coming back opened the keyboard")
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
        sleep(1)
        XCTAssertFalse(phone.named("Your words").exists, "sliding onto the X throws it away")
        middle.press(forDuration: 2)
        phone.see(phone.page(saying: "say hello to everyone"), "what you said, sent")
        phone.gone(phone.named("Your words"), "the grey words, once sent")
        XCTAssertFalse(keyboard(phone).exists, "holding opened the keyboard")
        phone.shoot("sent-by-letting-go")
    }

    private func pickEngine(_ name: String, in phone: Phone) {
        if !phone.hasColumns { phone.tap("Show the sidebar") }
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
        if !phone.hasColumns { phone.tap("Show the sidebar") }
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
        phone.app.terminate()
        phone.app.launch()
        phone.see(phone.row(Self.thread), Self.thread).tap()
        phone.see(phone.named("Message"), "the text field, after a restart")
        XCTAssertFalse(phone.named("Talk").exists, "Talk came back by itself")
        pickEngine("Apple", in: phone)
        openThread(phone)
        phone.see(phone.named("Talk"), "Talk again")
        phone.shoot("on-again")
    }
}
