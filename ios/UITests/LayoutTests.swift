import XCTest

@MainActor
final class LayoutTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testTheSidebarComesAndGoes() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        let sidebar = phone.named("Jump to anything")
        if phone.hasColumns {
            phone.shown(sidebar, "the sidebar column")
            phone.swipeSidebarAway()
            sleep(1)
            XCTAssertTrue(sidebar.isHittable, "a swipe leaves the column where it is")
            phone.tap("Hide the sidebar")
            phone.gone(sidebar, "the sidebar, once hidden")
            phone.shoot("sidebar-hidden")
            phone.swipeFromLeftEdge()
            sleep(1)
            XCTAssertFalse(sidebar.isHittable, "a swipe from the edge doesn't bring the column back")
            phone.tap("Show the sidebar")
            phone.shown(sidebar, "the sidebar, brought back")
        } else {
            phone.gone(sidebar, "the sidebar, once a thread is open")
            phone.swipeFromLeftEdge()
            phone.shown(sidebar, "the sidebar, from the edge")
            phone.shoot("swiped-out")
            phone.swipeSidebarAway()
            phone.gone(sidebar, "the sidebar, swiped away")
        }
    }

    func testSwipingFromTheEdgePopsAPushedScreenBeforeOpeningTheSidebar() throws {
        let phone = Phone(paired: true)
        try XCTSkipIf(phone.hasColumns, "only a drawer competes with the left edge")
        let sidebar = phone.named("Jump to anything")
        phone.tap("Settings")
        phone.gone(sidebar, "the sidebar, once settings is open")
        phone.tap("Usage")
        phone.see(phone.named("Back"), "the back button on a pushed screen")
        phone.shoot("pushed-usage")

        let edge = phone.app.windows.firstMatch
            .coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: 4, dy: phone.window.height * 0.45))
        edge.press(
            forDuration: 0.05,
            thenDragTo: edge.withOffset(CGVector(dx: phone.window.width * 0.65, dy: 0)),
            withVelocity: .fast,
            thenHoldForDuration: 0
        )

        phone.shown(phone.named("Usage"), "settings after swiping back from usage")
        phone.shown(phone.named("Show the sidebar"), "the sidebar button on settings root")
        XCTAssertFalse(sidebar.isHittable, "swiping back pops the pushed screen instead of opening the sidebar")
        phone.shoot("popped-to-settings")

        phone.swipeFromLeftEdge()
        phone.shown(sidebar, "the sidebar, from settings root")
        phone.shoot("sidebar-from-settings")
    }

    func testTheSidebarStaysPutWhileYouTypeInTheComposer() throws {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        try XCTSkipUnless(phone.hasColumns, "a drawer covers the composer")
        let settings = phone.named("Settings")
        let before = settings.frame
        phone.named("Message").tap()
        phone.shown(phone.app.keyboards.firstMatch, "the keyboard, while typing")
        phone.shoot("sidebar-behind-keyboard")
        XCTAssertEqual(settings.frame, before, "the keyboard doesn't push the sidebar up")
    }

    func testLookingFromTheTopOfTheSidebar() {
        let phone = Phone(paired: true)
        phone.tap("Jump to anything")
        let field = phone.app.textFields["Jump to anything"]
        phone.shown(field, "the field, where the name was")
        field.typeText("Explain")
        phone.shown(phone.row("Explain what calc does"), "what it found")
        phone.shoot("looking")
        phone.tap("Stop looking")
        phone.gone(field, "the field, once you stop")
        phone.shown(phone.named("Settings"), "the whole sidebar, once you stop")
    }

    func testAnIPadKeepsColumnsAndTheChoiceWhenItTurns() throws {
        try XCTSkipUnless(UIDevice.current.userInterfaceIdiom == .pad, "only an iPad turns into columns both ways")
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        XCTAssertTrue(phone.hasColumns, "an iPad in portrait has a sidebar column")
        phone.shoot("ipad-portrait")
        phone.tap("Hide the sidebar")
        phone.gone(phone.named("Jump to anything"), "the hidden sidebar")
        phone.shoot("ipad-portrait-hidden")
        XCUIDevice.shared.orientation = .landscapeLeft
        phone.see(phone.named("Show the sidebar"), "the sidebar still hidden after turning")
        phone.shoot("ipad-landscape-hidden")
        phone.tap("Show the sidebar")
        phone.shown(phone.named("Jump to anything"), "the sidebar column in landscape")
        phone.shoot("ipad-landscape")
    }

    func testTheDuoSplitsAtTheCreaseAndKeepsTheDraftWhenFolded() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo folds") }
        hinge.angle = .pi
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        XCTAssertTrue(phone.hasColumns, "an open Duo has a sidebar column")
        phone.shoot("duo-open")

        hinge.angle = .pi / 2
        phone.see(phone.named("Hide the sidebar"), "columns, half folded")
        let crease = phone.window.midX
        let sidebar = phone.named("Settings").frame
        let composer = phone.see(phone.named("Message"), "the composer, half folded").frame
        phone.shoot("duo-half")
        XCTAssertLessThanOrEqual(sidebar.maxX, crease, "nothing of the sidebar crosses the crease")
        XCTAssertGreaterThan(sidebar.maxX, crease - 48, "the sidebar reaches the crease, less its gap")
        XCTAssertGreaterThan(composer.minX, crease + 16, "nothing of the thread crosses the crease")

        hinge.angle = .pi
        let message = phone.see(phone.named("Message"), "the composer")
        message.tap()
        message.typeText("Half a thought")
        hinge.angle = 0
        phone.see(phone.named("Show the sidebar"), "the phone layout, closed")
        phone.shoot("duo-closed")
        XCTAssertEqual(phone.named("Message").value as? String, "Half a thought", "the draft survives closing")

        hinge.angle = .pi
        phone.see(phone.named("Hide the sidebar"), "columns again, opened")
        phone.shoot("duo-reopened")
        XCTAssertEqual(phone.named("Message").value as? String, "Half a thought", "the draft survives opening")
    }
}
