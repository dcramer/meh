import XCTest

@MainActor
final class AuditTests: PhoneTests {
    private struct Exemption: Hashable {
        let screen: String
        let audit: XCUIAccessibilityAuditType.RawValue
        let element: String

        init(_ screen: String, _ audit: XCUIAccessibilityAuditType, _ element: String) {
            self.screen = screen
            self.audit = audit.rawValue
            self.element = element
        }
    }

    private static let exemptions: Set = [
        Exemption("pair", .contrast, "Pair"),
        Exemption("pair", .textClipped, "Link"),
        Exemption("sidebar", .textClipped, "Fix add so the tests pass"),
        Exemption("sidebar", .textClipped, "Add a subtract function"),
        Exemption("thread", .textClipped, "Explain what calc does"),
        Exemption("thread", .hitRegion, "quick: explain what calc.py does"),
        Exemption("thread", .hitRegion, "I'll look at how it's done now."),
        Exemption("live", .textClipped, "Address"),
    ]

    private var found: [String] = []

    override func setUp() async throws {
        try await super.setUp()
        continueAfterFailure = true
    }

    private static func isExempt(_ issue: XCUIAccessibilityAuditIssue, on screen: String) -> Bool {
        if issue.auditType == .dynamicType { return issue.compactDescription.contains("partially") }
        guard let element = issue.element else { return false }
        return [element.identifier, element.label].contains {
            exemptions.contains(Exemption(screen, issue.auditType, $0))
        }
    }

    private func audit(_ screen: String, in look: String = "light", of phone: Phone) {
        let resizing: XCUIAccessibilityAuditType = [.dynamicType, .textClipped]
        do {
            for checks in [XCUIAccessibilityAuditType.all.subtracting(resizing), resizing] {
                try phone.app.performAccessibilityAudit(for: checks) { issue in
                    if Self.isExempt(issue, on: screen) { return true }
                    let what = issue.element.map { "\($0.elementType) \"\($0.label)\" \($0.identifier)" } ?? "the screen"
                    self.found.append("\(screen), \(look): \(issue.compactDescription), on \(what)")
                    return true
                }
            }
        } catch {
            found.append("\(screen), \(look): the audit failed: \(error)")
        }
    }

    func testEveryScreenPassesApplesAudit() {
        let unpaired = Phone(paired: false)
        unpaired.see(unpaired.named("Link"), "the pair screen")
        audit("pair", of: unpaired)
        unpaired.app.terminate()
        for look in ["light", "dark"] {
            let phone = Phone(paired: true, look: look)
            Phone.letItNotify()
            audit("sidebar", in: look, of: phone)
            phone.openThread("Explain what calc does")
            audit("thread", in: look, of: phone)
            phone.showSidebar()
            phone.openPage()
            phone.shoot("live-\(look)")
            audit("live", in: look, of: phone)
            phone.closePanel()
            phone.showSidebar()
            phone.tap("New thread")
            phone.see(phone.named("Project"), "a new thread")
            audit("new thread", in: look, of: phone)
            phone.showSidebar()
            phone.tap("Settings")
            phone.see(phone.named("Devices"), "settings")
            audit("settings", in: look, of: phone)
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
            audit("about", in: look, of: phone)
            phone.tap("Credits")
            phone.see(phone.named("All licenses"), "the credits")
            phone.shoot("credits-\(look)")
            audit("credits", in: look, of: phone)
            phone.app.swipeUp(velocity: .fast)
            phone.app.swipeUp(velocity: .fast)
            phone.shoot("credits-end-\(look)")
            audit("the end of the credits", in: look, of: phone)
            phone.app.swipeUp(velocity: .fast)
            phone.shown(phone.named("All licenses"), "the link to the licenses").tap()
            phone.tap("Search packages")
            phone.named("Search packages").typeText("libsqlite3-sys\n")
            phone.shown(phone.row("libsqlite3-sys"), "the package").tap()
            phone.see(phone.text(saying: "Permission is hereby granted"), "its license")
            phone.shoot("license-\(look)")
            audit("licenses", in: look, of: phone)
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
