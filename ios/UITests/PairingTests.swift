import XCTest

@MainActor
final class PairingTests: XCTestCase {
    override func setUp() async throws {
        continueAfterFailure = false
    }

    func testTheLinkInTheCodePairsWhenTheCameraOpensIt() {
        let phone = Phone(paired: false)
        phone.see(phone.text(saying: "Pair this \(phone.device)"), "the pair screen")
        let scanned = phone.invitation.replacingOccurrences(of: "https://", with: "meh://pair/")
        XCUIDevice.shared.system.open(URL(string: scanned)!)
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let open = springboard.buttons["Open"]
        if open.waitForExistence(timeout: 5) { open.tap() }
        phone.see(phone.named("Jump to anything"), "the sidebar, once paired")
        phone.shoot("paired-by-link")
    }
}
