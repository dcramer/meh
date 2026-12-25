import XCTest

final class HtmlTests: PhoneTests {
    private func page(in phone: Phone) -> XCUIElement { phone.app.webViews["Page"].firstMatch }

    private func button(_ words: String, in phone: Phone) -> XCUIElement {
        page(in: phone).buttons.matching(NSPredicate(format: "label BEGINSWITH %@", words)).firstMatch
    }

    private func opensPanel(_ name: String, look: String? = nil) -> Phone {
        let phone = Phone(paired: true, look: look, mock: "parts")
        phone.openThread("Fix the session timeout banner")
        phone.tap("Overview")
        phone.tap(name)
        phone.see(page(in: phone), "\(name), in HTML")
        return phone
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
            phone.shoot("graph-panel-side-\(look)", of: XCUIScreen.main)
            XCUIDevice.shared.orientation = .portrait
            Phone.comes("the graph never turned back") { !self.isOnItsSide(phone) }
            phone.rests(box, "the thread, upright")
            phone.shoot("graph-panel-\(look)")
        }
    }
}
