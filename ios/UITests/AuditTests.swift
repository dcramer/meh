import XCTest

@MainActor
final class AuditTests: XCTestCase {
    private var found: [String] = []

    override func setUp() async throws {
        continueAfterFailure = true
        XCUIDevice.shared.orientation = .portrait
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

    private func showSidebar(_ phone: Phone) {
        if !phone.hasColumns { phone.tap("Show the sidebar") }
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
            showSidebar(phone)
            phone.openPage()
            phone.shoot("live-\(look)")
            audit("live, \(look)", of: phone)
            phone.tap("Close panel")
            showSidebar(phone)
            phone.tap("New thread")
            phone.see(phone.named("Project"), "a new thread")
            audit("new thread, \(look)", of: phone)
            showSidebar(phone)
            phone.tap("Settings")
            phone.see(phone.named("Devices"), "settings")
            audit("settings, \(look)", of: phone)
            phone.app.terminate()
        }
        XCTAssertTrue(found.isEmpty, "\n" + found.joined(separator: "\n"))
    }
}
