import SwiftUI
import UIKit

struct OpenPanel: Hashable, Sendable {
    private static let live = "screen"

    let thread: String
    let panel: String
    let atJSON: String?
    let inlineTitle: String?
    let inlineImage: Data?
    let inlineViewJSON: String?

    init(
        thread: String,
        panel: String,
        atJSON: String? = nil,
        inlineTitle: String? = nil,
        inlineImage: Data? = nil,
        inlineViewJSON: String? = nil
    ) {
        self.thread = thread
        self.panel = panel
        self.atJSON = atJSON
        self.inlineTitle = inlineTitle
        self.inlineImage = inlineImage
        self.inlineViewJSON = inlineViewJSON
    }

    init(thread: String, screen: ScreenRef) {
        let at = (try? JSONEncoder().encode(screen)).map { String(decoding: $0, as: UTF8.self) }
        self.init(thread: thread, panel: Self.live, atJSON: at)
    }

    var screen: ScreenRef? {
        guard panel == Self.live, let atJSON else { return nil }
        return try? JSONDecoder().decode(ScreenRef.self, from: Data(atJSON.utf8))
    }
}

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

enum PanelDoes: Decodable, Equatable, Sendable {
    case action(String)
    case link(String)

    private enum CodingKeys: String, CodingKey { case action, link }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        if let url = try container.decodeIfPresent(String.self, forKey: .link) {
            self = .link(url)
        } else if let raw = try container.decodeIfPresent(RawJSON.self, forKey: .action) {
            self = .action(raw.json)
        } else {
            self = .action("null")
        }
    }
}

private struct RawJSON: Decodable, Equatable, Sendable {
    let json: String

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let value = try Self.decodeAny(container)
        if JSONSerialization.isValidJSONObject(value),
           let data = try? JSONSerialization.data(withJSONObject: value),
           let text = String(data: data, encoding: .utf8)
        {
            json = text
        } else if let text = value as? String,
                  let data = try? JSONSerialization.data(withJSONObject: text, options: .fragmentsAllowed),
                  let encoded = String(data: data, encoding: .utf8)
        {
            json = encoded
        } else if let number = value as? NSNumber {
            json = number.stringValue
        } else {
            json = "null"
        }
    }

    private static func decodeAny(_ container: SingleValueDecodingContainer) throws -> Any {
        if container.decodeNil() { return NSNull() }
        if let bool = try? container.decode(Bool.self) { return bool }
        if let int = try? container.decode(Int64.self) { return int }
        if let double = try? container.decode(Double.self) { return double }
        if let string = try? container.decode(String.self) { return string }
        if let array = try? container.decode([AnyDecodable].self) { return array.map(\.value) }
        if let dict = try? container.decode([String: AnyDecodable].self) { return dict.mapValues(\.value) }
        return NSNull()
    }
}

private struct AnyDecodable: Decodable {
    let value: Any

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() { value = NSNull() }
        else if let bool = try? container.decode(Bool.self) { value = bool }
        else if let int = try? container.decode(Int64.self) { value = int }
        else if let double = try? container.decode(Double.self) { value = double }
        else if let string = try? container.decode(String.self) { value = string }
        else if let array = try? container.decode([AnyDecodable].self) { value = array.map(\.value) }
        else if let dict = try? container.decode([String: AnyDecodable].self) { value = dict.mapValues(\.value) }
        else { value = NSNull() }
    }
}

struct PanelButton: Decodable, Identifiable, Equatable, Sendable {
    let label: String
    let does: PanelDoes
    let primary: Bool
    let confirm: String?
    var id: String { "\(label)-\(does)" }

    private enum CodingKeys: String, CodingKey { case label, primary, confirm }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        label = try container.decode(String.self, forKey: .label)
        primary = try container.decodeIfPresent(Bool.self, forKey: .primary) ?? false
        confirm = try container.decodeIfPresent(String.self, forKey: .confirm)
        does = try PanelDoes(from: decoder)
    }
}

struct PanelRow: Decodable, Identifiable, Equatable, Sendable {
    let icon: PanelIcon?
    let title: String
    let mono: Bool
    let detail: String
    let counts: [Int]?
    let body: String?
    let indent: Int
    let openJSON: String?
    let buttons: [PanelButton]
    var id: String { "\(indent)-\(title)-\(detail)-\(openJSON ?? "")" }

    private enum CodingKeys: String, CodingKey {
        case icon, title, mono, detail, counts, body, indent, open, buttons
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
        openJSON = try container.decodeIfPresent(RawJSON.self, forKey: .open)?.json
        buttons = try container.decodeIfPresent([PanelButton].self, forKey: .buttons) ?? []
    }
}

private indirect enum PanelNode: Decodable, Equatable, Sendable {
    case column([PanelNode])
    case heading(String)
    case text(String)
    case quiet(String)
    case markdown(String)
    case facts(rows: [[String]], code: [String])
    case rows(rows: [PanelRow], find: String?)
    case diff(path: String, text: String)
    case code(path: String, text: String, line: Int?)
    case buttons([PanelButton])
    case bars(label: String, values: [Double], first: String, last: String)
    case meter(label: String, percent: Double)
    case nothing(title: String, text: String)
    case unsupported

    private enum CodingKeys: String, CodingKey {
        case view, children, text, rows, code, find, path, line, buttons, label, values, first, last, percent, title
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
            self = .diff(
                path: try c.decodeIfPresent(String.self, forKey: .path) ?? "",
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            )
        case "code":
            self = .code(
                path: try c.decodeIfPresent(String.self, forKey: .path) ?? "",
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? "",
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
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? ""
            )
        default:
            self = .unsupported
        }
    }
}

private struct PanelResponse: Decodable, Sendable {
    let title: String
    let subtitle: String?
    let upJSON: String?
    let view: PanelNode

    private enum CodingKeys: String, CodingKey { case title, subtitle, up, view }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(String.self, forKey: .title)
        subtitle = try c.decodeIfPresent(String.self, forKey: .subtitle)
        upJSON = try c.decodeIfPresent(RawJSON.self, forKey: .up)?.json
        view = try c.decode(PanelNode.self, forKey: .view)
    }
}

struct PanelTitle: View {
    let title: String
    let subtitle: String?
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
                .font(.heading)
                .foregroundStyle(look.text)
                .lineLimit(1)
            if let subtitle, !subtitle.isEmpty {
                Text(subtitle)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }
}

struct PanelHeader<Leading: View, Buttons: View>: View {
    @ViewBuilder let leading: Leading
    @ViewBuilder let buttons: Buttons
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons
    @Environment(\.isSheet) private var isSheet

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                leading
                buttons
            }
            .padding(.horizontal, 10)
            .frame(height: hasSideButtons ? 42 : Size.bar)
            .padding(.top, !hasSideButtons ? 0 : isSheet ? 8 : 14)
            if !hasSideButtons { Rectangle().fill(look.line).frame(height: 1) }
        }
    }
}

private struct PanelButtons: View {
    let canExpand: Bool
    @Binding var isWide: Bool
    let close: () -> Void
    @Environment(\.hasSideButtons) private var hasSideButtons

    var body: some View {
        if canExpand {
            PlainButton(words: isWide ? "Split" : "Expand") { isWide.toggle() }.fixedSize()
        }
        if !hasSideButtons { IconButton(icon: "x", name: "Close panel", action: close) }
    }
}

private struct PanelDestination: Hashable, Sendable {
    let panel: String
    let atJSON: String?
}

struct PanelPane: View {
    @Binding var panel: OpenPanel
    let canExpand: Bool
    @Binding var isWide: Bool
    @Binding var isDeep: Bool
    let showMessage: () -> Void
    let close: () -> Void

    @State private var stack: [PanelDestination] = []
    @Environment(\.look) private var look

    private var isInline: Bool {
        panel.inlineImage != nil || panel.inlineViewJSON != nil
    }

    private var changed: String? {
        guard let at = panel.atJSON?.data(using: .utf8),
            let at = (try? JSONSerialization.jsonObject(with: at)) as? [String: Any]
        else { return nil }
        return at["change"] as? String
    }

    var body: some View {
        Group {
            if let screen = panel.screen {
                LivePane(thread: panel.thread, screen: screen, showMessage: showMessage) {
                    PanelButtons(canExpand: canExpand, isWide: $isWide, close: close)
                }
                .id(panel)
            } else {
                pages
            }
        }
        .background(look.ink)
        .onChange(of: panel.screen == nil && !stack.isEmpty, initial: true) { _, isIn in isDeep = isIn }
    }

    private var pages: some View {
        NavigationStack(path: $stack) {
            PanelPage(
                thread: panel.thread,
                panelName: panel.panel,
                atJSON: nil,
                asked: changed,
                inlineTitle: panel.inlineTitle,
                inlineImage: panel.inlineImage,
                inlineViewJSON: panel.inlineViewJSON,
                isPushed: false,
                canExpand: canExpand,
                isWide: $isWide,
                switchPanel: { next in
                    if next != panel.panel {
                        stack = []
                        panel = OpenPanel(thread: panel.thread, panel: next)
                    }
                },
                push: { nextAt in
                    stack.append(PanelDestination(panel: panel.panel, atJSON: nextAt))
                },
                back: {},
                close: close
            )
            .nativeStackRoot(depth: stack.count)
            .navigationDestination(for: PanelDestination.self) { dest in
                PanelPage(
                    thread: panel.thread,
                    panelName: dest.panel,
                    atJSON: dest.atJSON,
                    asked: nil,
                    inlineTitle: nil,
                    inlineImage: nil,
                    inlineViewJSON: nil,
                    isPushed: true,
                    canExpand: canExpand,
                    isWide: $isWide,
                    switchPanel: { _ in },
                    push: { nextAt in
                        stack.append(PanelDestination(panel: dest.panel, atJSON: nextAt))
                    },
                    back: {
                        if !stack.isEmpty { stack.removeLast() }
                    },
                    close: close
                )
                .nativePushDestination()
            }
        }
        .onAppear { seedStack(for: panel) }
        .onChange(of: panel) { _, next in seedStack(for: next) }
    }

    private func seedStack(for target: OpenPanel) {
        let nextStack: [PanelDestination] =
            if !isInline, changed == nil, target.screen == nil, let atJSON = target.atJSON, !atJSON.isEmpty {
                [PanelDestination(panel: target.panel, atJSON: atJSON)]
            } else {
                []
            }
        if stack != nextStack {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) {
                stack = nextStack
            }
        }
    }
}

private struct PanelPage: View {
    let thread: String
    let panelName: String
    let atJSON: String?
    let asked: String?
    let inlineTitle: String?
    let inlineImage: Data?
    let inlineViewJSON: String?
    let isPushed: Bool
    let canExpand: Bool
    @Binding var isWide: Bool
    let switchPanel: (String) -> Void
    let push: (String) -> Void
    let back: () -> Void
    let close: () -> Void

    @State private var loaded: PanelResponse?
    @State private var loading = false
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    private var isCodeLookup: Bool {
        panelName == "changes" || panelName == "files"
    }

    private var loadKey: String {
        "\(thread)|\(panelName)|\(atJSON ?? "")|\(inlineTitle ?? "")|\(inlineImage?.count ?? 0)|\(inlineViewJSON ?? "")"
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            bodyContent
        }
        .background(look.ink)
        .task(id: loadKey) { await load() }
    }

    private var header: some View {
        PanelHeader {
            if isPushed {
                IconButton(icon: "chevron-left", name: hasSideButtons ? "Up" : "Back", action: back)
            }
            if isCodeLookup && !isPushed && inlineImage == nil && inlineViewJSON == nil {
                Segments(
                    choices: [("changes", "Changes"), ("files", "Files")],
                    chosen: Binding(
                        get: { panelName },
                        set: { switchPanel($0) }
                    ),
                    hasGround: !hasSideButtons
                )
                .fixedSize()
                Spacer(minLength: 8)
                if panelName == "changes", let files = loaded?.subtitle, case .rows(let rows, _) = loaded?.view {
                    ViewThatFits(in: .horizontal) {
                        sum(rows, files: files)
                        sum(rows, files: nil)
                        Color.clear.frame(width: 0, height: 0)
                    }
                }
            } else {
                PanelTitle(title: loaded?.title ?? inlineTitle ?? panelName.capitalized, subtitle: loaded?.subtitle)
                    .padding(.leading, isPushed ? 0 : 8)
                Spacer(minLength: 8)
            }
        } buttons: {
            PanelButtons(canExpand: canExpand, isWide: $isWide, close: close)
        }
    }

    private func sum(_ rows: [PanelRow], files: String?) -> some View {
        HStack(spacing: 8) {
            if let files { Text(files) }
            Counts(of: rows.compactMap(\.counts))
        }
        .font(.mono(Size.note))
        .foregroundStyle(look.text)
        .fixedSize()
        .padding(.trailing, 6)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var bodyContent: some View {
        if let data = inlineImage, let image = UIImage(data: data) {
            ZoomableImage(image: image)
        } else if loading && loaded == nil {
            VStack {
                Spacer()
                ProgressView()
                Spacer()
            }
            .frame(maxWidth: .infinity)
        } else if let trouble {
            VStack(alignment: .leading, spacing: 14) {
                FailedLine(words: trouble)
                PlainButton(words: "Try again") { Task { await load() } }
                Spacer()
            }
            .padding(Layout.margin)
            .frame(maxWidth: .infinity, alignment: .leading)
        } else if panelName == "changes", case .rows(let rows, let find) = loaded?.view {
            ChangedFiles(thread: thread, rows: rows, find: find, asked: asked)
        } else if let loaded {
            PanelNodeScroll(node: loaded.view) { nextAt in
                push(nextAt)
            }
        } else {
            Spacer()
        }
    }

    private func load() async {
        trouble = nil
        if let inlineViewJSON,
           let data = inlineViewJSON.data(using: .utf8),
           let node = try? JSONDecoder().decode(PanelNode.self, from: data)
        {
            loaded = PanelResponse(
                title: inlineTitle ?? "Attachment",
                subtitle: nil,
                upJSON: nil,
                view: node
            )
            return
        }
        if inlineImage != nil {
            loaded = nil
            return
        }
        loading = true
        var ask: [String: Any] = [
            "ask": "panel",
            "thread": thread,
            "panel": panelName,
        ]
        if let atJSON,
           let atData = atJSON.data(using: .utf8),
           let atObj = try? JSONSerialization.jsonObject(with: atData)
        {
            ask["at"] = atObj
        }
        do {
            let data = try await gateway.ask(ask)
            loaded = try JSONDecoder().decode(PanelResponse.self, from: data)
        } catch {
            trouble = error.localizedDescription
        }
        loading = false
    }
}

private extension PanelResponse {
    init(title: String, subtitle: String?, upJSON: String?, view: PanelNode) {
        self.title = title
        self.subtitle = subtitle
        self.upJSON = upJSON
        self.view = view
    }
}

private struct PanelNodeScroll: View {
    let node: PanelNode
    let openAt: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        switch node {
        case .diff(_, let text):
            ScrollView { LazyVStack(spacing: 0) { DiffLines(diff: Diff(text)) }.padding(.vertical, 8) }
        case .code(_, let text, let line):
            CodeView(text: text, targetLine: line)
        default:
            ScrollView {
                PanelNodeView(node: node, openAt: openAt)
                    .padding(Layout.margin)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollDismissesKeyboard(.interactively)
        }
    }
}

private struct PanelNodeView: View {
    let node: PanelNode
    let openAt: (String) -> Void
    @Environment(\.openURL) private var openURL
    @Environment(\.look) private var look

    var body: some View {
        switch node {
        case .column(let children):
            VStack(alignment: .leading, spacing: 14) {
                ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                    PanelNodeView(node: child, openAt: openAt)
                }
            }
        case .heading(let text):
            Text(text).font(.heading).foregroundStyle(look.text)
        case .text(let text):
            Text(text).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .quiet(let text):
            Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
        case .markdown(let text):
            Text(LocalizedStringKey(text)).font(.reading).foregroundStyle(look.text).fixedSize(horizontal: false, vertical: true)
        case .facts(let rows, let code):
            VStack(spacing: 2) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, pair in
                    if pair.count >= 2 {
                        Panel {
                            HStack(spacing: 12) {
                                Text(pair[0]).font(.control).foregroundStyle(look.quiet)
                                Spacer(minLength: 8)
                                Text(pair[1])
                                    .font(code.contains(pair[0]) ? .code : .control)
                                    .foregroundStyle(look.text)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .rows(let rows, let find):
            RowsView(rows: rows, find: find, openAt: openAt)
        case .diff(_, let text):
            LazyVStack(spacing: 0) { DiffLines(diff: Diff(text)) }
        case .code(_, let text, let line):
            CodeLines(text: text, targetLine: line)
        case .buttons(let buttons):
            HStack(spacing: 10) {
                ForEach(buttons) { button in
                    PanelButtonView(button: button, openURL: openURL)
                }
            }
        case .bars(let label, let values, let first, let last):
            Panel {
                VStack(alignment: .leading, spacing: 10) {
                    Text(label).font(.control).foregroundStyle(look.text)
                    let most = values.max() ?? 0
                    if most > 0 {
                        HStack(alignment: .bottom, spacing: 3) {
                            ForEach(Array(values.enumerated()), id: \.offset) { _, val in
                                RoundedRectangle(cornerRadius: 2)
                                    .fill(look.bar)
                                    .frame(height: max(48 * val / most, 2))
                                    .frame(maxWidth: .infinity)
                            }
                        }
                        HStack {
                            Text(first)
                            Spacer()
                            Text(last)
                        }
                        .font(.note)
                        .foregroundStyle(look.quiet)
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .meter(let label, let percent):
            Panel {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(label).font(.control).foregroundStyle(look.quiet)
                        Spacer()
                        Text("\(Int(percent.rounded()))%").font(.sans(Size.control, .semibold)).foregroundStyle(look.text)
                    }
                    GeometryReader { space in
                        Capsule().fill(look.raise3)
                            .overlay(alignment: .leading) {
                                Capsule().fill(look.text)
                                    .frame(width: space.size.width * min(max(percent / 100, 0), 1))
                            }
                    }
                    .frame(height: 6)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        case .nothing(let title, let text):
            VStack(alignment: .leading, spacing: 6) {
                Text(title).font(.heading).foregroundStyle(look.text)
                Text(text).font(.control).foregroundStyle(look.quiet).fixedSize(horizontal: false, vertical: true)
            }
            .padding(.vertical, 24)
        case .unsupported:
            Text("Open this in meh on your computer.")
                .font(.control)
                .foregroundStyle(look.quiet)
        }
    }
}

private struct PanelButtonView: View {
    let button: PanelButton
    let openURL: OpenURLAction

    var body: some View {
        switch button.does {
        case .link(let urlString):
            if let url = URL(string: urlString) {
                if button.primary {
                    MainButton(words: button.label) { openURL(url) }
                } else {
                    PlainButton(words: button.label) { openURL(url) }
                }
            }
        case .action:
            EmptyView()
        }
    }
}

private struct RowsView: View {
    let rows: [PanelRow]
    let find: String?
    let openAt: (String) -> Void
    @State private var query = ""
    @Environment(\.look) private var look

    private var shown: [PanelRow] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return rows }
        return rows.filter {
            $0.title.localizedCaseInsensitiveContains(trimmed)
                || $0.detail.localizedCaseInsensitiveContains(trimmed)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let find {
                FilterField(words: find, typed: $query)
            }
            VStack(spacing: 2) {
                ForEach(shown) { row in
                    rowView(row)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
        }
    }

    @ViewBuilder
    private func rowView(_ row: PanelRow) -> some View {
        let body = Panel {
            HStack(spacing: 10) {
                if let icon = row.icon {
                    Icon(name: icon.asset, size: 15)
                        .foregroundStyle(iconColour(icon))
                        .frame(width: 18)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.title)
                        .font(row.mono ? .code : .sans(Size.control, .medium))
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if !row.detail.isEmpty {
                        Text(row.detail)
                            .font(.note)
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                    if let text = row.body, !text.isEmpty {
                        Text(text)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 8)
                if let counts = row.counts { Counts(of: [counts]).font(.mono(Size.note)) }
                if row.openJSON != nil {
                    Icon(name: "chevron-left", size: 13)
                        .foregroundStyle(look.quiet)
                        .rotationEffect(.degrees(180))
                }
            }
            .padding(.leading, CGFloat(row.indent) * 14)
        }
        if let target = row.openJSON {
            Button { openAt(target) } label: { body }
                .buttonStyle(Press())
                .named(row.title)
        } else {
            body
        }
    }

    private func iconColour(_ icon: PanelIcon) -> Color {
        switch icon {
        case .passed: look.open
        case .failed: look.failed
        default: look.quiet
        }
    }
}

private struct CodeView: View {
    let text: String
    let targetLine: Int?

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                CodeLines(text: text, targetLine: targetLine)
                    .padding(.vertical, 8)
            }
            .onAppear {
                if let targetLine {
                    proxy.scrollTo(targetLine, anchor: .center)
                }
            }
        }
    }
}

private struct CodeLines: View {
    let text: String
    let targetLine: Int?
    @Environment(\.look) private var look

    private var lines: [(Int, String)] {
        text.split(separator: "\n", omittingEmptySubsequences: false)
            .enumerated()
            .map { ($0.offset + 1, String($0.element)) }
    }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(lines, id: \.0) { number, line in
                CodeLine(number: number, sign: nil, text: line, colour: look.code)
                    .background(targetLine == number ? look.raise2 : .clear)
                    .id(number)
            }
        }
    }
}

private struct ZoomableImage: UIViewRepresentable {
    let image: UIImage

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UIScrollView {
        let scroll = UIScrollView()
        scroll.minimumZoomScale = 1
        scroll.maximumZoomScale = 5
        scroll.showsHorizontalScrollIndicator = false
        scroll.showsVerticalScrollIndicator = false
        scroll.delegate = context.coordinator
        let view = UIImageView(image: image)
        view.contentMode = .scaleAspectFit
        view.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            view.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            view.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            view.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
            view.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor),
        ])
        context.coordinator.imageView = view
        return scroll
    }

    func updateUIView(_ uiView: UIScrollView, context: Context) {
        context.coordinator.imageView?.image = image
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        weak var imageView: UIImageView?
        func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }
    }
}
