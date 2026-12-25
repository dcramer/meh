import SwiftUI
import UIKit

enum Crease: Equatable {
    case down(ClosedRange<CGFloat>)
    case across(ClosedRange<CGFloat>)
}

@MainActor
enum Platform {
    static let phoneSize = CGSize(width: 402, height: 874)

    static var turns = false {
        didSet {
            guard turns != oldValue else { return }
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                scene.windows.forEach { $0.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations() }
            }
        }
    }

    static var orientations: UIInterfaceOrientationMask {
        guard UIDevice.current.userInterfaceIdiom == .phone else { return .all }
        return turns ? .allButUpsideDown : .portrait
    }

    static var isMac: Bool {
        #if targetEnvironment(macCatalyst)
            true
        #else
            false
        #endif
    }

    static var device: String {
        #if targetEnvironment(macCatalyst)
            "Mac"
        #else
            UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "phone"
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

    static var model: String {
        #if targetEnvironment(simulator)
            return ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? ""
        #else
            var system = utsname()
            uname(&system)
            return withUnsafeBytes(of: &system.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        #endif
    }

    static func crease(in space: GeometryProxy) -> Crease? {
        guard #available(iOS 27.1, *), let fold = space.reservedRegions(kind: .division).first?.frame else { return nil }
        return fold.height > fold.width ? .down(fold.minX...fold.maxX) : .across(fold.minY...fold.maxY)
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
