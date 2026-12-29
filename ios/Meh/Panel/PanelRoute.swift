import Foundation
import Synchronization

struct Where: Codable, Hashable, Sendable {
    var thread: String?
    var panel: String?
    var page: String?
    var named: String?
    var project: String?

    init(thread: String, panel: String) {
        (self.thread, self.panel) = (thread, panel)
    }

    init(_ said: [String: Any]) {
        thread = said["thread"] as? String
        panel = said["panel"] as? String
        page = said["page"] as? String
        named = said["named"] as? String
        project = said["project"] as? String
    }

    init(page: String, named: String? = nil) {
        (self.page, self.named) = (page, named)
    }

    fileprivate init(_ look: PanelLook) {
        (thread, panel, page, named, project) = (look.thread, look.panel, look.page, look.named, look.project)
    }

    func asks(_ what: String, _ more: [String: Any] = [:]) -> [String: Any] {
        var said = more
        said["ask"] = what
        said["thread"] = thread
        said["panel"] = panel
        said["page"] = page
        said["named"] = named
        said["project"] = project
        return said
    }
}

extension PanelLook {
    var on: Where { Where(self) }
}

struct LookStep: Hashable, Sendable {
    private static let last = Atomic(0)

    let number: Int
    var at: String
    var asked: String?
    var unfolded: [String]?
    var typed = ""

    init(at: String = "", asked: String? = nil) {
        number = Self.last.add(1, ordering: .relaxed).newValue
        (self.at, self.asked) = (Self.plain(at), asked)
    }

    var onScreen: [String] { unfolded ?? [asked].compactMap { $0 } }

    static func plain(_ at: String) -> String { at == "null" ? "" : at }

    mutating func picks(_ next: String) {
        (at, asked, unfolded, typed) = (Self.plain(next), nil, nil, "")
    }
}

struct Looking: Hashable, Sendable {
    let on: Where
    var name = ""
    private(set) var steps: [LookStep]
    var since = ""

    init(on: Where, name: String = "", first: LookStep = LookStep()) {
        (self.on, self.name, steps) = (on, name, [first])
    }

    var now: LookStep { steps[steps.count - 1] }

    func step(_ number: Int) -> LookStep? { steps.first { $0.number == number } }

    mutating func changes(_ number: Int, _ change: (inout LookStep) -> Void) {
        guard let its = steps.firstIndex(where: { $0.number == number }) else { return }
        change(&steps[its])
    }

    func isStill(on step: LookStep) -> Bool { (now.number, now.at) == (step.number, step.at) }

    mutating func picks(_ next: String, from step: LookStep) {
        guard isStill(on: step) else { return }
        changes(step.number) { $0.picks(next) }
    }

    mutating func push(_ next: String, from step: LookStep) {
        guard isStill(on: step) else { return }
        if steps.count > 1, steps[steps.count - 2].at == LookStep.plain(next) {
            steps.removeLast()
        } else {
            steps.append(LookStep(at: next))
        }
    }

    mutating func goesOn(to next: String) {
        guard now.asked == next else { return }
        var first = steps[0]
        (first.asked, first.unfolded, first.typed) = (nil, nil, "")
        steps = [first, LookStep(at: next)]
    }

    mutating func keeps(first most: Int) {
        steps = Array(steps.prefix(max(most, 1)))
    }

    mutating func startsOver() {
        (steps, since) = ([LookStep()], "")
    }
}
