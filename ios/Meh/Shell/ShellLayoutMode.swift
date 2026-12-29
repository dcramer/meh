import SwiftUI

enum Arrangement: Equatable {
    case drawer
    case columns
    case aboveAndBelow(crease: ClosedRange<CGFloat>)
    case sideButtonsClosed(on: HorizontalEdge)
    case sideButtonsOpen(on: HorizontalEdge, crease: ClosedRange<CGFloat>?)

    init(width: CGFloat, isShort: Bool, buttonsOn side: HorizontalEdge?, crease: Crease?) {
        let isWide = width >= Layout.sidebar.lowerBound + Layout.readable && !isShort
        self =
            switch (side, isWide, crease) {
            case (nil, false, _): .drawer
            case (nil, true, .across(let crease)): .aboveAndBelow(crease: crease)
            case (nil, true, .down), (nil, true, nil): .columns
            case (let side?, false, _): .sideButtonsClosed(on: side)
            case (let side?, true, .down(let crease)): .sideButtonsOpen(on: side, crease: crease)
            case (let side?, true, .across), (let side?, true, nil): .sideButtonsOpen(on: side, crease: nil)
            }
    }

    var isWide: Bool {
        switch self {
        case .drawer, .sideButtonsClosed: false
        case .columns, .aboveAndBelow, .sideButtonsOpen: true
        }
    }

    var talkSize: TalkSize {
        switch self {
        case .drawer, .aboveAndBelow: .onItsOwn
        case .columns, .sideButtonsClosed, .sideButtonsOpen: .besideOthers
        }
    }
}
