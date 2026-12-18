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
        XCTAssertEqual(ready.wait(timeout: .now() + 10), .success, "nothing listens by \(name)")
        listeners.append(listener)
        return listener.port?.rawValue ?? 0
    }

    private func hear(_ what: String) {
        lock.withLock { heard.append(what) }
    }

    var all: [String] { lock.withLock { heard } }
}

@MainActor
final class FrameTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    private func thread(saying words: String) -> Phone {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        phone.see(phone.named("Message"), "the composer").tap()
        phone.named("Message").typeText(words)
        phone.tap("Send")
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
        let taller = XCTNSPredicateExpectation(
            predicate: NSPredicate { _, _ in MainActor.assumeIsolated { frame.frame.minY - grow.frame.minY > before + 100 } }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [taller], timeout: 10), .completed, "the frame never grew with its page")
        phone.shoot("page-grown")
    }

    func testAConnectorsAppCallsItsToolsAndAsksBeforeItOpensALink() {
        let phone = thread(saying: "connector")
        phone.see(phone.page(saying: "Ticket 12 is open"), "the connector's app, with what its tool was asked")
        phone.shoot("app")
        phone.app.webViews.buttons["Close the ticket"].firstMatch.tap()
        phone.see(phone.page(saying: "close_ticket worked"), "what the app's own tool said")
        phone.app.webViews.buttons["Read it on the web"].firstMatch.tap()
        let refuse = phone.see(phone.app.webViews.buttons["Don't open"].firstMatch, "the question before a link opens")
        phone.shoot("app-asks")
        sleep(1)
        refuse.tap()
        phone.see(phone.page(saying: "It stayed here"), "the app, told no")
        XCTAssertEqual(phone.app.state, .runningForeground)
    }

    func testAPageWiderThanThePhoneScrollsInsideItsFrame() {
        let phone = thread(saying: "wide")
        let month = phone.see(phone.app.webViews.staticTexts["Month 4"].firstMatch, "the fourth month")
        let conversation = phone.named("Conversation").frame
        let card = phone.see(phone.app.webViews.staticTexts["A wide table"].firstMatch, "its name")
        let (left, name) = (month.frame.minX, card.frame.minX)
        let from = month.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: -200, dy: 0)))
        sleep(1)
        XCTAssertLessThan(month.frame.minX, left - 100, "the table didn't move")
        XCTAssertEqual(card.frame.minX, name, accuracy: 1, "the conversation moved with it")
        XCTAssertLessThanOrEqual(card.frame.maxX, conversation.maxX)
        phone.shoot("page-scrolled-sideways")
    }

    func testDraggingAPageScrollsTheConversationAndPutsTheKeyboardAway() {
        let phone = thread(saying: "wide")
        let grow = phone.see(phone.app.webViews.buttons["Grow"].firstMatch, "the page the agent made")
        grow.tap()
        phone.see(phone.page(saying: "It grew"), "what the tap added")
        phone.named("Message").tap()
        let keyboard = phone.app.keyboards.firstMatch
        phone.shown(keyboard, "the keyboard")
        sleep(1)
        let from = phone.named("Conversation").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: 150)))
        phone.gone(keyboard, "the keyboard, once the page is dragged")
        sleep(1)
        let before = grow.frame.minY
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: 150)))
        sleep(1)
        XCTAssertGreaterThan(grow.frame.minY, before + 50, "the conversation didn't scroll")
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
        sleep(3)
        XCTAssertEqual(outside.all, [], "something got out")
        XCTAssertEqual(phone.app.state, .runningForeground, "the page opened another app")
        XCTAssertFalse(phone.page(saying: "forged").exists)
        XCTAssertTrue(phone.page(saying: "Nothing got out").exists, "the page made the conversation load again")
    }
}
