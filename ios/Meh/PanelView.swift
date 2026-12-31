import SwiftUI

enum PanelPage: Hashable, Sendable {
    case all
    case subthreads
    case artifacts
    case screen(ScreenRef, title: String)
    case thing(Thing)
    case artifact(id: String, name: String)
    case look(Int)

    struct Thing: Hashable, Sendable {
        let at: String
        let title: String
        let about: String
    }

    fileprivate var isAStep: Bool {
        if case .look = self { true } else { false }
    }
}

struct OpenPanel: Equatable, Sendable {
    let thread: String
    private var others: [PanelPage]
    var looking: Looking?
    var typed = "" {
        didSet { if typed != oldValue { atLeast = 0 } }
    }
    var atLeast = 0
    var showsArchived = false

    init(thread: String, page: PanelPage? = nil, looking: Looking? = nil) {
        (self.thread, others, self.looking) = (thread, page.map { [$0] } ?? [], looking)
    }

    var path: [PanelPage] {
        get { others + (looking?.steps ?? []).map { .look($0.number) } }
        set {
            others = newValue.filter { !$0.isAStep }
            let steps = newValue.count - others.count
            if steps == 0 { looking = nil } else { looking?.keeps(first: steps) }
        }
    }

    var words: String { typed.trimmingCharacters(in: .whitespacesAndNewlines) }

    var onScreen: Looks.OnScreen {
        if let looking { return .look(Looks.Asked(looking: looking)) }
        return switch path.last {
        case .all: .list(thread: thread, words: words, atLeast: atLeast, subthreads: false)
        case .subthreads: .list(thread: thread, words: words, atLeast: 0, subthreads: true)
        case .screen: .screen
        case .thing(let thing): .thing(thread: thread, at: thing.at)
        case .artifact: .screen
        case .artifacts, .look, nil: .list(thread: thread, words: nil, atLeast: 0, subthreads: false)
        }
    }

    func isAtAList(of thread: String) -> Bool {
        guard thread == self.thread, looking == nil else { return false }
        return switch others.last {
        case .all, .subthreads, .artifacts, nil: true
        case .screen, .thing, .artifact, .look: false
        }
    }

    func opening(_ next: OpenPanel) -> OpenPanel {
        guard isAtAList(of: next.thread) else { return next }
        var its = self
        its.others += next.others
        its.looking = next.looking
        return its
    }

    mutating func back() {
        if !path.isEmpty { path.removeLast() }
    }
}

extension OpenPanel: Decodable {
    private enum CodingKeys: String, CodingKey { case thread, panel, at, asked, thing, artifact, name, title, about }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let thread = try c.decode(String.self, forKey: .thread)
        if let artifact = try c.decodeIfPresent(String.self, forKey: .artifact) {
            let name = try c.decodeIfPresent(String.self, forKey: .name) ?? "Artifact"
            self.init(thread: thread, page: .artifact(id: artifact, name: name))
            return
        }
        if let thing = try c.decodeIfPresent(String.self, forKey: .thing) {
            let title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
            let about = try c.decodeIfPresent(String.self, forKey: .about) ?? ""
            self.init(thread: thread, page: .thing(PanelPage.Thing(at: thing, title: title, about: about)))
            return
        }
        let panel = try c.decode(String.self, forKey: .panel)
        if panel == "screen" {
            self.init(thread: thread, page: .screen(try c.decode(ScreenRef.self, forKey: .at), title: ""))
            return
        }
        let first = LookStep(
            at: try c.decodeIfPresent(String.self, forKey: .at) ?? "",
            asked: try c.decodeIfPresent(String.self, forKey: .asked))
        self.init(thread: thread, looking: Looking(on: Where(thread: thread, panel: panel), first: first))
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
                titles
                Spacer(minLength: 8)
                buttons
            }
            .padding(.leading, back == nil ? Layout.margin : Layout.margin - IconButton.around)
            .padding(.trailing, Layout.margin - IconButton.around)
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
            IconButton(
                icon: isWide ? "minimize-2" : "maximize-2",
                name: isWide ? "Split" : "Expand"
            ) { isWide.toggle() }
        }
        if !hasSideButtons { IconButton(icon: "x", name: "Close panel", action: close) }
    }
}

struct PanelPane: View {
    @Binding var open: OpenPanel
    let canExpand: Bool
    let isModal: Bool
    @Binding var isWide: Bool
    let showMessage: () -> Void
    let openThread: (String) -> Void
    let openProject: (String) -> Void
    let close: () -> Void
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    var body: some View {
        ZStack(alignment: .top) {
            PanelPages(
                open: $open, buttons: PanelButtons(canExpand: canExpand, isWide: $isWide, close: close),
                showMessage: showMessage, openThread: openThread, openProject: openProject
            )
            .id(open.thread)
            if isModal {
                ToastOverlay(alignment: .top, topInset: scale.holds(Size.bar) + 8)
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
    let openThread: (String) -> Void
    let openProject: (String) -> Void
    @State private var pages = UUID()
    @Environment(Gateway.self) private var gateway

    var body: some View {
        NavigationStack(path: $open.path) {
            OverviewPage(open: $open, buttons: buttons, openThread: openThread, openProject: openProject)
                .nativeStackRoot(depth: open.path.count)
                .navigationDestination(for: PanelPage.self) { page in
                    destination(page).nativePushDestination()
                }
        }
        .modifier(FollowsLooks(looking: $open.looking, onScreen: open.onScreen, pages: pages) { open.path = [] })
    }

    @ViewBuilder
    private func destination(_ page: PanelPage) -> some View {
        switch page {
        case .all:
            AllThingsPage(open: $open, buttons: buttons, back: back)
        case .subthreads:
            AllSubthreadsPage(open: $open, buttons: buttons, back: back, openThread: openThread)
        case .artifacts:
            AllArtifactsPage(open: $open, buttons: buttons, back: back)
        case .screen(let screen, let title):
            LivePane(thread: open.thread, screen: screen, name: title, showMessage: showMessage, back: back) { buttons }
                .id(screen)
        case .thing(let thing):
            ThingPage(thread: open.thread, thing: thing, buttons: buttons, back: back, again: again)
        case .artifact(let id, let name):
            ArtifactPage(thread: open.thread, artifactId: id, initialName: name, buttons: buttons, back: back)
                .id(id)
        case .look(let number):
            LookPage(looking: $open.looking, number: number, buttons: buttons, again: again, back: back, open: openThread)
                .id(number)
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
    @Binding var looking: Looking?
    let number: Int
    let buttons: PanelButtons
    let again: () -> Void
    let back: () -> Void
    let open: (String) -> Void
    @State private var opensFirst = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        LooksAt(looking: $looking, number: number, again: again, open: open) { step, shown, on in
            let title = shown?.title ?? looking?.name ?? ""
            PanelHeader(title: title, subtitle: subtitle(of: shown), back: back) {
                if let sum = shown?.sum { Counts(of: sum.counts).font(.mono(Size.note)).padding(.trailing, 4) }
                if let path = shown?.saves {
                    IconButton(icon: "download", name: "Save \(title)") { gateway.tell(on.place.asks("save_file", ["path": path])) }
                }
                buttons
            }
            if let search = shown?.search {
                let words = step.typed.trimmingCharacters(in: .whitespacesAndNewlines)
                let canOpenFirst = opensFirst && !words.isEmpty && search.typed == step.typed
                FilterField(words: search.label, typed: finds(step))
                    .submitLabel(.go)
                    .onSubmit { opensFirst = !words.isEmpty }
                    .padding([.horizontal, .top], Layout.margin)
                    .onChange(of: canOpenFirst) { _, canOpen in
                        guard canOpen else { return }
                        opensFirst = false
                        if let first = shown?.first { on.push(first) }
                    }
            }
        }
        .background(look.ink)
    }

    private func subtitle(of shown: PanelLook?) -> String? {
        let its = shown?.subtitle ?? ""
        return its.isEmpty ? shown?.sum?.says : its
    }

    private func finds(_ step: LookStep) -> Binding<String> {
        Binding(get: { step.typed }) { typed in
            opensFirst = false
            looking?.changes(number) { $0.typed = typed }
        }
    }
}
