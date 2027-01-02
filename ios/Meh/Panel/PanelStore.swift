import Foundation

struct SubthreadRowItem: Decodable, Equatable, Identifiable, Sendable {
    let thread: String
    let title: String
    let group: String
    let state: RowState
    let working: Bool
    let says: String
    let asks: String?
    let age: String
    let pr: PullRequests?
    var id: String { thread }
}

struct SubthreadsSection: Decodable, Equatable, Sendable {
    let rows: [SubthreadRowItem]
    let total: Int
    let all: String?
}

struct SubthreadGroup: Decodable, Equatable, Identifiable, Sendable {
    let name: String
    let count: Int
    let rows: [SubthreadRowItem]
    var id: String { name }
}

struct AllSubthreads: Decodable, Equatable, Sendable {
    let thread: String
    let words: String
    let search: String
    let groups: [SubthreadGroup]
    let says: String?
}

struct Overview: Decodable, Equatable, Sendable {
    struct Context: Decodable, Equatable, Sendable {
        let says: String
        let share: Double?
        let isHigh: Bool
    }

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

    struct Fact: Decodable, Equatable, Identifiable, Sendable {
        let name: String
        let says: String
        var id: String { name }
    }

    struct SpaceDocument: Decodable, Equatable, Identifiable, Sendable {
        let panel: String
        let name: String
        let icon: String
        let blocks: [MarkdownBlock]?
        let truncated: Bool
        let message: String?
        let note: String?
        var id: String { panel }

        private enum CodingKeys: String, CodingKey {
            case panel, name, icon, blocks, truncated, message, note
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            panel = try c.decode(String.self, forKey: .panel)
            name = try c.decode(String.self, forKey: .name)
            icon = try c.decode(String.self, forKey: .icon)
            blocks = try c.decodeIfPresent([MarkdownBlock].self, forKey: .blocks)
            truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
            message = try c.decodeIfPresent(String.self, forKey: .message)
            note = try c.decodeIfPresent(String.self, forKey: .note)
        }
    }

    struct SpaceProject: Decodable, Equatable, Identifiable, Sendable {
        let id: String
        let name: String
        let projectIcon: ProjectIcon?
    }

    struct Space: Decodable, Equatable, Sendable {
        let documents: [SpaceDocument]?
        let projects: [SpaceProject]?
        let searchProjects: Bool?
        let newThread: String?
        let facts: [Fact]
        let note: String
    }

    struct ListedArtifact: Decodable, Equatable, Identifiable, Sendable {
        let id: String
        let name: String
        let icon: String
        let scope: String
        let version: Int?
        let hasErrors: Bool
        let archived: Bool?
        let when: String
    }

    let thread: String
    let context: Context?
    let panels: [Place]
    let space: Space?
    let subthreads: SubthreadsSection?
    let artifacts: [ListedArtifact]?
    let from: String
    let live: [ListedThing]
    let things: [ListedThing]
    let all: String?
    let allHasNews: Bool
    let says: String?
    let isLoading: Bool

    var hasRows: Bool {
        space != nil || subthreads != nil || context != nil
            || !(panels.isEmpty && live.isEmpty && things.isEmpty && (artifacts ?? []).isEmpty)
    }
}

struct ListedThing: Decodable, Equatable, Identifiable, Sendable {
    struct Opens: Decodable, Equatable, Sendable {
        let screen: ScreenRef?
        let url: String?
        let file: String?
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

    struct TrailStep: Decodable, Equatable, Sendable {
        let label: String
        let open: String?
    }

    let thread: String?
    let panel: String?
    let artifact: String?
    let ext: String?
    let page: String?
    let named: String?
    let project: String?
    let step: Int?
    let at: String
    let since: String?
    let from: String?
    let title: String
    let subtitle: String?
    let updatedMs: UInt64?
    let updated: String?
    let saves: String?
    let trouble: String?
    let isLoading: Bool
    let isReloading: Bool
    let waits: Bool
    let isOld: Bool
    let html: Bool?
    let picks: [PanelPick]?
    let trail: [TrailStep]?
    let view: PanelNode?
    let footer: PanelFooter?
    let sum: Sum?
    let search: Search?
    let first: String?
    let goesOnTo: String?

    private enum CodingKeys: String, CodingKey {
        case thread, panel, artifact
        case ext = "extension"
        case page, named, project, step, at, since, from, title, subtitle, updatedMs, updated, saves, trouble, isLoading, isReloading, waits, isOld, html, picks, trail, view, footer, sum, search, first, goesOnTo
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        thread = try c.decodeIfPresent(String.self, forKey: .thread)
        panel = try c.decodeIfPresent(String.self, forKey: .panel)
        artifact = try c.decodeIfPresent(String.self, forKey: .artifact)
        ext = try c.decodeIfPresent(String.self, forKey: .ext)
        page = try c.decodeIfPresent(String.self, forKey: .page)
        named = try c.decodeIfPresent(String.self, forKey: .named)
        project = try c.decodeIfPresent(String.self, forKey: .project)
        step = try c.decodeIfPresent(Int.self, forKey: .step)
        at = try c.decodeIfPresent(String.self, forKey: .at) ?? ""
        since = try c.decodeIfPresent(String.self, forKey: .since)
        from = try c.decodeIfPresent(String.self, forKey: .from)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        subtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        updatedMs = try c.decodeIfPresent(UInt64.self, forKey: .updatedMs)
        updated = try c.decodeIfPresent(String.self, forKey: .updated)
        saves = try c.decodeIfPresent(String.self, forKey: .saves)
        trouble = try c.decodeIfPresent(String.self, forKey: .trouble)
        isLoading = try c.decodeIfPresent(Bool.self, forKey: .isLoading) ?? false
        isReloading = try c.decodeIfPresent(Bool.self, forKey: .isReloading) ?? false
        waits = try c.decodeIfPresent(Bool.self, forKey: .waits) ?? false
        isOld = try c.decodeIfPresent(Bool.self, forKey: .isOld) ?? false
        html = try c.decodeIfPresent(Bool.self, forKey: .html)
        picks = try c.decodeIfPresent([PanelPick].self, forKey: .picks)
        trail = try c.decodeIfPresent([TrailStep].self, forKey: .trail)
        view = try c.decodeIfPresent(PanelNode.self, forKey: .view)
        footer = try c.decodeIfPresent(PanelFooter.self, forKey: .footer)
        sum = try c.decodeIfPresent(Sum.self, forKey: .sum)
        search = try c.decodeIfPresent(Search.self, forKey: .search)
        first = try c.decodeIfPresent(String.self, forKey: .first)
        goesOnTo = try c.decodeIfPresent(String.self, forKey: .goesOnTo)
    }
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
        case list(thread: String, words: String?, atLeast: Int, subthreads: Bool)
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
    private var subthreads: AllSubthreads?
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
        case .list(let thread, let words, _, let isSubthreads):
            if isSubthreads {
                return subthreads(of: thread).map { !$0.groups.isEmpty || $0.says != nil } ?? false
            }
            if words == nil {
                guard let shown = overview(of: thread) else { return false }
                return shown.hasRows || shown.says != nil
            }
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

    func subthreads(of thread: String) -> AllSubthreads? { subthreads?.thread == thread ? subthreads : nil }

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

    func shows(_ now: OnScreen, in pages: UUID, again: Bool = false, reload: Bool = false) {
        showing.insert(pages)
        let before = onScreen
        guard again || reload || before != now else { return }
        if let away = before?.away, away != now.away { gateway?.tell(["ask": away]) }
        onScreen = now
        switch now {
        case .list(let thread, let words, let atLeast, let isSubthreads):
            if isSubthreads {
                if case .list(_, _, _, true)? = before {} else if subthreads?.words != words { subthreads = nil }
            } else if case .list(_, .some, _, false)? = before {} else if things?.words != words { things = nil }
            gateway?.tell([
                "ask": "list",
                "thread": thread,
                "words": words ?? NSNull(),
                "at_least": atLeast,
                "subthreads": isSubthreads,
            ])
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
            let since = looking.currentPlace == looking.on ? looking.since : ""
            gateway?.tell(looking.currentPlace.asks("look", [
                "step": now.number, "at": now.at, "since": since, "unfolded": now.onScreen,
                "asked": now.asked ?? NSNull(), "typed": now.typed, "again": again, "reload": reload,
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

    func hear(subthreads data: Data) {
        guard let said = Gateway.read(AllSubthreads.self, from: data),
            case .list(said.thread, let words, _, true)? = onScreen,
            (words ?? "") == said.words
        else {
            return
        }
        subthreads = said
    }

    func hear(things data: Data) {
        guard let said = Gateway.read(AllThings.self, from: data), case .list(said.thread, said.words, _, false)? = onScreen else {
            return
        }
        things = said
    }

    func hear(thing data: Data) {
        thing = Gateway.read(ShownThing.self, from: data)
    }

    func hear(look data: Data) {
        guard let look = Gateway.read(PanelLook.self, from: data), look.on == asked?.currentPlace else { return }
        if let step = look.step { steps[step] = look } else { files[look.at] = look }
    }

    func hear(old said: [String: Any]) {
        guard let on = asked?.currentPlace, on == Where(said) else { return }
        old = Old(on: on, isGone: said["is_gone"] as? Bool == true)
    }

    func hear(clicking said: [String: Any]) {
        clicking = said["on"] as? Bool == true ? Where(said) : nil
    }

    func leavesItsGateway() {
        forget()
        (newIn, overview, subthreads, things, thing, onScreen) = (nil, nil, nil, nil, nil, nil)
    }

    private func forget() {
        (steps, files, old, clicking) = ([:], [:], nil, nil)
    }
}
