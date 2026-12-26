import SwiftUI

enum Theme: String, CaseIterable, Identifiable, Sendable {
    case system = "system"
    case sentryDark = "sentry_dark"
    case mehDark = "meh_dark"
    case githubDark = "github_dark"
    case oneDark = "one_dark"
    case dracula = "dracula"
    case tokyoNight = "tokyo_night"
    case catppuccinMocha = "catppuccin_mocha"
    case gruvboxDark = "gruvbox_dark"
    case nord = "nord"
    case rosePine = "rose_pine"
    case solarizedDark = "solarized_dark"
    case ayuDark = "ayu_dark"
    case sentryLight = "sentry_light"
    case mehLight = "meh_light"
    case githubLight = "github_light"
    case oneLight = "one_light"
    case catppuccinLatte = "catppuccin_latte"
    case rosePineDawn = "rose_pine_dawn"
    case gruvboxLight = "gruvbox_light"
    case solarizedLight = "solarized_light"
    case ayuLight = "ayu_light"

    var id: String { rawValue }

    var name: String {
        switch self {
        case .system: "System"
        case .sentryDark: "Sentry Dark"
        case .mehDark: "Meh Dark"
        case .githubDark: "GitHub Dark"
        case .oneDark: "One Dark"
        case .dracula: "Dracula"
        case .tokyoNight: "Tokyo Night"
        case .catppuccinMocha: "Catppuccin Mocha"
        case .gruvboxDark: "Gruvbox Dark"
        case .nord: "Nord"
        case .rosePine: "Rosé Pine"
        case .solarizedDark: "Solarized Dark"
        case .ayuDark: "Ayu Dark"
        case .sentryLight: "Sentry Light"
        case .mehLight: "Meh Light"
        case .githubLight: "GitHub Light"
        case .oneLight: "One Light"
        case .catppuccinLatte: "Catppuccin Latte"
        case .rosePineDawn: "Rosé Pine Dawn"
        case .gruvboxLight: "Gruvbox Light"
        case .solarizedLight: "Solarized Light"
        case .ayuLight: "Ayu Light"
        }
    }
}

struct Look: Equatable, Sendable {
    let isDark: Bool
    let added: Color
    let addedRow: Color
    let addedText: Color
    let addedWord: Color
    let bar: Color
    let branch: Color
    let code: Color
    let deep: Color
    let failed: Color
    let faint: Color
    let focus: Color
    let hover: Color
    let ink: Color
    let key: Color
    let line: Color
    let merged: Color
    let needsYou: Color
    let news: Color
    let open: Color
    let panel: Color
    let pick: Color
    let pop: Color
    let quiet: Color
    let rail: Color
    let raise: Color
    let raise2: Color
    let raise3: Color
    let removed: Color
    let removedRow: Color
    let removedText: Color
    let removedWord: Color
    let ring: Color
    let text: Color
    let thread: Color
    let underline: Color
    let yours: Color

    static func of(_ theme: Theme, _ system: ColorScheme) -> Look {
        switch theme {
        case .system: system == .dark ? mehDark : mehLight
        case .sentryDark: sentryDark
        case .mehDark: mehDark
        case .githubDark: githubDark
        case .oneDark: oneDark
        case .dracula: dracula
        case .tokyoNight: tokyoNight
        case .catppuccinMocha: catppuccinMocha
        case .gruvboxDark: gruvboxDark
        case .nord: nord
        case .rosePine: rosePine
        case .solarizedDark: solarizedDark
        case .ayuDark: ayuDark
        case .sentryLight: sentryLight
        case .mehLight: mehLight
        case .githubLight: githubLight
        case .oneLight: oneLight
        case .catppuccinLatte: catppuccinLatte
        case .rosePineDawn: rosePineDawn
        case .gruvboxLight: gruvboxLight
        case .solarizedLight: solarizedLight
        case .ayuLight: ayuLight
        }
    }

    static let sentryDark = Look(
        isDark: true,
        added: Color(hex: 0x92dd00),
        addedRow: Color(hex: 0x2b322f),
        addedText: Color(hex: 0xc1eb95),
        addedWord: Color(hex: 0x3e5135),
        bar: Color(hex: 0x5f5870),
        branch: Color(hex: 0x544e64),
        code: Color(hex: 0xd6d5d9),
        deep: Color(hex: 0x0f091c),
        failed: Color(hex: 0xfe4144),
        faint: Color(hex: 0xa6a3ad),
        focus: Color(hex: 0xb0ecfd),
        hover: Color(hex: 0x1a1326),
        ink: Color(hex: 0x181225),
        key: Color(hex: 0x4b455b),
        line: Color(hex: 0x3c364c),
        merged: Color(hex: 0xff45a8),
        needsYou: Color(hex: 0xfdb81b),
        news: Color(hex: 0x3edcff),
        open: Color(hex: 0x92dd00),
        panel: Color(hex: 0x221c2f),
        pick: Color(hex: 0x322b40),
        pop: Color(hex: 0x2f293e),
        quiet: Color(hex: 0xb1aeb7),
        rail: Color(hex: 0x0b0516),
        raise: Color(hex: 0x282236),
        raise2: Color(hex: 0x363046),
        raise3: Color(hex: 0x403a50),
        removed: Color(hex: 0xff4547),
        removedRow: Color(hex: 0x3c1f2e),
        removedText: Color(hex: 0xffa098),
        removedWord: Color(hex: 0x5f2835),
        ring: Color(hex: 0x928f9a),
        text: Color(hex: 0xf9f8f9),
        thread: Color(hex: 0xe4e3e6),
        underline: Color(hex: 0x4c465d),
        yours: Color(hex: 0xc9c7cd)
    )

    static let mehDark = Look(
        isDark: true,
        added: Color(hex: 0x7fc08a),
        addedRow: Color(hex: 0x2a342f),
        addedText: Color(hex: 0xb3d5b5),
        addedWord: Color(hex: 0x3a4d40),
        bar: Color(hex: 0x5c5d61),
        branch: Color(hex: 0x525357),
        code: Color(hex: 0xd0cfcc),
        deep: Color(hex: 0x111215),
        failed: Color(hex: 0xef7b62),
        faint: Color(hex: 0xa2a1a0),
        focus: Color(hex: 0xbbdbe4),
        hover: Color(hex: 0x1a1b1c),
        ink: Color(hex: 0x191a1d),
        key: Color(hex: 0x494a4e),
        line: Color(hex: 0x3c3d40),
        merged: Color(hex: 0xb69cf2),
        needsYou: Color(hex: 0xf0b341),
        news: Color(hex: 0x7cc4dc),
        open: Color(hex: 0x7fc08a),
        panel: Color(hex: 0x222326),
        pick: Color(hex: 0x313233),
        pop: Color(hex: 0x2f3033),
        quiet: Color(hex: 0xacabaa),
        rail: Color(hex: 0x0c0d0e),
        raise: Color(hex: 0x28292c),
        raise2: Color(hex: 0x36373a),
        raise3: Color(hex: 0x3f4043),
        removed: Color(hex: 0xef7b62),
        removedRow: Color(hex: 0x3b2b2a),
        removedText: Color(hex: 0xf4b1a0),
        removedWord: Color(hex: 0x5b3a35),
        ring: Color(hex: 0x8e8e8e),
        text: Color(hex: 0xf1efeb),
        thread: Color(hex: 0xdddcd8),
        underline: Color(hex: 0x4b4c4f),
        yours: Color(hex: 0xc3c2c0)
    )

    static let githubDark = Look(
        isDark: true,
        added: Color(hex: 0x3fb950),
        addedRow: Color(hex: 0x172b23),
        addedText: Color(hex: 0x93d29c),
        addedWord: Color(hex: 0x20442d),
        bar: Color(hex: 0x50555d),
        branch: Color(hex: 0x464b52),
        code: Color(hex: 0xc4cbd1),
        deep: Color(hex: 0x06090f),
        failed: Color(hex: 0xff7b72),
        faint: Color(hex: 0x969ca2),
        focus: Color(hex: 0xa0dae2),
        hover: Color(hex: 0x091118),
        ink: Color(hex: 0x0d1117),
        key: Color(hex: 0x3d4249),
        line: Color(hex: 0x2f343b),
        merged: Color(hex: 0xbc8cff),
        needsYou: Color(hex: 0xd29922),
        news: Color(hex: 0x39c5cf),
        open: Color(hex: 0x3fb950),
        panel: Color(hex: 0x161a20),
        pick: Color(hex: 0x202830),
        pop: Color(hex: 0x23272e),
        quiet: Color(hex: 0xa0a6ad),
        rail: Color(hex: 0x010409),
        raise: Color(hex: 0x1c2027),
        raise2: Color(hex: 0x2a2e35),
        raise3: Color(hex: 0x32373e),
        removed: Color(hex: 0xff7b72),
        removedRow: Color(hex: 0x332327),
        removedText: Color(hex: 0xfab1ac),
        removedWord: Color(hex: 0x563435),
        ring: Color(hex: 0x82888f),
        text: Color(hex: 0xe6edf3),
        thread: Color(hex: 0xd2d9df),
        underline: Color(hex: 0x3f444b),
        yours: Color(hex: 0xb8bec4)
    )

    static let oneDark = Look(
        isDark: true,
        added: Color(hex: 0x8cc265),
        addedRow: Color(hex: 0x38453f),
        addedText: Color(hex: 0xa9cba0),
        addedWord: Color(hex: 0x485b47),
        bar: Color(hex: 0x5e636c),
        branch: Color(hex: 0x555a63),
        code: Color(hex: 0xb4bbc7),
        deep: Color(hex: 0x21252d),
        failed: Color(hex: 0xf0646e),
        faint: Color(hex: 0xaab1bc),
        focus: Color(hex: 0x92c5d2),
        hover: Color(hex: 0x2d3137),
        ink: Color(hex: 0x282c34),
        key: Color(hex: 0x4f535c),
        line: Color(hex: 0x454952),
        merged: Color(hex: 0xcb6ce8),
        needsYou: Color(hex: 0xd18f52),
        news: Color(hex: 0x42b3c2),
        open: Color(hex: 0x8cc265),
        panel: Color(hex: 0x30343c),
        pick: Color(hex: 0x3f444b),
        pop: Color(hex: 0x3a3e47),
        quiet: Color(hex: 0xaab1bc),
        rail: Color(hex: 0x21252b),
        raise: Color(hex: 0x353941),
        raise2: Color(hex: 0x40444c),
        raise3: Color(hex: 0x464b54),
        removed: Color(hex: 0xff7780),
        removedRow: Color(hex: 0x4c3a41),
        removedText: Color(hex: 0xeea5ac),
        removedWord: Color(hex: 0x6d474d),
        ring: Color(hex: 0x9298a3),
        text: Color(hex: 0xccd4e1),
        thread: Color(hex: 0xbdc5d2),
        underline: Color(hex: 0x50555e),
        yours: Color(hex: 0xaab1bd)
    )

    static let dracula = Look(
        isDark: true,
        added: Color(hex: 0x50fa7b),
        addedRow: Color(hex: 0x344c45),
        addedText: Color(hex: 0xacfbb4),
        addedWord: Color(hex: 0x3d6b51),
        bar: Color(hex: 0x696b79),
        branch: Color(hex: 0x5f626f),
        code: Color(hex: 0xd9d9d6),
        deep: Color(hex: 0x20222e),
        failed: Color(hex: 0xff5555),
        faint: Color(hex: 0xb7b8b9),
        focus: Color(hex: 0xc7f1f8),
        hover: Color(hex: 0x2f303a),
        ink: Color(hex: 0x282a36),
        key: Color(hex: 0x575a67),
        line: Color(hex: 0x4a4d5a),
        merged: Color(hex: 0xff79c6),
        needsYou: Color(hex: 0xf1fa8c),
        news: Color(hex: 0x8be9fd),
        open: Color(hex: 0x50fa7b),
        panel: Color(hex: 0x31333f),
        pick: Color(hex: 0x454752),
        pop: Color(hex: 0x3e404d),
        quiet: Color(hex: 0xb8b9ba),
        rail: Color(hex: 0x21222c),
        raise: Color(hex: 0x373945),
        raise2: Color(hex: 0x444754),
        raise3: Color(hex: 0x4d505d),
        removed: Color(hex: 0xff7b76),
        removedRow: Color(hex: 0x4c3942),
        removedText: Color(hex: 0xffb6ad),
        removedWord: Color(hex: 0x6c464d),
        ring: Color(hex: 0x9fa0a3),
        text: Color(hex: 0xf8f8f2),
        thread: Color(hex: 0xe5e6e1),
        underline: Color(hex: 0x585b68),
        yours: Color(hex: 0xcdcdcb)
    )

    static let tokyoNight = Look(
        isDark: true,
        added: Color(hex: 0x73daca),
        addedRow: Color(hex: 0x2a3940),
        addedText: Color(hex: 0x96ced6),
        addedWord: Color(hex: 0x375156),
        bar: Color(hex: 0x4e4f5c),
        branch: Color(hex: 0x464754),
        code: Color(hex: 0x9ea5c7),
        deep: Color(hex: 0x14151f),
        failed: Color(hex: 0xf7768e),
        faint: Color(hex: 0x939ab7),
        focus: Color(hex: 0x9ec7f1),
        hover: Color(hex: 0x21212a),
        ink: Color(hex: 0x1a1b26),
        key: Color(hex: 0x40414e),
        line: Color(hex: 0x353642),
        merged: Color(hex: 0xbb9af7),
        needsYou: Color(hex: 0xe0af68),
        news: Color(hex: 0x7dcfff),
        open: Color(hex: 0x73daca),
        panel: Color(hex: 0x21222d),
        pick: Color(hex: 0x33333c),
        pop: Color(hex: 0x2b2c38),
        quiet: Color(hex: 0x9399b6),
        rail: Color(hex: 0x16161e),
        raise: Color(hex: 0x262733),
        raise2: Color(hex: 0x31323e),
        raise3: Color(hex: 0x383945),
        removed: Color(hex: 0xf7768e),
        removedRow: Color(hex: 0x3d2b37),
        removedText: Color(hex: 0xdf9ab4),
        removedWord: Color(hex: 0x5e3947),
        ring: Color(hex: 0x7f839d),
        text: Color(hex: 0xb6bee3),
        thread: Color(hex: 0xa8afd2),
        underline: Color(hex: 0x41424f),
        yours: Color(hex: 0x959cbc)
    )

    static let catppuccinMocha = Look(
        isDark: true,
        added: Color(hex: 0xa6e3a1),
        addedRow: Color(hex: 0x343d42),
        addedText: Color(hex: 0xb8dec8),
        addedWord: Color(hex: 0x485b54),
        bar: Color(hex: 0x58596c),
        branch: Color(hex: 0x4f5062),
        code: Color(hex: 0xb3bad6),
        deep: Color(hex: 0x171726),
        failed: Color(hex: 0xf38ba8),
        faint: Color(hex: 0x9ca1bb),
        focus: Color(hex: 0xb3dce5),
        hover: Color(hex: 0x252533),
        ink: Color(hex: 0x1e1e2e),
        key: Color(hex: 0x47485a),
        line: Color(hex: 0x3c3d4e),
        merged: Color(hex: 0xf5c2e7),
        needsYou: Color(hex: 0xf9e2af),
        news: Color(hex: 0x94e2d5),
        open: Color(hex: 0xa6e3a1),
        panel: Color(hex: 0x262637),
        pick: Color(hex: 0x383947),
        pop: Color(hex: 0x323243),
        quiet: Color(hex: 0x9ca2bc),
        rail: Color(hex: 0x181825),
        raise: Color(hex: 0x2b2b3c),
        raise2: Color(hex: 0x373849),
        raise3: Color(hex: 0x3f3f51),
        removed: Color(hex: 0xf38ba8),
        removedRow: Color(hex: 0x403042),
        removedText: Color(hex: 0xe6aeca),
        removedWord: Color(hex: 0x604155),
        ring: Color(hex: 0x858aa3),
        text: Color(hex: 0xcdd6f4),
        thread: Color(hex: 0xbdc5e2),
        underline: Color(hex: 0x494a5c),
        yours: Color(hex: 0xa8b0cb)
    )

    static let gruvboxDark = Look(
        isDark: true,
        added: Color(hex: 0xa3a22b),
        addedRow: Color(hex: 0x3c3c2d),
        addedText: Color(hex: 0xc3bc6f),
        addedWord: Color(hex: 0x4e4f31),
        bar: Color(hex: 0x626262),
        branch: Color(hex: 0x595959),
        code: Color(hex: 0xcec09e),
        deep: Color(hex: 0x212121),
        failed: Color(hex: 0xfa5446),
        faint: Color(hex: 0xb8ae94),
        focus: Color(hex: 0xacbd8e),
        hover: Color(hex: 0x292929),
        ink: Color(hex: 0x282828),
        key: Color(hex: 0x525252),
        line: Color(hex: 0x464646),
        merged: Color(hex: 0xc6759a),
        needsYou: Color(hex: 0xd79921),
        news: Color(hex: 0x689d6a),
        open: Color(hex: 0x98971a),
        panel: Color(hex: 0x303030),
        pick: Color(hex: 0x3d3d3d),
        pop: Color(hex: 0x3b3b3b),
        quiet: Color(hex: 0xb9ae92),
        rail: Color(hex: 0x1c1c1c),
        raise: Color(hex: 0x353535),
        raise2: Color(hex: 0x414141),
        raise3: Color(hex: 0x494949),
        removed: Color(hex: 0xff705f),
        removedRow: Color(hex: 0x4c3632),
        removedText: Color(hex: 0xfba384),
        removedWord: Color(hex: 0x6c423b),
        ring: Color(hex: 0x9e967f),
        text: Color(hex: 0xebdbb2),
        thread: Color(hex: 0xdacba6),
        underline: Color(hex: 0x535353),
        yours: Color(hex: 0xc2b696)
    )

    static let nord = Look(
        isDark: true,
        added: Color(hex: 0xa3be8c),
        addedRow: Color(hex: 0x414b4e),
        addedText: Color(hex: 0xbfd2bb),
        addedWord: Color(hex: 0x53605a),
        bar: Color(hex: 0x686f7d),
        branch: Color(hex: 0x5f6674),
        code: Color(hex: 0xc8cfda),
        deep: Color(hex: 0x262c38),
        failed: Color(hex: 0xe17f87),
        faint: Color(hex: 0xbac1cd),
        focus: Color(hex: 0xb8d6e3),
        hover: Color(hex: 0x2f3541),
        ink: Color(hex: 0x2e3440),
        key: Color(hex: 0x585f6c),
        line: Color(hex: 0x4d5360),
        merged: Color(hex: 0xb690af),
        needsYou: Color(hex: 0xebcb8b),
        news: Color(hex: 0x88c0d0),
        open: Color(hex: 0xa3be8c),
        panel: Color(hex: 0x363c48),
        pick: Color(hex: 0x434a56),
        pop: Color(hex: 0x424855),
        quiet: Color(hex: 0xbac1cd),
        rail: Color(hex: 0x222833),
        raise: Color(hex: 0x3c424e),
        raise2: Color(hex: 0x484e5b),
        raise3: Color(hex: 0x4f5663),
        removed: Color(hex: 0xf69299),
        removedRow: Color(hex: 0x50454f),
        removedText: Color(hex: 0xf1bbc2),
        removedWord: Color(hex: 0x6e535d),
        ring: Color(hex: 0xa0a7b3),
        text: Color(hex: 0xe3eaf5),
        thread: Color(hex: 0xd3dae5),
        underline: Color(hex: 0x59606d),
        yours: Color(hex: 0xbec5d0)
    )

    static let rosePine = Look(
        isDark: true,
        added: Color(hex: 0x5395b2),
        addedRow: Color(hex: 0x242b3b),
        addedText: Color(hex: 0x94b6cf),
        addedWord: Color(hex: 0x2e3e50),
        bar: Color(hex: 0x585666),
        branch: Color(hex: 0x4e4c5c),
        code: Color(hex: 0xc2c0d5),
        deep: Color(hex: 0x110f1c),
        failed: Color(hex: 0xeb6f92),
        faint: Color(hex: 0x9e9cb0),
        focus: Color(hex: 0xc0d7e6),
        hover: Color(hex: 0x1a1825),
        ink: Color(hex: 0x191724),
        key: Color(hex: 0x464453),
        line: Color(hex: 0x3a3847),
        merged: Color(hex: 0xc4a7e7),
        needsYou: Color(hex: 0xf6c177),
        news: Color(hex: 0x9ccfd8),
        open: Color(hex: 0x4789a5),
        panel: Color(hex: 0x22202d),
        pick: Color(hex: 0x302e3c),
        pop: Color(hex: 0x2e2c3a),
        quiet: Color(hex: 0xa19fb2),
        rail: Color(hex: 0x0d0b17),
        raise: Color(hex: 0x272533),
        raise2: Color(hex: 0x343241),
        raise3: Color(hex: 0x3d3b4a),
        removed: Color(hex: 0xeb6f92),
        removedRow: Color(hex: 0x3a2636),
        removedText: Color(hex: 0xeba3bd),
        removedWord: Color(hex: 0x5a3447),
        ring: Color(hex: 0x888699),
        text: Color(hex: 0xe0def4),
        thread: Color(hex: 0xcecce1),
        underline: Color(hex: 0x484655),
        yours: Color(hex: 0xb6b4c9)
    )

    static let solarizedDark = Look(
        isDark: true,
        added: Color(hex: 0x8fa41c),
        addedRow: Color(hex: 0x1b403a),
        addedText: Color(hex: 0xa1b77b),
        addedWord: Color(hex: 0x31523c),
        bar: Color(hex: 0x39606c),
        branch: Color(hex: 0x325965),
        code: Color(hex: 0x9fb3b7),
        deep: Color(hex: 0x00252f),
        failed: Color(hex: 0xfb524a),
        faint: Color(hex: 0x94acb2),
        focus: Color(hex: 0x7eb7b3),
        hover: Color(hex: 0x0b2d37),
        ink: Color(hex: 0x002b36),
        key: Color(hex: 0x2a525e),
        line: Color(hex: 0x204853),
        merged: Color(hex: 0xf0539a),
        needsYou: Color(hex: 0xb58900),
        news: Color(hex: 0x2aa198),
        open: Color(hex: 0x859900),
        panel: Color(hex: 0x07323d),
        pick: Color(hex: 0x1f3f4a),
        pop: Color(hex: 0x153d49),
        quiet: Color(hex: 0x94acb2),
        rail: Color(hex: 0x00212b),
        raise: Color(hex: 0x0e3743),
        raise2: Color(hex: 0x1b424e),
        raise3: Color(hex: 0x224a55),
        removed: Color(hex: 0xff695e),
        removedRow: Color(hex: 0x373a3f),
        removedText: Color(hex: 0xe79b91),
        removedWord: Color(hex: 0x5d4547),
        ring: Color(hex: 0x7a959b),
        text: Color(hex: 0xb9cbcd),
        thread: Color(hex: 0xa9bdc0),
        underline: Color(hex: 0x2c535f),
        yours: Color(hex: 0x96acb0)
    )

    static let ayuDark = Look(
        isDark: true,
        added: Color(hex: 0x70bf56),
        addedRow: Color(hex: 0x1f2f29),
        addedText: Color(hex: 0x96bf85),
        addedWord: Color(hex: 0x2e4833),
        bar: Color(hex: 0x454a54),
        branch: Color(hex: 0x3c414b),
        code: Color(hex: 0xa4a39f),
        deep: Color(hex: 0x090d15),
        failed: Color(hex: 0xf06b73),
        faint: Color(hex: 0x929292),
        focus: Color(hex: 0xadcfbf),
        hover: Color(hex: 0x11151d),
        ink: Color(hex: 0x10141c),
        key: Color(hex: 0x353a43),
        line: Color(hex: 0x2b3039),
        merged: Color(hex: 0xd0a1ff),
        needsYou: Color(hex: 0xfdb04c),
        news: Color(hex: 0x93e2c8),
        open: Color(hex: 0x70bf56),
        panel: Color(hex: 0x171b23),
        pick: Color(hex: 0x232730),
        pop: Color(hex: 0x21262f),
        quiet: Color(hex: 0x929291),
        rail: Color(hex: 0x060911),
        raise: Color(hex: 0x1c2029),
        raise2: Color(hex: 0x272b34),
        raise3: Color(hex: 0x2d323b),
        removed: Color(hex: 0xf06b73),
        removedRow: Color(hex: 0x34242b),
        removedText: Color(hex: 0xdf9391),
        removedWord: Color(hex: 0x553239),
        ring: Color(hex: 0x7b7c7d),
        text: Color(hex: 0xbfbdb6),
        thread: Color(hex: 0xafaea8),
        underline: Color(hex: 0x373c45),
        yours: Color(hex: 0x9a9996)
    )

    static let sentryLight = Look(
        isDark: false,
        added: Color(hex: 0x007e00),
        addedRow: Color(hex: 0xddecdc),
        addedText: Color(hex: 0x1d4c26),
        addedWord: Color(hex: 0xbcd8b9),
        bar: Color(hex: 0xa9a9ab),
        branch: Color(hex: 0xa2a2a4),
        code: Color(hex: 0x312c3f),
        deep: Color(hex: 0xf6f6f8),
        failed: Color(hex: 0xe62330),
        faint: Color(hex: 0x555060),
        focus: Color(hex: 0x2654bf),
        hover: Color(hex: 0xebebed),
        ink: Color(hex: 0xffffff),
        key: Color(hex: 0xbfbfc1),
        line: Color(hex: 0xd2d2d3),
        merged: Color(hex: 0xa737b4),
        needsYou: Color(hex: 0xdd7000),
        news: Color(hex: 0x226dfc),
        open: Color(hex: 0x008900),
        panel: Color(hex: 0xf2f2f4),
        pick: Color(hex: 0xdbdbdd),
        pop: Color(hex: 0xdfdfe1),
        quiet: Color(hex: 0x534e5e),
        rail: Color(hex: 0xf6f6f8),
        raise: Color(hex: 0xededef),
        raise2: Color(hex: 0xd4d4d6),
        raise3: Color(hex: 0xc9c9cb),
        removed: Color(hex: 0xd70123),
        removedRow: Color(hex: 0xffe1de),
        removedText: Color(hex: 0x7b202d),
        removedWord: Color(hex: 0xfdc3bd),
        ring: Color(hex: 0x6d6978),
        text: Color(hex: 0x181225),
        thread: Color(hex: 0x272134),
        underline: Color(hex: 0xb4b4b6),
        yours: Color(hex: 0x433e4f)
    )

    static let mehLight = Look(
        isDark: false,
        added: Color(hex: 0x1f7a3f),
        addedRow: Color(hex: 0xdeebe1),
        addedText: Color(hex: 0x244e31),
        addedWord: Color(hex: 0xbed6c3),
        bar: Color(hex: 0xaeaca8),
        branch: Color(hex: 0xa7a5a1),
        code: Color(hex: 0x353537),
        deep: Color(hex: 0xf8f6f2),
        failed: Color(hex: 0xc4412a),
        faint: Color(hex: 0x57585a),
        focus: Color(hex: 0x236077),
        hover: Color(hex: 0xe1dfdb),
        ink: Color(hex: 0xffffff),
        key: Color(hex: 0xc3c1bd),
        line: Color(hex: 0xd5d3cf),
        merged: Color(hex: 0x7446c2),
        needsYou: Color(hex: 0xb87503),
        news: Color(hex: 0x1b7a99),
        open: Color(hex: 0x1f7a3f),
        panel: Color(hex: 0xf5f3ef),
        pick: Color(hex: 0xd2d0cc),
        pop: Color(hex: 0xe2e0dc),
        quiet: Color(hex: 0x555658),
        rail: Color(hex: 0xebe9e5),
        raise: Color(hex: 0xf0eeea),
        raise2: Color(hex: 0xd8d6d2),
        raise3: Color(hex: 0xcdcbc7),
        removed: Color(hex: 0xc13e27),
        removedRow: Color(hex: 0xf9e3de),
        removedText: Color(hex: 0x733328),
        removedWord: Color(hex: 0xf2c7be),
        ring: Color(hex: 0x6f7072),
        text: Color(hex: 0x1b1c1e),
        thread: Color(hex: 0x2a2b2d),
        underline: Color(hex: 0xb9b7b3),
        yours: Color(hex: 0x464748)
    )

    static let githubLight = Look(
        isDark: false,
        added: Color(hex: 0x116329),
        addedRow: Color(hex: 0xdce7dd),
        addedText: Color(hex: 0x1f462b),
        addedWord: Color(hex: 0xb9cfbb),
        bar: Color(hex: 0xadafb1),
        branch: Color(hex: 0xa6a8aa),
        code: Color(hex: 0x383c41),
        deep: Color(hex: 0xf5f7f9),
        failed: Color(hex: 0xcf222e),
        faint: Color(hex: 0x5b5e62),
        focus: Color(hex: 0x24646a),
        hover: Color(hex: 0xeceef0),
        ink: Color(hex: 0xffffff),
        key: Color(hex: 0xc1c3c5),
        line: Color(hex: 0xd3d5d7),
        merged: Color(hex: 0x8250df),
        needsYou: Color(hex: 0x9a6700),
        news: Color(hex: 0x1b7c83),
        open: Color(hex: 0x116329),
        panel: Color(hex: 0xf2f4f6),
        pick: Color(hex: 0xdcdee0),
        pop: Color(hex: 0xdfe1e3),
        quiet: Color(hex: 0x595c60),
        rail: Color(hex: 0xf6f8fa),
        raise: Color(hex: 0xedeff1),
        raise2: Color(hex: 0xd6d8da),
        raise3: Color(hex: 0xcbcdcf),
        removed: Color(hex: 0xcf222e),
        removedRow: Color(hex: 0xfde1df),
        removedText: Color(hex: 0x7d2f30),
        removedWord: Color(hex: 0xf9c4bf),
        ring: Color(hex: 0x6f7276),
        text: Color(hex: 0x1f2328),
        thread: Color(hex: 0x2e3237),
        underline: Color(hex: 0xb8babc),
        yours: Color(hex: 0x494d51)
    )

    static let oneLight = Look(
        isDark: false,
        added: Color(hex: 0x277a28),
        addedRow: Color(hex: 0xdbe7da),
        addedText: Color(hex: 0x355d3a),
        addedWord: Color(hex: 0xbcd3ba),
        bar: Color(hex: 0xb5b5b6),
        branch: Color(hex: 0xb0b0b1),
        code: Color(hex: 0x4f5158),
        deep: Color(hex: 0xf3f3f4),
        failed: Color(hex: 0xcd4036),
        faint: Color(hex: 0x5c5e64),
        focus: Color(hex: 0x256993),
        hover: Color(hex: 0xe2e2e3),
        ink: Color(hex: 0xfafafa),
        key: Color(hex: 0xc7c7c8),
        line: Color(hex: 0xd6d6d7),
        merged: Color(hex: 0xa626a4),
        needsYou: Color(hex: 0xb67900),
        news: Color(hex: 0x0079b1),
        open: Color(hex: 0x308230),
        panel: Color(hex: 0xf0f0f1),
        pick: Color(hex: 0xd5d5d6),
        pop: Color(hex: 0xe1e1e2),
        quiet: Color(hex: 0x5c5d64),
        rail: Color(hex: 0xeaeaeb),
        raise: Color(hex: 0xececed),
        raise2: Color(hex: 0xd8d8d9),
        raise3: Color(hex: 0xcfcfd0),
        removed: Color(hex: 0xc4372e),
        removedRow: Color(hex: 0xf6dedb),
        removedText: Color(hex: 0x85403c),
        removedWord: Color(hex: 0xf1c3bc),
        ring: Color(hex: 0x727379),
        text: Color(hex: 0x383a42),
        thread: Color(hex: 0x45474f),
        underline: Color(hex: 0xbfbfc0),
        yours: Color(hex: 0x5b5d64)
    )

    static let catppuccinLatte = Look(
        isDark: false,
        added: Color(hex: 0x077700),
        addedRow: Color(hex: 0xd0dfd3),
        addedText: Color(hex: 0x2d5f3c),
        addedWord: Color(hex: 0xb0cdb2),
        bar: Color(hex: 0xb0b3b8),
        branch: Color(hex: 0xabaeb3),
        code: Color(hex: 0x51556c),
        deep: Color(hex: 0xe7eaf0),
        failed: Color(hex: 0xd20f39),
        faint: Color(hex: 0x565a6d),
        focus: Color(hex: 0x256b76),
        hover: Color(hex: 0xdee1e7),
        ink: Color(hex: 0xeff1f5),
        key: Color(hex: 0xbfc2c8),
        line: Color(hex: 0xcdd0d6),
        merged: Color(hex: 0xb24297),
        needsYou: Color(hex: 0xc17200),
        news: Color(hex: 0x007a81),
        open: Color(hex: 0x177f00),
        panel: Color(hex: 0xe5e8ee),
        pick: Color(hex: 0xd2d5db),
        pop: Color(hex: 0xd7dae0),
        quiet: Color(hex: 0x56586c),
        rail: Color(hex: 0xe6e9ef),
        raise: Color(hex: 0xe1e4ea),
        raise2: Color(hex: 0xd0d2d8),
        raise3: Color(hex: 0xc7cad0),
        removed: Color(hex: 0xcd0035),
        removedRow: Color(hex: 0xf0d4d7),
        removedText: Color(hex: 0x8e384a),
        removedWord: Color(hex: 0xeeb8b9),
        ring: Color(hex: 0x6d6f81),
        text: Color(hex: 0x3c3f58),
        thread: Color(hex: 0x494c64),
        underline: Color(hex: 0xb9bbc1),
        yours: Color(hex: 0x55596e)
    )

    static let rosePineDawn = Look(
        isDark: false,
        added: Color(hex: 0x286983),
        addedRow: Color(hex: 0xdadedd),
        addedText: Color(hex: 0x3a5674),
        addedWord: Color(hex: 0xbbc9cd),
        bar: Color(hex: 0xbbb5b0),
        branch: Color(hex: 0xb6b0aa),
        code: Color(hex: 0x595475),
        deep: Color(hex: 0xf3ede7),
        failed: Color(hex: 0xa7576e),
        faint: Color(hex: 0x5e5a74),
        focus: Color(hex: 0x406a7c),
        hover: Color(hex: 0xe1dbd5),
        ink: Color(hex: 0xfaf4ed),
        key: Color(hex: 0xcbc5bf),
        line: Color(hex: 0xd9d3cd),
        merged: Color(hex: 0x7c6794),
        needsYou: Color(hex: 0xbb7100),
        news: Color(hex: 0x3b7984),
        open: Color(hex: 0x286983),
        panel: Color(hex: 0xf1ebe5),
        pick: Color(hex: 0xd6d0ca),
        pop: Color(hex: 0xe3ddd7),
        quiet: Color(hex: 0x5d5972),
        rail: Color(hex: 0xe9e3dd),
        raise: Color(hex: 0xede7e1),
        raise2: Color(hex: 0xdbd5cf),
        raise3: Color(hex: 0xd3cdc7),
        removed: Color(hex: 0x9d4e65),
        removedRow: Color(hex: 0xeddad7),
        removedText: Color(hex: 0x754865),
        removedWord: Color(hex: 0xe0c1c2),
        ring: Color(hex: 0x747086),
        text: Color(hex: 0x433e63),
        thread: Color(hex: 0x504b6e),
        underline: Color(hex: 0xc4beb8),
        yours: Color(hex: 0x5d5976)
    )

    static let gruvboxLight = Look(
        isDark: false,
        added: Color(hex: 0x6b6800),
        addedRow: Color(hex: 0xe4dbac),
        addedText: Color(hex: 0x555228),
        addedWord: Color(hex: 0xcdc691),
        bar: Color(hex: 0xb9af88),
        branch: Color(hex: 0xb4aa83),
        code: Color(hex: 0x534e48),
        deep: Color(hex: 0xf4eac1),
        failed: Color(hex: 0xcc241d),
        faint: Color(hex: 0x5e594d),
        focus: Color(hex: 0x456844),
        hover: Color(hex: 0xe2d8af),
        ink: Color(hex: 0xfbf1c7),
        key: Color(hex: 0xcac098),
        line: Color(hex: 0xd8cea6),
        merged: Color(hex: 0xa25579),
        needsYou: Color(hex: 0xae7200),
        news: Color(hex: 0x457948),
        open: Color(hex: 0x747100),
        panel: Color(hex: 0xf2e8bf),
        pick: Color(hex: 0xd6cca4),
        pop: Color(hex: 0xe3d9b0),
        quiet: Color(hex: 0x5f594e),
        rail: Color(hex: 0xeae0b7),
        raise: Color(hex: 0xeee4bb),
        raise2: Color(hex: 0xdbd1a9),
        raise3: Color(hex: 0xd2c8a0),
        removed: Color(hex: 0xc71c17),
        removedRow: Color(hex: 0xf8d5ad),
        removedText: Color(hex: 0x89372d),
        removedWord: Color(hex: 0xf3b993),
        ring: Color(hex: 0x736d5d),
        text: Color(hex: 0x3c3836),
        thread: Color(hex: 0x494540),
        underline: Color(hex: 0xc2b891),
        yours: Color(hex: 0x5e594f)
    )

    static let solarizedLight = Look(
        isDark: false,
        added: Color(hex: 0x5f7000),
        addedRow: Color(hex: 0xe4e1c4),
        addedText: Color(hex: 0x4b5f38),
        addedWord: Color(hex: 0xcbcda5),
        bar: Color(hex: 0xbdb8a5),
        branch: Color(hex: 0xb8b2a0),
        code: Color(hex: 0x4d5f63),
        deep: Color(hex: 0xf6f0dd),
        failed: Color(hex: 0xd72c2a),
        faint: Color(hex: 0x546061),
        focus: Color(hex: 0x20706c),
        hover: Color(hex: 0xe7e1ce),
        ink: Color(hex: 0xfdf6e3),
        key: Color(hex: 0xcec8b5),
        line: Color(hex: 0xdbd5c3),
        merged: Color(hex: 0xcc2e7c),
        needsYou: Color(hex: 0xaa7e00),
        news: Color(hex: 0x007e76),
        open: Color(hex: 0x677900),
        panel: Color(hex: 0xf3edda),
        pick: Color(hex: 0xdbd5c2),
        pop: Color(hex: 0xe5dfcd),
        quiet: Color(hex: 0x525f5f),
        rail: Color(hex: 0xeee8d5),
        raise: Color(hex: 0xf0ead7),
        raise2: Color(hex: 0xddd7c5),
        raise3: Color(hex: 0xd5cfbd),
        removed: Color(hex: 0xce2022),
        removedRow: Color(hex: 0xfbdac6),
        removedText: Color(hex: 0x8d443f),
        removedWord: Color(hex: 0xf7bda9),
        ring: Color(hex: 0x6b7572),
        text: Color(hex: 0x354a51),
        thread: Color(hex: 0x43565c),
        underline: Color(hex: 0xc6c1ae),
        yours: Color(hex: 0x506062)
    )

    static let ayuLight = Look(
        isDark: false,
        added: Color(hex: 0x2a7d00),
        addedRow: Color(hex: 0xdde9d9),
        addedText: Color(hex: 0x3a6636),
        addedWord: Color(hex: 0xbed6b7),
        bar: Color(hex: 0xbcbcbc),
        branch: Color(hex: 0xb7b7b7),
        code: Color(hex: 0x595e62),
        deep: Color(hex: 0xf5f5f5),
        failed: Color(hex: 0xc9484c),
        faint: Color(hex: 0x5e6265),
        focus: Color(hex: 0x29755d),
        hover: Color(hex: 0xe4e4e4),
        ink: Color(hex: 0xfcfcfc),
        key: Color(hex: 0xcccccc),
        line: Color(hex: 0xdadada),
        merged: Color(hex: 0x8d62b5),
        needsYou: Color(hex: 0xbc7800),
        news: Color(hex: 0x008562),
        open: Color(hex: 0x328500),
        panel: Color(hex: 0xf3f3f3),
        pick: Color(hex: 0xd8d8d8),
        pop: Color(hex: 0xe4e4e4),
        quiet: Color(hex: 0x5e6266),
        rail: Color(hex: 0xebebeb),
        raise: Color(hex: 0xefefef),
        raise2: Color(hex: 0xdddddd),
        raise3: Color(hex: 0xd4d4d4),
        removed: Color(hex: 0xbf3e44),
        removedRow: Color(hex: 0xf7e0df),
        removedText: Color(hex: 0x89494a),
        removedWord: Color(hex: 0xf0c5c2),
        ring: Color(hex: 0x74787b),
        text: Color(hex: 0x43484d),
        thread: Color(hex: 0x50555a),
        underline: Color(hex: 0xc5c5c5),
        yours: Color(hex: 0x5e6266)
    )
}
