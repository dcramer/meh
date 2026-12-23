import CoreGraphics
import Observation

enum Mode: String, Decodable {
    case observe, annotate, interact

    var icon: String {
        switch self {
        case .observe: "eye"
        case .annotate: "message-square-plus"
        case .interact: "mouse-pointer-2"
        }
    }

    var name: String {
        switch self {
        case .observe: "Observe"
        case .annotate: "Annotate"
        case .interact: "Interact"
        }
    }
}

struct GlassDrawn: Decodable {
    struct View: Decodable {
        let x: CGFloat
        let y: CGFloat
        let zoom: CGFloat
    }

    struct Part: Decodable, Equatable {
        let x: CGFloat
        let y: CGFloat
        let width: CGFloat
        let height: CGFloat
    }

    struct Ring: Decodable {
        let x: CGFloat
        let y: CGFloat
        let radius: CGFloat
        let by: Float
    }

    struct Agent: Decodable {
        let arrow: [[CGFloat]]
        let by: Float
        let rings: [Ring]
    }

    struct Note: Decodable {
        let role: String
        let name: String
        let text: String
        let isStill: Bool
        let dims: Float
        let holes: [[[CGFloat]]]
        let lines: [[[CGFloat]]]
    }

    let view: View?
    let goesOn: Bool
    let mode: Mode
    let modes: [Mode]
    let looks: Bool
    let canFollow: Bool
    let follows: Bool
    let seesAll: Bool
    let above: [String]
    let sees: Part?
    let agent: Agent?
    let note: Note?
}

struct NoteLine: Equatable {
    let role: String
    let name: String
}

@MainActor
@Observable
final class Glass {
    private(set) var mode = Mode.observe
    private(set) var modes: [Mode] = []
    private(set) var looks = false
    private(set) var canFollow = true
    private(set) var follows = true
    private(set) var seesAll = false
    private(set) var above: [String] = []
    private(set) var sees: GlassDrawn.Part?
    private(set) var note: NoteLine?
    @ObservationIgnored private(set) var unsaid = ""
    @ObservationIgnored var asks: ([String: Any]) -> GlassDrawn? = { _ in nil }

    func does(_ what: String, _ with: [String: Any] = [:]) -> GlassDrawn? {
        guard let now = asks(with.merging(["do": what]) { _, does in does }) else { return nil }
        put(now.mode, in: \.mode)
        put(now.modes, in: \.modes)
        put(now.looks, in: \.looks)
        put(now.canFollow, in: \.canFollow)
        put(now.follows, in: \.follows)
        put(now.seesAll, in: \.seesAll)
        put(now.above, in: \.above)
        put(now.sees, in: \.sees)
        unsaid = now.note?.text ?? ""
        put(now.note.map { NoteLine(role: $0.role, name: $0.name) }, in: \.note)
        return now
    }

    private func put<Value: Equatable>(_ value: Value, in place: ReferenceWritableKeyPath<Glass, Value>) {
        if self[keyPath: place] != value { self[keyPath: place] = value }
    }
}
