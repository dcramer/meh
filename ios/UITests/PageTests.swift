import XCTest

final class PageTests: PhoneTests {
    private func leaves(_ phone: Phone) {
        if phone.hasColumns { phone.back() } else { phone.swipeBack() }
    }

    func testAnExtensionsPageKeepsItsPlaceWhileAThreadIsOpen() {
        let phone = Phone(paired: true, mock: "typical")
        phone.see(phone.named("Jump to anything"), "the search").tap()
        phone.app.typeText("over time")
        phone.tap("Over time")
        let title = phone.app.staticTexts["Over time"].firstMatch
        phone.shown(title, "the page")
        phone.tap("Project")
        phone.shown(phone.app.textFields["Search"].firstMatch, "the search of a long menu").tap()
        phone.app.typeText("cal")
        phone.shoot("page-menu")
        phone.choice("calc").tap()
        let project = phone.named("Project")
        Phone.comes(NSPredicate(format: "value == 'calc'"), of: project, "the project you picked")

        phone.tap("cargo clippy takes longer")
        let chart = phone.shown(phone.named("Chart of cargo clippy takes longer"), "the change's chart")
        let last = chart.value as? String
        let from = chart.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.5))
        let gap = chart.coordinate(withNormalizedOffset: CGVector(dx: 0.36, dy: 0.5))
        from.press(forDuration: 0.05, thenDragTo: gap, withVelocity: .slow, thenHoldForDuration: 0.1)
        XCTAssertEqual(chart.value as? String, "Too little on December 6", "the finger reads a day without a value")
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: 200)))
        phone.rests(chart, "the chart, after a drag down the page")
        XCTAssertEqual(chart.value as? String, "Too little on December 6", "a drag down the page isn't for the chart")
        gap.press(forDuration: 0.05, thenDragTo: from, withVelocity: .fast, thenHoldForDuration: 0)
        phone.rests(chart, "the chart, which a finger to the right doesn't leave")
        let now = chart.value as? String
        XCTAssertTrue(now != last && now != "Too little on December 6", "the finger reads back to the right, not \(now ?? "nothing")")
        phone.shoot("page-chart")
        leaves(phone)
        phone.shown(project, "the start, one step back")

        let thread = phone.named("Clean up the build")
        for _ in 0..<8 where !(thread.exists && thread.isHittable) { phone.app.swipeUp(velocity: .slow) }
        phone.rests(thread, "a thread's row")
        let before = thread.frame
        thread.tap()
        phone.shown(phone.named("Message box"), "the thread")
        phone.shoot("page-thread")
        phone.back()
        phone.rests(thread, "its row, once back")
        XCTAssertEqual(thread.frame.minY, before.minY, accuracy: 2, "the page scrolled while the thread was open")
        thread.tap()
        phone.shown(phone.named("Message box"), "the thread again")
        leaves(phone)
        phone.rests(thread, "its row, back again")
        XCTAssertEqual(thread.frame.minY, before.minY, accuracy: 2, "the page scrolled on the way back")
        XCTAssertEqual(project.value as? String, "calc", "what you picked")
        phone.shoot("page-after-a-thread")
    }

    func testASecondTapDoesNothingUntilThePickIsThere() {
        let phone = Phone(paired: true, mock: "typical")
        phone.see(phone.named("Jump to anything"), "the search").tap()
        phone.app.typeText("over time")
        phone.tap("Over time")
        phone.tap("Project")
        phone.shown(phone.app.textFields["Search"].firstMatch, "the search of a long menu").tap()
        phone.app.typeText("infra")
        phone.choice("infra").tap()
        let (project, row) = (phone.named("Project"), phone.named("cargo clippy takes longer"))
        Phone.comes(NSPredicate(format: "value == 'infra'"), of: project, "the project you picked")
        for (its, what) in [(phone.named("Time"), "a picker"), (row, "a row")] {
            its.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.5)).tap()
            XCTAssertFalse(phone.named("Close the menu").exists, "\(what) took a second tap")
            XCTAssertFalse(phone.named("Chart of cargo clippy takes longer").exists, "\(what) took a second tap")
        }
        phone.shoot("page-second-tap")
        Phone.comes(NSPredicate(format: "isEnabled == true"), of: project, "the project's page")
        XCTAssertEqual(project.value as? String, "infra", "only the first tap counts")
        XCTAssertEqual(phone.named("Time").value as? String, "Last 30 days", "only the first tap counts")
    }

    func testEveryPartIsDrawnUsualLongEmptyAndFailed() throws {
        struct Page: Decodable {
            struct Example: Decodable {
                let sees: [String]
                let has_room: [String]?
                let in_one_line: [String]?
            }
            let page: String
            let has: [Example]
        }
        let set = URL(fileURLWithPath: #filePath).appendingPathComponent("../../../crates/meh-extensions/parts.json").standardized
        let pages = try JSONDecoder().decode([Page].self, from: Data(contentsOf: set))
        let phone = Phone(paired: true, mock: "parts")
        phone.openThread("Fix the session timeout banner")
        phone.tap("Overview")
        phone.tap("Every part")
        for page in pages {
            let row = phone.named(page.page)
            for _ in 0..<12 where !(row.exists && row.isHittable) { phone.app.swipeUp(velocity: .slow) }
            phone.see(row, "\(page.page), in the list").tap()
            for example in page.has {
                for words in example.sees {
                    let drawn = NSPredicate(format: "label CONTAINS %@ OR value CONTAINS %@", words, words)
                    let it = phone.app.descendants(matching: .any).matching(drawn).firstMatch
                    if !Phone.mayCome(it) {
                        for _ in 0..<20 where !it.exists { phone.app.swipeUp(velocity: .slow) }
                    }
                    phone.see(it, "“\(words)” on \(page.page)")
                }
                for words in example.has_room ?? [] {
                    let its = phone.app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", words))
                    let widths = its.allElementsBoundByIndex.map(\.frame).map { min($0.maxX, phone.window.maxX) - max($0.minX, 0) }
                    XCTAssertGreaterThanOrEqual(widths.max() ?? 0, 90, "“\(words)” has no room on \(page.page)")
                }
                let beside = (example.in_one_line ?? []).map { phone.rests(phone.app.buttons[$0].firstMatch, $0).frame.midY }
                XCTAssertTrue(beside.allSatisfy { abs($0 - beside[0]) < 1 }, "\(example.in_one_line ?? []) are at \(beside)")
            }
            phone.shoot("part-\(page.page)")
            phone.tap("Back")
        }
    }

    func testTheThreadListSaysWhatFailedToo() {
        let phone = Phone(paired: true, mock: "parts")
        phone.openThread("Fix the session timeout banner")
        phone.tap("Overview")
        phone.tap("Every part")
        let row = phone.named("Buttons")
        for _ in 0..<12 where !(row.exists && row.isHittable) { phone.app.swipeUp(velocity: .slow) }
        phone.see(row, "Buttons, in the list").tap()
        phone.shown(phone.app.textFields["Name"].firstMatch, "the field").tap()
        phone.app.typeText(String(repeating: "a", count: 81) + "\n")
        let why = phone.named("Trouble")
        phone.see(why, "why it's refused")
        phone.closePanel()
        phone.showSidebar()
        phone.see(phone.named("Jump to anything"), "the thread list")
        phone.shown(why, "why it's refused, on the thread list")
        phone.shoot("trouble-on-the-list")
        phone.tap("Hide")
        phone.gone(why, "what was hidden")
    }

    func testAFieldKeepsWhatsTooLongAndSaysWhy() {
        let phone = Phone(paired: true, mock: "parts")
        phone.openThread("Fix the session timeout banner")
        phone.tap("Overview")
        phone.tap("Every part")
        let row = phone.named("Buttons")
        for _ in 0..<12 where !(row.exists && row.isHittable) { phone.app.swipeUp(velocity: .slow) }
        phone.see(row, "Buttons, in the list").tap()
        let field = phone.app.textFields["Name"].firstMatch
        phone.shown(field, "the field").tap()
        let long = String(repeating: "a", count: 81)
        field.typeText(long + "\n")
        phone.see(phone.named("Trouble"), "why it's refused")
        XCTAssertTrue((field.value as? String)?.contains(long) == true, "the field emptied itself")
        phone.shoot("field-too-long")
        phone.tap("Hide")
        field.tap()
        let rest = String(repeating: XCUIKeyboardKey.delete.rawValue, count: 60)
        field.typeText(rest + "\n")
        Phone.comes("the field kept what was taken") { field.value as? String == "cart" }
        phone.shoot("field-taken")
    }

    func testAWideTableSlidesUnderItsFirstColumn() {
        let phone = Phone(paired: true, mock: "typical")
        phone.openThread("Fix the session timeout banner")
        phone.tap("Overview")
        phone.tap("Slow requests")
        let route = phone.app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Calls'")).firstMatch
        phone.rests(route, "a row of the table")
        let before = route.frame
        func others() -> Data? {
            let all = phone.app.screenshot().image
            guard let picture = all.cgImage else { return nil }
            let part = CGRect(x: before.maxX + 8, y: before.minY, width: phone.window.maxX - before.maxX - 24, height: before.height)
            let scaled = part.applying(CGAffineTransform(scaleX: all.scale, y: all.scale))
            return picture.cropping(to: scaled).flatMap { UIImage(cgImage: $0).pngData() }
        }
        let columns = others()
        XCTAssertNotNil(columns, "the other columns have a picture")
        phone.shoot("table")
        let from = route.coordinate(withNormalizedOffset: CGVector(dx: 1, dy: 0.5)).withOffset(CGVector(dx: 110, dy: 0))
        from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: -100, dy: 0)))
        Phone.comes("the other columns never moved") { others() != columns }
        phone.rests(route, "the row, once it slid")
        XCTAssertEqual(route.frame.minX, before.minX, accuracy: 1, "the first column stays")
        phone.shoot("table-slid")
        let back = from.withOffset(CGVector(dx: -100, dy: 0))
        back.press(forDuration: 0.05, thenDragTo: from)
        Phone.comes("the other columns never came back") { others() == columns }
        phone.rests(route, "the row, once it slid back")
        XCTAssertEqual(route.frame.minX, before.minX, accuracy: 1, "sliding back doesn't leave the panel")
        phone.shoot("table-slid-back")
    }

    func testTheConversationIsThereWhereverItsThreadIsOpenedFrom() {
        let phone = Phone(paired: true, mock: "typical")
        let (own, its) = (phone.page(saying: "stale timeout banner"), phone.page(saying: "Updated the CLI help output"))
        phone.openThread("Fix the session timeout banner")
        phone.shown(own, "the first conversation")
        for time in ["first", "second"] {
            phone.showSidebar()
            phone.shown(phone.named("Jump to anything"), "the search").tap()
            phone.app.typeText("over time")
            phone.tap("Over time")
            phone.tap("opus-5-5 got slower")
            let row = phone.app.buttons.matching(NSPredicate(format: "label CONTAINS 'Clean up CLI help text' AND label CONTAINS ' runs'")).firstMatch
            phone.rests(row, "a thread's row").tap()
            phone.shown(its, "the conversation over the page, the \(time) time")
            phone.shoot("over-the-page-\(time)")
            if !phone.hasColumns {
                phone.back()
                phone.shown(row, "the step")
                phone.back()
                phone.showSidebar()
            }
            phone.shown(phone.row("Fix the session timeout banner"), "another thread, in the sidebar").tap()
            phone.shown(own, "the conversation without the page, the \(time) time")
            phone.shoot("without-the-page-\(time)")
        }
    }
}
