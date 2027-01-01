import XCTest

@MainActor
final class LayoutTests: PhoneTests {
    private static let edge: CGFloat = 16

    func testTheSidebarComesAndGoes() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge != nil, "a Duo has a page or a column, and buttons down the side")
        let phone = Phone(paired: true)
        phone.openThread("Explain what calc does")
        let sidebar = phone.named("Jump to anything")
        if phone.hasColumns {
            phone.shown(sidebar, "the sidebar column")
            phone.swipeSidebarAway()
            phone.rests(sidebar, "the sidebar, once swiped")
            XCTAssertTrue(sidebar.isHittable, "a swipe leaves the column where it is")
            phone.tap("Hide the sidebar")
            phone.gone(sidebar, "the sidebar, once hidden")
            phone.shoot("sidebar-hidden")
            phone.swipeFromLeftEdge()
            phone.allRests()
            XCTAssertFalse(sidebar.isHittable, "a swipe from the edge doesn't bring the column back")
            phone.tap("Show the sidebar")
            phone.shown(sidebar, "the sidebar, brought back")
        } else {
            phone.gone(sidebar, "the sidebar, once a thread is open")
            phone.shown(phone.named("Threads"), "the button back to the threads")
            phone.swipeFromLeftEdge()
            phone.shown(sidebar, "the sidebar, from the edge")
            phone.shoot("swiped-out")
            XCTAssertGreaterThan(phone.named("Settings").frame.maxX, phone.window.maxX - Self.edge, "the sidebar fills the screen")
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
        phone.rests(sidebar, "the sidebar, once scrolled")
        XCTAssertTrue(sidebar.isHittable, "a diagonal vertical scroll leaves the sidebar open")
        XCTAssertGreaterThan(phone.named("Settings").frame.maxX, phone.window.maxX - Self.edge, "the sidebar stays in place")
        phone.swipeSidebarAway()
        phone.gone(sidebar, "the sidebar, swiped away after scrolling")
    }

    func testOpeningASubthreadFromOverviewKeepsOnlyTheParentInTheSidebar() {
        let phone = Phone(paired: true, look: "dark", mock: "crowd")
        let parent = "Add unit conversions to calc"
        let child = "Parse compound units"
        let sibling = "Document the new units"
        let grandchild = "Check temperature offsets"

        func nativeRow(_ title: String) -> XCUIElement {
            phone.app.buttons.matching(NSPredicate(format: "identifier == %@", title)).firstMatch
        }

        func checkSidebar(selected: Bool) {
            let row = phone.shown(nativeRow(parent), "the parent in the sidebar")
            XCTAssertEqual(row.isSelected, selected, "the parent row follows the open thread")
            XCTAssertFalse(nativeRow(child).exists)
            XCTAssertFalse(nativeRow(sibling).exists)
            XCTAssertFalse(nativeRow(grandchild).exists)
        }

        let hasColumns = phone.hasColumns
        checkSidebar(selected: false)
        phone.openThread(parent)
        phone.showSidebar()
        checkSidebar(selected: true)
        phone.shoot("parent-selected")
        if !hasColumns { phone.openThread(parent) }

        phone.tap("Overview")
        phone.shown(phone.text(saying: "Subthreads"), "the subthreads in Overview")
        phone.shown(nativeRow(sibling), "the other direct child")
        let subthread = phone.shown(nativeRow(child), "the subthread to open")
        phone.shoot("subthreads-in-overview")
        subthread.tap()
        let parentLink = phone.shown(phone.named("Back to \(parent)"), "the subthread's link to its parent")
        let heading = XCUIDevice.shared.hinge == nil ? parentLink : phone.named("Heading")
        XCTAssertTrue(heading.label.contains(child))
        phone.shoot("subthread-open")

        if !hasColumns {
            phone.tap("Overview")
            phone.shown(nativeRow(grandchild), "the nested subthread").tap()
            phone.shown(phone.named("Back to \(child)"), "the link back to the child outside Overview").tap()
            phone.shown(parentLink, "the child again")
            phone.showSidebar()
        }
        checkSidebar(selected: true)
        phone.shoot("parent-still-selected")
    }

    func testSwipingFromTheEdgePopsAPushedScreenBeforeOpeningTheSidebar() throws {
        let phone = Phone(paired: true)
        try XCTSkipIf(phone.hasColumns, "only a drawer competes with the left edge")
        let sidebar = phone.named("Jump to anything")
        phone.tap("Settings")
        phone.gone(sidebar, "the sidebar, once settings is open")
        phone.tap("Devices")
        phone.see(phone.named("Back"), "the back button on a pushed screen")
        phone.rests(phone.named("Back"), "the pushed screen")
        phone.shoot("pushed-devices")

        phone.swipeBack()
        phone.leaves(phone.named("Back"), "devices, once swiped back,")
        phone.shown(phone.named("Devices"), "settings after swiping back from devices")
        phone.shown(phone.named("Threads"), "the button back to the threads on settings root")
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
        let jump = phone.named("Jump to anything")
        let before = jump.frame
        phone.named("Message").tap()
        phone.shown(phone.keyboard, "the keyboard, while typing")
        phone.shoot("sidebar-behind-keyboard")
        XCTAssertEqual(jump.frame, before, "the keyboard doesn't push the sidebar up")
    }

    func testLookingFromTheBottomOfTheSidebar() {
        let phone = Phone(paired: true)
        let field = phone.app.textFields["Jump to anything"]
        phone.shown(field, "the search pill at the bottom")
        field.tap()
        field.typeText("calc")
        phone.shown(phone.row("Explain what calc does"), "a thread it found")
        phone.shown(phone.row("New thread in calc"), "a place to go, below the threads")
        phone.shoot("looking")
        phone.tap("Stop looking")
        phone.shown(phone.named("New thread"), "the whole sidebar, once you stop")
    }

    func testAnIPadKeepsColumnsAndTheChoiceWhenItTurns() throws {
        try XCTSkipUnless(Phone.isPad, "only an iPad turns into columns both ways")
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
        try XCTSkipUnless(Phone.isPad, "only an iPad expands a panel beside columns")
        let phone = Phone(paired: true)
        XCUIDevice.shared.orientation = .landscapeLeft
        phone.openThread("Explain what calc does")
        phone.send("quick: say hello")
        phone.see(phone.page(saying: "say hello"), "the message")
        phone.tap("Overview")
        phone.shown(phone.named("Expand"), "the panel")
        phone.shoot("ipad-panel-after-typing")
        phone.tap("Expand")
        phone.shown(phone.named("Split"), "the expanded panel")
        phone.shoot("ipad-expanded-after-typing")
        phone.closePanel()
        phone.shown(phone.named("Message box"), "the thread after closing the expanded panel")
        phone.shoot("ipad-after-close")
        sharesTheBottomLine(phone, "after closing expanded panel")
    }

    func testFoldingADuoKeepsYourPlaceAndWhatYouTyped() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo folds") }
        let phone = Phone(paired: true)
        let (jump, message) = (phone.named("Jump to anything"), phone.named("Message"))
        let (list, back, threads) = (phone.named("Hide the list"), phone.named("Back"), phone.named("Threads"))
        phone.shown(phone.row("Explain what calc does"), "the list, closed")
        XCTAssertFalse(threads.exists, "closed, the list is all there is")
        phone.shoot("closed-list")

        hinge.angle = CGFloat.pi
        phone.see(list, "the list as a column, opened").tap()
        phone.see(threads, "the button that brings the list back, once you hide it").tap()
        phone.see(list, "the list as a column again")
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
            if angle > 0 { phone.see(list, "the list, \(name)") } else { phone.leaves(list, "the list, \(name),") }
            phone.shown(message, "the thread, \(name)")
            XCTAssertEqual(message.value as? String, "Half a thought", "what you typed, \(name)")
        }

        phone.tap("Overview")
        phone.shown(back, "the list of the panel, closed")
        XCTAssertFalse(threads.exists, "closed, the panel is all there is")
        picksFromAllModels(phone)
        phone.tap("Overview")
        phone.shown(back, "the list of the panel, after picking a model")
        let (up, file) = (phone.named("Up"), phone.named("calc.py"))
        XCTAssertFalse(up.exists, "nothing is above the list")
        phone.tap("Files")
        phone.shown(file, "the files, closed")
        for (name, angle) in [("open", CGFloat.pi), ("half", CGFloat.pi / 2)] {
            hinge.angle = angle
            phone.shown(back, "the panel, \(name)")
            phone.shown(message, "the thread beside its panel, \(name)")
            XCTAssertFalse(list.exists, "an open Duo shows the last two, \(name)")
            phone.shown(file, "the files, \(name)")
            phone.shown(up, "the way back to the list, \(name)")
            phone.shoot("\(name)-files")
            if angle < CGFloat.pi { clearOfTheCrease(phone, "a thread and its panel") }
        }
        hinge.angle = 0
        phone.shown(back, "the panel, closed again")
        phone.shown(file, "the files, closed again")
        up.tap()
        phone.shown(phone.named("Changes"), "the list, one page up")
        phone.tap("Back")
        phone.shown(message, "the thread, one step back")
        XCTAssertEqual(message.value as? String, "Half a thought", "what you typed, after its panel")

        phone.tap("New thread")
        phone.see(phone.named("Project"), "a new thread")
        message.tap()
        message.typeText("Something new")
        for angle in [CGFloat.pi, CGFloat.pi / 2, 0] {
            hinge.angle = angle
            phone.shown(message, "the new thread at \(angle)")
            XCTAssertEqual(message.value as? String, "Something new", "what you typed in a new thread, at \(angle)")
        }
        message.tap()
        phone.clear()
        phone.tap("Threads")
        phone.shown(jump, "the list, one step back from a new thread")
        phone.openThread("Explain what calc does")
        phone.shown(threads, "a thread, closed")
        phone.swipeFromLeftEdge()
        phone.shown(jump, "the list, swiped back to")
    }

    private func picksFromAllModels(_ phone: Phone) {
        phone.tap("More")
        phone.shown(phone.choice("Archive"), "all of the menu")
        phone.shoot("closed-menu")
        phone.choice("Model").tap()
        phone.choice("More models").tap()
        phone.choice("All models").tap()
        phone.shown(phone.app.textFields["Search models"], "the search, over the thread")
        phone.shoot("closed-all-models")
        phone.pick("Opus 4.7", closing: false)
        let its = NSPredicate(format: "identifier == 'Model' AND label CONTAINS 'Opus 4.7'")
        phone.see(phone.app.buttons.matching(its).firstMatch, "the menu, with the model you picked")
        phone.closeTheMenu()
    }

    func testEveryPaneOfADuoHasTheSameTopAndBottomLine() throws {
        guard let hinge = XCUIDevice.shared.hinge else { throw XCTSkip("only an iPhone Duo has panes with one top and bottom line") }
        let title = "Coalesce token refresh requests"
        let phone = Phone(paired: true, mock: "typical")
        let (closed, open) = (CGFloat(48), CGFloat(44))
        onTheTopLine(phone.named("Logo"), closed, "the logo, closed")
        onTheBottomLine(phone, ["Jump to anything", "New thread"], "the closed list")
        phone.shoot("top-closed-list")
        phone.openThread(title)
        let name = phone.named("Heading")
        onTheTopLine(name, closed, "a thread, closed")
        onTheBottomLine(phone, ["Message box", "New thread"], "a thread, closed")
        phone.shoot("top-closed-thread")
        typesAndReturnsToTheBottomLine(phone, "closed")
        phone.tap("Overview")
        phone.tap("Changes")
        onTheTopLine(phone.named("Up"), closed, "its changes, closed")
        phone.shoot("top-closed-changes")
        let (folded, unfolded) = (phone.named("src/auth/refresh.rs"), phone.named("tests/auth_refresh.rs"))
        unfolded.tap()
        folded.tap()
        foldsAsYouLeftIt(folded, unfolded, "closed")
        for (fold, angle) in [("open", CGFloat.pi), ("half", CGFloat.pi / 2)] {
            hinge.angle = angle
            foldsAsYouLeftIt(folded, unfolded, fold)
            onTheTopLine(phone.named("Up"), open, "its changes, \(fold)")
            onTheTopLine(name, open, "a thread beside its changes, \(fold)")
            onTheBottomLine(phone, ["Message box", "New thread"], "a thread beside its changes, \(fold)")
            phone.shoot("top-\(fold)-changes")
        }
        phone.tap("Back")
        for (fold, angle) in [("half", CGFloat.pi / 2), ("open", CGFloat.pi)] {
            hinge.angle = angle
            onTheTopLine(phone.named("Settings"), open, "the list's head, \(fold)")
            onTheTopLine(name, open, "a thread beside the list, \(fold)")
            onTheBottomLine(phone, ["Jump to anything", "Message box", "New thread"], "a thread beside the list, \(fold)")
            phone.shoot("top-\(fold)-list")
        }
        typesAndReturnsToTheBottomLine(phone, "open")
        phone.tap("New thread")
        phone.shown(phone.named("Greeting"), "the greeting")
        onTheBottomLine(phone, ["Jump to anything", "Message box"], "a new thread beside the list")
        phone.shoot("bottom-open-new-thread")
        phone.tap("Settings")
        onTheTopLine(name, open, "settings, open")
        phone.shoot("top-open-settings")
        hinge.angle = 0
        onTheTopLine(name, closed, "settings, closed")
        phone.shoot("top-closed-settings")
    }

    func testTheSideGivesWayToTheKeyboardFromTheBottom() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge == nil, "only an iPhone Duo has buttons down the side")
        let phone = Phone(paired: true, mock: "typical")
        phone.openThread("Coalesce token refresh requests")
        let (new, pull) = (phone.named("New thread"), phone.named("Pull request"))
        phone.shown(new, "New thread, at the bottom")
        phone.shown(pull, "the pull request")
        let top = phone.named("Threads").frame
        phone.named("Message").tap()
        phone.shown(phone.keyboard, "the keyboard")
        phone.gone(new, "New thread, while typing")
        phone.gone(pull, "the pull request, while typing")
        XCTAssertEqual(phone.named("Threads").frame, top, "the top ones never move")
        phone.tap("More")
        let its = NSPredicate(format: "identifier BEGINSWITH 'Pull request #482'")
        phone.see(phone.app.buttons.matching(its).firstMatch, "the pull request, in More")
        phone.shoot("closed-typing-more")
    }

    func testTheMessageBoxNeverGoesUnderTheSideButtons() throws {
        try XCTSkipIf(XCUIDevice.shared.hinge == nil, "only an iPhone Duo has buttons down the side")
        let phone = Phone(paired: true)
        let (message, keyboard) = (phone.named("Message"), phone.keyboard)
        phone.openThread("Explain what calc does")
        isBesideTheButtons(phone, ["Threads", "Overview", "More", "New thread"], "a thread")
        message.tap()
        phone.shown(keyboard, "the keyboard, in a thread")
        isBesideTheButtons(phone, ["Threads", "Overview", "More"], "a thread, while typing")
        phone.tap("Threads")
        phone.gone(keyboard, "the keyboard, in the list")
        phone.tap("New thread")
        phone.shown(phone.named("Greeting"), "the greeting")
        XCTAssertFalse(phone.named("New thread").exists, "a button to the page you're on")
        isBesideTheButtons(phone, ["Threads", "Settings"], "a new thread")
        phone.shown(phone.bell, "the bell, beside a new thread")
        onTheBottomLine(phone, ["Settings", "Message box"], "a new thread, closed")
        phone.shoot("box-new-thread")
        message.tap()
        phone.shown(keyboard, "the keyboard, in a new thread")
        phone.gone(phone.named("Settings"), "Settings, while typing")
        phone.gone(phone.bell, "the bell, while typing")
        message.typeText(String(repeating: "A line that's long enough to wrap at the end of the box.\n", count: 9))
        XCTAssertFalse(phone.named("Greeting").exists, "the greeting, while typing")
        isBesideTheButtons(phone, ["Threads"], "a long new thread")
        let (box, title) = (phone.named("Message box").frame, phone.named("Project").frame)
        XCTAssertGreaterThanOrEqual(box.minY, title.maxY, "the box covers the title")
        XCTAssertLessThanOrEqual(box.maxY, keyboard.frame.minY, "the keyboard covers the box")
        phone.shoot("box-long-draft")
        phone.clear()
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
    }

    private func foldsAsYouLeftIt(_ folded: XCUIElement, _ unfolded: XCUIElement, _ fold: String) {
        for (file, value) in [(folded, "Folded"), (unfolded, "Unfolded")] {
            Phone.comes("a changed file isn't \(value) any more, \(fold)") {
                file.exists && file.value as? String == value
            }
        }
    }

    private func onTheTopLine(_ element: XCUIElement, _ height: CGFloat, _ what: String) {
        Phone.comes("\(what) is at \(element.frame.midY), not \(height)") {
            element.exists && abs(element.frame.midY - height) < 0.5
        }
    }

    private func onTheBottomLine(_ phone: Phone, _ names: [String], _ what: String) {
        for name in names {
            let element = phone.named(name)
            let above = { @MainActor in phone.window.maxY - element.frame.midY }
            Phone.comes("\(what): \(name) has its middle \(above()) above the screen's end, not 40") {
                element.exists && abs(above() - 40) < 0.5
            }
        }
    }

    private func sharesTheBottomLine(_ phone: Phone, _ way: String) {
        let box = phone.shown(phone.named("Message box"), "the message box, \(way)").frame
        for (name, element) in [("Settings", phone.named("Settings")), ("the bell", phone.bell)] {
            XCTAssertEqual(element.frame.midY, box.midY, accuracy: 0.5, "\(name) isn't level with the message box, \(way)")
        }
    }

    private func typesAndReturnsToTheBottomLine(_ phone: Phone, _ fold: String) {
        let keyboard = phone.keyboard
        phone.named("Message").tap()
        phone.shown(keyboard, "the keyboard, \(fold)")
        XCTAssertLessThan(phone.named("Message box").frame.maxY, keyboard.frame.minY, "the keyboard covers the box, \(fold)")
        phone.dragTheConversationDown()
        phone.gone(keyboard, "the keyboard, once the conversation is dragged, \(fold)")
        onTheBottomLine(phone, ["Message box", "New thread"], "a thread after typing, \(fold)")
    }

    private func isBesideTheButtons(_ phone: Phone, _ buttons: [String], _ what: String) {
        phone.allRests()
        let box = phone.see(phone.named("Message box"), "the message box").frame
        for name in buttons {
            let button = phone.shown(phone.named(name), "\(name), beside \(what)").frame
            XCTAssertLessThanOrEqual(box.maxX, button.minX, "\(what): the box goes under \(name)")
        }
    }

    private func clearOfTheCrease(_ phone: Phone, _ what: String) {
        phone.allRests()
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
