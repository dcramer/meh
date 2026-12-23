import Foundation

struct Panels: Decodable, Equatable, Sendable {
    struct Place: Decodable, Equatable, Sendable {
        let id: String
        let name: String
    }

    let all: [Place]
    let says: String
    let whyNone: String?

    static let unknown = Panels(all: [], says: "", whyNone: nil)

    var hasSomethingToSay: Bool { !all.isEmpty || whyNone != nil }
}

struct PanelLook: Decodable, Equatable, Sendable {
    struct Sum: Decodable, Equatable, Sendable {
        let says: String
        let counts: [Int]
    }

    let thread: String
    let panel: String
    let at: String
    let from: String?
    let title: String
    let subtitle: String?
    let up: String?
    let saves: String?
    let trouble: String?
    let isLoading: Bool
    let view: PanelNode?
    let sum: Sum?
    let goesOnTo: String?
}

@MainActor
@Observable
final class Looks {
    struct OnScreen: Equatable {
        let thread: String
        let panel: String
        let at: String
        let unfolded: [String]
        let asked: String?
        let kept: Set<String>
    }

    private struct Page: Hashable {
        let panel: String
        let at: String
    }

    private(set) var panels = Panels.unknown
    private(set) var gone: String?
    private(set) var clicking: String?
    private var all: [Page: PanelLook] = [:]
    @ObservationIgnored private var showing: Set<UUID> = []
    @ObservationIgnored private var onScreen: OnScreen?
    @ObservationIgnored private weak var gateway: Gateway?

    var hasAnswered: Bool {
        guard let onScreen else { return false }
        return ([onScreen.at] + onScreen.unfolded).allSatisfy {
            look(onScreen.panel, $0).map { $0.view != nil || $0.trouble != nil } ?? false
        }
    }

    func start(gateway: Gateway) {
        self.gateway = gateway
    }

    func look(_ panel: String, _ at: String) -> PanelLook? {
        all[Page(panel: panel, at: at)]
    }

    func looks(at now: OnScreen, in pages: UUID, again: Bool = false) {
        if (onScreen?.thread, onScreen?.panel) != (now.thread, now.panel) { forget() }
        let kept = now.kept.union(onScreen?.kept ?? [])
        all = all.filter { kept.contains($0.key.at) }
        showing.insert(pages)
        onScreen = now
        gateway?.tell([
            "ask": "look", "thread": now.thread, "panel": now.panel, "at": now.at, "unfolded": now.unfolded,
            "asked": now.asked ?? NSNull(), "again": again,
        ])
    }

    func looksAway(from pages: UUID) {
        guard showing.remove(pages) != nil, showing.isEmpty else { return }
        forget()
        onScreen = nil
        gateway?.tell(["ask": "look_away"])
    }

    func hear(panels data: Data) {
        panels = Gateway.read(Panels.self, from: data) ?? .unknown
    }

    func hear(look data: Data) {
        guard let look = Gateway.read(PanelLook.self, from: data), look.thread == onScreen?.thread,
            look.panel == onScreen?.panel
        else { return }
        all[Page(panel: look.panel, at: look.at)] = look
    }

    func hear(old said: [String: Any]) {
        guard let panel = said["panel"] as? String, panel == onScreen?.panel else { return }
        all = [:]
        if said["is_gone"] as? Bool == true { gone = panel }
    }

    func hear(clicking said: [String: Any]) {
        clicking = said["on"] as? Bool == true ? said["panel"] as? String : nil
    }

    func leavesItsGateway() {
        forget()
        (panels, onScreen) = (.unknown, nil)
    }

    private func forget() {
        (all, gone, clicking) = ([:], nil, nil)
    }
}
