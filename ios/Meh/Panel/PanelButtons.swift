import SwiftUI
import UIKit

struct PanelButtonsView: View {
    private struct Run {
        var buttons: [PanelButton]
        let field: PanelButton.Ask?
    }

    let on: OnPanel
    let buttons: [PanelButton]
    var isWide = false

    private var runs: [Run] {
        buttons.reduce(into: []) { runs, button in
            if button.ask == nil, let last = runs.last, last.field == nil {
                runs[runs.count - 1].buttons.append(button)
            } else {
                runs.append(Run(buttons: [button], field: button.ask))
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: isWide ? 8 : 10) {
            ForEach(Array(runs.enumerated()), id: \.offset) { _, run in
                if let field = run.field {
                    FieldWithButton(on: on, button: run.buttons[0], field: field).id(field.initial)
                } else if isWide {
                    ForEach(Array(run.buttons.enumerated()), id: \.offset) { _, button in
                        PanelButtonView(on: on, button: button, place: .column)
                    }
                } else {
                    Wrapping(gap: 10) {
                        ForEach(Array(run.buttons.enumerated()), id: \.offset) { _, button in
                            PanelButtonView(on: on, button: button)
                        }
                    }
                }
            }
        }
    }
}

private struct FieldWithButton: View {
    let on: OnPanel
    let button: PanelButton
    let field: PanelButton.Ask
    @State private var typed: String
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway

    init(on: OnPanel, button: PanelButton, field: PanelButton.Ask) {
        (self.on, self.button, self.field) = (on, button, field)
        _typed = State(initialValue: field.initial)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                FilterField(words: field.label, typed: $typed)
                    .submitLabel(.go)
                    .onSubmit {
                        if !on.waits, gateway.looks.clicking != on.place {
                            submit()
                        }
                    }
                    .onChange(of: typed) { trouble = nil }
                    .named(field.label)
                PanelButtonView(on: on, button: button, typed: typed, taken: taken, failed: failed).fixedSize()
            }
            if let trouble {
                FailedLine(words: trouble).named("Field trouble")
            }
        }
    }

    private func submit() {
        trouble = nil
        button.press(on, typed: typed, through: gateway, taken: taken, failed: failed)
    }

    private func taken() {
        trouble = nil
        Keyboard.dismiss()
        typed = field.initial
    }

    private func failed(_ why: String) {
        trouble = why
    }
}

private extension PanelButton {
    var weight: DialogWeight {
        switch (danger, primary, quiet) {
        case (true, true, _): .danger
        case (true, false, true): .quietDanger
        case (true, false, false): .subtleDanger
        case (false, true, _): .main
        case (false, false, true): .quiet
        case (false, false, false): .plain
        }
    }

    @MainActor func press(
        _ on: OnPanel,
        typed: String?,
        through gateway: Gateway,
        taken: @escaping @MainActor () -> Void,
        failed: (@MainActor (String) -> Void)? = nil
    ) {
        guard let action, typed?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != true else { return }
        let click = on.click(action, typed: typed)
        if let confirm {
            on.asks(PanelQuestion(words: confirm, button: label, danger: danger, click: click, taken: taken, failed: failed))
        } else {
            click.goes(through: gateway, taken: taken, failed: failed)
        }
    }
}

struct PanelButtonView: View {
    enum Place { case beside, column, footer, menu }

    let on: OnPanel
    let button: PanelButton
    var place = Place.beside
    var typed: String?
    var taken: @MainActor () -> Void = {}
    var failed: (@MainActor (String) -> Void)? = nil
    @Environment(Gateway.self) private var gateway
    @Environment(\.openURL) private var openURL

    private var isLocal: Bool { button.link != nil || button.copy != nil || button.prompt != nil || button.destination != nil || button.signIn != nil }

    var body: some View {
        drawn
            .disabled(!isLocal && gateway.looks.clicking == on.place)
            .allowsHitTesting(isLocal || !on.waits)
            .sheet(item: signInPage) { sheet in
                if case .page(let url) = sheet { SignInPage(url: url, done: gateway.stopSignIn).coversToasts() }
            }
    }

    private var signInPage: Binding<SignInSheet?> {
        Binding {
            guard button.signIn != nil, case .page = gateway.signInSheet else { return nil }
            return gateway.signInSheet
        } set: {
            gateway.signInSheet = $0
        }
    }

    @ViewBuilder
    private var drawn: some View {
        switch place {
        case .footer: DialogButton(words: button.label, weight: button.weight == .quietDanger ? .subtleDanger : button.weight, action: press)
        case .menu: Button(button.label, role: button.danger ? .destructive : nil, action: press).named(button.label)
        case .beside, .column:
            if let icon = button.icon {
                IconButton(icon: icon, name: button.label, action: press)
            } else {
                worded(isWide: place == .column)
            }
        }
    }

    private func worded(isWide: Bool) -> some View {
        Button(action: press) {
            Text(button.label)
                .multilineTextAlignment(.center)
                .lineLimitIfUsual()
                .font(.sans(Size.control, fontWeight(isWide: isWide)))
                .padding(.horizontal, 14)
                .frame(maxWidth: isWide ? .infinity : nil)
                .holdsText()
                .weighted(button.weight)
        }
        .buttonStyle(Press())
        .named(button.label)
    }

    private func fontWeight(isWide: Bool) -> Font.Weight {
        if button.primary { return isWide ? .semibold : .medium }
        return button.danger ? .medium : .regular
    }

    private func press() {
        if let link = button.link {
            if let url = URL(string: link) { openURL(url) }
        } else if let copy = button.copy {
            UIPasteboard.general.string = copy
            gateway.toast(.done, "Copied")
        } else if let prompt = button.prompt {
            gateway.openPrompt(text: prompt.text, source: prompt.source)
        } else if let destination = button.destination {
            on.navigate(destination)
        } else if let signIn = button.signIn {
            gateway.signIn(signIn)
        } else {
            button.press(on, typed: typed, through: gateway, taken: taken, failed: failed)
        }
    }
}

struct PanelFooterView: View {
    let on: OnPanel
    let footer: PanelFooter

    private var isApartBelow: Bool { footer.buttons.count > 1 }

    var body: some View {
        VStack(spacing: 8) {
            SideBySide(spacing: 8) {
                if !footer.more.isEmpty { more }
                if !isApartBelow { apart }
                ForEach(Array(footer.buttons.enumerated()), id: \.offset) { _, button in
                    PanelButtonView(on: on, button: button, place: .footer)
                }
            }
            if isApartBelow { apart }
        }
        .padding([.horizontal, .top], Layout.margin)
        .measuredInDialog()
    }

    private var more: some View {
        Menu {
            ForEach(Array(footer.more.enumerated()), id: \.offset) { _, button in
                PanelButtonView(on: on, button: button, place: .menu)
            }
        } label: {
            DialogButtonLabel(words: "More…", weight: .quiet, isWide: false)
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(Press())
        .named("More…")
    }

    @ViewBuilder
    private var apart: some View {
        if let apart = footer.apart { PanelButtonView(on: on, button: apart, place: .footer) }
    }
}

struct AsksPanelQuestion: ViewModifier {
    @Binding var question: PanelQuestion?
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        content.sheet(item: $question) { asked in
            ConfirmAction(title: asked.words, button: asked.button, removes: asked.danger) {
                asked.click.goes(through: gateway, taken: asked.taken, failed: asked.failed)
            }
        }
    }
}

struct Wrapping: SwiftUI.Layout {
    let gap: CGFloat
    var between: CGFloat?
    var isAtTheEnd = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let all = places(subviews, within: proposal.width ?? .infinity)
        return CGSize(width: all.map(\.maxX).max() ?? 0, height: all.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let all = places(subviews, within: bounds.width)
        for (view, its) in zip(subviews, all) {
            let ends = all.filter { $0.minY == its.minY }.map(\.maxX).max() ?? 0
            let left = isAtTheEnd ? bounds.width - ends : 0
            view.place(at: CGPoint(x: bounds.minX + left + its.minX, y: bounds.minY + its.minY), proposal: .init(its.size))
        }
    }

    private func places(_ subviews: Subviews, within width: CGFloat) -> [CGRect] {
        var (x, y, tallest) = (CGFloat.zero, CGFloat.zero, CGFloat.zero)
        return subviews.map { view in
            let ideal = view.sizeThatFits(.unspecified)
            let size = ideal.width > width ? view.sizeThatFits(.init(width: width, height: nil)) : ideal
            if x > 0, x + size.width > width { (x, y, tallest) = (0, y + tallest + (between ?? gap), 0) }
            defer { (x, tallest) = (x + size.width + gap, max(tallest, size.height)) }
            return CGRect(origin: CGPoint(x: x, y: y), size: size)
        }
    }
}
