import XCTest

@MainActor
final class Phone {
    let app = XCUIApplication()
    let invitation: String
    private let shots: URL?
    private let patience: TimeInterval = 30
    private static var taken = 0

    init(paired: Bool, look: String? = nil, mock: String? = nil, home: String? = nil, owner: String? = nil, types: Bool = true, says: String? = nil, sees first: String = "Jump to anything") {
        let said = ProcessInfo.processInfo.environment
        let invitations = said["MEH_INVITATIONS"].flatMap(URL.init(string:))
        invitation = invitations.flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
        shots = said["MEH_SHOTS"].map { URL(fileURLWithPath: $0) }
        if invitation.isEmpty { XCTFail("./dev ios uitest sets MEH_INVITATIONS, MEH_HOMES and MEH_SHOTS") }
        let homes = URL(fileURLWithPath: said["MEH_HOMES"] ?? NSTemporaryDirectory())
        let home = homes.appendingPathComponent(home ?? (paired && mock == nil ? "paired" : UUID().uuidString))
        app.launchArguments = ["-MehHome", home.path]
        if types { app.launchArguments += ["-composes", "typing"] }
        if let says { app.launchArguments += ["-MehSays", says] }
        if let owner { app.launchArguments += ["-MehOwner", owner] }
        if let look { app.launchArguments += ["-theme", "meh_\(look)"] }
        if let mock {
            app.launchArguments += ["-MehMock", mock, "-MehMockInstant", "YES"]
        } else if paired {
            app.launchArguments += ["-MehPair", invitation]
        }
        app.launch()
        if paired { see(named(first), first) }
    }

    var device: String { UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "phone" }

    var hasColumns: Bool { named("Hide the sidebar").exists || named("Hide the list").exists }

    func named(_ name: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: name).firstMatch
    }

    func row(_ title: String) -> XCUIElement {
        app.buttons[title].firstMatch
    }

    func page(saying words: String) -> XCUIElement {
        app.webViews.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
    }

    func text(saying words: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
    }

    @discardableResult
    func see(_ element: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        XCTAssertTrue(element.waitForExistence(timeout: patience), "never saw \(what)", file: file, line: line)
        return element
    }

    func tap(_ name: String, file: StaticString = #filePath, line: UInt = #line) {
        see(named(name), name, file: file, line: line).tap()
    }

    @discardableResult
    func choice(_ name: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let all = app.buttons.matching(identifier: name)
        let by = Date(timeIntervalSinceNow: patience)
        while Date() < by {
            if let its = all.allElementsBoundByIndex.first(where: \.isHittable) { return its }
            Thread.sleep(forTimeInterval: 0.3)
        }
        let seen = all.allElementsBoundByIndex.map(\.debugDescription).joined(separator: "\n")
        shoot("no-\(name)")
        XCTFail("never saw \(name), in the menu:\n\(seen)", file: file, line: line)
        return all.firstMatch
    }

    func pick(_ name: String, in lists: String..., closing: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        for list in lists + [name] { choice(list, file: file, line: line).tap() }
        guard closing else { return }
        let away = NSPredicate(format: "exists == false OR isHittable == false")
        let closed = XCTNSPredicateExpectation(predicate: away, object: named("Close the menu"))
        if XCTWaiter.wait(for: [closed], timeout: 1) != .completed {
            shown(named("Close"), "Close", file: file, line: line).tap()
            gone(named("Close the menu"), "the menu, once \(name) is picked", file: file, line: line)
        }
    }

    func startThread(in project: String, file: StaticString = #filePath, line: UInt = #line) {
        tap("New thread", file: file, line: line)
        tap("Project", file: file, line: line)
        pick(project, in: "Project", file: file, line: line)
        let its = NSPredicate(format: "identifier == 'Project' AND label BEGINSWITH %@", project)
        see(app.buttons.matching(its).firstMatch, "a new thread in \(project)", file: file, line: line)
    }

    func gone(_ element: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        let away = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false OR isHittable == false"), object: element)
        XCTAssertEqual(XCTWaiter.wait(for: [away], timeout: patience), .completed, "\(what) never went away", file: file, line: line)
    }

    @discardableResult
    func shown(_ element: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let here = XCTNSPredicateExpectation(predicate: NSPredicate(format: "isHittable == true"), object: element)
        XCTAssertEqual(XCTWaiter.wait(for: [here], timeout: patience), .completed, "\(what) never showed", file: file, line: line)
        return element
    }

    private func still(_ element: XCUIElement) -> XCUIElement {
        let by = Date(timeIntervalSinceNow: patience)
        var before = CGRect.null
        while element.frame != before, Date() < by {
            before = element.frame
            Thread.sleep(forTimeInterval: 0.5)
        }
        return element
    }

    func openThread(_ title: String) {
        see(row(title), title).tap()
        see(named("Message"), "the thread \(title)")
    }

    func start(_ words: String) {
        tap("New thread")
        send(words)
        see(page(saying: words), "the thread it started")
    }

    func send(_ words: String) {
        let message = see(named("Message"), "the composer")
        message.tap()
        message.typeText(words)
        tap("Send")
    }

    @discardableResult
    func openPage(_ words: String = "browser") -> XCUIElement {
        start(words)
        let card = NSPredicate(format: "label BEGINSWITH 'Sign in, Live'")
        still(shown(app.webViews.buttons.matching(card).firstMatch, "the card of the page")).tap()
        see(named("Add a picture to your message"), "that its picture is there")
        return named("Screen")
    }

    var window: CGRect { app.windows.firstMatch.frame }

    func swipeFromLeftEdge() {
        let button = named(XCUIDevice.shared.hinge == nil ? "Show the sidebar" : "Threads")
        let edge = button.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: 4 - button.frame.minX, dy: 120))
        edge.press(forDuration: 0.05, thenDragTo: edge.withOffset(CGVector(dx: window.width * 0.6, dy: 0)), withVelocity: .fast, thenHoldForDuration: 0)
    }

    func swipeSidebarAway() {
        let settings = named("Settings")
        let from = settings.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0)).withOffset(CGVector(dx: 0, dy: -100))
        let far = settings.frame.width * 0.8
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: -far, dy: 0)), withVelocity: .fast, thenHoldForDuration: 0)
    }

    func shoot(_ name: String, of other: XCUIApplication? = nil) {
        Self.taken += 1
        let shot = (other ?? app).screenshot()
        let attachment = XCTAttachment(screenshot: shot)
        attachment.name = name
        attachment.lifetime = .keepAlways
        XCTContext.runActivity(named: name) { $0.add(attachment) }
        guard let shots else { return }
        let file = shots.appendingPathComponent(String(format: "%02d-%@.png", Self.taken, name))
        try? shot.pngRepresentation.write(to: file)
    }
}
