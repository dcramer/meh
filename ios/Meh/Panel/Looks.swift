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

    let thread: String
    let panel: String
    let at: String
    let from: String?
    let title: String
    let subtitle: String?
    let saves: String?
    let trouble: String?
    let isLoading: Bool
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
        let thread: String
        let panel: String
        let at: String
        let unfolded: [String]
        let asked: String?
        let typed: String
        let kept: Set<String>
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

    private struct Page: Hashable {
        let panel: String
        let at: String
    }

    private(set) var gone: String?
    private(set) var clicking: String?
    var drawn: String?
    private var newIn: String?
    private var overview: Overview?
    private var things: AllThings?
    private var thing: ShownThing?
    private var all: [Page: PanelLook] = [:]
    @ObservationIgnored private var showing: Set<UUID> = []
    @ObservationIgnored private var onScreen: OnScreen?
    @ObservationIgnored private weak var gateway: Gateway?

    private var asked: Asked? {
        if case .look(let asked) = onScreen { asked } else { nil }
    }

    var hasAnswered: Bool {
        switch onScreen {
        case .list(let thread, let words, _):
            if words == nil { return overview(of: thread).map { !$0.things.isEmpty || $0.says != nil } ?? false }
            return things(of: thread).map { !$0.rows.isEmpty || $0.says != nil } ?? false
        case .look(let asked):
            return ([asked.at] + asked.unfolded).allSatisfy {
                look(asked.panel, $0).map { $0.view != nil || $0.trouble != nil } ?? false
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

    func look(_ panel: String, _ at: String) -> PanelLook? {
        all[Page(panel: panel, at: at)]
    }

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
        case .look(let now):
            if case .look(let before)? = before, (before.thread, before.panel) == (now.thread, now.panel) {
                let kept = now.kept.union(before.kept)
                all = all.filter { kept.contains($0.key.at) }
            } else {
                forget()
            }
            gateway?.tell([
                "ask": "look", "thread": now.thread, "panel": now.panel, "at": now.at, "unfolded": now.unfolded,
                "asked": now.asked ?? NSNull(), "typed": now.typed, "again": again,
            ])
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
        guard let look = Gateway.read(PanelLook.self, from: data), look.thread == asked?.thread, look.panel == asked?.panel
        else { return }
        all[Page(panel: look.panel, at: look.at)] = look
    }

    func hear(old said: [String: Any]) {
        guard let panel = said["panel"] as? String, panel == asked?.panel else { return }
        all = [:]
        if said["is_gone"] as? Bool == true { gone = panel }
    }

    func hear(clicking said: [String: Any]) {
        clicking = said["on"] as? Bool == true ? said["panel"] as? String : nil
    }

    func leavesItsGateway() {
        forget()
        (newIn, overview, things, thing, onScreen) = (nil, nil, nil, nil, nil)
    }

    private func forget() {
        (all, gone, clicking) = ([:], nil, nil)
    }
}
