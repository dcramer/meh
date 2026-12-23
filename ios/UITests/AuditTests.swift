import XCTest

@MainActor
final class AuditTests: PhoneTests {
    private var found: [String] = []

    override func setUp() async throws {
        try await super.setUp()
        continueAfterFailure = true
    }

    private func audit(_ screen: String, of phone: Phone) {
        do {
            try phone.app.performAccessibilityAudit(for: .all) { issue in
                let what = issue.element.map { "\($0.elementType) \"\($0.label)\" \($0.identifier)" } ?? "the screen"
                self.found.append("\(screen): \(issue.compactDescription), on \(what)")
                return true
            }
        } catch {
            found.append("\(screen): the audit failed: \(error)")
        }
    }

    func testEveryScreenPassesApplesAudit() {
        let unpaired = Phone(paired: false)
        unpaired.see(unpaired.named("Link"), "the pair screen")
        audit("pair", of: unpaired)
        unpaired.app.terminate()
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look)
            audit("sidebar, \(look)", of: phone)
            phone.openThread("Explain what calc does")
            audit("thread, \(look)", of: phone)
            phone.showSidebar()
            phone.openPage()
            phone.shoot("live-\(look)")
            audit("live, \(look)", of: phone)
            phone.tap("Close panel")
            phone.showSidebar()
            phone.tap("New thread")
            phone.see(phone.named("Project"), "a new thread")
            audit("new thread, \(look)", of: phone)
            phone.showSidebar()
            phone.tap("Settings")
            phone.see(phone.named("Devices"), "settings")
            audit("settings, \(look)", of: phone)
            phone.app.terminate()
        }
        XCTAssertTrue(found.isEmpty, "\n" + found.joined(separator: "\n"))
    }

    func testAboutCreditsAndLicensesPassApplesAudit() {
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look, mock: "typical")
            phone.showSidebar()
            phone.tap("Settings")
            phone.tap("About meh")
            phone.see(phone.named("Changelog"), "about")
            audit("about, \(look)", of: phone)
            phone.tap("Credits")
            phone.see(phone.named("All licenses"), "the credits")
            phone.shoot("credits-\(look)")
            audit("credits, \(look)", of: phone)
            phone.app.swipeUp(velocity: .fast)
            phone.app.swipeUp(velocity: .fast)
            phone.shoot("credits-end-\(look)")
            audit("the end of the credits, \(look)", of: phone)
            phone.shown(phone.named("All licenses"), "the link to the licenses").tap()
            phone.tap("Search packages")
            phone.named("Search packages").typeText("libsqlite3-sys\n")
            phone.shown(phone.row("libsqlite3-sys"), "the package").tap()
            phone.see(phone.text(saying: "Permission is hereby granted"), "its license")
            phone.shoot("license-\(look)")
            audit("licenses, \(look)", of: phone)
            phone.tap("Back")
            phone.shown(phone.named("All licenses"), "the credits again")
            phone.tap("Back")
            phone.shown(phone.named("Changelog"), "about again")
            phone.tap("Back")
            phone.shown(phone.named("Devices"), "settings again")
            phone.app.terminate()
        }
        XCTAssertTrue(found.isEmpty, "\n" + found.joined(separator: "\n"))
    }
}
