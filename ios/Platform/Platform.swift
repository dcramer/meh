import UIKit

@MainActor
enum Platform {
    static let phoneSize = CGSize(width: 402, height: 874)

    static var isMac: Bool {
        #if targetEnvironment(macCatalyst)
            true
        #else
            false
        #endif
    }

    static var deviceName: String {
        #if targetEnvironment(macCatalyst)
            let host = ProcessInfo.processInfo.hostName
            return host.split(separator: ".").first.map(String.init) ?? host
        #else
            UIDevice.current.name
        #endif
    }

    static func fit(_ scene: UIWindowScene) {
        #if targetEnvironment(macCatalyst)
            scene.sizeRestrictions?.minimumSize = phoneSize
            scene.sizeRestrictions?.maximumSize = phoneSize
            scene.titlebar?.titleVisibility = .hidden
            scene.titlebar?.toolbar = nil
        #endif
    }
}
