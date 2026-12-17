import SwiftUI

struct Tab: Identifiable, Sendable {
    let id: String
    let name: String
    let badge: Int?
}

struct PanelSheet: View {
    let thread: String
    let close: () -> Void
    @State private var tabs: [Tab] = []
    @State private var tab: String?
    @State private var shown: [String: Any]?
    @State private var trouble: String?
    @State private var loading = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(gateway.threads[thread]?.title ?? "")
                    .font(.sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                Spacer()
                IconButton(symbol: "xmark", name: "Close the panel", action: close)
            }
            .padding(.leading, 16)
            .padding(.trailing, 4)
            .frame(height: 52)
            ScrollView(.horizontal) {
                HStack(spacing: 4) {
                    ForEach(tabs) { one in
                        Button {
                            pick(one.id)
                        } label: {
                            HStack(spacing: 5) {
                                Text(one.name)
                                    .font(.sans(Size.control, tab == one.id ? .semibold : .regular))
                                    .foregroundStyle(tab == one.id ? look.text : look.quiet)
                                if let badge = one.badge {
                                    Text("\(badge)")
                                        .font(.note)
                                        .foregroundStyle(look.faint)
                                }
                            }
                            .padding(.horizontal, 12)
                            .frame(height: 36)
                            .background(tab == one.id ? look.pick : .clear, in: RoundedRectangle(cornerRadius: Rounded.control))
                        }
                        .buttonStyle(.plain)
                        .named(one.name)
                    }
                }
                .padding(.horizontal, 12)
            }
            .scrollIndicators(.hidden)
            Rectangle().fill(look.line).frame(height: 1).padding(.top, 6)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let trouble {
                        Text(trouble)
                            .font(.control)
                            .foregroundStyle(look.quiet)
                    }
                    if let view = shown?["view"] as? [String: Any] {
                        ViewTree(node: view) { action in run(action) } open: { url in open(url) }
                    }
                    if tab == "info" { info }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .task { await loadTabs() }
    }

    @ViewBuilder
    private var info: some View {
        if let info = gateway.threads[thread] {
            HStack(spacing: 8) {
                PlainButton(words: info.pinned ? "Unpin" : "Pin") {
                    gateway.tell(["ask": "tell", "thread": thread, "command": ["do": "pin", "pinned": !info.pinned]])
                }
                PlainButton(words: info.archived ? "Restore" : "Archive") {
                    gateway.tell(["ask": "tell", "thread": thread, "command": ["do": info.archived ? "restore" : "archive"]])
                }
            }
        }
    }

    private func loadTabs() async {
        do {
            let data = try await gateway.ask(["ask": "tabs", "thread": thread])
            let all = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] ?? []
            tabs = all.compactMap { one in
                guard let id = one["id"] as? String, let name = one["name"] as? String else { return nil }
                return Tab(id: id, name: name, badge: one["badge"] as? Int)
            }
            let wanted = Shot.asked?.tab
            pick(tabs.first { $0.id == wanted }?.id ?? tabs.first?.id)
        } catch {
            trouble = error.localizedDescription
        }
    }

    private func pick(_ id: String?) {
        guard let id else { return }
        tab = id
        shown = nil
        ask(action: NSNull())
    }

    private func run(_ action: Any) {
        ask(action: action)
    }

    private func ask(action: Any) {
        guard let tab else { return }
        loading = true
        Task {
            do {
                let shownNow = try await gateway.askObject(["ask": "panel", "thread": thread, "panel": tab, "action": action])
                if self.tab == tab {
                    shown = shownNow
                    trouble = nil
                    ShotMarks.panelShown = true
                }
                if let toast = shownNow["toast"] as? String { gateway.trouble = toast }
            } catch {
                trouble = error.localizedDescription
            }
            loading = false
        }
    }

    private func open(_ url: String) {
        if let url = URL(string: url), ["http", "https"].contains(url.scheme ?? "") {
            UIApplication.shared.open(url)
        }
    }
}

struct ViewTree: View {
    let node: [String: Any]
    let run: (Any) -> Void
    let open: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        content
    }

    private func text(_ key: String) -> String {
        node[key] as? String ?? ""
    }

    @ViewBuilder
    private var content: some View {
        switch node["view"] as? String {
        case "column":
            VStack(alignment: .leading, spacing: 14) {
                let children = node["children"] as? [[String: Any]] ?? []
                ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                    ViewTree(node: child, run: run, open: open)
                }
            }
        case "heading":
            Text(text("text"))
                .font(.sans(Size.body, .semibold))
                .foregroundStyle(look.text)
        case "text":
            Text(text("text"))
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
        case "quiet":
            Text(text("text"))
                .font(.control)
                .foregroundStyle(look.quiet)
                .fixedSize(horizontal: false, vertical: true)
        case "facts":
            let rows = node["rows"] as? [[String]] ?? []
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    HStack(alignment: .firstTextBaseline) {
                        Text(row.first ?? "")
                            .font(.control)
                            .foregroundStyle(look.quiet)
                            .frame(width: 100, alignment: .leading)
                        Text(row.dropFirst().first ?? "")
                            .font(.control)
                            .foregroundStyle(look.text)
                            .textSelection(.enabled)
                    }
                }
            }
        case "rows":
            let rows = node["rows"] as? [[String: Any]] ?? []
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    PanelRow(row: row, run: run, open: open)
                }
            }
        case "diff", "code":
            VStack(alignment: .leading, spacing: 6) {
                Text(text("path"))
                    .font(.code)
                    .foregroundStyle(look.quiet)
                ScrollView(.horizontal) {
                    Code(text: text("text"), isDiff: node["view"] as? String == "diff")
                }
                .background(look.deep, in: RoundedRectangle(cornerRadius: Rounded.card))
            }
        case "buttons":
            let buttons = node["buttons"] as? [[String: Any]] ?? []
            HStack(spacing: 8) {
                ForEach(Array(buttons.enumerated()), id: \.offset) { _, button in
                    PanelButton(button: button, run: run, open: open)
                }
            }
        case "input":
            PanelInput(placeholder: text("placeholder"), button: text("button"), action: node["action"] ?? NSNull(), run: run)
        case "bars":
            Bars(label: text("label"), values: node["values"] as? [Double] ?? [], first: text("first"), last: text("last"))
        case "meter":
            Meter(label: text("label"), percent: node["percent"] as? Double ?? 0)
        case "terminal":
            Text("The terminal works on your computer for now. Here it'd need keys this phone hasn't got yet.")
                .font(.control)
                .foregroundStyle(look.quiet)
        case "page":
            Text("Previews open on your computer for now.")
                .font(.control)
                .foregroundStyle(look.quiet)
        case "nothing":
            VStack(alignment: .leading, spacing: 6) {
                Text(text("title"))
                    .font(.sans(Size.body, .semibold))
                    .foregroundStyle(look.text)
                Text(text("text"))
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        default:
            EmptyView()
        }
    }
}

private struct Code: View {
    let text: String
    let isDiff: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(text.split(separator: "\n", omittingEmptySubsequences: false).prefix(400).enumerated()), id: \.offset) { _, line in
                Text(line.isEmpty ? " " : String(line))
                    .font(.code)
                    .foregroundStyle(colour(line))
                    .padding(.horizontal, 10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(ground(line))
            }
        }
        .padding(.vertical, 8)
        .textSelection(.enabled)
    }

    private func colour(_ line: Substring) -> Color {
        guard isDiff else { return look.code }
        if line.hasPrefix("+") { return look.added }
        if line.hasPrefix("-") { return look.removed }
        if line.hasPrefix("@@") { return look.quiet }
        return look.code
    }

    private func ground(_ line: Substring) -> Color {
        guard isDiff else { return .clear }
        if line.hasPrefix("+"), !line.hasPrefix("+++") { return look.addedRow }
        if line.hasPrefix("-"), !line.hasPrefix("---") { return look.removedRow }
        return .clear
    }
}

private struct PanelRow: View {
    let row: [String: Any]
    let run: (Any) -> Void
    let open: (String) -> Void
    @Environment(\.look) private var look

    var body: some View {
        let title = row["title"] as? String ?? ""
        let line = VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                if let icon = row["icon"] as? String {
                    Image(systemName: symbol(icon))
                        .font(.system(size: 12))
                        .foregroundStyle(tint(icon))
                        .frame(width: 16)
                }
                Text(title)
                    .font(row["mono"] as? Bool == true ? .code : .control)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 0)
                if let counts = row["counts"] as? [Int], counts.count == 2 {
                    Text("+\(counts[0])").font(.note).foregroundStyle(look.added)
                    Text("−\(counts[1])").font(.note).foregroundStyle(look.removed)
                }
                Text(row["detail"] as? String ?? "")
                    .font(.note)
                    .foregroundStyle(look.faint)
                    .lineLimit(1)
            }
            if let body = row["body"] as? String {
                Text(body)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
            let buttons = row["buttons"] as? [[String: Any]] ?? []
            if !buttons.isEmpty {
                HStack(spacing: 6) {
                    ForEach(Array(buttons.enumerated()), id: \.offset) { _, button in
                        PanelButton(button: button, run: run, open: open)
                    }
                }
            }
        }
        .padding(.leading, CGFloat(row["indent"] as? Int ?? 0) * 16)
        .frame(minHeight: Size.row)
        if let action = row["open"], !(action is NSNull) {
            Button { run(action) } label: { line.contentShape(Rectangle()) }
                .buttonStyle(.plain)
                .named(title)
        } else {
            line
        }
    }

    private func symbol(_ icon: String) -> String {
        switch icon {
        case "folder": "folder"
        case "file": "doc"
        case "passed": "checkmark"
        case "failed": "xmark"
        case "running": "circle.dotted"
        case "skipped": "minus"
        case "person": "person"
        default: "circle"
        }
    }

    private func tint(_ icon: String) -> Color {
        switch icon {
        case "failed": look.failed
        case "running": look.running
        default: look.quiet
        }
    }
}

private struct PanelButton: View {
    let button: [String: Any]
    let run: (Any) -> Void
    let open: (String) -> Void
    @State private var asking = false
    @Environment(\.look) private var look

    var body: some View {
        let label = button["label"] as? String ?? ""
        PlainButton(words: label) {
            if button["confirm"] is String {
                asking = true
            } else {
                act()
            }
        }
        .confirmationDialog(button["confirm"] as? String ?? "", isPresented: $asking, titleVisibility: .visible) {
            Button(label, role: .destructive) { act() }
        }
    }

    private func act() {
        if let link = button["link"] as? String {
            open(link)
        } else if let action = button["action"] {
            run(action)
        }
    }
}

private struct PanelInput: View {
    let placeholder: String
    let button: String
    let action: Any
    let run: (Any) -> Void
    @State private var text = ""
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            TextField("", text: $text, prompt: Text(placeholder).foregroundStyle(look.faint))
                .font(.control)
                .foregroundStyle(look.text)
                .padding(.horizontal, 12)
                .frame(height: Size.row)
                .background(look.raise, in: RoundedRectangle(cornerRadius: Rounded.control))
                .named(placeholder)
            PlainButton(words: button) {
                let typed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !typed.isEmpty else { return }
                var action = action as? [String: Any] ?? [:]
                action["text"] = typed
                text = ""
                run(action)
            }
        }
    }
}

private struct Bars: View {
    let label: String
    let values: [Double]
    let first: String
    let last: String
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.note).foregroundStyle(look.quiet)
            let top = max(values.max() ?? 1, 1)
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(values.enumerated()), id: \.offset) { _, value in
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(look.bar)
                        .frame(height: max(2, 60 * value / top))
                }
            }
            .frame(height: 60, alignment: .bottom)
            HStack {
                Text(first)
                Spacer()
                Text(last)
            }
            .font(.note)
            .foregroundStyle(look.faint)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct Meter: View {
    let label: String
    let percent: Double
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(label).font(.control).foregroundStyle(look.text)
                Spacer()
                Text("\(Int(percent.rounded()))%").font(.note).foregroundStyle(look.quiet)
            }
            GeometryReader { space in
                ZStack(alignment: .leading) {
                    Capsule().fill(look.raise2)
                    Capsule().fill(look.bar).frame(width: space.size.width * min(max(percent, 0), 100) / 100)
                }
            }
            .frame(height: 6)
        }
        .accessibilityElement(children: .combine)
    }
}
