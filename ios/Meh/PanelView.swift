import SwiftUI

struct OpenPanel: Identifiable, Equatable, Sendable {
    enum Shows: Equatable, Sendable {
        case screen(ScreenRef)
        case attachment(name: String, image: Data?, view: PanelNode?)
        case look(panel: String, at: String?, asked: String?)
    }

    let id = UUID()
    let thread: String
    let shows: Shows

    var isScreen: Bool {
        if case .screen = shows { true } else { false }
    }
}

extension OpenPanel: Decodable {
    private enum CodingKeys: String, CodingKey { case thread, panel, at, asked, title, picture, view }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        thread = try c.decode(String.self, forKey: .thread)
        let panel = try c.decode(String.self, forKey: .panel)
        switch panel {
        case "screen":
            shows = .screen(try c.decode(ScreenRef.self, forKey: .at))
        case "attachment":
            shows = .attachment(
                name: try c.decode(String.self, forKey: .title),
                image: Data.handed(try c.decodeIfPresent(String.self, forKey: .picture)),
                view: try c.decodeIfPresent(PanelNode.self, forKey: .view))
        default:
            shows = .look(
                panel: panel,
                at: try c.decodeIfPresent(String.self, forKey: .at),
                asked: try c.decodeIfPresent(String.self, forKey: .asked))
        }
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
                .accessibilityAddTraits(.isHeader)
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

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                leading
                buttons
            }
            .padding(.horizontal, 10)
            .onTopLine(height: hasSideButtons ? 42 : Size.bar)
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

struct PanelPane: View {
    let panel: OpenPanel
    let canExpand: Bool
    let coversThread: Bool
    @Binding var isWide: Bool
    @Binding var isDeep: Bool
    @Binding var looking: Looking
    let showMessage: () -> Void
    let close: () -> Void
    @Environment(\.look) private var look

    private var buttons: PanelButtons {
        PanelButtons(canExpand: canExpand, isWide: $isWide, close: close)
    }

    var body: some View {
        VStack(spacing: 0) {
            switch panel.shows {
            case .screen(let screen):
                LivePane(thread: panel.thread, screen: screen, showMessage: showMessage) { buttons }
                    .id(screen)
                    .onAppear { isDeep = false }
            case .attachment(let name, let image, let view):
                AttachmentPage(name: name, image: image, view: view, thread: panel.thread, buttons: buttons)
                    .id(panel.id)
                    .onAppear { isDeep = false }
            case .look:
                LookPages(thread: panel.thread, buttons: buttons, isDeep: $isDeep, looking: $looking, close: close)
                    .id(panel.id)
            }
            if coversThread {
                VStack(spacing: 0) { ThreadNews() }
                    .padding(.bottom, 6)
            }
        }
        .background(look.ink)
    }
}

private struct AttachmentPage: View {
    let name: String
    let image: Data?
    let view: PanelNode?
    let thread: String
    let buttons: PanelButtons

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader {
                PanelTitle(title: name, subtitle: nil).padding(.leading, 8)
                Spacer(minLength: 8)
            } buttons: {
                buttons
            }
            Group {
                if let image {
                    PanelImage(data: image, name: name, isAlone: true)
                } else if let view {
                    PanelContent(on: OnPanel(thread: thread, panel: "", at: "", from: nil), node: view)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

struct PanelFailure: View {
    let words: String
    let again: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            FailedLine(words: words)
            PlainButton(words: "Try again", action: again)
        }
    }
}

struct Looking: Equatable {
    struct Pushed: Hashable {
        let depth: Int
        let at: String
    }

    var panel: String
    var start = ""
    var stack: [Pushed]
    var isLinked: Bool
    var asked: String?
    var unfolded: [Int: [String]] = [:]

    var kept: Set<String> {
        Set([start] + [asked].compactMap { $0 } + stack.map(\.at) + unfolded.values.flatMap { $0 })
    }

    init(panel: String = "", at: String? = nil, asked: String? = nil) {
        (self.panel, self.asked) = (panel, asked)
        stack = at.map { [Pushed(depth: 1, at: $0)] } ?? []
        isLinked = at != nil
    }
}

private struct LookPages: View {
    let thread: String
    let buttons: PanelButtons
    @Binding var isDeep: Bool
    @Binding var looking: Looking
    let close: () -> Void
    @State private var pages = UUID()
    @Environment(Gateway.self) private var gateway

    private var onScreen: Looks.OnScreen {
        let asked = looking.stack.isEmpty ? looking.asked : nil
        return Looks.OnScreen(
            thread: thread, panel: looking.panel, at: looking.stack.last?.at ?? looking.start,
            unfolded: looking.unfolded[looking.stack.count] ?? [asked].compactMap { $0 }, asked: asked,
            kept: looking.kept)
    }

    private var shown: PanelLook? { gateway.looks.look(looking.panel, onScreen.at) }
    private var isUnder: Bool { looking.stack.isEmpty && shown?.up != nil }

    var body: some View {
        NavigationStack(path: $looking.stack) {
            page(at: looking.start, depth: 0)
                .id([looking.panel, looking.start, looking.asked ?? ""])
                .nativeStackRoot(depth: looking.stack.count)
                .navigationDestination(for: Looking.Pushed.self) { one in
                    page(at: one.at, depth: one.depth).nativePushDestination()
                }
        }
        .overlay(alignment: .leading) {
            if isUnder { EdgeStrip().goesBack(back).padding(.top, Size.bar) }
        }
        .onChange(of: onScreen, initial: true) { _, now in gateway.looks.looks(at: now, in: pages) }
        .onChange(of: looking.stack.isEmpty && !isUnder, initial: true) { _, isAtStart in isDeep = !isAtStart }
        .onChange(of: looking.stack.count) { _, count in
            looking.isLinked = false
            looking.unfolded = looking.unfolded.filter { $0.key <= count }
        }
        .onChange(of: gateway.looks.gone) { _, gone in
            if gone == looking.panel { close() }
        }
        .onChange(of: looking.isLinked && shown?.view != nil, initial: true) { _, hasArrived in
            guard hasArrived else { return }
            (looking.isLinked, looking.start) = (false, shown?.up ?? looking.start)
        }
        .onChange(of: shown?.goesOnTo, initial: true) { _, next in
            guard looking.stack.isEmpty, let next, next == looking.asked else { return }
            (looking.asked, looking.unfolded) = (nil, [:])
            var still = Transaction()
            still.disablesAnimations = true
            withTransaction(still) { looking.stack = [Looking.Pushed(depth: 1, at: next)] }
        }
        .onDisappear { gateway.looks.looksAway(from: pages) }
    }

    private func page(at: String, depth: Int) -> some View {
        LookPage(
            thread: thread, panel: looking.panel, at: at, asked: depth == 0 ? looking.asked : nil,
            opened: looking.unfolded[depth], isPushed: depth > 0, buttons: buttons, turn: turn, unfolds: { looking.unfolded[depth] = $0 },
            again: { gateway.looks.looks(at: onScreen, in: pages, again: true) },
            push: { push($0, from: depth) }, back: back)
    }

    private func turn(to next: String) {
        guard next != looking.panel else { return }
        Keyboard.dismiss()
        looking = Looking(panel: next)
    }

    private func push(_ next: String, from depth: Int) {
        guard depth == looking.stack.count else { return }
        Keyboard.dismiss()
        if next == shown?.up { back() } else { looking.stack.append(Looking.Pushed(depth: depth + 1, at: next)) }
    }

    private func back() {
        Keyboard.dismiss()
        if !looking.stack.isEmpty {
            looking.stack.removeLast()
        } else if let up = shown?.up {
            (looking.start, looking.unfolded) = (up, [:])
        }
    }
}

private struct LookPage: View {
    let thread: String
    let panel: String
    let at: String
    let asked: String?
    let opened: [String]?
    let isPushed: Bool
    let buttons: PanelButtons
    let turn: (String) -> Void
    let unfolds: ([String]) -> Void
    let again: () -> Void
    let push: (String) -> Void
    let back: () -> Void
    @State private var question: PanelQuestion?
    @State private var typed = ""
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    private var shown: PanelLook? { gateway.looks.look(panel, at) }
    private var isStart: Bool { !isPushed && shown?.up == nil }

    var body: some View {
        VStack(spacing: 0) {
            header
            content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .background(look.ink)
        .modifier(AsksPanelQuestion(question: $question, typed: $typed))
    }

    private var header: some View {
        PanelHeader {
            if isStart, gateway.looks.panels.all.count > 1 {
                Segments(
                    choices: gateway.looks.panels.all.map { ($0.id, $0.name) },
                    chosen: Binding(get: { panel }, set: { turn($0) }), hasGround: !hasSideButtons
                )
                .fixedSize()
                Spacer(minLength: 8)
                if let sum = shown?.sum {
                    ViewThatFits(in: .horizontal) {
                        says(sum, files: true)
                        says(sum, files: false)
                        Color.clear.frame(width: 0, height: 0)
                    }
                }
            } else {
                if !isStart { IconButton(icon: "chevron-left", name: hasSideButtons ? "Up" : "Back", action: back) }
                PanelTitle(title: shown?.title ?? "", subtitle: shown?.subtitle)
                    .padding(.leading, isStart ? 8 : 0)
                Spacer(minLength: 8)
            }
        } buttons: {
            if let path = shown?.saves {
                IconButton(icon: "download", name: "Save \(shown?.title ?? "")") {
                    gateway.tell(["ask": "save_file", "thread": thread, "path": path])
                }
            }
            buttons
        }
    }

    private func ask(_ asked: PanelQuestion) {
        (typed, question) = (asked.button.ask?.initial ?? "", asked)
    }

    private func says(_ sum: PanelLook.Sum, files: Bool) -> some View {
        HStack(spacing: 8) {
            if files { Text(sum.says) }
            Counts(of: [sum.counts])
        }
        .font(.mono(Size.note))
        .foregroundStyle(look.text)
        .fixedSize()
        .padding(.trailing, 6)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var content: some View {
        if let shown, let view = shown.view {
            PanelContent(
                on: OnPanel(
                    thread: thread, panel: panel, at: at, from: shown.from, asks: ask, again: again, push: push),
                node: view, asked: asked, opened: opened, unfolds: unfolds)
        } else if let trouble = shown?.trouble {
            PanelFailure(words: trouble, again: again).padding(Layout.margin)
        } else if shown?.isLoading == true {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
