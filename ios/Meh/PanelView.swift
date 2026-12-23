import SwiftUI

enum PanelPage: Hashable, Sendable {
    case all
    case screen(ScreenRef, title: String)
    case thing(Thing)
    case look(Look)

    struct Thing: Hashable, Sendable {
        let at: String
        let title: String
        let about: String
    }

    struct Look: Hashable, Sendable {
        var depth = 0
        let panel: String
        var name = ""
        var at = ""
        var asked: String?
    }
}

struct OpenPanel: Equatable, Sendable {
    let thread: String
    var path: [PanelPage] = [] {
        didSet {
            unfolded = unfolded.filter { path.contains(.look($0.key)) }
            finds = finds.filter { path.contains(.look($0.key)) }
        }
    }
    var typed = "" {
        didSet { if typed != oldValue { atLeast = 0 } }
    }
    var atLeast = 0
    var unfolded: [PanelPage.Look: [String]] = [:]
    var finds: [PanelPage.Look: String] = [:]

    var look: PanelPage.Look? {
        if case .look(let look) = path.last { look } else { nil }
    }

    var words: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

    var onScreen: Looks.OnScreen {
        switch path.last {
        case nil: .list(thread: thread, words: nil, atLeast: 0)
        case .all: .list(thread: thread, words: words, atLeast: atLeast)
        case .screen: .screen
        case .thing(let thing): .thing(thread: thread, at: thing.at)
        case .look(let look):
            .look(
                Looks.Asked(
                    thread: thread, panel: look.panel, at: look.at,
                    unfolded: unfolded[look] ?? [look.asked].compactMap { $0 }, asked: look.asked, typed: finds[look] ?? "",
                    kept: kept))
        }
    }

    private var kept: Set<String> {
        let looks = path.compactMap { page in
            if case .look(let look) = page { look } else { nil }
        }
        return Set(looks.flatMap { [$0.at, $0.asked].compactMap { $0 } } + unfolded.values.flatMap { $0 })
    }

    mutating func back() {
        if !path.isEmpty { path.removeLast() }
    }

    mutating func push(_ next: String, from look: PanelPage.Look) {
        guard path.last == .look(look) else { return }
        if case .look(let before) = path.dropLast().last, (before.panel, before.at) == (look.panel, next) { return back() }
        path.append(.look(PanelPage.Look(depth: path.count, panel: look.panel, name: look.name, at: next)))
    }

    mutating func goesOn(to next: String) {
        guard var look, look.asked == next else { return }
        look.asked = nil
        path = path.dropLast() + [
            .look(look), .look(PanelPage.Look(depth: path.count, panel: look.panel, name: look.name, at: next)),
        ]
    }
}

struct PanelOpened: Decodable, Equatable, Sendable {
    let thread: String
    let page: PanelPage

    private enum CodingKeys: String, CodingKey { case thread, panel, at, asked, thing, title, about }

    init(thread: String, page: PanelPage) {
        (self.thread, self.page) = (thread, page)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        thread = try c.decode(String.self, forKey: .thread)
        if let thing = try c.decodeIfPresent(String.self, forKey: .thing) {
            let title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
            let about = try c.decodeIfPresent(String.self, forKey: .about) ?? ""
            page = .thing(PanelPage.Thing(at: thing, title: title, about: about))
            return
        }
        let panel = try c.decode(String.self, forKey: .panel)
        page = panel == "screen"
            ? .screen(try c.decode(ScreenRef.self, forKey: .at), title: "")
            : .look(
                PanelPage.Look(
                    panel: panel, at: try c.decodeIfPresent(String.self, forKey: .at) ?? "",
                    asked: try c.decodeIfPresent(String.self, forKey: .asked)))
    }
}

struct PanelHeader<Buttons: View>: View {
    let title: String
    var subtitle: String?
    var back: (() -> Void)?
    @ViewBuilder let buttons: Buttons
    @Environment(\.look) private var look
    @Environment(\.hasSideButtons) private var hasSideButtons

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                if let back { IconButton(icon: "chevron-left", name: hasSideButtons ? "Up" : "Back", action: back) }
                titles.padding(.leading, back == nil ? 8 : 0)
                Spacer(minLength: 8)
                buttons
            }
            .padding(.horizontal, 10)
            .onTopLine(height: hasSideButtons ? 42 : Size.bar)
            if !hasSideButtons { Rectangle().fill(look.line).frame(height: 1) }
        }
    }

    private var titles: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
                .font(.heading)
                .foregroundStyle(look.text)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
                .named("Panel title")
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

struct PanelButtons: View {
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
    @Binding var open: OpenPanel
    let canExpand: Bool
    let coversThread: Bool
    @Binding var isWide: Bool
    let showMessage: () -> Void
    let close: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            PanelPages(
                open: $open, buttons: PanelButtons(canExpand: canExpand, isWide: $isWide, close: close),
                showMessage: showMessage
            )
            .id(open.thread)
            if coversThread {
                VStack(spacing: 0) { ThreadNews() }
                    .padding(.bottom, 6)
            }
        }
        .background(look.ink)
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

private struct PanelPages: View {
    @Binding var open: OpenPanel
    let buttons: PanelButtons
    let showMessage: () -> Void
    @State private var pages = UUID()
    @Environment(Gateway.self) private var gateway

    private var goesOnTo: String? {
        open.look.flatMap { gateway.looks.look($0.panel, $0.at)?.goesOnTo }
    }

    var body: some View {
        NavigationStack(path: $open.path) {
            OverviewPage(open: $open, buttons: buttons)
                .nativeStackRoot(depth: open.path.count)
                .navigationDestination(for: PanelPage.self) { page in
                    destination(page).nativePushDestination()
                }
        }
        .onChange(of: open.onScreen, initial: true) { _, now in gateway.looks.shows(now, in: pages) }
        .onChange(of: gateway.looks.gone) { _, gone in
            if let gone, gone == open.look?.panel { open.path = [] }
        }
        .onChange(of: goesOnTo, initial: true) { _, next in
            guard let next else { return }
            withoutMoving { open.goesOn(to: next) }
        }
        .onDisappear { gateway.looks.leaves(pages) }
    }

    @ViewBuilder
    private func destination(_ page: PanelPage) -> some View {
        switch page {
        case .all:
            AllThingsPage(open: $open, buttons: buttons, back: back)
        case .screen(let screen, let title):
            LivePane(thread: open.thread, screen: screen, name: title, showMessage: showMessage, back: back) { buttons }
                .id(screen)
        case .thing(let thing):
            ThingPage(thread: open.thread, thing: thing, buttons: buttons, back: back, again: again)
        case .look(let look):
            LookPage(
                thread: open.thread, look: look, opened: open.unfolded[look],
                find: Binding(get: { open.finds[look] ?? "" }, set: { open.finds[look] = $0 }), buttons: buttons,
                unfolds: { open.unfolded[look] = $0 }, again: again,
                push: {
                    Keyboard.dismiss()
                    open.push($0, from: look)
                }, back: back)
        }
    }

    private func again() {
        gateway.looks.shows(open.onScreen, in: pages, again: true)
    }

    private func back() {
        Keyboard.dismiss()
        open.back()
    }
}

@MainActor
func withoutMoving(_ change: () -> Void) {
    var still = Transaction()
    still.disablesAnimations = true
    withTransaction(still, change)
}

private struct LookPage: View {
    let thread: String
    let look: PanelPage.Look
    let opened: [String]?
    @Binding var find: String
    let buttons: PanelButtons
    let unfolds: ([String]) -> Void
    let again: () -> Void
    let push: (String) -> Void
    let back: () -> Void
    @State private var question: PanelQuestion?
    @State private var typed = ""
    @State private var opensFirst = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var colours

    private var shown: PanelLook? { gateway.looks.look(look.panel, look.at) }
    private var title: String { shown?.title ?? look.name }
    private var subtitle: String? {
        let its = shown?.subtitle ?? ""
        return its.isEmpty ? shown?.sum?.says : its
    }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader(title: title, subtitle: subtitle, back: back) {
                if let sum = shown?.sum { Counts(of: [sum.counts]).font(.mono(Size.note)).padding(.trailing, 4) }
                if let path = shown?.saves {
                    IconButton(icon: "download", name: "Save \(title)") {
                        gateway.tell(["ask": "save_file", "thread": thread, "path": path])
                    }
                }
                buttons
            }
            if let search = shown?.search {
                FilterField(words: search.label, typed: $find)
                    .submitLabel(.go)
                    .onSubmit { opensFirst = hasWords }
                    .padding([.horizontal, .top], Layout.margin)
            }
            content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .background(colours.ink)
        .onChange(of: find) { opensFirst = false }
        .onChange(of: canOpenFirst) { _, canOpen in
            guard canOpen else { return }
            opensFirst = false
            if let first = shown?.first { push(first) }
        }
        .modifier(AsksPanelQuestion(question: $question, typed: $typed))
    }

    private var hasWords: Bool { !find.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var canOpenFirst: Bool { opensFirst && hasWords && shown?.search?.typed == find }

    private func open(_ next: String) {
        opensFirst = false
        push(next)
    }

    private func ask(_ asked: PanelQuestion) {
        (typed, question) = (asked.button.ask?.initial ?? "", asked)
    }

    @ViewBuilder
    private var content: some View {
        if let shown, let view = shown.view {
            PanelContent(
                on: OnPanel(
                    thread: thread, panel: look.panel, at: look.at, from: shown.from, asks: ask, again: again, push: open),
                node: view, asked: look.asked, opened: opened, unfolds: unfolds
            )
            .id(shown.search?.typed)
        } else if let trouble = shown?.trouble {
            PanelFailure(words: trouble, again: again).padding(Layout.margin)
        } else if shown?.isLoading == true {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}
