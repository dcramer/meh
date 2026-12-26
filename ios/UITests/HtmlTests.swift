import XCTest

final class HtmlTests: PhoneTests {
    private func page(in phone: Phone) -> XCUIElement { phone.app.webViews["Page"].firstMatch }

    private func button(_ words: String, in phone: Phone) -> XCUIElement {
        page(in: phone).buttons.matching(NSPredicate(format: "label BEGINSWITH %@", words)).firstMatch
    }

    private func opensPanel(_ name: String, of thread: String = "Fix the session timeout banner", look: String? = nil) -> Phone {
        let phone = Phone(paired: true, look: look, mock: "parts")
        phone.openThread(thread)
        showsPanel(name, in: phone)
        return phone
    }

    private func showsPanel(_ name: String, in phone: Phone) {
        phone.tap("Overview")
        phone.tap(name)
        phone.see(page(in: phone), "\(name), in HTML")
    }

    private func opensPage(_ name: String, look: String? = nil) -> Phone {
        let phone = Phone(paired: true, look: look, mock: "parts")
        phone.see(phone.named("Jump to anything"), "the search").tap()
        phone.app.typeText(name.lowercased())
        phone.tap(name)
        phone.see(page(in: phone), "\(name), in HTML")
        return phone
    }

    private func drags(_ element: XCUIElement, from: CGVector, by: CGVector) {
        let start = element.coordinate(withNormalizedOffset: from)
        start.press(forDuration: 0.05, thenDragTo: start.withOffset(by), withVelocity: .default, thenHoldForDuration: 0.1)
    }

    private func pauses(_ phone: Phone, _ why: String, while covers: () -> Void) {
        let its = page(in: phone).staticTexts.matching(NSPredicate(format: "label MATCHES '(Never paused|Paused .*)'")).firstMatch
        let before = Int(phone.see(its, "how often the page paused").label.filter(\.isNumber)) ?? 0
        covers()
        phone.see(page(in: phone).staticTexts["Paused \(before + 1)"].firstMatch, "that the page paused behind \(why)")
    }

    private func staysCovered() {
        Phone.never("the page wasn't covered for long enough") { false }
    }

    private func isOnItsSide(_ phone: Phone) -> Bool { phone.window.width > phone.window.height }

    func testATapADragAndAPinchBelongToTheGraph() {
        let phone = opensPanel("Graph")
        let (graph, box) = (page(in: phone), button("Cart page", in: phone))
        phone.rests(box, "a thread, in the graph")
        phone.shoot("graph-panel")
        box.tap()
        let opens = button("Open the thread", in: phone)
        phone.shown(opens, "the thread's details")
        phone.rests(box, "the thread, beside its details")
        phone.shoot("graph-details")
        button("Close", in: phone).tap()
        phone.gone(opens, "the details")
        let ways: [(String, CGVector, CGVector)] = [
            ("down", CGVector(dx: 0.5, dy: 0.05), CGVector(dx: 0, dy: 120)),
            ("from the left edge", CGVector(dx: 0.03, dy: 0.6), CGVector(dx: 120, dy: 0)),
        ]
        for (way, from, by) in ways {
            let before = phone.rests(box, "the thread, before a drag \(way)").frame
            drags(graph, from: from, by: by)
            Phone.comes("a drag \(way) didn't move the graph") {
                abs(box.frame.minX - before.minX - by.dx) < 25 && abs(box.frame.minY - before.minY - by.dy) < 25
            }
        }
        phone.shoot("graph-dragged")
        let whole = phone.rests(box, "the thread, before a pinch").frame.height
        graph.pinch(withScale: 1.4, velocity: 1)
        XCTAssertGreaterThan(phone.rests(box, "the thread, after a pinch").frame.height, whole * 1.1, "a pinch zooms")
        phone.shoot("graph-pinched")
        XCTAssertTrue(phone.named("Panel title").isHittable, "the panel is still there")

        if !Phone.isPad, XCUIDevice.shared.hinge == nil {
            drags(phone.named("Panel title"), from: CGVector(dx: 0.5, dy: 0.5), by: CGVector(dx: 0, dy: 600))
            phone.gone(graph, "the panel, pulled down by its title")
        }
    }

    func testAnActionAsksFirstAndAFilterTakesItsPlace() {
        let phone = opensPanel("Progress")
        button("Cart page", in: phone).tap()
        let asks = button("Ask how far it is", in: phone)
        phone.shown(asks, "what a thread has").tap()
        let question = phone.app.alerts.firstMatch
        phone.see(question, "the question")
        phone.shoot("html-asks")
        question.buttons["Cancel"].firstMatch.tap()
        phone.see(phone.page(saying: "It wasn't confirmed"), "what the page heard of a no")
        asks.tap()
        phone.see(question.buttons["Continue"].firstMatch, "the question again").tap()
        phone.gone(phone.page(saying: "It wasn't confirmed"), "the no, once it's done")
        phone.gone(question, "the question")

        button("Only what's working", in: phone).tap()
        Phone.never("the filter took the page away") { !self.page(in: phone).exists }
        phone.shoot("html-filtered")
        phone.back()
        phone.shown(phone.named("Progress"), "the list, one step back from a filter")
    }

    func testAQuestionOfAPageIsANoUnlessYouContinue() {
        let phone = opensPanel("Checks")
        let (run, question) = (button("Run the action", in: phone), phone.app.alerts["Run it?"].firstMatch)
        for (number, name, says) in [(1, "Continue", "done"), (2, "Cancel", "It wasn't confirmed"), (3, "Continue", "done")] {
            phone.shown(run, "the action's button").tap()
            phone.see(question.buttons[name].firstMatch, "the question").tap()
            phone.see(phone.page(saying: "Action \(number): \(says)"), "the answer to \(name)")
            phone.gone(question, "the question")
        }
        let other = phone.see(phone.page(saying: "meh://thread/"), "a link to another thread").label
        run.tap()
        phone.see(question, "the question, before another thread opens")
        XCUIDevice.shared.system.open(URL(string: other)!)
        let open = Phone.system.buttons["Open"]
        if Phone.mayCome(open) { open.tap() }
        phone.gone(question, "the question, with its panel")
        phone.shoot("html-question-gone")
        phone.showSidebar()
        phone.openThread("Fix the session timeout banner")
        showsPanel("Checks", in: phone)
        Phone.never("the old question came back") { question.exists }
        run.tap()
        phone.see(question.buttons["Continue"].firstMatch, "a new question").tap()
        phone.see(phone.page(saying: "Action 1: done"), "the new page's answer")
    }

    func testAPagePausesWhileSomethingCoversIt() {
        let phone = opensPanel("Checks", of: "Speed up invoice export queries")
        pauses(phone, "the home screen") {
            if XCUIDevice.shared.hinge == nil { XCUIDevice.shared.press(.home) } else { Phone.system.activate() }
            Phone.comes("the app never left the screen") { phone.app.state != .runningForeground }
            staysCovered()
            phone.app.activate()
            phone.isInFront()
        }
        guard phone.named("Expand").exists else { return }
        pauses(phone, "a menu") {
            phone.tap("More")
            phone.choice("Model")
            staysCovered()
            phone.shoot("html-behind-a-menu")
            phone.closeTheMenu()
        }
        pauses(phone, "a sheet") {
            phone.tap("Usage")
            let others = phone.shown(phone.text(saying: "Other profiles"), "the profile's limits")
            staysCovered()
            phone.shoot("html-behind-a-sheet")
            let bottom = phone.app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.99))
            others.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).press(forDuration: 0.05, thenDragTo: bottom)
            phone.gone(others, "the limits, once swiped away")
        }
    }

    func testAProjectsPagePausesBehindTheSidebar() {
        let phone = opensPage("Checks")
        guard !phone.hasColumns else { return }
        pauses(phone, "the sidebar") {
            phone.showSidebar()
            staysCovered()
            phone.shoot("html-behind-the-sidebar")
            phone.swipeSidebarAway()
        }
    }

    func testOnlyATapOpensAThreadOrALink() {
        let phone = opensPanel("Checks")
        phone.see(phone.page(saying: "The thread: It needs a click or a key"), "a thread, without a tap")
        phone.see(phone.page(saying: "The link: It needs a click or a key"), "a link, without a tap")
        phone.shoot("html-without-a-tap")
        XCTAssertEqual(phone.app.state, .runningForeground, "the link opened without a tap")

        button("Open the link", in: phone).tap()
        Phone.comes("the link never opened") { phone.app.state != .runningForeground }
        phone.app.activate()
        phone.isInFront()
        phone.see(phone.page(saying: "The link opened"), "what the page heard")

        let isBeside = phone.named("Expand").exists
        if isBeside { phone.tap("Expand") }
        button("Open the thread", in: phone).tap()
        phone.shown(phone.named("Message box"), "the messages of the thread you're in")
        if !isBeside { phone.gone(page(in: phone), "the panel") }
        XCTAssertFalse(phone.named("Back").exists && !isBeside, "nothing is behind the thread you're in")
        phone.shoot("html-own-thread")
    }

    func testAnAccountsPageKeepsItsDragsAndItsTitleDoesnt() {
        let phone = opensPage("Busy hours")
        button("Monday, 15:00", in: phone).tap()
        phone.see(phone.page(saying: "Monday, 15:00: 6 orders"), "the hour you tapped")
        phone.shoot("html-account")
        guard !Phone.isPad, !phone.hasColumns else { return }
        drags(page(in: phone), from: CGVector(dx: 0.01, dy: 0.5), by: CGVector(dx: 250, dy: 0))
        Phone.never("a drag in the page opened the sidebar") { phone.named("Jump to anything").isHittable }
        let title = phone.app.staticTexts["Busy hours"].firstMatch.frame.midY
        let edge = phone.app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 4, dy: title))
        edge.press(forDuration: 0.05, thenDragTo: edge.withOffset(CGVector(dx: 300, dy: 0)), withVelocity: .fast, thenHoldForDuration: 0)
        phone.shown(phone.named("Jump to anything"), "the sidebar, pulled out beside the title")
    }

    func testAThreadOpenedFromAProjectsGraphComesBackToIt() {
        let phone = opensPage("Graph")
        let box = button("Cart page", in: phone)
        phone.rests(box, "a thread, in the graph").tap()
        let opens = button("Open the thread", in: phone)
        phone.shown(opens, "its details")
        drags(page(in: phone), from: CGVector(dx: 0.5, dy: 0.05), by: CGVector(dx: 0, dy: 60))
        let before = phone.rests(box, "the thread, where you dragged it").frame
        phone.shoot("graph-page-before")
        opens.tap()
        phone.shown(phone.named("Message box"), "the thread")
        phone.shoot("graph-page-thread")
        phone.tap("Back")
        phone.shown(opens, "its details, once back")
        phone.rests(box, "the thread, once back")
        XCTAssertEqual(box.frame.minX, before.minX, accuracy: 2, "the graph is where it was")
        XCTAssertEqual(box.frame.minY, before.minY, accuracy: 2, "the graph is where it was")
        phone.shoot("graph-page-after")
    }

    func testAProjectsPageStaysWhileThreadsOpenFromPanelsAboveIt() {
        let phone = opensPage("Graph")
        if !phone.hasColumns { phone.shown(phone.named("Threads"), "the button back to the threads on a page") }
        let ways: [(String, () -> Void)] = [
            ("its button", { phone.tap("Back") }),
            ("a swipe from the edge", { if Phone.isPad { phone.tap("Back") } else { phone.swipeBack() } }),
            ("a swipe from beside the edge", {
                phone.swipeBack(from: 20)
                Phone.never("the swipe skipped the panel") { self.page(in: phone).exists && !phone.named("Panel title").exists }
                if !phone.named("Panel title").exists { phone.tap("Back") }
            }),
        ]
        let box = button("Cart page", in: phone)
        phone.rests(box, "a thread, in the graph").tap()
        let opens = button("Open the thread", in: phone)
        phone.shown(opens, "its details")
        drags(page(in: phone), from: CGVector(dx: 0.5, dy: 0.05), by: CGVector(dx: 0, dy: 60))
        let before = phone.rests(box, "the thread, where you dragged it").frame
        opens.tap()
        phone.shown(phone.named("Message box"), "the thread")
        showsPanel("Graph", in: phone)
        if phone.named("Expand").exists { phone.tap("Expand") }
        let other = button("Cart API", in: phone)
        phone.rests(other, "another thread, in the panel")
        other.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 30, dy: 30)).tap()
        for (way, goesBack) in ways {
            phone.shown(opens, "the other thread's details, before \(way)").tap()
            phone.gone(page(in: phone), "the panel, before \(way)")
            phone.shown(phone.named("Overview"), "the other thread, before \(way)")
            goesBack()
            phone.shown(phone.named("Panel title"), "the panel, after \(way)")
            phone.shown(opens, "the other thread's details, after \(way)")
        }
        phone.closePanel()
        phone.shown(phone.named("Message box"), "the first thread")
        phone.tap("Back")
        phone.shown(opens, "the project's page, once back")
        phone.rests(box, "the thread, once back")
        XCTAssertEqual(box.frame.minX, before.minX, accuracy: 2, "the page is where it was")
        XCTAssertEqual(box.frame.minY, before.minY, accuracy: 2, "the page is where it was")
        phone.shoot("graph-page-after-panels")
    }

    func testAThreadOpenedFromAPanelsGraphComesBackToIt() {
        let phone = opensPanel("Graph")
        if phone.named("Expand").exists { phone.tap("Expand") }
        let box = button("Cart page", in: phone)
        phone.rests(box, "a thread, in the graph").tap()
        let opens = button("Open the thread", in: phone)
        phone.shown(opens, "its details")
        drags(page(in: phone), from: CGVector(dx: 0.5, dy: 0.05), by: CGVector(dx: 0, dy: 60))
        let before = phone.rests(box, "the thread, where you dragged it").frame
        phone.shoot("graph-panel-before")
        opens.tap()
        phone.shown(phone.named("Message box"), "the thread")
        phone.gone(page(in: phone), "the panel")
        phone.shoot("graph-panel-thread")
        phone.tap("Back")
        phone.shown(opens, "its details, once back")
        phone.rests(box, "the thread, once back")
        XCTAssertEqual(box.frame.minX, before.minX, accuracy: 2, "the graph is where it was")
        XCTAssertEqual(box.frame.minY, before.minY, accuracy: 2, "the graph is where it was")
        phone.shoot("graph-panel-after")
        phone.closePanel()
        phone.shown(phone.named("Message box"), "the thread it was opened from")
        XCTAssertFalse(phone.named("Back").exists, "nothing is behind it")
    }

    func testAGraphTurnsWithThePhoneAndNothingElseDoes() {
        for look in ["light", "dark"] {
            XCUIDevice.shared.orientation = .portrait
            let phone = opensPage("Graph", look: look)
            let box = button("Cart page", in: phone)
            phone.rests(box, "a thread, in the project's graph")
            phone.shoot("graph-page-\(look)")
            XCUIDevice.shared.orientation = .landscapeLeft
            Phone.comes("the graph never turned") { self.isOnItsSide(phone) }
            phone.rests(box, "the thread, on its side")
            if !Phone.isPad { XCTAssertFalse(phone.hasColumns, "a phone on its side has no columns") }
            phone.shoot("graph-page-side-\(look)", of: XCUIScreen.main)

            phone.showSidebar()
            phone.shown(phone.named("Jump to anything"), "the sidebar")
            if !Phone.isPad { Phone.comes("the sidebar stayed on its side") { !self.isOnItsSide(phone) } }
            phone.openThread("Fix the session timeout banner")
            if !Phone.isPad { XCTAssertFalse(isOnItsSide(phone), "a thread on its side") }
            phone.tap("Overview")
            phone.tap("Graph")
            Phone.comes("the panel's graph never turned") { self.isOnItsSide(phone) }
            phone.rests(box, "a thread, in the panel's graph")
            XCTAssertGreaterThan(page(in: phone).frame.maxY, phone.window.height * 0.9, "the graph fills the panel, with no room for a keyboard that's gone")
            phone.shoot("graph-panel-side-\(look)", of: XCUIScreen.main)
            XCUIDevice.shared.orientation = .portrait
            Phone.comes("the graph never turned back") { !self.isOnItsSide(phone) }
            phone.rests(box, "the thread, upright")
            phone.shoot("graph-panel-\(look)")
        }
    }
}
