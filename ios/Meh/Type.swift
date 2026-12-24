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
    static let subthread: CGFloat = 31
    static let belowFamily: CGFloat = 4
    static let project: CGFloat = 30
    static let betweenThreads: CGFloat = 1
    static let aboveProject: CGFloat = 14
    static let abovePins: CGFloat = 16
    static let bar: CGFloat = 52
    static let icon: CGFloat = 16
    static let iconAlone: CGFloat = 20
}

struct TalkSize: Equatable, Sendable {
    static let onItsOwn = TalkSize(height: 56, words: 18)
    static let besideOthers = TalkSize(height: 48, words: 17)

    let height: CGFloat
    let words: CGFloat

    var around: CGFloat { (height - Size.row) / 2 }
    var within: CGFloat { height - 12 }
    var font: Font { .sans(words, .semibold) }
}

enum Face {
    static let sans = "Geist"
    static let mono = "Geist Mono"
    static let slab = "Besley"
}

extension Font {
    static func sans(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom(Face.sans, fixedSize: size).weight(weight)
    }

    static func mono(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom(Face.mono, fixedSize: size).weight(weight)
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
    static let greeting = Font.custom(Face.slab, fixedSize: Size.greeting).weight(.heavy)

    static func name(_ size: CGFloat) -> Font {
        .custom(Face.slab, fixedSize: size).weight(.heavy)
    }
}

extension UIFont {
    static func sans(_ size: CGFloat) -> UIFont {
        UIFont(name: "Geist-Regular", size: size) ?? .systemFont(ofSize: size)
    }

    static func figures(_ size: CGFloat) -> UIFont {
        let descriptor = sans(size).fontDescriptor.addingAttributes([
            .featureSettings: [[
                UIFontDescriptor.FeatureKey.type: kNumberSpacingType,
                UIFontDescriptor.FeatureKey.selector: kMonospacedNumbersSelector,
            ]]
        ])
        return UIFont(descriptor: descriptor, size: size)
    }
}
