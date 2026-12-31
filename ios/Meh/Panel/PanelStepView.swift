import SwiftUI

struct FollowsLooks: ViewModifier {
    @Binding var looking: Looking?
    let onScreen: Looks.OnScreen?
    let pages: UUID
    let leave: () -> Void
    @Environment(Gateway.self) private var gateway

    private var shown: PanelLook? { looking.flatMap { gateway.looks.look($0.now.number) } }

    func body(content: Content) -> some View {
        content
            .onChange(of: onScreen, initial: true) { _, now in
                if let now { gateway.looks.shows(now, in: pages) } else { gateway.looks.leaves(pages) }
            }
            .onChange(of: gateway.looks.old) { _, old in
                guard let old, old.on == looking?.currentPlace else { return }
                gateway.looks.old = nil
                withoutMoving { if old.isGone { leave() } else { looking?.startsOver() } }
            }
            .onChange(of: shown?.since) { _, since in
                if let since, looking?.currentPlace == looking?.on { looking?.since = since }
            }
            .onChange(of: shown?.goesOnTo, initial: true) { _, next in
                guard let next else { return }
                withoutMoving { looking?.goesOn(to: next) }
            }
            .onDisappear { gateway.looks.leaves(pages) }
    }
}

struct LooksAt<Above: View>: View {
    private struct Drawn: Equatable {
        let step: LookStep
        let look: PanelLook?
        let at: String?

        var waits: Bool { look.map { $0.waits || $0.at != step.at } ?? false }
    }

    @Binding var looking: Looking?
    let number: Int
    let again: () -> Void
    var refresh: (@Sendable () async -> Void)? = nil
    let open: (String) -> Void
    var inset: CGFloat = 0
    var isDialog = false
    @ViewBuilder let above: (LookStep, PanelLook?, OnPanel) -> Above
    @State private var last: Drawn?
    @State private var menu = PickMenu()
    @State private var question: PanelQuestion?
    @Environment(Gateway.self) private var gateway
    @Environment(\.isCovered) private var isCovered
    @Environment(\.scenePhase) private var phase

    private var isOnTop: Bool { looking?.now.number == number && !isCovered }

    private var drawn: Drawn? {
        guard let step = looking?.step(number) else { return last }
        let look = gateway.looks.look(number) ?? last?.look
        return Drawn(step: step, look: look, at: look?.waits == true ? last?.at : look?.at)
    }

    var body: some View {
        ZStack {
            if let drawn {
                let on = onPanel(drawn)
                let isHtml = drawn.look?.html == true
                VStack(spacing: 0) {
                    above(drawn.step, drawn.look, on)
                    if let trail = drawn.look?.trail, !trail.isEmpty {
                        PanelTrailBar(trail: trail, on: on)
                            .padding(.horizontal, max(inset, Layout.margin))
                            .frame(maxWidth: inset > 0 ? Layout.form : .infinity, alignment: .leading)
                            .measuredInDialog()
                    }
                    content(drawn, on)
                        .frame(maxWidth: .infinity, maxHeight: isDialog && !isHtml ? nil : .infinity, alignment: .topLeading)
                        .opacity(drawn.look?.isOld == true ? 0.5 : 1)
                        .follows(drawn.look?.isOld == true, Motion.quick)
                        .padding(.horizontal, isHtml ? 0 : max(inset - Layout.margin, 0))
                        .frame(maxWidth: inset > 0 && !isHtml ? Layout.form : nil)
                    if isDialog, let footer = drawn.look?.footer { PanelFooterView(on: on, footer: footer) }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: isDialog ? .top : .center)
        .accessibilityHidden(menu.pick != nil)
        .overlay { OpenPick(menu: menu, veilReach: isDialog ? 1000 : 0) }
        .modifier(AsksPanelQuestion(question: $question))
        .modifier(ConfirmsHtmlAction(isOnTop: isOnTop))
        .onChange(of: gateway.html.navigation) { _, navigation in
            if let navigation { follow(navigation.target) }
        }
        .onChange(of: drawn, initial: true) { last = $1 }
        .onDisappear(perform: menu.close)
    }

    private func follow(_ target: HtmlPageController.Navigation.Target) {
        switch target {
        case .thread(let thread):
            if isOnTop { open(thread) }
        case .step(let from, let at, let replaces):
            guard from == number, let step = looking?.now, step.number == number else { return }
            withoutMoving {
                if replaces { looking?.picks(at, from: step) } else { looking?.push(at, from: step) }
                if let next = looking?.now { gateway.looks.stays(from: number, to: next.number) }
            }
        }
    }

    private func onPanel(_ drawn: Drawn) -> OnPanel {
        let (step, look) = (drawn.step, drawn.look)
        let place = looking?.place(for: step) ?? Where([:])
        return OnPanel(
            place: place, at: step.at, from: look?.from, menu: menu, waits: drawn.waits,
            hasFailed: look?.trouble != nil, asks: { question = $0 }, again: again,
            pick: { next in
                if LookStep.plain(next) == step.at { return again() }
                looking?.picks(next, from: step)
            },
            push: { next in
                Keyboard.dismiss()
                looking?.push(next, from: step)
            },
            navigate: { raw in
                Keyboard.dismiss()
                guard let parsed = parseDestination(raw) else { return }
                looking?.pushDestination(page: parsed.page, at: parsed.at, from: step, fromTitle: look?.title)
            },
            open: open)
    }

    @ViewBuilder
    private func dialogContent(_ drawn: Drawn, _ on: OnPanel) -> some View {
        if let look = drawn.look, let view = look.view {
            PanelNodeView(on: on, node: view).id(drawn.at)
        }
        if let trouble = drawn.look?.trouble {
            PanelFailure(words: trouble, again: again).padding(.top, drawn.look?.view == nil ? 0 : Layout.margin)
        } else if drawn.look?.view == nil, drawn.look?.isLoading != false {
            DialogLoading()
        }
    }

    @ViewBuilder
    private func content(_ drawn: Drawn, _ on: OnPanel) -> some View {
        if isDialog, drawn.look?.html != true {
            DialogScroll { dialogContent(drawn, on) }
        } else if drawn.look?.html == true {
            HtmlPage(html: gateway.html, isSeen: isOnTop && phase.isInFront).fillsDialog()
        } else if let look = drawn.look, let trouble = look.trouble {
            VStack(alignment: .leading, spacing: 0) {
                if let view = look.view { PanelNodeView(on: on, node: view).padding([.horizontal, .top], Layout.margin) }
                PanelFailure(words: trouble, again: again).padding(Layout.margin)
            }
        } else if let look = drawn.look, let view = look.view {
            PanelContent(on: on, node: view, step: drawn.step, refresh: refresh) { all in
                looking?.changes(number) { $0.unfolded = all }
            }
            .id([look.search?.typed, drawn.at])
        } else if drawn.look?.isLoading == true {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

private func parseDestination(_ raw: String) -> (page: String?, at: String)? {
    guard let data = raw.data(using: .utf8),
        let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    else {
        return nil
    }
    let page = object["page"] as? String
    let atValue = object["at"]
    let at: String
    if let atValue, !(atValue is NSNull) {
        if let serialized = try? JSONSerialization.data(withJSONObject: atValue, options: [.fragmentsAllowed]),
            let text = String(data: serialized, encoding: .utf8)
        {
            at = LookStep.plain(text)
        } else {
            at = ""
        }
    } else {
        at = ""
    }
    return (page, at)
}

private struct PanelTrailBar: View {
    let trail: [PanelLook.TrailStep]
    let on: OnPanel
    @Environment(\.look) private var look

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 4) {
                ForEach(Array(trail.enumerated()), id: \.offset) { index, step in
                    if index > 0 {
                        Text("/")
                            .font(.code)
                            .foregroundStyle(look.quiet)
                    }
                    let isLast = index == trail.count - 1
                    if !isLast, let open = step.open {
                        Button {
                            on.push(open)
                        } label: {
                            Text(step.label)
                                .font(.code)
                                .foregroundStyle(look.quiet)
                                .lineLimit(1)
                        }
                        .buttonStyle(Press(whenOff: 0.5))
                        .disabled(on.waits)
                        .named(step.label)
                    } else {
                        Text(step.label)
                            .font(.code)
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                    }
                }
            }
            .padding(.vertical, 6)
        }
    }
}
