import XCTest

@MainActor
final class SkillsTests: XCTestCase {
    private static let thread = "Explain what calc does"

    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    private func typing(_ words: String, in phone: Phone) -> XCUIElement {
        let message = phone.see(phone.named("Message"), "the composer")
        if !phone.app.keyboards.firstMatch.exists { focus(message) }
        message.typeText(words)
        return message
    }

    private func waitForTheAgent(_ message: XCUIElement, in phone: Phone) {
        message.typeText("$")
        phone.shown(phone.named("changelog"), "a skill of the project's own")
        message.typeText(XCUIKeyboardKey.delete.rawValue)
        phone.gone(phone.named("Skills"), "the list, without a sign")
    }

    private func focus(_ message: XCUIElement) {
        message.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)).tap()
        sleep(1)
    }

    private func clear(_ message: XCUIElement) {
        let count = (message.value as? String ?? "").count
        message.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: count))
        sleep(1)
    }

    private func needsKeys() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "XCUITest's plain key presses reach no field on the Duo")
    }

    private func topBar(_ phone: Phone) -> CGRect {
        phone.named(phone.hasColumns ? "Hide the sidebar" : "Show the sidebar").frame
    }

    private func press(_ key: XCUIKeyboardKey, in message: XCUIElement) {
        message.typeKey(key, modifierFlags: [])
    }

    private func pressEnter(in message: XCUIElement) {
        message.typeKey("\n", modifierFlags: [])
    }

    private func says(_ message: XCUIElement, _ words: String, line: UInt = #line) {
        let said = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", words), object: message)
        let result = XCTWaiter.wait(for: [said], timeout: 10)
        XCTAssertEqual(result, .completed, "the composer says \(message.value ?? "nothing")", line: line)
    }

    private func showSidebar(_ phone: Phone) {
        if !phone.hasColumns { phone.tap("Show the sidebar") }
    }

    private func isAboveTheKeyboard(_ phone: Phone, line: UInt = #line) {
        let list = phone.named("Skills").frame
        let composer = phone.named("Message").frame
        let keyboard = phone.app.keyboards.firstMatch.frame
        XCTAssertLessThanOrEqual(list.maxY, composer.minY, "the list covers the composer", line: line)
        XCTAssertLessThanOrEqual(composer.maxY, keyboard.minY, "the keyboard covers the composer", line: line)
        XCTAssertGreaterThanOrEqual(list.minY, topBar(phone).maxY, "it covers the top bar", line: line)
    }

    func testASkillIsPickedInBothComposersAndBothLooks() {
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look)
            for place in ["thread", "new"] {
                if place == "thread" {
                    phone.openThread(Self.thread)
                } else {
                    showSidebar(phone)
                    phone.startThread(in: "calc")
                }
                let message = typing("Use $", in: phone)
                let first = phone.shown(phone.named("changelog"), "a skill of the project's own")
                XCTAssertGreaterThanOrEqual(first.frame.height, 44)
                let picked = NSPredicate(format: "label CONTAINS 'PR titles' AND label BEGINSWITH 'acme-skills:'")
                phone.see(phone.app.buttons.matching(picked).firstMatch, "one you picked in meh, and where it's from")
                isAboveTheKeyboard(phone)
                phone.shoot("skills-many-\(place)-\(look)")
                message.typeText("shi")
                phone.gone(phone.named("pr-writer"), "what doesn't match")
                isAboveTheKeyboard(phone)
                phone.shoot("skills-one-\(place)-\(look)")
                phone.tap("acme-skills:ship-it")
                says(message, "Use $acme-skills:ship-it ")
                phone.gone(phone.named("Skills"), "the list, once one is picked")
                XCTAssertTrue(phone.app.keyboards.firstMatch.isHittable, "the keyboard went away")
                message.typeText("then /write")
                phone.tap("acme-skills:write-tests")
                says(message, "Use $acme-skills:ship-it then /acme-skills:write-tests ")
                phone.shoot("skills-picked-\(place)-\(look)")
                clear(message)
            }
            phone.app.terminate()
        }
    }

    func testASkillThatsOffIsReviewedBeforeItsInTheMessage() {
        let phone = Phone(paired: true)
        phone.openThread(Self.thread)
        let message = typing("$hand", in: phone)
        phone.shown(phone.named("tickets:handover"), "a skill of a connector that isn't on")
        phone.shoot("skills-off")
        phone.tap("tickets:handover")
        phone.shown(phone.named("What it says"), "what's in the skill")
        phone.shoot("skills-review")
        phone.tap("Turn on")
        phone.gone(phone.named("What it says"), "the review, once it's on")
        let isWritten = NSPredicate(format: "value CONTAINS 'handover '")
        let written = XCTNSPredicateExpectation(predicate: isWritten, object: message)
        XCTAssertEqual(XCTWaiter.wait(for: [written], timeout: 10), .completed, "it says \(message.value ?? "nothing")")
        phone.shoot("skills-turned-on")
        clear(message)
    }

    func testTheListGoesWhenNothingMatchesOrTheCursorLeaves() throws {
        try needsKeys()
        let phone = Phone(paired: true)
        phone.openThread(Self.thread)
        let message = typing("", in: phone)
        waitForTheAgent(message, in: phone)
        message.typeText("/shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill")
        message.typeText("x")
        phone.gone(phone.named("Skills"), "the list, with no match")
        message.typeText(XCUIKeyboardKey.delete.rawValue)
        phone.shown(phone.named("acme-skills:ship-it"), "the skill, matching again")
        press(.leftArrow, in: message)
        phone.gone(phone.named("Skills"), "the list, with the cursor inside the name")
        press(.rightArrow, in: message)
        phone.shown(phone.named("acme-skills:ship-it"), "the skill, with the cursor back")
        message.typeText(" now")
        phone.gone(phone.named("Skills"), "the list, after a space")
        for _ in 0..<4 { press(.leftArrow, in: message) }
        phone.tap("acme-skills:ship-it")
        says(message, "/acme-skills:ship-it now")
        message.typeText("!")
        says(message, "/acme-skills:ship-it! now")
        clear(message)
    }

    func testTheListScrollsAndStaysInSightAboveALongMessage() {
        let phone = Phone(paired: true)
        showSidebar(phone)
        phone.startThread(in: "calc")
        let message = typing("$", in: phone)
        let list = phone.shown(phone.named("Skills"), "the list")
        let from = phone.shown(phone.named("changelog"), "the first row").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -60)))
        phone.gone(phone.named("changelog"), "the first row, once you scroll")
        XCTAssertTrue(phone.app.keyboards.firstMatch.isHittable, "scrolling put the keyboard away")
        phone.shoot("skills-scrolled")
        clear(message)
        message.typeText(String(repeating: "A line.\n", count: 14) + "$shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill, below a long message")
        XCTAssertGreaterThanOrEqual(list.frame.minY, topBar(phone).maxY, "the list covers the top bar")
        phone.shoot("skills-long-message")
        phone.tap("acme-skills:ship-it")
        phone.gone(list, "the list, once one is picked")
        clear(message)
    }

    func testTheListFollowsWhereANewThreadRuns() {
        let phone = Phone(paired: true)
        showSidebar(phone)
        phone.startThread(in: "calc")
        let message = typing("", in: phone)
        waitForTheAgent(message, in: phone)
        message.typeText("$shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill")
        phone.tap("Project")
        phone.pick("Anywhere", in: "Device")
        let picked = NSPredicate(format: "identifier == 'Project' AND label CONTAINS[c] ', anywhere, '")
        phone.see(phone.app.buttons.matching(picked).firstMatch, "the place you picked")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill, wherever it runs")
        phone.tap("acme-skills:ship-it")
        says(message, "$acme-skills:ship-it ")
        clear(message)
    }

    func testAKeyboardPicksASkillToo() throws {
        try needsKeys()
        let phone = Phone(paired: true)
        phone.openThread(Self.thread)
        let message = typing("$", in: phone)
        phone.shown(phone.named("changelog"), "every skill")
        press(.downArrow, in: message)
        XCTAssertTrue(phone.named("pr-writer").isSelected, "down goes to the next")
        phone.shoot("skills-keys")
        press(.upArrow, in: message)
        XCTAssertTrue(phone.named("changelog").isSelected, "up goes back")
        pressEnter(in: message)
        says(message, "$changelog ")
        message.typeText("$shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill")
        press(.tab, in: message)
        says(message, "$changelog $acme-skills:ship-it ")
        clear(message)
        message.typeText("Add a route for /it")
        phone.shown(phone.named("acme-skills:ship-it"), "what only has it further on")
        XCTAssertFalse(phone.named("acme-skills:ship-it").isSelected, "Enter would pick what wasn't meant")
        phone.shoot("skills-not-likely")
        pressEnter(in: message)
        says(message, "Add a route for /it\n")
        phone.gone(phone.named("Skills"), "the list, on a new line")
        clear(message)
    }

    func testAMessageThatNamesASkillGoesAndTheNextOneListsAgain() {
        let phone = Phone(paired: true)
        phone.openThread(Self.thread)
        let message = typing("quick: /shi", in: phone)
        phone.tap("acme-skills:ship-it")
        phone.tap("Send")
        phone.see(phone.page(saying: "ship-it"), "the message")
        message.typeText("$runbook-3")
        phone.shown(phone.named("acme-runbooks:runbook-3"), "a skill for the next message")
        showSidebar(phone)
        phone.openThread("Deploy the docs")
        XCTAssertFalse(phone.named("Skills").exists, "another thread shows this one's list")
        phone.shoot("skills-other-thread")
        showSidebar(phone)
        phone.openThread(Self.thread)
        focus(message)
        clear(message)
    }
}
