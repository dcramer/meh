import Foundation
import Synchronization

struct Where: Codable, Hashable, Sendable {
    var thread: String?
    var panel: String?
    var artifact: String?
    var ext: String?
    var page: String?
    var named: String?
    var project: String?

    private enum CodingKeys: String, CodingKey {
        case thread, panel, artifact
        case ext = "extension"
        case page, named, project
    }

    init(thread: String, panel: String) {
        (self.thread, self.panel) = (thread, panel)
    }

    init(artifact: String, extension ext: String) {
        (self.artifact, self.ext) = (artifact, ext)
    }

    init(_ said: [String: Any]) {
        thread = said["thread"] as? String
        panel = said["panel"] as? String
        artifact = said["artifact"] as? String
        ext = said["extension"] as? String
        page = said["page"] as? String
        named = said["named"] as? String
        project = said["project"] as? String
    }

    init(page: String, named: String? = nil, project: String? = nil) {
        (self.page, self.named, self.project) = (page, named, project)
    }

    fileprivate init(_ look: PanelLook) {
        (thread, panel, artifact, ext, page, named, project) = (look.thread, look.panel, look.artifact, look.ext, look.page, look.named, look.project)
    }

    func asks(_ what: String, _ more: [String: Any] = [:]) -> [String: Any] {
        var said = more
        said["ask"] = what
        said["thread"] = thread
        said["panel"] = panel
        said["artifact"] = artifact
        said["extension"] = ext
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
    var on: Where?
    var fromPage: String?

    init(at: String = "", asked: String? = nil, on: Where? = nil, fromPage: String? = nil) {
        number = Self.last.add(1, ordering: .relaxed).newValue
        (self.at, self.asked, self.on, self.fromPage) = (Self.plain(at), asked, on, fromPage)
    }

    var onScreen: [String] { unfolded ?? [asked].compactMap { $0 } }

    static func plain(_ at: String) -> String { at == "null" ? "" : at }

    mutating func picks(_ next: String) {
        (at, asked, unfolded, typed) = (Self.plain(next), nil, nil, "")
    }
}

struct Looking: Hashable, Sendable {
    private static let maxSteps = 32

    let on: Where
    var name = ""
    private(set) var steps: [LookStep]
    var since = ""

    init(on: Where, name: String = "", first: LookStep = LookStep()) {
        (self.on, self.name, steps) = (on, name, [first])
    }

    var now: LookStep { steps[steps.count - 1] }

    var currentPlace: Where { now.on ?? on }

    func place(for step: LookStep) -> Where { step.on ?? on }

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
        let place = step.on ?? on
        let plain = LookStep.plain(next)
        if let index = steps.dropLast().lastIndex(where: { ($0.on ?? on) == place && $0.at == plain }) {
            steps = Array(steps.prefix(index + 1))
        } else {
            appendBounded(LookStep(at: next, on: step.on))
        }
    }

    mutating func pushDestination(page: String?, at next: String, from step: LookStep, fromTitle: String?) {
        guard isStill(on: step) else { return }
        let base = step.on ?? on
        guard let extensionId = base.page else { return }
        let targetNamed = page?.isEmpty == true ? nil : page
        let target = Where(page: extensionId, named: targetNamed, project: base.project)
        let crossPage = target.named != base.named
        let fromLabel = crossPage ? fromTitle?.trimmingCharacters(in: .whitespacesAndNewlines) : nil
        let cleanedFrom = fromLabel?.isEmpty == true ? nil : fromLabel
        appendBounded(LookStep(at: next, on: target, fromPage: cleanedFrom))
    }

    private mutating func appendBounded(_ step: LookStep) {
        steps.append(step)
        while steps.count > Self.maxSteps {
            steps.remove(at: 1)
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
