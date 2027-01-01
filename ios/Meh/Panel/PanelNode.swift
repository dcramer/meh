import Foundation

enum PanelIcon: String, Decodable, Sendable {
    case folder
    case file
    case passed
    case failed
    case running
    case skipped
    case person
    case project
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
        case .folder, .file, .person, .project, .unknown: nil
        }
    }

    var asset: String {
        switch self {
        case .folder, .project: "folder"
        case .file: "file"
        case .passed: "circle-check"
        case .failed: "circle-alert"
        case .running: "ring"
        case .skipped: "circle-dot"
        case .person: Icons.meh
        case .unknown: "file"
        }
    }
}

enum PanelTone: String, Decodable, Equatable, Sendable {
    case good
    case warn
    case bad
    case unknown

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = Self(rawValue: raw) ?? .unknown
    }
}

struct PanelPrompt: Decodable, Equatable, Sendable {
    let text: String
    let source: String?
}

struct PanelButton: Decodable, Equatable, Sendable {
    struct Ask: Decodable, Equatable, Sendable {
        let label: String
        let initial: String
    }

    let label: String
    let action: String?
    let link: String?
    let copy: String?
    let prompt: PanelPrompt?
    let destination: String?
    let signIn: String?
    let primary: Bool
    let danger: Bool
    let quiet: Bool
    let confirm: String?
    let ask: Ask?
    let icon: String?

    private enum CodingKeys: String, CodingKey {
        case label, action, link, copy, prompt, destination, signIn, primary, danger, quiet, confirm, ask, icon
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        action = try c.decodeIfPresent(String.self, forKey: .action)
        link = try c.decodeIfPresent(String.self, forKey: .link)
        copy = try c.decodeIfPresent(String.self, forKey: .copy)
        prompt = try c.decodeIfPresent(PanelPrompt.self, forKey: .prompt)
        destination = try c.decodeIfPresent(String.self, forKey: .destination)
        signIn = try c.decodeIfPresent(String.self, forKey: .signIn)
        primary = try c.decodeIfPresent(Bool.self, forKey: .primary) ?? false
        danger = try c.decodeIfPresent(Bool.self, forKey: .danger) ?? false
        quiet = try c.decodeIfPresent(Bool.self, forKey: .quiet) ?? false
        confirm = try c.decodeIfPresent(String.self, forKey: .confirm)
        ask = try c.decodeIfPresent(Ask.self, forKey: .ask)
        icon = try c.decodeIfPresent(String.self, forKey: .icon)
    }
}

struct PanelFooter: Decodable, Equatable, Sendable {
    let apart: PanelButton?
    let more: [PanelButton]
    let buttons: [PanelButton]
}

struct PanelStat: Decodable, Equatable, Sendable {
    let label: String
    let value: String
    let detail: String
    let tone: PanelTone?

    private enum CodingKeys: String, CodingKey {
        case label, value, detail, tone
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        value = try c.decodeIfPresent(String.self, forKey: .value) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail) ?? ""
        tone = try c.decodeIfPresent(PanelTone.self, forKey: .tone)
    }
}

struct PanelChartSeries: Decodable, Equatable, Sendable {
    let label: String
    let tone: PanelTone?
    let points: [Double?]
    let values: [String]
}

struct PanelChartMarker: Decodable, Equatable, Sendable {
    let at: Int
    let label: String
    let detail: String

    private enum CodingKeys: String, CodingKey {
        case at, label, detail
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        at = try c.decodeIfPresent(Int.self, forKey: .at) ?? 0
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail) ?? ""
    }
}

struct PanelChartXTick: Decodable, Equatable, Sendable {
    let index: Int
    let position: Double
    let label: String
}

struct PanelChart: Decodable, Equatable, Sendable {
    let label: String
    let labels: [String]
    let yTicks: [String]
    let xTicks: [PanelChartXTick]
    let series: [PanelChartSeries]
    let markers: [PanelChartMarker]
    let last: Int

    private enum CodingKeys: String, CodingKey {
        case label, labels, yTicks, xTicks, series, markers, last
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        labels = try c.decodeIfPresent([String].self, forKey: .labels) ?? []
        yTicks = try c.decodeIfPresent([String].self, forKey: .yTicks) ?? []
        xTicks = try c.decodeIfPresent([PanelChartXTick].self, forKey: .xTicks) ?? []
        series = try c.decodeIfPresent([PanelChartSeries].self, forKey: .series) ?? []
        markers = try c.decodeIfPresent([PanelChartMarker].self, forKey: .markers) ?? []
        last = try c.decodeIfPresent(Int.self, forKey: .last) ?? 0
    }
}

struct TrendPoint: Decodable, Equatable, Sendable {
    let share: Double?
    let says: String
}

struct PanelShare: Decodable, Equatable, Sendable {
    let label: String
    let says: String
    let share: Double?
}

struct PickLine: Decodable, Equatable, Sendable {
    let name: String
    let mark: ChoiceMark
    let isChosen: Bool
    let opens: String?
    let does: String?
}

struct PanelPick: Decodable, Equatable, Sendable {
    let label: String
    let detail: String?
    let says: String
    let isSegmented: Bool
    let lines: [PickLine]

    private enum CodingKeys: String, CodingKey {
        case label, detail, says, isSegmented, lines
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail)
        says = try c.decodeIfPresent(String.self, forKey: .says) ?? ""
        isSegmented = try c.decodeIfPresent(Bool.self, forKey: .isSegmented) ?? false
        lines = try c.decodeIfPresent([PickLine].self, forKey: .lines) ?? []
    }
}

struct PanelRowTiming: Decodable, Equatable, Sendable {
    let left: Double
    let width: Double

    private enum CodingKeys: String, CodingKey {
        case left, width
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        left = try c.decodeIfPresent(Double.self, forKey: .left) ?? 0
        width = try c.decodeIfPresent(Double.self, forKey: .width) ?? 0
    }
}

struct PanelRow: Decodable, Equatable, Sendable {
    let icon: PanelIcon?
    let projectIcon: ProjectIconInfo?
    let tone: PanelTone?
    let title: String
    let mono: Bool
    let detail: String
    let counts: [Int]?
    let body: String?
    let indent: Int
    let open: String?
    let destination: String?
    let isAPick: Bool
    let thread: String?
    let state: RowState?
    let working: Bool
    let says: String
    let timing: PanelRowTiming?
    let trend: [TrendPoint]
    let last: Int
    let buttons: [PanelButton]

    private enum CodingKeys: String, CodingKey {
        case icon, projectIcon, tone, title, mono, detail, counts, body, indent, open, destination, isAPick, thread, state, working, says, timing, trend, last, buttons
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        icon = try container.decodeIfPresent(PanelIcon.self, forKey: .icon)
        projectIcon = try container.decodeIfPresent(ProjectIconInfo.self, forKey: .projectIcon)
        tone = try container.decodeIfPresent(PanelTone.self, forKey: .tone)
        title = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        mono = try container.decodeIfPresent(Bool.self, forKey: .mono) ?? false
        detail = try container.decodeIfPresent(String.self, forKey: .detail) ?? ""
        counts = try container.decodeIfPresent([Int].self, forKey: .counts)
        body = try container.decodeIfPresent(String.self, forKey: .body)
        indent = try container.decodeIfPresent(Int.self, forKey: .indent) ?? 0
        open = try container.decodeIfPresent(String.self, forKey: .open)
        destination = try container.decodeIfPresent(String.self, forKey: .destination)
        isAPick = try container.decodeIfPresent(Bool.self, forKey: .isAPick) ?? false
        thread = try container.decodeIfPresent(String.self, forKey: .thread)
        state = try container.decodeIfPresent(RowState.self, forKey: .state)
        working = try container.decodeIfPresent(Bool.self, forKey: .working) ?? false
        says = try container.decodeIfPresent(String.self, forKey: .says) ?? ""
        timing = try container.decodeIfPresent(PanelRowTiming.self, forKey: .timing)
        trend = try container.decodeIfPresent([TrendPoint].self, forKey: .trend) ?? []
        last = try container.decodeIfPresent(Int.self, forKey: .last) ?? 0
        buttons = try container.decodeIfPresent([PanelButton].self, forKey: .buttons) ?? []
    }
}

indirect enum PanelNode: Decodable, Equatable, Sendable {
    case column([PanelNode])
    case heading(String)
    case text(String)
    case quiet(String)
    case status(label: String, tone: PanelTone?, detail: String?)
    case notice(text: String, tone: PanelTone?, title: String?)
    case copyField(value: String, label: String?, open: String?, primary: Bool)
    case markdown(text: String, blocks: [MarkdownBlock]?)
    case facts(rows: [[String]], code: [String])
    case rows(rows: [PanelRow], find: String?, totalMs: Double?, timingTicks: [String])
    case diff(Diff)
    case code(lines: [String], line: Int?)
    case buttons([PanelButton])
    case bars(label: String, values: [Double], first: String, last: String)
    case meter(label: String, percent: Double)
    case nothing(title: String, text: String, button: PanelButton?)
    case unfolds(rows: [PanelRow], find: String?, most: Int)
    case picture(path: String, name: String, mark: String)
    case file(thing: String, name: String)
    case pick(PanelPick)
    case shares([PanelShare])
    case stats([PanelStat])
    case chart(PanelChart)
    case table(head: [String], rows: [[String]])
    case unsupported

    var unfolds: Bool {
        if case .unfolds = self { true } else { false }
    }

    private enum CodingKeys: String, CodingKey {
        case view, children, text, blocks, rows, code, find, totalMs, timingTicks, path, line, buttons, label, values, first, last, percent, title, button, name, mark, most, shares, stats, head, thing, tone, detail, value, open, primary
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
        case "status":
            self = .status(
                label: try c.decodeIfPresent(String.self, forKey: .label) ?? "",
                tone: try c.decodeIfPresent(PanelTone.self, forKey: .tone),
                detail: try c.decodeIfPresent(String.self, forKey: .detail)
            )
        case "notice":
            self = .notice(
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? "",
                tone: try c.decodeIfPresent(PanelTone.self, forKey: .tone),
                title: try c.decodeIfPresent(String.self, forKey: .title)
            )
        case "copy_field":
            self = .copyField(
                value: try c.decodeIfPresent(String.self, forKey: .value) ?? "",
                label: try c.decodeIfPresent(String.self, forKey: .label),
                open: try c.decodeIfPresent(String.self, forKey: .open),
                primary: try c.decodeIfPresent(Bool.self, forKey: .primary) ?? false
            )
        case "markdown":
            self = .markdown(
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? "",
                blocks: try c.decodeIfPresent([MarkdownBlock].self, forKey: .blocks)
            )
        case "facts":
            self = .facts(
                rows: try c.decodeIfPresent([[String]].self, forKey: .rows) ?? [],
                code: try c.decodeIfPresent([String].self, forKey: .code) ?? []
            )
        case "rows":
            self = .rows(
                rows: try c.decodeIfPresent([PanelRow].self, forKey: .rows) ?? [],
                find: try c.decodeIfPresent(String.self, forKey: .find),
                totalMs: try c.decodeIfPresent(Double.self, forKey: .totalMs),
                timingTicks: try c.decodeIfPresent([String].self, forKey: .timingTicks) ?? []
            )
        case "diff":
            self = .diff(Diff(try c.decodeIfPresent(String.self, forKey: .text) ?? ""))
        case "code":
            let text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            self = .code(
                lines: text.lines.map(String.init),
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
        case "file":
            self = .file(
                thing: try c.decodeIfPresent(String.self, forKey: .thing) ?? "",
                name: try c.decodeIfPresent(String.self, forKey: .name) ?? ""
            )
        case "pick":
            self = .pick(try PanelPick(from: decoder))
        case "shares":
            self = .shares(try c.decodeIfPresent([PanelShare].self, forKey: .shares) ?? [])
        case "stats":
            self = .stats(try c.decodeIfPresent([PanelStat].self, forKey: .stats) ?? [])
        case "chart":
            self = .chart(try PanelChart(from: decoder))
        case "table":
            self = .table(
                head: try c.decodeIfPresent([String].self, forKey: .head) ?? [],
                rows: try c.decodeIfPresent([[String]].self, forKey: .rows) ?? []
            )
        default:
            self = .unsupported
        }
    }
}
