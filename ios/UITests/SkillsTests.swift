import XCTest

@MainActor
final class SkillsTests: PhoneTests {
    private static let thread = "Explain what calc does"

    private func typing(_ words: String, in phone: Phone) -> XCUIElement {
        let message = phone.see(phone.named("Message"), "the composer")
        if !phone.keyboard.exists { focus(message) }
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
        Phone.comes(NSPredicate(format: "hasKeyboardFocus == true"), of: message, "the composer never had the keyboard")
    }

    private func needsKeys() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "XCUITest's plain key presses reach no field on the Duo")
    }

    private func topBar(_ phone: Phone) -> CGRect {
        if XCUIDevice.shared.hinge == nil { return (phone.hasColumns ? phone.named("Hide the sidebar") : phone.sidebarButton).frame }
        let place = phone.named("Project")
        return (place.exists ? place : phone.text(saying: Self.thread)).frame
    }

    private func press(_ key: XCUIKeyboardKey, in message: XCUIElement) {
        message.typeKey(key, modifierFlags: [])
    }

    private func pressEnter(in message: XCUIElement) {
        message.typeKey("\n", modifierFlags: [])
    }

    private func isAboveTheKeyboard(_ phone: Phone, line: UInt = #line) {
        let list = phone.named("Skills").frame
        let composer = phone.named("Message").frame
        let keyboard = phone.keyboard.frame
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
                    phone.showSidebar()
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
                phone.says("Use $acme-skills:ship-it ")
                phone.gone(phone.named("Skills"), "the list, once one is picked")
                XCTAssertTrue(phone.keyboard.isHittable, "the keyboard went away")
                message.typeText("then /write")
                phone.tap("acme-skills:write-tests")
                phone.says("Use $acme-skills:ship-it then /acme-skills:write-tests ")
                phone.shoot("skills-picked-\(place)-\(look)")
                phone.clear()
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
        phone.shown(phone.named("Skill contents"), "what's in the skill")
        phone.shoot("skills-review")
        phone.tap("Turn on")
        phone.gone(phone.named("Skill contents"), "the review, once it's on")
        let isWritten = NSPredicate(format: "value CONTAINS 'handover '")
        Phone.comes(isWritten, of: message, "it says \(message.value ?? "nothing")")
        phone.shoot("skills-turned-on")
        phone.clear()
    }

    func testTheReviewShowsWhatIsMissingOnlyWhenItNeedsTo() {
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look, mock: "typical")
            phone.openThread("Add unit conversions to calc")
            func review(_ name: String) {
                _ = typing(" $\(name)", in: phone)
                phone.shown(phone.named("acme-skills:\(name)"), name).tap()
                let reviews = phone.app.scrollViews.containing(.staticText, identifier: "Skill contents")
                let scroll = phone.rests(reviews.firstMatch, "the review")
                if scroll.frame.minY > phone.window.height * 0.4 {
                    let handle = scroll.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.02))
                    let top = phone.app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.1))
                    handle.press(forDuration: 0.05, thenDragTo: top)
                }
                phone.shown(phone.text(saying: "Turn on \(name)?"), "the review title")
                phone.shown(phone.named("Skill contents"), "the skill")
                phone.shoot("review-\(name)-\(look)")
            }

            review("look-closely")
            phone.shown(phone.text(saying: "marked where it is"), "the hidden character warning")
            phone.shown(phone.text(saying: "The last 12 KB"), "the size of the missing part")
            XCTAssertTrue(phone.named("Skill contents").label.contains("[U+202E]"))
            for (path, note) in [("SKILL.md", "Hidden characters"), ("logo.png", "Not text"), ("long.md", "Too long")] {
                let row = NSPredicate(format: "label CONTAINS %@ AND label CONTAINS %@", path, note)
                phone.shown(phone.app.staticTexts.matching(row).firstMatch, "\(note) beside \(path)")
            }
            phone.tap("Cancel")
            phone.gone(phone.named("Skill contents"), "the first review")
            review("write-docs")
            phone.shown(phone.app.staticTexts["scripts/run.sh"].firstMatch, "the plain skill's script")
            XCTAssertFalse(phone.text(saying: "marked where it is").exists)
            XCTAssertFalse(phone.text(saying: "too long to show").exists)
            XCTAssertFalse(phone.text(saying: "Not text").exists)
            phone.app.terminate()
        }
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
        phone.says("/acme-skills:ship-it now")
        message.typeText("!")
        phone.says("/acme-skills:ship-it! now")
        phone.clear()
    }

    func testTheListScrollsAndStaysInSightAboveALongMessage() {
        let phone = Phone(paired: true)
        phone.showSidebar()
        phone.startThread(in: "calc")
        let message = typing("$", in: phone)
        let list = phone.shown(phone.named("Skills"), "the list")
        let from = phone.shown(phone.named("changelog"), "the first row").coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -60)))
        phone.gone(phone.named("changelog"), "the first row, once you scroll")
        XCTAssertTrue(phone.keyboard.isHittable, "scrolling put the keyboard away")
        phone.shoot("skills-scrolled")
        phone.clear()
        message.typeText(String(repeating: "A line.\n", count: 14) + "$shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill, below a long message")
        XCTAssertGreaterThanOrEqual(list.frame.minY, topBar(phone).maxY, "the list covers the top bar")
        phone.shoot("skills-long-message")
        phone.tap("acme-skills:ship-it")
        phone.gone(list, "the list, once one is picked")
        phone.clear()
    }

    func testTheListFollowsWhereANewThreadRuns() {
        let phone = Phone(paired: true)
        phone.showSidebar()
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
        phone.says("$acme-skills:ship-it ")
        phone.clear()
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
        phone.says("$changelog ")
        message.typeText("$shi")
        phone.shown(phone.named("acme-skills:ship-it"), "the skill")
        press(.tab, in: message)
        phone.says("$changelog $acme-skills:ship-it ")
        phone.clear()
        message.typeText("Add a route for /it")
        phone.shown(phone.named("acme-skills:ship-it"), "what only has it further on")
        XCTAssertFalse(phone.named("acme-skills:ship-it").isSelected, "Enter would pick what wasn't meant")
        phone.shoot("skills-not-likely")
        pressEnter(in: message)
        phone.says("Add a route for /it\n")
        phone.gone(phone.named("Skills"), "the list, on a new line")
        phone.clear()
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
        phone.showSidebar()
        phone.openThread("Deploy the docs")
        XCTAssertFalse(phone.named("Skills").exists, "another thread shows this one's list")
        phone.shoot("skills-other-thread")
        phone.showSidebar()
        phone.openThread(Self.thread)
        focus(message)
        phone.clear()
    }
}
