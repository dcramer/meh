import Network
import XCTest

private final class Outside: @unchecked Sendable {
    private let lock = NSLock()
    private var heard: [String] = []
    private var listeners: [NWListener] = []

    func listen(_ how: NWParameters, as name: String) throws -> UInt16 {
        let listener = try NWListener(using: how, on: .any)
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.newConnectionHandler = { [weak self] connection in
            connection.start(queue: .global())
            connection.receive(minimumIncompleteLength: 1, maximumLength: 2048) { said, _, _, _ in
                let words = (said ?? Data()).prefix(400).map { (32..<127).contains($0) ? Character(UnicodeScalar($0)) : "." }
                self?.hear("\(name) from \(connection.endpoint): \(String(words))")
            }
        }
        listener.start(queue: .global())
        XCTAssertEqual(ready.wait(timeout: .now() + patience), .success, "nothing listens by \(name)")
        listeners.append(listener)
        return listener.port?.rawValue ?? 0
    }

    private func hear(_ what: String) {
        lock.withLock { heard.append(what) }
    }

    var all: [String] { lock.withLock { heard } }
}

@MainActor
final class FrameTests: PhoneTests {
    private func thread(saying words: String) -> Phone {
        let phone = Phone(paired: true)
        phone.start(words)
        return phone
    }

    func testAPageShowsTakesATapAndGrows() {
        let phone = thread(saying: "wide")
        let grow = phone.see(phone.app.webViews.buttons["Grow"].firstMatch, "the page the agent made")
        let frame = phone.see(phone.app.webViews.staticTexts["A wide table"].firstMatch, "its name")
        phone.shoot("page")
        let before = frame.frame.minY - grow.frame.minY
        grow.tap()
        phone.see(phone.page(saying: "It grew"), "what the tap added")
        Phone.comes("the frame never grew with its page") { frame.frame.minY - grow.frame.minY > before + 100 }
        phone.shoot("page-grown")
    }

    func testAConnectorsAppCallsItsToolsAndAsksBeforeItOpensALink() {
        let phone = Phone(paired: true)
        phone.start("connector")
        phone.see(phone.page(saying: "Ticket 12 is open"), "the connector's app, with what its tool was asked")
        phone.shoot("app")
        phone.app.webViews.buttons["Close the ticket"].firstMatch.tap()
        phone.see(phone.page(saying: "close_ticket worked"), "what the app's own tool said")
        phone.app.webViews.buttons["Read it on the web"].firstMatch.tap()
        let refuse = phone.see(phone.app.webViews.buttons["Don't open"].firstMatch, "the question before a link opens")
        phone.shoot("app-asks")
        phone.rests(refuse, "the question").tap()
        phone.see(phone.page(saying: "It stayed here"), "the app, told no")
        XCTAssertEqual(phone.app.state, .runningForeground)
    }

    func testATallPageOpensInThePanelAndItsQuestionIsAnsweredInTheConversation() {
        let phone = Phone(paired: true)
        phone.start("mocks")
        let buttons = phone.app.webViews.buttons
        let opens = buttons.matching(identifier: "Open Calculator on a phone")
        let choice = buttons.matching(NSPredicate(format: "label CONTAINS 'The answer below'")).firstMatch
        let words = phone.drawing(saying: "The answer goes under the numbers.")
        phone.shown(choice, "the question's choices")
        opens.element(boundBy: opens.count - 1).tap()
        phone.rests(phone.shown(words, "the page its question opened"), "the opened page")
        phone.shoot("page-opened")
        let top = words.frame.minY
        let middle = phone.app.webViews["Shown"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        middle.press(forDuration: 0.05, thenDragTo: middle.withOffset(CGVector(dx: 0, dy: -200)))
        Phone.comes("the opened page didn't scroll") { words.frame.minY < top - 100 }
        phone.closePanel()
        phone.gone(words, "the page, once closed")

        phone.named("Conversation").swipeDown(velocity: .slow)
        phone.rests(opens.firstMatch, "the conversation, scrolled up")
        let cut = opens.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: -100, dy: -80))
        cut.tap()
        phone.shown(words, "the page, tapped where it's cut")
        phone.back()
        phone.shown(phone.named("Changes"), "the list, behind the page")
        phone.closePanel()
        if !Phone.isPad {
            buttons.matching(NSPredicate(format: "label CONTAINS 'Which one should I build'")).firstMatch.tap()
        }
        phone.shown(choice, "the choices, back in sight").tap()
        phone.gone(choice, "the question, once it's answered")
    }

    func testAPageThatGrowsUnderADraggedSliderIsntCut() {
        let phone = Phone(paired: true)
        phone.start("mocks")
        let slider = phone.app.webViews.sliders.firstMatch
        phone.see(phone.app.webViews.buttons["Open Calculator on a phone"].firstMatch, "the page after it")
        phone.named("Conversation").swipeDown(velocity: .slow)
        phone.rests(slider, "the slider")
        let thumb = slider.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        thumb.press(forDuration: 0.05, thenDragTo: thumb.withOffset(CGVector(dx: 40, dy: 0)))
        phone.see(phone.page(saying: "Row"), "what the slider added, in a page that still works")
        phone.rests(slider, "the slider, once dragged")
        phone.shoot("page-dragged-taller")
        XCTAssertTrue(slider.exists, "the page was cut while a finger was on it")
    }

    func testAPageWiderThanThePhoneScrollsInsideItsFrame() {
        let phone = thread(saying: "wide")
        let month = phone.see(phone.app.webViews.staticTexts["Month 4"].firstMatch, "the fourth month")
        let conversation = phone.named("Conversation").frame
        let card = phone.see(phone.app.webViews.staticTexts["A wide table"].firstMatch, "its name")
        let (left, name) = (month.frame.minX, card.frame.minX)
        let from = month.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: -200, dy: 0)))
        Phone.comes("the table didn't move") { month.frame.minX < left - 100 }
        phone.rests(month, "the table")
        XCTAssertEqual(card.frame.minX, name, accuracy: 1, "the conversation moved with it")
        XCTAssertLessThanOrEqual(card.frame.maxX, conversation.maxX)
        phone.shoot("page-scrolled-sideways")
    }

    func testDraggingAPageScrollsTheConversationAndPutsTheKeyboardAway() {
        let phone = thread(saying: "long")
        phone.send("wide")
        let grow = phone.see(phone.app.webViews.buttons["Grow"].firstMatch, "the page the agent made")
        grow.tap()
        let first = phone.see(phone.page(saying: "It grew"), "what the tap added")
        let all = phone.app.webViews.staticTexts.matching(NSPredicate(format: "label == 'It grew'"))
        let last = all.element(boundBy: all.count - 1)
        phone.named("Message").tap()
        let keyboard = phone.keyboard
        phone.shown(keyboard, "the keyboard")
        phone.rests(keyboard, "the keyboard")
        func drags(_ words: XCUIElement) {
            let from = words.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: 150)))
        }
        drags(phone.rests(last, "the page, above the keyboard"))
        phone.gone(keyboard, "the keyboard, once the page is dragged")
        phone.rests(grow, "the page, without the keyboard")
        let before = grow.frame.minY
        drags(first)
        Phone.comes("the conversation didn't scroll") { grow.frame.minY > before + 50 }
        phone.shoot("page-dragged")
    }

    func testAHostilePageGetsNothingOut() throws {
        let outside = Outside()
        let tcp = try outside.listen(.tcp, as: "TCP")
        let udp = try outside.listen(.udp, as: "UDP")
        let phone = thread(saying: "escape \(tcp) \(udp)")
        phone.see(phone.page(saying: "Tried everything"), "the page that tries to get out")
        continueAfterFailure = true
        phone.shoot("hostile")
        XCTAssertTrue(phone.page(saying: "Nothing got out").exists, "the page says what got out, in the picture")
        Phone.never("something got out") { !outside.all.isEmpty }
        XCTAssertEqual(outside.all, [], "something got out")
        XCTAssertEqual(phone.app.state, .runningForeground, "the page opened another app")
        XCTAssertFalse(phone.page(saying: "forged").exists)
        XCTAssertTrue(phone.page(saying: "Nothing got out").exists, "the page made the conversation load again")
    }

    func testAPageThatLeavesGetsToNoOtherPage() {
        let phone = thread(saying: "leaves")
        phone.see(phone.page(saying: "Beside it, given nothing"), "the page beside it")
        phone.see(phone.page(saying: "Goes to the page beside it"), "the page that leaves")
        Phone.never("a page got what another knew") { phone.page(saying: "given a secret").exists }
        XCTAssertTrue(phone.page(saying: "Goes to the page beside it").exists, "the page is gone after it tried to leave")
        phone.shoot("leaves")
    }
}
