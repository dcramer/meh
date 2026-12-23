import SwiftUI

enum Place: Hashable {
    case thread(String)
    case newThread
    case usage
    case settings
    case profiles
    case profile(String)
    case devices
    case device(String)
    case speech
    case about
    case credits
    case licenses
    case notifications
    case nothing

    var thread: String? {
        if case .thread(let thread) = self { thread } else { nil }
    }
}

enum Step: Hashable {
    case threads, place, panel
}

struct Trail: Equatable {
    var place: Place = .nothing {
        didSet { if panel?.thread != place.thread { panel = nil } }
    }
    private(set) var isAtThreads: Bool
    private(set) var panel: OpenPanel?

    init(isAtThreads: Bool = true) {
        self.isAtThreads = isAtThreads
    }

    var last: Step { isAtThreads ? .threads : panel == nil ? .place : .panel }

    var showsFiles: Bool { panel.map { $0.screen == nil } ?? false }

    func shown(_ most: Int) -> [Step] {
        let all: [Step] = panel == nil ? [.threads, .place] : [.threads, .place, .panel]
        return most == 1 ? [last] : all.suffix(most)
    }

    mutating func go(to place: Place) {
        self.place = place
        isAtThreads = false
    }

    mutating func open(_ panel: OpenPanel) {
        self.panel = panel
        isAtThreads = false
    }

    mutating func stay() {
        isAtThreads = false
    }

    mutating func back() {
        if panel == nil { isAtThreads = true } else { panel = nil }
    }
}
