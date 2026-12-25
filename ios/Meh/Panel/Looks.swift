import Foundation

struct Overview: Decodable, Equatable, Sendable {
    struct Place: Decodable, Equatable, Identifiable, Sendable {
        let panel: String
        let name: String
        let icon: String
        let about: String
        let says: String
        let counts: [Int]?
        let failed: Bool
        var id: String { panel }
    }

    let thread: String
    let panels: [Place]
    let from: String
    let live: [ListedThing]
    let things: [ListedThing]
    let all: String?
    let allHasNews: Bool
    let says: String?
    let isLoading: Bool
}

struct ListedThing: Decodable, Equatable, Identifiable, Sendable {
    struct Opens: Decodable, Equatable, Sendable {
        let screen: ScreenRef?
        let url: String?
        let thing: String?
    }

    let id: String
    let name: String
    let icon: String
    let about: String
    let when: String
    let isNew: Bool
    let opens: Opens?

    var page: PanelPage? {
        if let screen = opens?.screen { return .screen(screen, title: name) }
        return opens?.thing.map { .thing(PanelPage.Thing(at: $0, title: name, about: about)) }
    }
}

struct AllThings: Decodable, Equatable, Sendable {
    let thread: String
    let words: String
    let from: String
    let search: String
    let rows: [ListedThing]
    let asksFrom: Int
    let atLeast: Int?
    let says: String?
    let isLoading: Bool
}

struct ShownThing: Decodable, Equatable, Sendable {
    let thread: String
    let thing: String
    let saves: Bool
    let trouble: String?
    let isLoading: Bool
}

struct PanelLook: Decodable, Equatable, Sendable {
    struct Sum: Decodable, Equatable, Sendable {
        let says: String
        let counts: [Int]
    }

    struct Search: Decodable, Equatable, Sendable {
        let label: String
        let typed: String
    }

    let thread: String?
    let panel: String?
    let page: String?
    let project: String?
    let step: Int?
    let at: String
    let since: String?
    let from: String?
    let title: String
    let subtitle: String?
    let saves: String?
    let trouble: String?
    let isLoading: Bool
    let waits: Bool
    let isOld: Bool
    let html: Bool?
    let picks: [PanelPick]?
    let view: PanelNode?
    let sum: Sum?
    let search: Search?
    let first: String?
    let goesOnTo: String?
}

@MainActor
@Observable
final class Looks {
    struct Asked: Equatable {
        let looking: Looking

        static func == (one: Self, other: Self) -> Bool {
            (one.looking.on, one.looking.now) == (other.looking.on, other.looking.now)
        }
    }

    struct Old: Equatable {
        let on: Where
        let isGone: Bool
    }

    enum OnScreen: Equatable {
        case list(thread: String, words: String?, atLeast: Int)
        case look(Asked)
        case thing(thread: String, at: String)
        case screen

        fileprivate var away: String? {
            switch self {
            case .list: "list_away"
            case .look: "look_away"
            case .thing: "close_thing"
            case .screen: nil
            }
        }
    }

    var old: Old?
    private(set) var clicking: Where?
    var drawn: String?
    private var newIn: String?
    private var overview: Overview?
    private var things: AllThings?
    private var thing: ShownThing?
    private var steps: [Int: PanelLook] = [:]
    private var files: [String: PanelLook] = [:]
    @ObservationIgnored private var showing: Set<UUID> = []
    @ObservationIgnored private var onScreen: OnScreen?
    @ObservationIgnored private weak var gateway: Gateway?

    private var asked: Looking? {
        if case .look(let asked) = onScreen { asked.looking } else { nil }
    }

    var hasAnswered: Bool {
        switch onScreen {
        case .list(let thread, let words, _):
            if words == nil { return overview(of: thread).map { !$0.things.isEmpty || $0.says != nil } ?? false }
            return things(of: thread).map { !$0.rows.isEmpty || $0.says != nil } ?? false
        case .look(let asked):
            let now = asked.looking.now
            return ([look(now.number)] + now.onScreen.map(unfolded(at:))).allSatisfy {
                $0.map { $0.view != nil || $0.trouble != nil || ($0.html == true && drawn == HtmlPageController.name) } ?? false
            }
        case .thing(let thread, let at): return drawn == at || thing(at, in: thread)?.trouble != nil
        case .screen, nil: return false
        }
    }

    func start(gateway: Gateway) {
        self.gateway = gateway
    }

    func hasSomethingNew(in thread: String) -> Bool { newIn == thread }

    func overview(of thread: String) -> Overview? { overview?.thread == thread ? overview : nil }

    func things(of thread: String) -> AllThings? { things?.thread == thread ? things : nil }

    func thing(_ at: String, in thread: String) -> ShownThing? {
        (thing?.thread, thing?.thing) == (thread, at) ? thing : nil
    }

    func look(_ step: Int) -> PanelLook? { steps[step] }

    func isHtml(_ looking: Looking?) -> Bool {
        looking.flatMap { look($0.now.number) }?.html == true
    }

    func stays(from: Int, to: Int) {
        if steps[to] == nil { steps[to] = steps[from] }
    }

    func unfolded(at: String) -> PanelLook? { files[at] }

    func shows(_ now: OnScreen, in pages: UUID, again: Bool = false) {
        showing.insert(pages)
        let before = onScreen
        guard again || before != now else { return }
        if let away = before?.away, away != now.away { gateway?.tell(["ask": away]) }
        onScreen = now
        switch now {
        case .list(let thread, let words, let atLeast):
            if case .list(_, .some, _)? = before {} else if things?.words != words { things = nil }
            gateway?.tell(["ask": "list", "thread": thread, "words": words ?? NSNull(), "at_least": atLeast])
        case .look(let asked):
            let looking = asked.looking
            if case .look(let before)? = before, before.looking.on == looking.on {
                let kept = looking.steps + before.looking.steps
                let (numbers, opened) = (Set(kept.map(\.number)), Set(kept.flatMap(\.onScreen)))
                steps = steps.filter { numbers.contains($0.key) }
                files = files.filter { opened.contains($0.key) }
            } else {
                forget()
            }
            let now = looking.now
            gateway?.tell(looking.on.asks("look", [
                "step": now.number, "at": now.at, "since": looking.since, "unfolded": now.onScreen,
                "asked": now.asked ?? NSNull(), "typed": now.typed, "again": again,
            ]))
        case .thing(let thread, let at): gateway?.tell(["ask": "open_thing", "thread": thread, "thing": at])
        case .screen: break
        }
    }

    func leaves(_ pages: UUID) {
        guard showing.remove(pages) != nil, showing.isEmpty else { return }
        if let away = onScreen?.away { gateway?.tell(["ask": away]) }
        forget()
        onScreen = nil
    }

    func hear(new said: [String: Any]) {
        newIn = said["on"] as? Bool == true ? said["thread"] as? String : nil
    }

    func hear(overview data: Data) {
        overview = Gateway.read(Overview.self, from: data)
    }

    func hear(things data: Data) {
        guard let said = Gateway.read(AllThings.self, from: data), case .list(said.thread, said.words, _)? = onScreen else {
            return
        }
        things = said
    }

    func hear(thing data: Data) {
        thing = Gateway.read(ShownThing.self, from: data)
    }

    func hear(look data: Data) {
        guard let look = Gateway.read(PanelLook.self, from: data), look.on == asked?.on else { return }
        if let step = look.step { steps[step] = look } else { files[look.at] = look }
    }

    func hear(old said: [String: Any]) {
        guard let on = asked?.on, on == Where(said) else { return }
        old = Old(on: on, isGone: said["is_gone"] as? Bool == true)
    }

    func hear(clicking said: [String: Any]) {
        clicking = said["on"] as? Bool == true ? Where(said) : nil
    }

    func leavesItsGateway() {
        forget()
        (newIn, overview, things, thing, onScreen) = (nil, nil, nil, nil, nil)
    }

    private func forget() {
        (steps, files, old, clicking) = ([:], [:], nil, nil)
    }
}
