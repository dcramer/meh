import SwiftUI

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
    let code: Color
    let needsYou: Color
    let news: Color
    let failed: Color
    let added: Color
    let removed: Color
    let addedRow: Color
    let removedRow: Color
    let focus: Color

    static let dark = Look(
        isDark: true,
        ink: Color(hex: 0x191a1d),
        rail: Color(hex: 0x0c0d0e),
        panel: Color(hex: 0x1e1f22),
        hover: Color(hex: 0x16171a),
        pick: Color(hex: 0x2c2d32),
        raise: Color(hex: 0x232428),
        raise2: Color(hex: 0x2c2d32),
        raise3: Color(hex: 0x35373c),
        pop: Color(hex: 0x26272b),
        bar: Color(hex: 0x5b5d64),
        branch: Color(hex: 0x3a3c42),
        line: Color(hex: 0x303237),
        deep: Color(hex: 0x111214),
        text: Color(hex: 0xf1efeb),
        thread: Color(hex: 0xc4c2bd),
        quiet: Color(hex: 0xa3a19c),
        faint: Color(hex: 0x8f8d88),
        code: Color(hex: 0xcfcdc8),
        needsYou: Color(hex: 0xf0b341),
        news: Color(hex: 0x7cc4dc),
        failed: Color(hex: 0xef7b62),
        added: Color(hex: 0x7fb2ee),
        removed: Color(hex: 0xefa06a),
        addedRow: Color(hex: 0x15253a),
        removedRow: Color(hex: 0x2c1e12),
        focus: Color(hex: 0xbfd8ea)
    )

    static let light = Look(
        isDark: false,
        ink: Color(hex: 0xffffff),
        rail: Color(hex: 0xebe9e5),
        panel: Color(hex: 0xf8f7f5),
        hover: Color(hex: 0xe5e3de),
        pick: Color(hex: 0xd3d0c9),
        raise: Color(hex: 0xf4f3f0),
        raise2: Color(hex: 0xe8e6e1),
        raise3: Color(hex: 0xdddbd5),
        pop: Color(hex: 0xffffff),
        bar: Color(hex: 0xaeaca5),
        branch: Color(hex: 0xc2bfb8),
        line: Color(hex: 0xdcdad4),
        deep: Color(hex: 0xf7f6f4),
        text: Color(hex: 0x1b1c1e),
        thread: Color(hex: 0x47464a),
        quiet: Color(hex: 0x5e5c57),
        faint: Color(hex: 0x65635d),
        code: Color(hex: 0x333438),
        needsYou: Color(hex: 0xb87503),
        news: Color(hex: 0x1b7a99),
        failed: Color(hex: 0xc4412a),
        added: Color(hex: 0x1c5fa8),
        removed: Color(hex: 0xa04e0c),
        addedRow: Color(hex: 0xe2eefb),
        removedRow: Color(hex: 0xfbebdc),
        focus: Color(hex: 0x1b5e80)
    )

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
