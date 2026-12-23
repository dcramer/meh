import XCTest

@MainActor
final class PairingTests: PhoneTests {
    func testTheLinkInTheCodePairsWhenTheCameraOpensIt() {
        let phone = Phone(paired: false)
        phone.see(phone.text(saying: "Pair this \(phone.device)"), "the pair screen")
        let scanned = phone.invitation.replacingOccurrences(of: "https://", with: "meh://pair/")
        XCUIDevice.shared.system.open(URL(string: scanned)!)
        let open = Phone.system.buttons["Open"]
        if open.waitForExistence(timeout: 5) { open.tap() }
        phone.see(phone.named("Jump to anything"), "the sidebar, once paired")
        phone.shoot("paired-by-link")
    }
}
