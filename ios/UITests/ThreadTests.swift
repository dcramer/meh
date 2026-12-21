import XCTest

@MainActor
final class ThreadTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testAThreadRunsOnTheDeviceYouPick() {
        let phone = Phone(paired: true)
        phone.startThread(in: "calc")
        phone.tap("Project")
        phone.see(phone.choice("studio"), "the second device")
        phone.shoot("devices")
        phone.pick("studio")
        phone.see(phone.named("Notice"), "that it clones calc there first")
        phone.shoot("device-picked")
        phone.send("quick: say where you are")
        phone.see(phone.page(saying: "say where you are"), "the thread it started")
        phone.see(phone.text(saying: "studio"), "the device it runs on")
        phone.shoot("started-on-studio")
    }

    func testAModelIsPickedForANewThreadAndForOneThatRuns() {
        let phone = Phone(paired: true)
        phone.tap("New thread")
        phone.tap("Model")
        phone.see(phone.named("More models"), "that there are more")
        phone.shoot("models")
        phone.pick("Sonnet 5.5")
        phone.tap("Model")
        phone.pick("Effort")
        phone.shoot("efforts")
        phone.pick("Extra high")
        phone.shoot("model-picked")
        phone.send("quick: say which model you are")
        phone.see(phone.page(saying: "say which model"), "the thread it started")
        phone.tap("Model")
        phone.see(phone.named("Opus 5.5"), "the thread's models")
        phone.shoot("thread-model")
        phone.pick("Opus 5.5")
        phone.see(phone.page(saying: "Switched to Opus 5.5, extra high effort."), "that it switched")
        phone.shoot("model-switched")
    }

    func testAnotherProfilesModelIsPickedInOneStep() {
        let phone = Phone(paired: true, mock: "typical")
        phone.tap("New thread")
        let model = phone.see(phone.named("Model"), "the model")
        XCTAssertEqual(model.label, "Model Claude Pro, high effort")
        model.tap()
        phone.pick("Codex Pro")
        let picked = NSPredicate(format: "identifier == 'Model' AND label == 'Model Codex Pro, high effort'")
        phone.see(phone.app.buttons.matching(picked).firstMatch, "the other profile's model, with the same effort")
        phone.shoot("profile-picked")
    }

    func testHoldingAMessageCopiesAllOfIt() {
        let phone = Phone(paired: true)
        let message = "quick: say why the sky is blue"
        phone.tap("New thread")
        phone.send(message)
        phone.see(phone.app.webViews.staticTexts[message].firstMatch, "the message").press(forDuration: 1)
        let copy = phone.see(phone.app.menuItems["Copy message"].firstMatch, "what holding it offers")
        phone.shoot("message-held")
        copy.tap()
        let composer = phone.see(phone.named("Message"), "the composer")
        composer.tap()
        composer.press(forDuration: 1.2)
        phone.see(phone.app.menuItems["Paste"], "Paste, in the menu").tap()
        let pasted = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value == %@", message), object: composer)
        XCTAssertEqual(XCTWaiter.wait(for: [pasted], timeout: 10), .completed, "the whole message is copied")
    }

    func testAThreadIsRenamedPinnedAndArchived() {
        let phone = Phone(paired: true)
        phone.openThread("Deploy the docs")
        phone.tap("More")
        phone.see(phone.named("Archive"), "the thread's menu")
        phone.shoot("more")
        phone.tap("Rename")
        let title = phone.see(phone.app.alerts.textFields.firstMatch, "the title")
        title.typeText(" again")
        phone.shoot("rename")
        phone.app.alerts.buttons["Rename"].tap()
        phone.see(phone.text(saying: "Deploy the docs again"), "its new title")
        if !phone.hasColumns { phone.tap("Show the sidebar") }
        phone.see(phone.row("Deploy the docs again"), "its row").press(forDuration: 1)
        phone.see(phone.named("Archive"), "the row's menu")
        phone.shoot("row-menu")
        phone.tap("Pin")
        phone.gone(phone.named("Pin"), "the menu")
        phone.see(phone.row("Deploy the docs again"), "its row, pinned").press(forDuration: 1)
        phone.see(phone.named("Unpin"), "that it's pinned")
        phone.tap("Archive")
        phone.gone(phone.row("Deploy the docs again"), "the archived row")
        phone.shoot("archived")
    }

    func testArchivingWhatRunsAsksFirst() {
        let phone = Phone(paired: true)
        phone.start("long: port calc to Go")
        phone.tap("More")
        phone.tap("Archive")
        let asks = phone.see(phone.app.alerts.firstMatch, "what archiving stops")
        phone.shoot("archiving-asks")
        asks.buttons["Cancel"].tap()
        phone.see(phone.named("More"), "the thread, which stays")
    }
}
