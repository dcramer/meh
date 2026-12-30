import SwiftUI
import UIKit

enum Screen: String, CaseIterable, Sendable {
    case pair
    case lock
    case locked
    case sidebar
    case jump
    case thread
    case live
    case panel
    case new
    case limits
    case settings
    case profiles
    case profile
    case devices
    case device
    case connectors
    case connector
    case skills
    case skillSource = "skill-source"
    case extensions
    case extensionDetail = "extension"
    case speech
    case words
    case about
    case credits
    case licenses
    case notifications
    case page

    var sidebarOut: Bool {
        [.sidebar, .jump].contains(self)
    }
}

@MainActor
enum ShotMarks {
    static var answered = false
    static var showsLive = false
    static var showsLicenses = false
    private static var tapped = false
    static var hasTapped: Bool { Shot.asked?.taps == nil || tapped }

    static func taps(_ what: String) -> Bool {
        guard !tapped, Shot.asked?.taps == what else { return false }
        tapped = true
        return true
    }
}

struct Shot: Sendable {
    let screen: Screen
    let scheme: ColorScheme
    let file: URL
    let thread: String?
    let typed: String?
    let say: String?
    let panel: String?
    let taps: String?
    let opens: [String]?
    let size: CGSize?
    let text: DynamicTypeSize?

    static let asked: Shot? = {
        #if DEBUG
            let said = UserDefaults.standard
            guard let name = said.string(forKey: "MehShot"), let path = said.string(forKey: "MehShotTo") else {
                return nil
            }
            guard let screen = Screen(rawValue: name) else {
                FileHandle.standardError.write(Data("no screen called \(name)\n".utf8))
                exit(2)
            }
            let scheme: ColorScheme = said.string(forKey: "MehLook") == "light" ? .light : .dark
            return Shot(
                screen: screen, scheme: scheme, file: URL(fileURLWithPath: path),
                thread: said.string(forKey: "MehShotThread"), typed: said.string(forKey: "MehShotTyped"),
                say: said.string(forKey: "MehShotSay"), panel: said.string(forKey: "MehShotPanel"),
                taps: said.string(forKey: "MehShotTaps"),
                opens: said.string(forKey: "MehShotOpens").map { $0.split(separator: "/").map(String.init) },
                size: said.string(forKey: "MehShotSize").flatMap(Self.size(from:)),
                text: said.string(forKey: "MehShotText").map(Self.text(from:)))
        #else
            return nil
        #endif
    }()

    private static func text(from name: String) -> DynamicTypeSize {
        guard let size = DynamicTypeSize.allCases.first(where: { "\($0)" == name }) else {
            let all = DynamicTypeSize.allCases.map { "\($0)" }.joined(separator: ", ")
            FileHandle.standardError.write(Data("no text size called \(name). There's \(all)\n".utf8))
            exit(2)
        }
        return size
    }

    private static func size(from text: String) -> CGSize? {
        let sides = text.split(separator: "x").compactMap { Double($0) }
        guard sides.count == 2 else { return nil }
        return CGSize(width: sides[0], height: sides[1])
    }

    @MainActor
    func take(when ready: () -> Bool, saying state: () -> String) async {
        let apart = Duration.milliseconds(300)
        let tries = 200
        var last: Data?
        for _ in 0..<tries {
            try? await Task.sleep(for: apart)
            guard ready(), let view = Self.window().map(Self.onTop(of:)), !view.bounds.isEmpty else {
                last = nil
                continue
            }
            let frame = Self.picture(of: view)
            if let last, frame == last {
                do {
                    try frame.write(to: file)
                    exit(0)
                } catch {
                    FileHandle.standardError.write(Data("couldn't save \(file.path): \(error)\n".utf8))
                    exit(1)
                }
            }
            last = frame
        }
        FileHandle.standardError.write(Data("the screen wasn't ready, or never stood still, after a minute: \(state())\n".utf8))
        exit(3)
    }

    @MainActor
    private static func window() -> UIWindow? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let shown = scenes.flatMap(\.windows).filter { $0.bounds.width > 0 && !$0.isHidden }
        return shown.first { $0 is CoverWindow } ?? shown.first
    }

    @MainActor
    private static func onTop(of window: UIWindow) -> UIView {
        var top = window.rootViewController?.presentedViewController
        while let next = top?.presentedViewController { top = next }
        return top?.view ?? window
    }

    @MainActor
    private static func picture(of view: UIView) -> Data {
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2
        format.opaque = true
        return UIGraphicsImageRenderer(bounds: view.bounds, format: format).pngData { _ in
            view.drawHierarchy(in: view.bounds, afterScreenUpdates: true)
        }
    }
}
