import SwiftUI
import UIKit

@MainActor
@Observable
final class InHtml {
    struct Leads: Equatable {
        enum To: Equatable {
            case step(from: Int, at: String, replaces: Bool)
            case thread(String)
        }

        let to: To
        let number: Int
    }

    struct Asked {
        let number: Int
        let words: String
        let button: String
    }

    static let name = "html"
    private static let staysUnseenFor = Duration.seconds(60)

    private(set) var leads: Leads?
    var asks: Asked?
    @ObservationIgnored private var host: PageHost?
    @ObservationIgnored private weak var holder: HtmlHolder?
    @ObservationIgnored private var leaving: Task<Void, Never>?
    @ObservationIgnored private weak var gateway: Gateway?

    func start(gateway: Gateway) {
        self.gateway = gateway
    }

    func hear(opens said: [String: Any]) {
        guard let step = said["step"] as? Int else { return }
        leads(to: .step(from: step, at: said["at"] as? String ?? "", replaces: said["replace"] as? Bool == true))
    }

    func hear(goes said: [String: Any]) {
        if let thread = said["thread"] as? String { leads(to: .thread(thread)) }
    }

    func hear(asks said: [String: Any]) {
        guard let number = said["number"] as? Int, let words = said["words"] as? String else { return asks = nil }
        asks = Asked(number: number, words: words, button: said["button"] as? String ?? "")
    }

    func answers(_ asked: Asked, _ yes: Bool) {
        asks = nil
        gateway?.tell(["ask": "confirm_in_html", "number": asked.number, "yes": yes])
    }

    private func leads(to next: Leads.To) {
        leads = Leads(to: next, number: (leads?.number ?? 0) + 1)
    }

    fileprivate func goes(to new: HtmlHolder, _ look: Look) {
        guard let gateway else { return }
        leaving?.cancel()
        let its = host ?? PageHost(gateway: gateway, of: Self.name)
        host = its
        its.setGround(look)
        if holder !== new { holder?.rests() }
        holder = new
        new.holds(its.webView)
    }

    fileprivate func leaves(_ old: HtmlHolder) {
        guard holder === old else { return }
        old.rests()
        holder = nil
        leaving = Task { [weak self] in
            try? await Task.sleep(for: Self.staysUnseenFor)
            if !Task.isCancelled { self?.closes() }
        }
    }

    func leavesItsGateway() {
        (leads, asks) = (nil, nil)
        closes()
    }

    private func closes() {
        leaving?.cancel()
        holder?.empties()
        host?.close()
        (host, holder) = (nil, nil)
    }
}

struct HtmlPage: UIViewRepresentable {
    let html: InHtml
    let isSeen: Bool
    @Environment(\.look) private var look

    func makeUIView(context: Context) -> HtmlHolder { HtmlHolder(html, look) }

    func updateUIView(_ view: HtmlHolder, context: Context) {
        (view.isSeen, view.look) = (isSeen, look)
        view.settles()
    }

    static func dismantleUIView(_ view: HtmlHolder, coordinator: ()) {
        view.isSeen = false
        view.settles()
    }
}

final class HtmlHolder: UIView {
    var isSeen = false
    var look: Look
    private let html: InHtml
    private var still: UIView?

    init(_ html: InHtml, _ look: Look) {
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
        settles()
    }

    func settles() {
        accessibilityElementsHidden = !isSeen
        if isSeen, window != nil { html.goes(to: self, look) } else { html.leaves(self) }
    }

    fileprivate func holds(_ page: UIView) {
        guard page.superview !== self else { return }
        page.frame = bounds
        page.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(page)
        still?.removeFromSuperview()
        still = nil
    }

    fileprivate func rests() {
        guard let page = subviews.first(where: { $0 !== still }) else { return }
        if window != nil, let its = page.snapshotView(afterScreenUpdates: false) {
            addSubview(its)
            still = its
        }
        page.removeFromSuperview()
    }

    fileprivate func empties() {
        subviews.forEach { $0.removeFromSuperview() }
        still = nil
    }
}

struct AsksInHtml: ViewModifier {
    let isOnTop: Bool
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        let html = gateway.html
        let isAsking = Binding(get: { isOnTop && html.asks != nil }, set: { if !$0 { html.asks = nil } })
        content
            .alert(html.asks?.words ?? "", isPresented: isAsking, presenting: html.asks) { asked in
                Button(asked.button) { html.answers(asked, true) }
                Button("Cancel", role: .cancel) { html.answers(asked, false) }
            }
    }
}
