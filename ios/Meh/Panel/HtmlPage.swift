import SwiftUI
import UIKit

@MainActor
@Observable
final class HtmlPageController {
    struct Navigation: Equatable {
        enum Target: Equatable {
            case step(from: Int, at: String, replaces: Bool)
            case thread(String)
        }

        let target: Target
        let number: Int
    }

    struct OpenPrompt: Equatable {
        let number: Int
        let project: String?
        let needsProject: Bool
    }

    struct Confirmation: Identifiable {
        let number: Int
        let question: String
        let button: String
        var id: Int { number }
    }

    static let name = "html"
    private static let keepsHostFor = Duration.seconds(60)

    private(set) var navigation: Navigation?
    private(set) var openPrompt: OpenPrompt?
    fileprivate(set) var confirmation: Confirmation?
    @ObservationIgnored private var host: PageHost?
    @ObservationIgnored private weak var container: HtmlPageContainer?
    @ObservationIgnored private var closing: Task<Void, Never>?
    @ObservationIgnored private weak var gateway: Gateway?

    func start(gateway: Gateway) {
        self.gateway = gateway
    }

    func handle(openStep said: [String: Any]) {
        guard let step = said["step"] as? Int else { return }
        navigate(to: .step(from: step, at: said["at"] as? String ?? "", replaces: said["replace"] as? Bool == true))
    }

    func handle(openThread said: [String: Any]) {
        if let thread = said["thread"] as? String { navigate(to: .thread(thread)) }
    }

    func handle(openPrompt said: [String: Any]) {
        let project = said["project"] as? String
        let needsProject = said["needs_project"] as? Bool == true
        openPrompt = OpenPrompt(number: (openPrompt?.number ?? 0) + 1, project: project, needsProject: needsProject)
    }

    func clearOpenPrompt() {
        openPrompt = nil
    }

    func handle(confirm said: [String: Any]) {
        guard let number = said["number"] as? Int, let question = said["question"] as? String else { return confirmation = nil }
        confirmation = Confirmation(number: number, question: question, button: said["button"] as? String ?? "")
    }

    func answer(_ asked: Confirmation, _ yes: Bool) {
        guard confirmation?.number == asked.number else { return }
        confirmation = nil
        gateway?.tell(["ask": "answer_html_confirmation", "number": asked.number, "yes": yes])
    }

    private func navigate(to target: Navigation.Target) {
        navigation = Navigation(target: target, number: (navigation?.number ?? 0) + 1)
    }

    fileprivate func attach(to new: HtmlPageContainer, _ look: Look) {
        guard let gateway else { return }
        closing?.cancel()
        let its = host ?? PageHost(gateway: gateway, of: Self.name)
        host = its
        its.setGround(look)
        if container !== new { container?.freeze() }
        container = new
        new.hold(its.webView)
    }

    fileprivate func detach(_ old: HtmlPageContainer) {
        guard container === old else { return }
        old.freeze()
        container = nil
        closing = Task { [weak self] in
            try? await Task.sleep(for: Self.keepsHostFor)
            if !Task.isCancelled { self?.close() }
        }
    }

    func disconnect() {
        (navigation, openPrompt, confirmation) = (nil, nil, nil)
        close()
    }

    private func close() {
        closing?.cancel()
        container?.clear()
        host?.close()
        (host, container) = (nil, nil)
    }
}

struct HtmlPage: UIViewRepresentable {
    let html: HtmlPageController
    let isSeen: Bool
    @Environment(\.look) private var look
    @Environment(Choosing.self) private var choosing: Choosing?
    @Environment(ThreadCard.self) private var card: ThreadCard?

    private var isBehindAMenu: Bool { choosing?.isOpen == true || card?.isOpen == true && card?.showsAll != true }

    func makeUIView(context: Context) -> HtmlPageContainer { HtmlPageContainer(html, look) }

    func updateUIView(_ view: HtmlPageContainer, context: Context) {
        (view.isSeen, view.look) = (isSeen && !isBehindAMenu, look)
        view.update()
    }

    static func dismantleUIView(_ view: HtmlPageContainer, coordinator: ()) {
        view.isSeen = false
        view.update()
    }
}

final class HtmlPageContainer: UIView {
    var isSeen = false
    var look: Look
    private let html: HtmlPageController
    private var snapshot: UIView?

    init(_ html: HtmlPageController, _ look: Look) {
        (self.html, self.look) = (html, look)
        super.init(frame: .zero)
        clipsToBounds = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        update()
    }

    func update() {
        accessibilityElementsHidden = !isSeen
        if isSeen, window != nil { html.attach(to: self, look) } else { html.detach(self) }
    }

    fileprivate func hold(_ page: UIView) {
        guard page.superview !== self else { return }
        page.frame = bounds
        page.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(page)
        snapshot?.removeFromSuperview()
        snapshot = nil
    }

    fileprivate func freeze() {
        guard let page = subviews.first(where: { $0 !== snapshot }) else { return }
        if window != nil, let its = page.snapshotView(afterScreenUpdates: false) {
            addSubview(its)
            snapshot = its
        }
        page.removeFromSuperview()
    }

    fileprivate func clear() {
        subviews.forEach { $0.removeFromSuperview() }
        snapshot = nil
    }
}

struct ConfirmsHtmlAction: ViewModifier {
    let isOnTop: Bool
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        let html = gateway.html
        let asked = isOnTop ? html.confirmation : nil
        let asking = Binding(get: { asked }, set: { if $0 == nil, let asked { html.answer(asked, false) } })
        content
            .sheet(item: asking) { asked in
                ConfirmAction(title: asked.question, button: asked.button) { html.answer(asked, true) }
            }
            .onChange(of: isOnTop) { _, isOnTop in
                if !isOnTop, let asked = html.confirmation { html.answer(asked, false) }
            }
    }
}
