import XCTest

@MainActor
final class LayoutTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testTheSidebarComesAndGoesBySwiping() {
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        let sidebar = phone.named("Jump to anything")
        if phone.hasColumns {
            phone.shown(sidebar, "the sidebar column")
            phone.swipeSidebarAway()
            phone.gone(sidebar, "the sidebar, swiped away")
            phone.shoot("swiped-away")
            phone.swipeFromLeftEdge()
            phone.shown(sidebar, "the sidebar, swiped back")
            phone.shoot("swiped-back")
        } else {
            phone.gone(sidebar, "the sidebar, once a thread is open")
            phone.swipeFromLeftEdge()
            phone.shown(sidebar, "the sidebar, from the edge")
            phone.shoot("swiped-out")
            phone.swipeSidebarAway()
            phone.gone(sidebar, "the sidebar, swiped away")
        }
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
        let sidebar = phone.named("Jump to anything").frame
        phone.shoot("duo-half")
        XCTAssertLessThanOrEqual(sidebar.maxX, crease, "nothing of the sidebar crosses the crease")
        XCTAssertGreaterThan(sidebar.maxX, crease - 64, "the sidebar reaches the crease, less its margins")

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
