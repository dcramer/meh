import SwiftUI
import UIKit

enum Screen: String, CaseIterable, Sendable {
    case sidebar
    case thread
}

struct Shot: Sendable {
    let screen: Screen
    let scheme: ColorScheme
    let file: URL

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
            return Shot(screen: screen, scheme: scheme, file: URL(fileURLWithPath: path))
        #else
            return nil
        #endif
    }()

    @MainActor
    func take() async {
        let apart = Duration.milliseconds(300)
        let tries = 40
        var last: Data?
        for _ in 0..<tries {
            try? await Task.sleep(for: apart)
            guard let window = Self.window() else { continue }
            let frame = Self.picture(of: window)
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
        FileHandle.standardError.write(Data("the screen never stood still\n".utf8))
        exit(3)
    }

    @MainActor
    private static func window() -> UIWindow? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap(\.windows).first { $0.bounds.width > 0 }
    }

    @MainActor
    private static func picture(of window: UIWindow) -> Data {
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2
        format.opaque = true
        return UIGraphicsImageRenderer(bounds: window.bounds, format: format).pngData { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
    }
}
