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

    static func seam(in size: CGSize) -> CGFloat? {
        guard Shot.asked?.seam == true, size.width > size.height else { return nil }
        return (size.width / 2).rounded()
    }

    static func fit(_ scene: UIWindowScene, to size: CGSize?) {
        #if targetEnvironment(macCatalyst)
            let pinned = size ?? phoneSize
            scene.sizeRestrictions?.minimumSize = pinned
            scene.sizeRestrictions?.maximumSize = pinned
            scene.titlebar?.titleVisibility = .hidden
            scene.titlebar?.toolbar = nil
            guard size == nil else { return }
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(300))
                scene.sizeRestrictions?.minimumSize = CGSize(width: 320, height: 480)
                scene.sizeRestrictions?.maximumSize = CGSize(width: 4000, height: 4000)
            }
        #endif
    }
}
