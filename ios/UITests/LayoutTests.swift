import XCTest

@MainActor
final class LayoutTests: XCTestCase {
    private static let edge: CGFloat = 16

    override func setUp() async throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
    }

    func testTheSidebarComesAndGoes() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "a Duo has a page or a column, and buttons down the side")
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
            XCTAssertGreaterThan(sidebar.frame.maxX, phone.window.maxX - Self.edge, "the sidebar fills the screen")
            phone.swipeSidebarAway()
            phone.gone(sidebar, "the sidebar, swiped away")
        }
    }

    func testScrollingTheSidebarDiagonallyKeepsItOpen() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "a Duo has a page or a column, and buttons down the side")
        let phone = Phone(paired: true, look: "dark", mock: "crowd")
        try XCTSkipIf(phone.hasColumns, "only a drawer can be swiped away")
        let sidebar = phone.named("Jump to anything")
        phone.shown(sidebar, "the sidebar")
        let start = phone.app.windows.firstMatch
            .coordinate(withNormalizedOffset: CGVector(dx: 0.7, dy: 0.65))
        start.press(
            forDuration: 0.05,
            thenDragTo: start.withOffset(CGVector(dx: -110, dy: -260)),
            withVelocity: .fast,
            thenHoldForDuration: 0
        )
        sleep(1)
        XCTAssertTrue(sidebar.isHittable, "a diagonal vertical scroll leaves the sidebar open")
        XCTAssertGreaterThan(sidebar.frame.maxX, phone.window.maxX - Self.edge, "the sidebar stays in place")
        phone.swipeSidebarAway()
        phone.gone(sidebar, "the sidebar, swiped away after scrolling")
    }

    func testAFamilyFoldsByItsArrowAndKeepsWhatIsOpen() {
        XCUIDevice.shared.hinge?.angle = 0
        let phone = Phone(paired: true, look: "dark", mock: "crowd")
        let (parent, open) = ("Add unit conversions to calc", "Check temperature offsets")
        let (arrow, other) = (phone.named("Fold \(parent)"), phone.row("Document the new units"))
        phone.openThread(open)
        if !phone.hasColumns { phone.swipeFromLeftEdge() }
        phone.shown(other, "a subthread, unfolded")
        XCTAssertEqual(arrow.value as? String, "Unfolded")
        phone.shoot("family-unfolded")
        arrow.tap()
        phone.gone(other, "a subthread, once folded")
        phone.shown(phone.row(open), "the open subthread, folded")
        XCTAssertEqual(arrow.value as? String, "Folded")
        phone.shoot("family-folded")
        arrow.tap()
        phone.shown(other, "a subthread, unfolded again")
        phone.row(parent).tap()
        phone.shown(phone.named("Message"), "the parent's thread, by its title")
    }

    func testSwipingFromTheEdgePopsAPushedScreenBeforeOpeningTheSidebar() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "a closed Duo sends the pushed screen back")
        let phone = Phone(paired: true)
        try XCTSkipIf(phone.hasColumns, "only a drawer competes with the left edge")
        let sidebar = phone.named("Jump to anything")
        phone.tap("Settings")
        phone.gone(sidebar, "the sidebar, once settings is open")
        phone.tap("Usage")
        phone.see(phone.named("Back"), "the back button on a pushed screen")
        phone.shoot("pushed-usage")
        sleep(2)

        let edge = phone.app.windows.firstMatch
            .coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: 4, dy: phone.window.height * 0.45))
        edge.press(
            forDuration: 0.05,
            thenDragTo: edge.withOffset(CGVector(dx: phone.window.width * 0.65, dy: 0)),
            withVelocity: .fast,
            thenHoldForDuration: 0
        )
        sleep(2)
        XCTAssertFalse(phone.named("Back").exists, "swiping back leaves usage")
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
        sharesTheBottomLine(phone, "portrait")
        phone.shoot("ipad-portrait")
        phone.tap("Hide the sidebar")
        phone.gone(phone.named("Jump to anything"), "the hidden sidebar")
        phone.shoot("ipad-portrait-hidden")
        XCUIDevice.shared.orientation = .landscapeLeft
        phone.see(phone.named("Show the sidebar"), "the sidebar still hidden after turning")
        phone.shoot("ipad-landscape-hidden")
        phone.tap("Show the sidebar")
        phone.shown(phone.named("Jump to anything"), "the sidebar column in landscape")
        sharesTheBottomLine(phone, "landscape")
        phone.shoot("ipad-landscape")
    }

    func testAnIPadFillsTheHeightAfterTypingAndExpandingThePanel() throws {
        try XCTSkipUnless(UIDevice.current.userInterfaceIdiom == .pad, "only an iPad expands a panel beside columns")
        let phone = Phone(paired: true)
        XCUIDevice.shared.orientation = .landscapeLeft
        phone.openThread("Explain what calc does")
        phone.send("quick: say hello")
        phone.see(phone.page(saying: "say hello"), "the message")
        phone.tap("Changes and files")
        phone.shown(phone.named("Expand"), "the panel")
        phone.shoot("ipad-panel-after-typing")
        phone.tap("Expand")
        phone.shown(phone.named("Split"), "the expanded panel")
        phone.shoot("ipad-expanded-after-typing")
        phone.tap("Close panel")
        phone.shown(phone.named("Message box"), "the thread after closing the expanded panel")
        phone.shoot("ipad-after-close")
        sharesTheBottomLine(phone, "after closing expanded panel")
    }

    func testFoldingADuoKeepsYourPlaceAndWhatYouTyped() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo folds") }
        hinge.angle = 0
        let phone = Phone(paired: true)
        let (jump, message) = (phone.named("Jump to anything"), phone.named("Message"))
        let (list, back, threads) = (phone.named("Hide the list"), phone.named("Back"), phone.named("Threads"))
        phone.shown(phone.row("Explain what calc does"), "the list, closed")
        XCTAssertFalse(threads.exists, "closed, the list is all there is")
        phone.shoot("closed-list")

        hinge.angle = CGFloat.pi
        phone.shown(list, "the list as a column, opened")
        phone.shown(message, "the thread beside the list")
        phone.shoot("open-list")
        hinge.angle = CGFloat.pi / 2
        clearOfTheCrease(phone, "the list and a thread")
        phone.shoot("half-list")
        hinge.angle = 0
        phone.shown(jump, "the list again, closed")
        XCTAssertFalse(threads.exists, "closed on the list, not on the thread")

        phone.openThread("Add a subtract function")
        message.tap()
        message.typeText("Half a thought")
        phone.shoot("closed-typing")
        for (name, angle) in [("open", CGFloat.pi), ("half", CGFloat.pi / 2), ("closed", CGFloat(0))] {
            hinge.angle = angle
            phone.shown(message, "the thread, \(name)")
            XCTAssertEqual(message.value as? String, "Half a thought", "what you typed, \(name)")
            XCTAssertEqual(list.exists, angle > 0, "the list, \(name)")
        }

        phone.tap("Changes and files")
        phone.shown(back, "the changes, closed")
        XCTAssertFalse(threads.exists, "closed, the changes are all there is")
        for (name, angle) in [("open", CGFloat.pi), ("half", CGFloat.pi / 2)] {
            hinge.angle = angle
            phone.shown(back, "the changes, \(name)")
            phone.shown(message, "the thread beside its changes, \(name)")
            XCTAssertFalse(list.exists, "an open Duo shows the last two, \(name)")
            if angle < CGFloat.pi { clearOfTheCrease(phone, "a thread and its changes") }
        }
        hinge.angle = 0
        phone.shown(back, "the changes, closed again")
        phone.tap("Back")
        phone.shown(message, "the thread, one step back")
        XCTAssertEqual(message.value as? String, "Half a thought", "what you typed, after its changes")

        phone.tap("New thread")
        phone.shown(phone.named("Project"), "a new thread")
        message.tap()
        message.typeText("Something new")
        for angle in [CGFloat.pi, CGFloat.pi / 2, 0] {
            hinge.angle = angle
            phone.shown(message, "the new thread at \(angle)")
            XCTAssertEqual(message.value as? String, "Something new", "what you typed in a new thread, at \(angle)")
        }
        message.tap()
        message.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: "Something new".count))
        phone.tap("Threads")
        phone.shown(jump, "the list, one step back from a new thread")
        phone.openThread("Explain what calc does")
        phone.shown(threads, "a thread, closed")
        phone.swipeFromLeftEdge()
        phone.shown(jump, "the list, swiped back to")
    }

    func testEveryPaneOfADuoHasTheSameTopAndBottomLine() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo has panes with one top and bottom line") }
        hinge.angle = 0
        let title = "Coalesce token refresh requests"
        let phone = Phone(paired: true, mock: "typical")
        let (closed, open) = (CGFloat(48), CGFloat(44))
        onTheTopLine(phone.named("Logo"), closed, "the logo, closed")
        let first = phone.row(title).frame.minY
        phone.tap("Jump to anything")
        phone.shown(phone.app.textFields["Jump to anything"], "the search, where the logo was")
        XCTAssertEqual(phone.row(title).frame.minY, first, accuracy: 1, "the list stays where it is")
        phone.tap("Stop looking")
        onTheBottomLine(phone, ["New thread"], "the closed list")
        phone.shoot("top-closed-list")
        phone.openThread(title)
        let name = phone.named("Heading")
        onTheTopLine(name, closed, "a thread, closed")
        onTheBottomLine(phone, ["Message box", "New thread"], "a thread, closed")
        phone.shoot("top-closed-thread")
        typesAndReturnsToTheBottomLine(phone, "closed")
        phone.tap("Changes and files")
        onTheTopLine(phone.named("Changes"), closed, "its changes, closed")
        phone.shoot("top-closed-changes")
        for (fold, angle) in [("open", CGFloat.pi), ("half", CGFloat.pi / 2)] {
            hinge.angle = angle
            onTheTopLine(phone.named("Changes"), open, "its changes, \(fold)")
            onTheTopLine(name, open, "a thread beside its changes, \(fold)")
            onTheBottomLine(phone, ["Message box", "New thread"], "a thread beside its changes, \(fold)")
            phone.shoot("top-\(fold)-changes")
        }
        phone.tap("Back")
        for (fold, angle) in [("half", CGFloat.pi / 2), ("open", CGFloat.pi)] {
            hinge.angle = angle
            onTheTopLine(phone.named("Jump to anything"), open, "the list's head, \(fold)")
            onTheTopLine(name, open, "a thread beside the list, \(fold)")
            onTheBottomLine(phone, ["Settings", "Message box", "New thread"], "a thread beside the list, \(fold)")
            phone.shoot("top-\(fold)-list")
        }
        typesAndReturnsToTheBottomLine(phone, "open")
        phone.tap("New thread")
        phone.shown(phone.named("Greeting"), "the greeting")
        onTheBottomLine(phone, ["Settings", "Message box"], "a new thread beside the list")
        phone.shoot("bottom-open-new-thread")
        phone.tap("Settings")
        onTheTopLine(name, open, "settings, open")
        phone.shoot("top-open-settings")
        hinge.angle = 0
        onTheTopLine(name, closed, "settings, closed")
        phone.shoot("top-closed-settings")
    }

    func testTheSideGivesWayToTheKeyboardFromTheBottom() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo has buttons down the side") }
        hinge.angle = 0
        let phone = Phone(paired: true, mock: "typical")
        phone.openThread("Coalesce token refresh requests")
        let (new, pull) = (phone.named("New thread"), phone.named("Pull request"))
        phone.shown(new, "New thread, at the bottom")
        phone.shown(pull, "the pull request")
        let top = phone.named("Threads").frame
        phone.named("Message").tap()
        phone.shown(phone.app.keyboards.firstMatch, "the keyboard")
        phone.gone(new, "New thread, while typing")
        phone.gone(pull, "the pull request, while typing")
        XCTAssertEqual(phone.named("Threads").frame, top, "the top ones never move")
        phone.tap("More")
        let its = NSPredicate(format: "label BEGINSWITH 'Pull request #482'")
        phone.see(phone.app.collectionViews.buttons.matching(its).firstMatch, "the pull request, in More")
        phone.shoot("closed-typing-more")
    }

    func testTheMessageBoxNeverGoesUnderTheSideButtons() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo has buttons down the side") }
        hinge.angle = 0
        let phone = Phone(paired: true)
        let (message, keyboard) = (phone.named("Message"), phone.app.keyboards.firstMatch)
        phone.openThread("Explain what calc does")
        isBesideTheButtons(phone, ["Threads", "Changes and files", "More", "New thread"], "a thread")
        message.tap()
        phone.shown(keyboard, "the keyboard, in a thread")
        isBesideTheButtons(phone, ["Threads", "Changes and files", "More"], "a thread, while typing")
        phone.tap("Threads")
        phone.gone(keyboard, "the keyboard, in the list")
        phone.tap("New thread")
        phone.shown(phone.named("Greeting"), "the greeting")
        XCTAssertFalse(phone.named("New thread").exists, "a button to the page you're on")
        isBesideTheButtons(phone, ["Threads"], "a new thread")
        phone.shoot("box-new-thread")
        message.tap()
        phone.shown(keyboard, "the keyboard, in a new thread")
        message.typeText(String(repeating: "A line that's long enough to wrap at the end of the box.\n", count: 9))
        XCTAssertFalse(phone.named("Greeting").exists, "the greeting, while typing")
        isBesideTheButtons(phone, ["Threads"], "a long new thread")
        let (box, title) = (phone.named("Message box").frame, phone.named("Project").frame)
        XCTAssertGreaterThanOrEqual(box.minY, title.maxY, "the box covers the title")
        XCTAssertLessThanOrEqual(box.maxY, keyboard.frame.minY, "the keyboard covers the box")
        phone.shoot("box-long-draft")
        let said = message.value as? String ?? ""
        message.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: said.count))
    }

    func testAnOpenDuoHeldUprightKeepsItsTopBars() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo folds") }
        hinge.angle = CGFloat.pi
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        XCUIDevice.shared.orientation = .landscapeLeft
        phone.shown(phone.named("Hide the sidebar"), "the sidebar column, upright")
        XCTAssertFalse(phone.named("Hide the list").exists, "no buttons down the side, upright")
        phone.shoot("open-upright")
        hinge.angle = CGFloat.pi / 2
        phone.gone(phone.named("Hide the sidebar"), "the column, folded across")
        clearOfTheCrease(phone, "a thread above the list")
        phone.shoot("half-upright")
        hinge.angle = CGFloat.pi
    }

    private func onTheTopLine(_ element: XCUIElement, _ height: CGFloat, _ what: String) {
        let there = XCTNSPredicateExpectation(
            predicate: NSPredicate { [element] _, _ in
                MainActor.assumeIsolated { element.exists && abs(element.frame.midY - height) < 0.5 }
            }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [there], timeout: 10), .completed, "\(what) is at \(element.frame.midY), not \(height)")
    }

    private func onTheBottomLine(_ phone: Phone, _ names: [String], _ what: String) {
        for name in names {
            let element = phone.named(name)
            let there = XCTNSPredicateExpectation(
                predicate: NSPredicate { [phone, element] _, _ in
                    MainActor.assumeIsolated { element.exists && abs(phone.window.maxY - element.frame.midY - 40) < 0.5 }
                }, object: nil)
            XCTAssertEqual(
                XCTWaiter.wait(for: [there], timeout: 10), .completed,
                "\(what): \(name) has its middle \(phone.window.maxY - element.frame.midY) above the screen's end, not 40")
        }
    }

    private func sharesTheBottomLine(_ phone: Phone, _ way: String) {
        let box = phone.shown(phone.named("Message box"), "the message box, \(way)").frame
        let bell = phone.app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'Notifications'")).firstMatch
        for (name, element) in [("Settings", phone.named("Settings")), ("the bell", bell)] {
            XCTAssertEqual(element.frame.midY, box.midY, accuracy: 0.5, "\(name) isn't level with the message box, \(way)")
        }
    }

    private func typesAndReturnsToTheBottomLine(_ phone: Phone, _ fold: String) {
        let (keyboard, page) = (phone.app.keyboards.firstMatch, phone.named("Conversation"))
        phone.named("Message").tap()
        phone.shown(keyboard, "the keyboard, \(fold)")
        XCTAssertLessThan(phone.named("Message box").frame.maxY, keyboard.frame.minY, "the keyboard covers the box, \(fold)")
        page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(
            forDuration: 0.05, thenDragTo: page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)))
        phone.gone(keyboard, "the keyboard, once the conversation is dragged, \(fold)")
        onTheBottomLine(phone, ["Message box", "New thread"], "a thread after typing, \(fold)")
    }

    private func isBesideTheButtons(_ phone: Phone, _ buttons: [String], _ what: String) {
        sleep(1)
        let box = phone.see(phone.named("Message box"), "the message box").frame
        for name in buttons {
            let button = phone.shown(phone.named(name), "\(name), beside \(what)").frame
            XCTAssertLessThanOrEqual(box.maxX, button.minX, "\(what): the box goes under \(name)")
        }
    }

    private func clearOfTheCrease(_ phone: Phone, _ what: String) {
        sleep(1)
        let screen = phone.window
        let crease = screen.width > screen.height
            ? CGRect(x: screen.midX - 20, y: 0, width: 40, height: screen.height)
            : CGRect(x: 0, y: screen.midY - 20, width: screen.width, height: 40)
        for kind in [XCUIElement.ElementType.button, .staticText, .textView, .textField] {
            for element in phone.app.descendants(matching: kind).allElementsBoundByIndex where element.isHittable {
                let frame = element.frame
                XCTAssertFalse(frame.insetBy(dx: 1, dy: 1).intersects(crease), "\(what): \(element) is on the crease, at \(frame)")
            }
        }
    }
}
