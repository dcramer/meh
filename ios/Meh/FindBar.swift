import SwiftUI

struct Finding: Equatable, Sendable {
    let says: String
    let canStep: Bool
    let note: String?

    init(_ said: [String: Any]) {
        says = said["says"] as? String ?? ""
        canStep = said["can_step"] as? Bool ?? false
        note = said["note"] as? String
    }
}

struct FindBar: View {
    let thread: String
    @State private var words = ""
    @Environment(Gateway.self) private var gateway
    @Environment(\.showSidebar) private var showSidebar
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var finding: Finding? { gateway.finding }
    private var canStep: Bool { finding?.canStep == true }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let note = finding?.note {
                Text(note)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14)
                    .named("Find note")
            }
            if !words.isBlank {
                Button(action: searchThreads) {
                    HStack(spacing: 8) {
                        Icon(name: "search")
                        Text("All threads").font(.control)
                    }
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 14)
                    .holdsText()
                    .contentShape(Rectangle())
                }
                .buttonStyle(Press())
                .named("All threads")
            }
            HStack(spacing: 0) {
                FindField(words: $words, prompt: "Find in this thread", requests: gateway.findRequests, look: look, scale: scale) {
                    gateway.findNext(older: true, in: thread)
                }
                Text(finding?.says ?? "")
                    .font(.note)
                    .monospacedDigit()
                    .lineLimit(1)
                    .foregroundStyle(look.quiet)
                    .padding(.horizontal, 6)
                    .named("Matches")
                IconButton(icon: "chevron-up", name: "Older match") { gateway.findNext(older: true, in: thread) }
                    .disabled(!canStep)
                IconButton(icon: "chevron-down", name: "Newer match") { gateway.findNext(older: false, in: thread) }
                    .disabled(!canStep)
                IconButton(icon: "x", name: "Close") { gateway.endFind() }
            }
            .padding(.leading, 14)
            .padding(.trailing, 2)
            .frame(minHeight: TalkSize.besideOthers.height)
            .background(look.pop, in: Capsule())
            .outlined(Capsule())
        }
        .padding(.horizontal, column.margin)
        .padding(.top, 6)
        .padding(.bottom, bottomLine ?? column.bottomGap)
        .onChange(of: words) { gateway.find(words, in: thread) }
    }

    private func searchThreads() {
        gateway.jumpsTo = words.trimmingCharacters(in: .whitespacesAndNewlines)
        gateway.endFind()
        showSidebar?()
    }
}

private struct FindField: UIViewRepresentable {
    @Binding var words: String
    let prompt: String
    let requests: Int
    let look: Look
    let scale: TextScale
    let submit: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> FocusedTextField {
        let field = FocusedTextField()
        field.delegate = context.coordinator
        field.addTarget(context.coordinator, action: #selector(Coordinator.edited), for: .editingChanged)
        field.autocapitalizationType = .none
        field.autocorrectionType = .no
        field.returnKeyType = .search
        field.accessibilityLabel = prompt
        field.accessibilityIdentifier = prompt
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateUIView(_ field: FocusedTextField, context: Context) {
        (context.coordinator.type, context.coordinator.submit) = ({ words = $0 }, submit)
        field.font = Lettering.threadTitle.uiFont(at: scale)
        field.textColor = UIColor(look.text)
        field.tintColor = UIColor(look.text)
        field.attributedPlaceholder = NSAttributedString(string: prompt, attributes: [.foregroundColor: UIColor(look.quiet)])
        if field.text != words { field.text = words }
        field.focus(for: requests)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView field: FocusedTextField, context: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        return CGSize(width: width, height: field.intrinsicContentSize.height)
    }

    @MainActor
    final class Coordinator: NSObject, UITextFieldDelegate {
        var type: (String) -> Void = { _ in }
        var submit: () -> Void = {}

        @objc func edited(_ field: UITextField) { type(field.text ?? "") }

        func textFieldShouldReturn(_ field: UITextField) -> Bool {
            submit()
            return false
        }
    }
}

private final class FocusedTextField: UITextField {
    private var requests = 0
    private var focusedRequests = 0

    func focus(for requests: Int) {
        self.requests = requests
        focusIfAsked()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        focusIfAsked()
    }

    private func focusIfAsked() {
        guard window != nil, focusedRequests != requests else { return }
        focusedRequests = requests
        Task { becomeFirstResponder() }
    }
}
