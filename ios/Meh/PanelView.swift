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
    private enum CodingKeys: String, CodingKey { case thread, panel, at, asked, title, image, view }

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
                image: try c.decodeIfPresent(Data.self, forKey: .image),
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
            case .look(let first, let at, let asked):
                LookPages(
                    thread: panel.thread, opening: panel.id, first: first, at: at, asked: asked, buttons: buttons,
                    isDeep: $isDeep, close: close
                )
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
                    PanelImage(data: image, isAlone: true)
                } else if let view {
                    PanelContent(on: OnPanel(thread: thread, panel: "", at: "", from: nil), node: view)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private struct LookPages: View {
    private struct Pushed: Hashable {
        let depth: Int
        let at: String
    }

    let thread: String
    let opening: UUID
    let buttons: PanelButtons
    @Binding var isDeep: Bool
    let close: () -> Void
    @State private var panel: String
    @State private var start = ""
    @State private var stack: [Pushed]
    @State private var isLinked: Bool
    @State private var asked: String?
    @State private var unfolded: [Int: [String]] = [:]
    @Environment(Gateway.self) private var gateway

    init(
        thread: String, opening: UUID, first: String, at: String?, asked: String?, buttons: PanelButtons,
        isDeep: Binding<Bool>, close: @escaping () -> Void
    ) {
        self.thread = thread
        self.opening = opening
        self.buttons = buttons
        self.close = close
        _isDeep = isDeep
        _panel = State(initialValue: first)
        _stack = State(initialValue: at.map { [Pushed(depth: 1, at: $0)] } ?? [])
        _isLinked = State(initialValue: at != nil)
        _asked = State(initialValue: asked)
    }

    private var onScreen: Looks.OnScreen {
        let asked = stack.isEmpty ? asked : nil
        return Looks.OnScreen(
            thread: thread, panel: panel, at: stack.last?.at ?? start,
            unfolded: unfolded[stack.count] ?? [asked].compactMap { $0 }, asked: asked)
    }

    private var shown: PanelLook? { gateway.looks.look(panel, onScreen.at) }
    private var isUnder: Bool { stack.isEmpty && shown?.up != nil }

    var body: some View {
        NavigationStack(path: $stack) {
            page(at: start, depth: 0)
                .id([panel, start, asked ?? ""])
                .nativeStackRoot(depth: stack.count)
                .navigationDestination(for: Pushed.self) { one in
                    page(at: one.at, depth: one.depth).nativePushDestination()
                }
        }
        .overlay(alignment: .leading) {
            if isUnder { EdgeStrip().goesBack(back).padding(.top, Size.bar) }
        }
        .onChange(of: onScreen, initial: true) { _, now in gateway.looks.looks(at: now, in: opening) }
        .onChange(of: stack.isEmpty && !isUnder, initial: true) { _, isAtStart in isDeep = !isAtStart }
        .onChange(of: stack.count) { _, count in unfolded = unfolded.filter { $0.key <= count } }
        .onChange(of: gateway.looks.gone) { _, gone in
            if gone == panel { close() }
        }
        .onChange(of: shown?.up) { _, up in
            guard isLinked, let up else { return }
            isLinked = false
            start = up
        }
        .onChange(of: shown?.goesOnTo) { _, next in
            guard stack.isEmpty, let next else { return }
            asked = nil
            var still = Transaction()
            still.disablesAnimations = true
            withTransaction(still) { stack = [Pushed(depth: 1, at: next)] }
        }
        .onDisappear { gateway.looks.looksAway(from: opening) }
    }

    private func page(at: String, depth: Int) -> some View {
        LookPage(
            thread: thread, panel: panel, at: at, asked: depth == 0 ? asked : nil, isPushed: depth > 0,
            buttons: buttons, turn: turn, unfolds: { unfolded[depth] = $0 },
            again: { gateway.looks.looks(at: onScreen, in: opening, again: true) },
            push: { push($0, from: depth) }, back: back)
    }

    private func turn(to next: String) {
        guard next != panel else { return }
        Keyboard.dismiss()
        (start, asked, unfolded, panel) = ("", nil, [:], next)
    }

    private func push(_ next: String, from depth: Int) {
        guard depth == stack.count else { return }
        Keyboard.dismiss()
        if next == shown?.up { back() } else { stack.append(Pushed(depth: depth + 1, at: next)) }
    }

    private func back() {
        Keyboard.dismiss()
        if !stack.isEmpty {
            stack.removeLast()
        } else if let up = shown?.up {
            (start, unfolded) = (up, [:])
        }
    }
}

private struct LookPage: View {
    let thread: String
    let panel: String
    let at: String
    let asked: String?
    let isPushed: Bool
    let buttons: PanelButtons
    let turn: (String) -> Void
    let unfolds: ([String]) -> Void
    let again: () -> Void
    let push: (String) -> Void
    let back: () -> Void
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
                on: OnPanel(thread: thread, panel: panel, at: at, from: shown.from, again: again, push: push),
                node: view, asked: asked, unfolds: unfolds)
        } else if let trouble = shown?.trouble {
            VStack(alignment: .leading, spacing: 14) {
                FailedLine(words: trouble)
                PlainButton(words: "Try again", action: again)
            }
            .padding(Layout.margin)
        } else if shown?.isLoading == true {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
