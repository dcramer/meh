import SwiftUI
import UIKit

enum Size {
    static let title: CGFloat = 22
    static let body: CGFloat = 15
    static let control: CGFloat = 14
    static let note: CGFloat = 12
    static let name: CGFloat = 20
    static let nameByCamera: CGFloat = 25
    static let barTitle: CGFloat = 17
    static let threadTitle: CGFloat = 16
    static let besideTitle: CGFloat = 13
    static let greeting: CGFloat = 32
    static let row: CGFloat = 44
    static let thread: CGFloat = 44
    static let needsYouThread: CGFloat = 61
    static let project: CGFloat = 40
    static let betweenThreads: CGFloat = 1
    static let aboveProject: CGFloat = 14
    static let aboveSection: CGFloat = 4
    static let projectTile: CGFloat = 24
    static let bar: CGFloat = 52
    static let icon: CGFloat = 16
    static let iconAlone: CGFloat = 20
    static let markColumn: CGFloat = 18
}

struct TextScale: Equatable, Sendable {
    private static let usual: CGFloat = 17

    let factor: CGFloat

    init(_ size: DynamicTypeSize) {
        let body: CGFloat =
            switch size {
            case .xSmall: 14
            case .small: 15
            case .medium: 16
            case .large: Self.usual
            case .xLarge: 19
            case .xxLarge: 21
            case .xxxLarge: 23
            case .accessibility1: 28
            default: 33
            }
        factor = body / Self.usual
    }

    var isLarge: Bool { factor > 1 }

    func holds(_ length: CGFloat) -> CGFloat { isLarge ? (length * factor).rounded() : length }
}

struct TalkSize: Equatable, Sendable {
    static let onItsOwn = TalkSize(usual: 56, words: 18)
    static let besideOthers = TalkSize(usual: 48, words: 17)

    private let usual: CGFloat
    private let words: CGFloat
    private var more: CGFloat = 0

    var height: CGFloat { usual + more }
    var around: CGFloat { (height - Size.row) / 2 }
    var within: CGFloat { usual - 12 }
    var lettering: Lettering { .sans(words, .semibold) }

    func holding(_ scale: TextScale) -> TalkSize {
        TalkSize(usual: usual, words: words, more: scale.holds(words) - words)
    }
}

struct Lettering {
    private enum Face: String {
        case sans = "Geist"
        case mono = "Geist Mono"
        case slab = "Besley"
    }

    private let face: Face
    private let size: CGFloat
    private let weight: Font.Weight
    private var tight: CGFloat = 0
    private var hasEvenFigures = false

    static func sans(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Lettering {
        Lettering(face: .sans, size: size, weight: weight)
    }

    static func mono(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Lettering {
        Lettering(face: .mono, size: size, weight: weight)
    }

    static func name(_ size: CGFloat, tight: CGFloat = 0) -> Lettering {
        Lettering(face: .slab, size: size, weight: .heavy, tight: tight)
    }

    static let pageTitle = sans(Size.title, .semibold)
    static let heading = sans(Size.body, .semibold)
    static let barTitle = sans(Size.barTitle, .semibold)
    static let threadTitle = sans(Size.threadTitle)
    static let besideTitle = sans(Size.besideTitle)
    static let reading = sans(Size.body)
    static let control = sans(Size.control)
    static let note = sans(Size.note)
    static let code = mono(Size.control)
    static let greeting = name(Size.greeting)

    func monospacedDigit() -> Lettering {
        var its = self
        its.hasEvenFigures = true
        return its
    }

    func font(at scale: TextScale) -> Font {
        let font = Font.custom(face.rawValue, fixedSize: size * scale.factor).weight(weight)
        return hasEvenFigures ? font.monospacedDigit() : font
    }

    func kerning(at scale: TextScale) -> CGFloat { -tight * size * scale.factor }

    func uiFont(at scale: TextScale) -> UIFont {
        let size = size * scale.factor
        let plain = UIFont(name: face.rawValue, size: size) ?? .systemFont(ofSize: size)
        guard hasEvenFigures else { return plain }
        let descriptor = plain.fontDescriptor.addingAttributes([
            .featureSettings: [[
                UIFontDescriptor.FeatureKey.type: kNumberSpacingType,
                UIFontDescriptor.FeatureKey.selector: kMonospacedNumbersSelector,
            ]]
        ])
        return UIFont(descriptor: descriptor, size: size)
    }
}

extension EnvironmentValues {
    @Entry var textScale = TextScale(.large)
}

extension View {
    func font(_ lettering: Lettering) -> some View {
        modifier(Lettered(lettering: lettering))
    }

    func holdsText(_ least: CGFloat = Size.row, alignment: Alignment = .center) -> some View {
        modifier(HoldsText(least: least, alignment: alignment))
    }

    func lineLimitIfUsual(_ most: Int = 1) -> some View {
        modifier(LineLimitIfUsual(most: most))
    }
}

private struct Lettered: ViewModifier {
    let lettering: Lettering
    @Environment(\.textScale) private var scale

    func body(content: Content) -> some View {
        let kerning = lettering.kerning(at: scale)
        if kerning == 0 {
            content.font(lettering.font(at: scale))
        } else {
            content.font(lettering.font(at: scale)).kerning(kerning)
        }
    }
}

private struct HoldsText: ViewModifier {
    let least: CGFloat
    let alignment: Alignment
    @Environment(\.textScale) private var scale

    func body(content: Content) -> some View {
        content.frame(minHeight: scale.holds(least), alignment: alignment)
    }
}

private struct LineLimitIfUsual: ViewModifier {
    let most: Int
    @Environment(\.textScale) private var scale

    func body(content: Content) -> some View {
        content.lineLimit(scale.isLarge ? nil : most)
    }
}
