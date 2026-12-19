import SwiftUI

enum Tone: String, Codable, Sendable {
    case quiet, open, failed, merged
}

struct Look: Sendable {
    let isDark: Bool
    let ink: Color
    let rail: Color
    let panel: Color
    let hover: Color
    let pick: Color
    let raise: Color
    let raise2: Color
    let raise3: Color
    let pop: Color
    let bar: Color
    let branch: Color
    let line: Color
    let deep: Color
    let text: Color
    let thread: Color
    let quiet: Color
    let faint: Color
    let ring: Color
    let code: Color
    let needsYou: Color
    let news: Color
    let failed: Color
    let added: Color
    let removed: Color
    let open: Color
    let merged: Color
    let addedRow: Color
    let removedRow: Color
    let focus: Color

    static let dark = Look(
        isDark: true,
        ink: Color(hex: 0x191a1d),
        rail: Color(hex: 0x0c0d0e),
        panel: Color(hex: 0x222327),
        hover: Color(hex: 0x1a1b1e),
        pick: Color(hex: 0x303238),
        raise: Color(hex: 0x28292e),
        raise2: Color(hex: 0x35373d),
        raise3: Color(hex: 0x3e4046),
        pop: Color(hex: 0x26272b),
        bar: Color(hex: 0x5b5d64),
        branch: Color(hex: 0x50535a),
        line: Color(hex: 0x3a3d43),
        deep: Color(hex: 0x111214),
        text: Color(hex: 0xf1efeb),
        thread: Color(hex: 0xdedcd7),
        quiet: Color(hex: 0xadaba6),
        faint: Color(hex: 0xa3a19c),
        ring: Color(hex: 0x908e89),
        code: Color(hex: 0xcfcdc8),
        needsYou: Color(hex: 0xf0b341),
        news: Color(hex: 0x7cc4dc),
        failed: Color(hex: 0xef7b62),
        added: Color(hex: 0x7fb2ee),
        removed: Color(hex: 0xefa06a),
        open: Color(hex: 0x7fc08a),
        merged: Color(hex: 0xb69cf2),
        addedRow: Color(hex: 0x15253a),
        removedRow: Color(hex: 0x2c1e12),
        focus: Color(hex: 0xbfd8ea)
    )

    static let light = Look(
        isDark: false,
        ink: Color(hex: 0xffffff),
        rail: Color(hex: 0xebe9e5),
        panel: Color(hex: 0xf4f3f0),
        hover: Color(hex: 0xe2dfd9),
        pick: Color(hex: 0xd3d0c9),
        raise: Color(hex: 0xf0eeea),
        raise2: Color(hex: 0xe2dfd9),
        raise3: Color(hex: 0xd5d2cb),
        pop: Color(hex: 0xffffff),
        bar: Color(hex: 0xaeaca5),
        branch: Color(hex: 0xa8a59d),
        line: Color(hex: 0xd6d3cc),
        deep: Color(hex: 0xf7f6f4),
        text: Color(hex: 0x1b1c1e),
        thread: Color(hex: 0x2a2b2e),
        quiet: Color(hex: 0x585651),
        faint: Color(hex: 0x5a5853),
        ring: Color(hex: 0x737069),
        code: Color(hex: 0x333438),
        needsYou: Color(hex: 0xb87503),
        news: Color(hex: 0x1b7a99),
        failed: Color(hex: 0xc4412a),
        added: Color(hex: 0x1c5fa8),
        removed: Color(hex: 0xa04e0c),
        open: Color(hex: 0x1f7a3f),
        merged: Color(hex: 0x7446c2),
        addedRow: Color(hex: 0xe2eefb),
        removedRow: Color(hex: 0xfbebdc),
        focus: Color(hex: 0x1b5e80)
    )

    var underWhite: Color { isDark ? raise3 : text }

    static func of(_ scheme: ColorScheme) -> Look {
        scheme == .dark ? dark : light
    }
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

extension Look {
    func colour(of tone: Tone) -> Color {
        switch tone {
        case .quiet: quiet
        case .open: open
        case .failed: failed
        case .merged: merged
        }
    }
}
