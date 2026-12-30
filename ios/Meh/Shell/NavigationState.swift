import SwiftUI

enum Place: Hashable {
    case thread(String)
    case newThread
    case settings
    case profiles
    case profile(String)
    case devices
    case device(String)
    case connectors
    case connector(String)
    case skills
    case skillSource(String)
    case extensions
    case extensionDetail(String)
    case speech
    case words
    case about
    case credits
    case licenses
    case notifications
    case page(Where)
    case artifact(String, String)
    case nothing

    var thread: String? {
        if case .thread(let thread) = self { thread } else { nil }
    }
}

enum AbovePage: Hashable {
    case step(Int)
    case thread(String)
}

enum Step: Hashable {
    case threads, place, panel
}

struct Behind: Equatable {
    let panel: OpenPanel
    let isExpanded: Bool
}

struct Trail: Equatable {
    private static let mostBehind = 8

    var place: Place = .nothing {
        didSet {
            if place != oldValue { behind = [] }
            if panel?.thread != place.thread { panel = nil }
            if case .page(let on) = place {
                if page?.on != on { page = Looking(on: on) }
            } else {
                page = nil
            }
        }
    }
    var page: Looking?
    private(set) var behind: [Behind] = []
    private(set) var isAtThreads: Bool
    var panel: OpenPanel?

    init(isAtThreads: Bool = true) {
        self.isAtThreads = isAtThreads
    }

    var last: Step { isAtThreads ? .threads : panel == nil ? .place : .panel }

    func shown(_ most: Int) -> [Step] {
        let all: [Step] = panel == nil ? [.threads, .place] : [.threads, .place, .panel]
        return most == 1 ? [last] : all.suffix(most)
    }

    var hasPageBehind: Bool { page != nil && place.thread != nil }

    var abovePage: [AbovePage] {
        get {
            guard let page else { return [] }
            let steps = page.steps.dropFirst().map { AbovePage.step($0.number) }
            return steps + [place.thread].compactMap { $0.map(AbovePage.thread) }
        }
        set {
            var steps = newValue.count
            if case .thread = newValue.last { steps -= 1 } else if hasPageBehind { backToPage() }
            page?.keeps(first: steps + 1)
        }
    }

    mutating func openFromPage(_ thread: String) {
        let from = page
        go(to: .thread(thread))
        page = from
    }

    mutating func backToPage() {
        guard let from = page else { return }
        place = .page(from.on)
    }

    mutating func backInPage() {
        if !abovePage.isEmpty { abovePage.removeLast() }
    }

    mutating func go(to place: Place) {
        if self.place != place { page = nil }
        self.place = place
        isAtThreads = false
    }

    mutating func opensFromPanel(_ thread: String, isExpanded: Bool) {
        guard let panel else { return go(to: .thread(thread)) }
        let (from, page) = (behind + [Behind(panel: panel, isExpanded: isExpanded)], page)
        go(to: .thread(thread))
        self.page = page
        behind = from.suffix(Self.mostBehind)
    }

    mutating func backToPanel() {
        guard let from = behind.last else { return }
        let (others, page) = (behind.dropLast(), page)
        go(to: .thread(from.panel.thread))
        self.page = page
        (panel, behind) = (from.panel, Array(others))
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
