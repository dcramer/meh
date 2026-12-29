import SwiftUI

enum Tone: String, Codable, Sendable {
    case quiet, open, failed, queued, merged
}

extension Color {
    init(hex: UInt32) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xff) / 255,
            green: Double((hex >> 8) & 0xff) / 255,
            blue: Double(hex & 0xff) / 255
        )
    }
}

extension Theme {
    static func keepTheChoiceOfBefore(_ kept: UserDefaults = .standard) {
        guard kept.string(forKey: "theme") == nil, let before = kept.string(forKey: "look") else { return }
        let theme: Theme = before == "dark" ? .mehDark : before == "light" ? .mehLight : .system
        kept.set(theme.rawValue, forKey: "theme")
        kept.removeObject(forKey: "look")
    }
}

extension Look {
    var underWhite: Color { isDark ? raise3 : text }

    func colour(of tone: Tone) -> Color {
        switch tone {
        case .quiet: quiet
        case .open: open
        case .failed: failed
        case .queued: needsYou
        case .merged: merged
        }
    }

    func pageUnread(_ tone: String) -> Color {
        switch tone {
        case "bad": failed
        case "warn": needsYou
        case "good": added
        default: news
        }
    }

    func projectTint(_ index: Int) -> (bg: Color, fg: Color) {
        switch index % 6 {
        case 0: (project0Bg, project0Fg)
        case 1: (project1Bg, project1Fg)
        case 2: (project2Bg, project2Fg)
        case 3: (project3Bg, project3Fg)
        case 4: (project4Bg, project4Fg)
        default: (project5Bg, project5Fg)
        }
    }
}
