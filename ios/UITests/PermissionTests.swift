import XCTest

@MainActor
final class PermissionTests: PhoneTests {
    func testTheInboxOpensAPermissionOnlyTheThreadCanDecline() {
        let phone = Phone(paired: true, mock: "permissions")
        let thread = "Fix the slow query"
        let title = "Add Postgres from acme/tools?"
        let row = phone.see(phone.row(thread), "a request")
        XCTAssertTrue(row.label.contains("needs you, \(title)"), row.label)
        phone.shoot("permissions")
        phone.see(phone.named("Inbox, needs you"), "the bell").tap()
        let notification = phone.app.collectionViews.buttons[thread].firstMatch
        phone.see(notification, "the request in the Inbox")
        XCTAssertTrue(notification.label.contains(title), notification.label)
        phone.shoot("permission-inbox")
        notification.tap()
        phone.see(phone.page(saying: title), "what the agent wants")
        phone.see(phone.page(saying: "Approve this on a device that has permission."), "where to review it")
        let decline = phone.app.webViews.buttons["Not now"].firstMatch
        phone.shown(decline, "Not now")
        XCTAssertFalse(phone.app.webViews.buttons["Review"].firstMatch.exists)
        phone.shoot("permission-waiting")
        decline.tap()
        phone.see(phone.page(saying: "You didn't add Postgres"), "the outcome")
        phone.leaves(decline, "Not now")
        phone.shoot("permission-declined")
        if phone.hasColumns {
            XCTAssertFalse(row.label.contains("needs you"), row.label)
            XCTAssertFalse(row.label.contains(title), row.label)
        }
    }
}
