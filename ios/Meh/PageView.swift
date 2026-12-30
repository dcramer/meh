import Network
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import WebKit

@MainActor
final class PageHost: NSObject, WKScriptMessageHandler, WKURLSchemeHandler, WKNavigationDelegate, WKUIDelegate, UIGestureRecognizerDelegate, UIScrollViewDelegate {
    private(set) var webView: WKWebView!
    private let gateway: Gateway
    private let of: String
    private var isHtml: Bool { of == HtmlPageController.name }
    private var isArtifact: Bool { of == ArtifactPageController.name }
    private var isClosedFrame: Bool { isHtml || isArtifact }
    private var stopped: Set<ObjectIdentifier> = []
    private(set) var loaded = false
    private var scale: CGFloat = 1

    static let bridge = "window.ipc = { postMessage: (said) => window.webkit.messageHandlers.ipc.postMessage(said) };"

    static let withoutWaysOut = """
        delete window.RTCPeerConnection;
        delete window.webkitRTCPeerConnection;
        delete window.WebTransport;
        if (window !== window.top) {
          delete Navigator.prototype.clipboard;
          delete Navigator.prototype.share;
          delete Document.prototype.execCommand;
        }
        """

    private static let address = URL(string: "meh://page/")!

    private let store = WKWebsiteDataStore.nonPersistent()
    private var onlyNames = false

    init(gateway: Gateway, of thing: String = "") {
        (self.gateway, of) = (gateway, thing)
        super.init()
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = store
        staysBehindTheFence()
        let controller = WKUserContentController()
        controller.addUserScript(
            WKUserScript(source: Self.bridge, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        controller.addUserScript(
            WKUserScript(source: Self.withoutWaysOut, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        controller.add(self, name: "ipc")
        configuration.userContentController = controller
        configuration.allowsInlineMediaPlayback = true
        configuration.mediaTypesRequiringUserActionForPlayback = []
        configuration.setURLSchemeHandler(self, forURLScheme: "meh")
        configuration.setURLSchemeHandler(self, forURLScheme: "meh-app")
        let page = HeldPage(frame: .zero, configuration: configuration)
        if of.isEmpty {
            page.copiesMessage = { [weak gateway] in gateway?.tell(["ask": "copy_message"]) }
            page.repliesToMessage = { [weak gateway] in gateway?.tell(["ask": "reply_to_message"]) }
        } else if !isClosedFrame {
            let thing = of
            page.repliesToMessage = { [weak gateway] in
                gateway?.tell(["ask": "reply_to_message", "of": thing])
            }
        }
        webView = page
        webView.navigationDelegate = self
        webView.uiDelegate = self
        webView.isOpaque = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.scrollView.delegate = self
        webView.scrollView.minimumZoomScale = 1
        webView.scrollView.maximumZoomScale = 1
        webView.scrollView.bouncesZoom = false
        webView.scrollView.pinchGestureRecognizer?.isEnabled = false
        webView.allowsLinkPreview = false
        webView.accessibilityIdentifier = of.isEmpty ? "Conversation" : isClosedFrame ? "Page" : "Shown"
        #if DEBUG
            webView.isInspectable = true
        #endif
        gateway.pages.setObject(self, forKey: of as NSString)
        if of.isEmpty { isTheConversation() }
        if isClosedFrame { keepsItsDrags() }
        Task {
            await letOnlyNamesOut()
            load()
        }
    }

    func load() {
        webView?.load(URLRequest(url: Self.address))
    }

    private func isTheConversation() {
        Drive.page = webView
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged))
        drag.cancelsTouchesInView = false
        drag.delegate = self
        webView.addGestureRecognizer(drag)
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
        tap.cancelsTouchesInView = false
        tap.delegate = self
        webView.addGestureRecognizer(tap)
        gateway.pageAsked = { [weak self] ask in self?.does(ask) }
    }

    private func keepsItsDrags() {
        let drag = UIPanGestureRecognizer()
        drag.cancelsTouchesInView = false
        drag.delegate = self
        webView.addGestureRecognizer(drag)
    }

    func run(_ js: String) {
        let draws = isClosedFrame && js.contains("\"post\"")
        webView?.evaluateJavaScript(js) { [weak self] _, _ in
            if draws, let self { gateway.looks.drawn = of }
        }
    }

    func close() {
        webView?.stopLoading()
        webView?.configuration.userContentController.removeAllScriptMessageHandlers()
        webView = nil
        if gateway.looks.drawn == of { gateway.looks.drawn = nil }
    }

    private func letOnlyNamesOut() async {
        do {
            guard let names = Bundle.main.url(forResource: "only_names", withExtension: "json") else { return }
            let rules = try await WKContentRuleListStore.default().compileContentRuleList(
                forIdentifier: "only-names", encodedContentRuleList: String(contentsOf: names, encoding: .utf8))
            guard let rules else { return }
            webView?.configuration.userContentController.add(rules)
            onlyNames = true
        } catch {
            FileHandle.standardError.write(Data("pages in a conversation won't show: \(error)\n".utf8))
        }
    }

    func staysBehindTheFence() {
        let port = isClosedFrame ? Gateway.nowhere : gateway.fence
        var fence = ProxyConfiguration(httpCONNECTProxy: .hostPort(host: "127.0.0.1", port: port))
        fence.allowFailover = false
        store.proxyConfigurations = [fence]
    }

    @objc private func tapped() {
        gateway.touched += 1
    }

    @objc private func dragged(_ drag: UIPanGestureRecognizer) {
        guard drag.state == .began else { return }
        gateway.touched += 1
        let speed = drag.velocity(in: webView)
        if abs(speed.y) > abs(speed.x) { gateway.dragged += 1 }
    }

    func gestureRecognizer(_ one: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        !isClosedFrame || isInside(other)
    }

    func gestureRecognizer(_ one: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        isClosedFrame && !isInside(other)
    }

    private func isInside(_ gesture: UIGestureRecognizer) -> Bool {
        guard let webView, let its = gesture.view else { return false }
        return its.isDescendant(of: webView)
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        if scrollView.contentOffset != .zero { scrollView.contentOffset = .zero }
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? {
        nil
    }

    func scrollViewWillBeginZooming(_ scrollView: UIScrollView, with view: UIView?) {
        scrollView.pinchGestureRecognizer?.isEnabled = false
    }

    private func does(_ ask: PageAsk) {
        switch ask {
        case .open(let url): UIApplication.shared.open(url)
        case .copy(let text): UIPasteboard.general.string = text
        case .copyPicture(let bytes, let mime):
            guard let type = UTType(mimeType: mime) else { return }
            UIPasteboard.general.setData(bytes, forPasteboardType: type.identifier)
        }
    }

    private static func isOwn(_ frame: WKFrameInfo) -> Bool {
        frame.isMainFrame && frame.securityOrigin.protocol == address.scheme
            && frame.securityOrigin.host == address.host()
    }

    func scales(by factor: CGFloat) {
        guard scale != factor else { return }
        scale = factor
        if loaded { scalesPage() }
    }

    private func scalesPage() {
        let same = "initial-scale=\(scale), minimum-scale=\(scale), maximum-scale=\(scale), user-scalable=no"
        run("document.querySelector('meta[name=viewport]').content = '\(same)'")
    }

    func setGround(_ look: Look) {
        webView.backgroundColor = UIColor(look.ink)
        webView.scrollView.backgroundColor = UIColor(look.ink)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard Self.isOwn(message.frameInfo), let raw = message.body as? String else { return }
        if raw.contains("\"ready\"") {
            loaded = true
            if scale != 1 { scalesPage() }
            if !of.isEmpty { gateway.looks.drawn = isClosedFrame ? nil : of }
        }
        gateway.passOn(pageSaid: raw, of: of)
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let url = task.request.url
        let path = url?.path ?? "/"
        if url?.scheme == "meh-app" {
            guard onlyNames else { return missing(task) }
            let dest = task.request.value(forHTTPHeaderField: "Sec-Fetch-Dest")?.lowercased() ?? ""
            let accept = task.request.value(forHTTPHeaderField: "Accept")?.lowercased() ?? ""
            let isDocNav = dest == "document" || dest == "iframe" || (dest.isEmpty && accept.contains("text/html"))
            answer(task, asking: ["ask": "frame", "path": path, "of": whose, "is_doc_nav": isDocNav]) { found in
                guard let policy = found["policy"] as? String else { return nil }
                let mime = (found["mime"] as? String) ?? "text/html; charset=utf-8"
                return (mime, policy)
            }
        } else if path == "/" || path.isEmpty {
            let page = Bundle.main.url(forResource: isClosedFrame ? "frame" : "conversation", withExtension: "html")
            let body = page.flatMap { try? Data(contentsOf: $0) } ?? Data("No page.".utf8)
            respond(task, status: 200, mime: "text/html; charset=utf-8", body: body, policy: nil)
        } else if !isClosedFrame, ["/preview/", "/light/", "/blob/", "/file/", "/video/", "/icon/"].contains(where: path.hasPrefix) {
            var ask: [String: Any] = ["ask": "served", "path": path, "of": whose]
            if let range = task.request.value(forHTTPHeaderField: "Range") {
                ask["range"] = range
            }
            answer(task, asking: ask) { found in
                (found["mime"] as? String).map { ($0, "default-src 'none'; sandbox") }
            }
        } else {
            missing(task)
        }
    }

    private var whose: Any { of.isEmpty ? NSNull() : of }

    private func answer(
        _ task: any WKURLSchemeTask, asking: [String: Any],
        as kind: @escaping ([String: Any]) -> (mime: String, policy: String)?
    ) {
        let id = ObjectIdentifier(task)
        Task {
            let found = try? await gateway.askObject(asking)
            guard stopped.remove(id) == nil else { return }
            if let found, let kind = kind(found), let bytes = Data.handed(found["picture"]) ?? (found["bytes"] as? String).flatMap({ Data(base64Encoded: $0) }) {
                let status = found["status"] as? Int ?? 200
                let contentRange = found["content_range"] as? String
                let acceptRanges = found["accept_ranges"] as? Bool ?? false
                respond(
                    task,
                    status: status,
                    mime: kind.mime,
                    body: bytes,
                    policy: kind.policy,
                    contentRange: contentRange,
                    acceptRanges: acceptRanges
                )
            } else {
                missing(task, status: found?["status"] as? Int ?? 404)
            }
        }
    }

    private func missing(_ task: any WKURLSchemeTask, status: Int = 404) {
        respond(task, status: status, mime: "text/plain", body: Data("Not here.".utf8), policy: nil)
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        stopped.insert(ObjectIdentifier(task))
    }

    private func respond(
        _ task: any WKURLSchemeTask,
        status: Int,
        mime: String,
        body: Data,
        policy: String?,
        contentRange: String? = nil,
        acceptRanges: Bool = false
    ) {
        guard let url = task.request.url else { return }
        var headers = [
            "Content-Type": mime,
            "Content-Length": String(body.count),
            "X-Content-Type-Options": "nosniff",
            "Cache-Control": "no-store",
        ]
        if let policy { headers["Content-Security-Policy"] = policy }
        if isArtifact {
            headers["Referrer-Policy"] = "no-referrer"
            headers["Access-Control-Allow-Origin"] = "*"
        }
        if acceptRanges { headers["Accept-Ranges"] = "bytes" }
        if let contentRange { headers["Content-Range"] = contentRange }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)
        guard let response else { return }
        task.didReceive(response)
        task.didReceive(body)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error) {
        FileHandle.standardError.write(Data("page failed: \(error)\n".utf8))
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        decisionHandler(Self.allows(action) ? .allow : .cancel)
    }

    private static func allows(_ action: WKNavigationAction) -> Bool {
        guard let url = action.request.url, let target = action.targetFrame, !action.shouldPerformDownload else { return false }
        if target.isMainFrame { return url == address }
        if url.absoluteString == "about:srcdoc" { return target.request.url?.scheme != "meh-app" }
        return url.scheme == "meh-app" && isOwn(action.sourceFrame)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor response: WKNavigationResponse,
        decisionHandler: @escaping @MainActor (WKNavigationResponsePolicy) -> Void
    ) {
        decisionHandler(response.canShowMIMEType ? .allow : .cancel)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        loaded = false
        gateway.tell(["ask": "page_crashed", "of": whose])
    }

    func webView(
        _ webView: WKWebView,
        runOpenPanelWith parameters: WKOpenPanelParameters,
        initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping @MainActor ([URL]?) -> Void
    ) {
        completionHandler(nil)
    }

    func webView(
        _ webView: WKWebView,
        requestMediaCapturePermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        type: WKMediaCaptureType,
        decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void
    ) {
        decisionHandler(.deny)
    }

    func webView(
        _ webView: WKWebView,
        requestDeviceOrientationAndMotionPermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo,
        decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void
    ) {
        decisionHandler(.deny)
    }

    func webView(
        _ webView: WKWebView,
        contextMenuConfigurationForElement element: WKContextMenuElementInfo,
        completionHandler: @escaping @MainActor (UIContextMenuConfiguration?) -> Void
    ) {
        completionHandler(nil)
    }
}

private final class HeldPage: WKWebView {
    var copiesMessage: (() -> Void)?
    var repliesToMessage: (() -> Void)?

    override func buildMenu(with builder: any UIMenuBuilder) {
        super.buildMenu(with: builder)
        let isTyping = canPerformAction(#selector(paste(_:)), withSender: nil)
        let hasSelection = canPerformAction(#selector(copy(_:)), withSender: nil)
        guard builder.system == .context, hasSelection, !isTyping else { return }
        var actions: [UIAction] = []
        if let repliesToMessage {
            actions.append(UIAction(title: "Reply") { _ in repliesToMessage() })
        }
        if let copiesMessage {
            actions.append(UIAction(title: "Copy message") { _ in copiesMessage() })
        }
        guard !actions.isEmpty else { return }
        builder.insertSibling(UIMenu(options: .displayInline, children: actions), beforeMenu: .standardEdit)
    }
}

struct PageView: UIViewRepresentable {
    let host: PageHost
    @Environment(Choosing.self) private var choosing: Choosing?
    @Environment(ThreadCard.self) private var card: ThreadCard?
    @Environment(\.textScale) private var scale

    private var isBehindAMenu: Bool { choosing?.isOpen == true || card?.isOpen == true }

    func makeUIView(context: Context) -> PageHolder {
        PageHolder(host.webView)
    }

    func updateUIView(_ view: PageHolder, context: Context) {
        view.accessibilityElementsHidden = context.environment.isOutOfSight || isBehindAMenu
        host.scales(by: scale.factor)
    }
}

final class PageHolder: UIView {
    private weak var page: UIView?

    init(_ page: UIView) {
        self.page = page
        super.init(frame: .zero)
        holds()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { holds() }
    }

    private func holds() {
        guard let page, page.superview !== self else { return }
        page.frame = bounds
        page.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(page)
    }
}
