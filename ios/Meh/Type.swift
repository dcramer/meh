import SwiftUI

enum Size {
    static let title: CGFloat = 22
    static let body: CGFloat = 15
    static let control: CGFloat = 14
    static let note: CGFloat = 12
    static let name: CGFloat = 20
    static let barTitle: CGFloat = 17
    static let threadTitle: CGFloat = 16
    static let besideTitle: CGFloat = 13
    static let greeting: CGFloat = 32
    static let row: CGFloat = 44
    static let thread: CGFloat = 44
    static let subthread: CGFloat = 42
    static let project: CGFloat = 30
    static let betweenThreads: CGFloat = 1
    static let aboveProject: CGFloat = 14
    static let abovePins: CGFloat = 16
    static let bar: CGFloat = 52
    static let icon: CGFloat = 16
}

enum Rounded {
    static let control: CGFloat = 6
    static let thread: CGFloat = 8
    static let card: CGFloat = 8
    static let popup: CGFloat = 10
    static let frame: CGFloat = 12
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
    static let name = Font.custom(Face.slab, fixedSize: Size.name).weight(.heavy)
}
