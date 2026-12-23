import Foundation

enum PanelIcon: String, Decodable, Sendable {
    case folder
    case file
    case passed
    case failed
    case running
    case skipped
    case person
    case unknown

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = Self(rawValue: raw) ?? .unknown
    }

    var says: String? {
        switch self {
        case .passed: "Passed"
        case .failed: "Failed"
        case .running: "Running"
        case .skipped: "Skipped"
        case .folder, .file, .person, .unknown: nil
        }
    }

    var asset: String {
        switch self {
        case .folder: "folder"
        case .file: "file"
        case .passed: "circle-check"
        case .failed: "circle-alert"
        case .running: "ring"
        case .skipped: "circle-dot"
        case .person: "meh-face"
        case .unknown: "file"
        }
    }
}

struct PanelButton: Decodable, Equatable, Sendable {
    struct Ask: Decodable, Equatable, Sendable {
        let label: String
        let initial: String
    }

    let label: String
    let action: String?
    let link: String?
    let primary: Bool
    let confirm: String?
    let ask: Ask?
}

struct PanelRow: Decodable, Equatable, Sendable {
    let icon: PanelIcon?
    let title: String
    let mono: Bool
    let detail: String
    let counts: [Int]?
    let body: String?
    let indent: Int
    let open: String?

    private enum CodingKeys: String, CodingKey {
        case icon, title, mono, detail, counts, body, indent, open
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        icon = try container.decodeIfPresent(PanelIcon.self, forKey: .icon)
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        mono = try container.decodeIfPresent(Bool.self, forKey: .mono) ?? false
        detail = try container.decodeIfPresent(String.self, forKey: .detail) ?? ""
        counts = try container.decodeIfPresent([Int].self, forKey: .counts)
        body = try container.decodeIfPresent(String.self, forKey: .body)
        indent = try container.decodeIfPresent(Int.self, forKey: .indent) ?? 0
        open = try container.decodeIfPresent(String.self, forKey: .open)
    }
}

indirect enum PanelNode: Decodable, Equatable, Sendable {
    case column([PanelNode])
    case heading(String)
    case text(String)
    case quiet(String)
    case markdown(String)
    case facts(rows: [[String]], code: [String])
    case rows(rows: [PanelRow], find: String?)
    case diff(Diff)
    case code(lines: [String], line: Int?)
    case buttons([PanelButton])
    case bars(label: String, values: [Double], first: String, last: String)
    case meter(label: String, percent: Double)
    case nothing(title: String, text: String, button: PanelButton?)
    case unfolds(rows: [PanelRow], find: String?, most: Int)
    case picture(path: String, name: String, mark: String)
    case unsupported

    var unfolds: Bool {
        if case .unfolds = self { true } else { false }
    }

    private enum CodingKeys: String, CodingKey {
        case view, children, text, rows, code, find, path, line, buttons, label, values, first, last, percent, title, button, name, mark, most
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decodeIfPresent(String.self, forKey: .view) {
        case "column":
            self = .column(try c.decodeIfPresent([PanelNode].self, forKey: .children) ?? [])
        case "heading":
            self = .heading(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "text":
            self = .text(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "quiet":
            self = .quiet(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "markdown":
            self = .markdown(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "facts":
            self = .facts(
                rows: try c.decodeIfPresent([[String]].self, forKey: .rows) ?? [],
                code: try c.decodeIfPresent([String].self, forKey: .code) ?? []
            )
        case "rows":
            self = .rows(
                rows: try c.decodeIfPresent([PanelRow].self, forKey: .rows) ?? [],
                find: try c.decodeIfPresent(String.self, forKey: .find)
            )
        case "diff":
            self = .diff(Diff(try c.decodeIfPresent(String.self, forKey: .text) ?? ""))
        case "code":
            let text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            self = .code(
                lines: text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init),
                line: try c.decodeIfPresent(Int.self, forKey: .line)
            )
        case "buttons":
            self = .buttons(try c.decodeIfPresent([PanelButton].self, forKey: .buttons) ?? [])
        case "bars":
            self = .bars(
                label: try c.decodeIfPresent(String.self, forKey: .label) ?? "",
                values: try c.decodeIfPresent([Double].self, forKey: .values) ?? [],
                first: try c.decodeIfPresent(String.self, forKey: .first) ?? "",
                last: try c.decodeIfPresent(String.self, forKey: .last) ?? ""
            )
        case "meter":
            self = .meter(
                label: try c.decodeIfPresent(String.self, forKey: .label) ?? "",
                percent: try c.decodeIfPresent(Double.self, forKey: .percent) ?? 0
            )
        case "nothing":
            self = .nothing(
                title: try c.decodeIfPresent(String.self, forKey: .title) ?? "",
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? "",
                button: try c.decodeIfPresent(PanelButton.self, forKey: .button)
            )
        case "unfolds":
            self = .unfolds(
                rows: try c.decodeIfPresent([PanelRow].self, forKey: .rows) ?? [],
                find: try c.decodeIfPresent(String.self, forKey: .find),
                most: try c.decode(Int.self, forKey: .most)
            )
        case "picture":
            self = .picture(
                path: try c.decodeIfPresent(String.self, forKey: .path) ?? "",
                name: try c.decodeIfPresent(String.self, forKey: .name) ?? "",
                mark: try c.decodeIfPresent(String.self, forKey: .mark) ?? ""
            )
        default:
            self = .unsupported
        }
    }
}
