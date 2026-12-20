import Foundation
import LocalAuthentication

enum Way: Equatable, Sendable {
    case faceID, touchID, opticID, passcode

    var name: String {
        switch self {
        case .faceID: "Face ID"
        case .touchID: "Touch ID"
        case .opticID: "Optic ID"
        case .passcode: "passcode"
        }
    }
}

enum Owner {
    enum Found: Sendable {
        case you
        case someoneElse
        case noPasscode
    }

    static func way() -> Way? {
        if let pretend { return pretend == .noPasscode ? nil : .faceID }
        let context = LAContext()
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { return nil }
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) else { return .passcode }
        return switch context.biometryType {
        case .faceID: .faceID
        case .touchID: .touchID
        case .opticID: .opticID
        default: .passcode
        }
    }

    nonisolated static func check(to why: String) async -> Found {
        if let pretend { return pretend }
        let context = LAContext()
        do {
            return try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: why) ? .you : .someoneElse
        } catch LAError.passcodeNotSet {
            return .noPasscode
        } catch {
            return .someoneElse
        }
    }

    private static var pretend: Found? {
        #if DEBUG
            switch UserDefaults.standard.string(forKey: "MehOwner") {
            case "you": .you
            case "someone_else": .someoneElse
            default: UserDefaults.standard.string(forKey: "MehHome") == nil ? nil : .noPasscode
            }
        #else
            nil
        #endif
    }
}
