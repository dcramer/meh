import SwiftUI

enum DialogWeight {
    case main, danger, subtleDanger, quietDanger, plain, quiet

    func ground(_ look: Look) -> Color {
        switch self {
        case .main: look.main
        case .danger: look.danger
        case .subtleDanger: look.failed.opacity(0.11)
        case .plain: look.button
        case .quiet, .quietDanger: .clear
        }
    }

    func ink(_ look: Look) -> Color {
        switch self {
        case .main: look.ink
        case .danger: look.onDanger
        case .subtleDanger, .quietDanger: look.failed
        case .plain: look.text
        case .quiet: look.quiet
        }
    }

    func groundWhenOff(_ look: Look) -> Color {
        switch self {
        case .main, .danger, .subtleDanger, .plain: look.button
        case .quiet, .quietDanger: .clear
        }
    }

    var font: Font.Weight {
        switch self {
        case .main, .danger: .semibold
        case .subtleDanger, .quietDanger: .medium
        case .plain, .quiet: .regular
        }
    }
}

struct DialogSheet<Content: View, Footer: View>: View {
    let title: String
    var subtitle = ""
    var badge = ""
    var isDanger = false
    var scrolls = true
    var isOnlyTitle = false
    var back: (() -> Void)?
    @ViewBuilder let content: Content
    @ViewBuilder let footer: Footer
    @State private var height: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            if isOnlyTitle {
                DialogScroll(inset: 0) { header }
            } else {
                header.measuredInDialog()
                if scrolls {
                    DialogScroll { VStack(alignment: .leading, spacing: 12) { content } }
                } else {
                    content
                }
            }
            footer
                .padding([.horizontal, .top], Layout.margin)
                .measuredInDialog()
        }
        .padding(.bottom, Layout.margin)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(look.pop.ignoresSafeArea())
        .onPreferenceChange(DialogHeight.self) { [$height] now in $height.wrappedValue = now }
        .presentationDetents(height > 0 ? [.height(height + Layout.margin)] : [.height(DialogLoading.height)])
        .presentationSizing(.form.fitted(horizontal: false, vertical: true))
        .presentationDragIndicator(.visible)
        .coversToasts()
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 12) {
            if let back {
                IconButton(icon: "chevron-left", name: "Back", action: back)
                    .padding(.leading, -IconButton.around)
            } else if !badge.isEmpty {
                Icon(name: badge, size: 18)
                    .foregroundStyle(isDanger ? look.failed : look.text)
                    .frame(width: 40, height: 40)
                    .background(
                        isDanger ? look.failed.opacity(0.14) : look.raise2,
                        in: RoundedRectangle(cornerRadius: Rounded.control))
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.dialogTitle)
                    .foregroundStyle(look.text)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                    .named("Dialog title")
                if !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, minHeight: back == nil && badge.isEmpty ? nil : 40, alignment: .leading)
        }
        .padding(.horizontal, Layout.margin)
        .padding(.top, 28)
        .padding(.bottom, 12)
    }
}

struct DialogScroll<Content: View>: View {
    var inset = Layout.margin
    @ViewBuilder let content: Content
    @State private var height: CGFloat = .infinity

    var body: some View {
        ScrollView {
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, inset)
                .measuredInDialog()
                .onGeometryChange(for: CGFloat.self, of: \.size.height) { height = $0 }
        }
        .frame(maxHeight: height)
        .scrollBounceBehavior(.basedOnSize)
        .scrollDismissesKeyboard(.interactively)
    }
}

struct DialogLoading: View {
    static let height: CGFloat = 160

    var body: some View {
        ProgressView().frame(maxWidth: .infinity).frame(height: Self.height)
    }
}

private struct DialogHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0

    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value += nextValue()
    }
}

extension View {
    func measuredInDialog() -> some View {
        background {
            GeometryReader { Color.clear.preference(key: DialogHeight.self, value: $0.size.height) }
        }
    }

    func fillsDialog() -> some View {
        preference(key: DialogHeight.self, value: 10_000)
    }
}

struct DialogText: View {
    let words: String
    @Environment(\.look) private var look

    var body: some View {
        Text(words)
            .font(.control)
            .foregroundStyle(look.quiet)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct DialogButtons<Apart: View, Buttons: View>: View {
    @ViewBuilder let apart: Apart
    @ViewBuilder let buttons: Buttons

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            apart
            SideBySide(spacing: 8) { buttons }
        }
    }
}

extension DialogButtons where Apart == EmptyView {
    init(@ViewBuilder buttons: () -> Buttons) {
        self.init(apart: { EmptyView() }, buttons: buttons)
    }
}

private struct Weighted: ViewModifier {
    let weight: DialogWeight
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    func body(content: Content) -> some View {
        content
            .foregroundStyle(isEnabled ? weight.ink(look) : look.faint)
            .background(
                isEnabled ? weight.ground(look) : weight.groundWhenOff(look),
                in: RoundedRectangle(cornerRadius: Rounded.control))
    }
}

extension View {
    func weighted(_ weight: DialogWeight) -> some View { modifier(Weighted(weight: weight)) }
}

struct DialogButton: View {
    let words: String
    let weight: DialogWeight
    var isWide = true
    let action: () -> Void

    var body: some View {
        Button(action: action) { DialogButtonLabel(words: words, weight: weight, isWide: isWide) }
            .buttonStyle(Press())
            .named(words)
    }
}

struct DialogButtonLabel: View {
    let words: String
    let weight: DialogWeight
    var isWide = true

    var body: some View {
        Text(words)
            .multilineTextAlignment(.center)
            .lineLimitIfUsual(2)
            .fixedSize(horizontal: false, vertical: true)
            .font(.sans(Size.control, weight.font))
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .frame(maxWidth: isWide ? .infinity : nil)
            .holdsText()
            .weighted(weight)
            .contentShape(Rectangle())
    }
}

struct ConfirmAction<Leading: View, Content: View>: View {
    let title: String
    let button: String
    var removes = false
    var isOnlyTitle = false
    let confirm: () -> Void
    @ViewBuilder let leading: Leading
    @ViewBuilder let content: Content
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        DialogSheet(title: title, badge: removes ? "trash" : "", isDanger: removes, isOnlyTitle: isOnlyTitle) {
            content
        } footer: {
            DialogButtons {
                leading
            } buttons: {
                DialogButton(words: "Cancel", weight: .plain) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                DialogButton(words: button, weight: removes ? .danger : .main) {
                    confirm()
                    dismiss()
                }
            }
        }
    }
}

extension ConfirmAction where Leading == EmptyView {
    init(title: String, button: String, removes: Bool = false, confirm: @escaping () -> Void, @ViewBuilder content: () -> Content) {
        self.init(title: title, button: button, removes: removes, confirm: confirm, leading: { EmptyView() }, content: content)
    }
}

extension ConfirmAction where Leading == EmptyView, Content == DialogText {
    init(title: String, button: String, says: String = "", removes: Bool = false, confirm: @escaping () -> Void) {
        self.init(
            title: title, button: button, removes: removes, isOnlyTitle: says.isEmpty, confirm: confirm,
            leading: { EmptyView() }, content: { DialogText(words: says) })
    }
}

struct DialogChoice {
    let words: String
    let act: () -> Void
}

struct ChooseAction: View {
    let title: String
    let says: String
    let choices: [DialogChoice]
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        DialogSheet(title: title) {
            DialogText(words: says)
            ForEach(choices, id: \.words) { choice in
                DialogButton(words: choice.words, weight: .plain) {
                    choice.act()
                    dismiss()
                }
            }
        } footer: {
            DialogButtons {
                DialogButton(words: "Cancel", weight: .plain) { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
    }
}

struct RemoveDeviceDialog: View {
    let device: String?
    let remove: () -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        let its = gateway.devices.first { $0.id == device }
        ConfirmAction(
            title: "Remove \(its?.name ?? "this device")?", button: "Remove device", removes: true, confirm: remove
        ) {
            if let removal = its?.removal {
                DialogText(words: removal.says)
                if !removal.commands.isEmpty {
                    Text(removal.commands.joined(separator: "\n"))
                        .font(.code)
                        .foregroundStyle(look.text)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }
}

struct NameDialog: View {
    let title: String
    let action: String
    let label: String
    let change: (String) -> Void
    @State private var typed: String
    @Environment(\.dismiss) private var dismiss

    init(title: String, action: String, label: String, initial: String = "", change: @escaping (String) -> Void) {
        (self.title, self.action, self.label, self.change) = (title, action, label, change)
        _typed = State(initialValue: initial)
    }

    var body: some View {
        ConfirmAction(title: title, button: action, confirm: save) {
            Field(words: label, text: $typed, prompt: label, startsFocused: true)
                .submitLabel(.done)
                .onSubmit {
                    save()
                    dismiss()
                }
        }
    }

    private func save() {
        let name = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { change(name) }
    }
}
