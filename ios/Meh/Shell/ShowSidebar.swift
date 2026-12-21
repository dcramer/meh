import SwiftUI

enum ShowSidebar: Equatable {
    case sliding(Binding<Trail>)
    case asColumn(hidden: Binding<Bool>, closingPanelOf: Binding<Trail>?)

    @MainActor func callAsFunction() {
        Keyboard.dismiss()
        switch self {
        case .sliding(let trail):
            trail.wrappedValue.back()
        case .asColumn(let hidden, let trail):
            trail?.wrappedValue.back()
            hidden.wrappedValue = false
        }
    }

    static func == (one: Self, other: Self) -> Bool {
        switch (one, other) {
        case (.sliding, .sliding): true
        case (.asColumn(_, let one), .asColumn(_, let other)): (one == nil) == (other == nil)
        case (.sliding, .asColumn), (.asColumn, .sliding): false
        }
    }
}
