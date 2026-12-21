import Network
import SwiftUI
import UIKit
import UniformTypeIdentifiers
import WebKit

@MainActor
final class PageHost: NSObject, WKScriptMessageHandler, WKURLSchemeHandler, WKNavigationDelegate, WKUIDelegate, UIGestureRecognizerDelegate, UIScrollViewDelegate {
    private(set) var webView: WKWebView!
    private let gateway: Gateway
    private var stopped: Set<ObjectIdentifier> = []
    private(set) var loaded = false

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

    private static let notByNumber = """
        [
          { "trigger": { "url-filter": "^[a-z]+://([^/]*@)?[0-9.]+[:/]" }, "action": { "type": "block" } },
          { "trigger": { "url-filter": "^[a-z]+://([^/]*@)?\\\\[" }, "action": { "type": "block" } }
        ]
        """

    private let store = WKWebsiteDataStore.nonPersistent()
    private var blocksNumbers = false

    init(gateway: Gateway) {
        self.gateway = gateway
        super.init()
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = store
        raiseFence()
        let controller = WKUserContentController()
        controller.addUserScript(
            WKUserScript(source: Self.bridge, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        controller.addUserScript(
            WKUserScript(source: Self.withoutWaysOut, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        controller.add(self, name: "ipc")
        configuration.userContentController = controller
        configuration.setURLSchemeHandler(self, forURLScheme: "meh")
        configuration.setURLSchemeHandler(self, forURLScheme: "meh-app")
        let page = HeldPage(frame: .zero, configuration: configuration)
        page.copiesMessage = { [weak gateway] in gateway?.tell(["ask": "copy_message"]) }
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
        webView.accessibilityIdentifier = "Conversation"
        Drive.page = webView
        #if DEBUG
            webView.isInspectable = true
        #endif
        gateway.runPage = { [weak self] js in
            self?.webView.evaluateJavaScript(js, completionHandler: nil)
        }
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged))
        drag.cancelsTouchesInView = false
        drag.delegate = self
        webView.addGestureRecognizer(drag)
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped))
        tap.cancelsTouchesInView = false
        tap.delegate = self
        webView.addGestureRecognizer(tap)
        gateway.pageAsked = { [weak self] ask in self?.does(ask) }
        NotificationCenter.default.addObserver(
            self, selector: #selector(raiseFence), name: UIApplication.willEnterForegroundNotification, object: nil)
        Task {
            await blockNumbers()
            webView.load(URLRequest(url: Self.address))
        }
    }

    private func blockNumbers() async {
        do {
            let rules = try await WKContentRuleListStore.default().compileContentRuleList(
                forIdentifier: "not-by-number", encodedContentRuleList: Self.notByNumber)
            guard let rules else { return }
            webView.configuration.userContentController.add(rules)
            blocksNumbers = true
        } catch {
            FileHandle.standardError.write(Data("pages in a conversation won't show: \(error)\n".utf8))
        }
    }

    @objc private func raiseFence() {
        var fence = ProxyConfiguration(httpCONNECTProxy: .hostPort(host: "127.0.0.1", port: gateway.raiseFence()))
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
        true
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
        case .save(let bytes, let name): save(bytes, as: name)
        }
    }

    private func save(_ bytes: Data, as name: String) {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let file = folder.appendingPathComponent(name)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try bytes.write(to: file)
        } catch {
            gateway.trouble = "Couldn't save \(name): \(error.localizedDescription)"
            return
        }
        let picker = UIDocumentPickerViewController(forExporting: [file])
        webView.window?.rootViewController?.present(picker, animated: true)
    }

    private static func isOwn(_ frame: WKFrameInfo) -> Bool {
        frame.isMainFrame && frame.securityOrigin.protocol == address.scheme
            && frame.securityOrigin.host == address.host()
    }

    func setGround(_ look: Look) {
        webView.backgroundColor = UIColor(look.ink)
        webView.scrollView.backgroundColor = UIColor(look.ink)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard Self.isOwn(message.frameInfo), let raw = message.body as? String else { return }
        if raw.contains("\"ready\"") { loaded = true }
        gateway.passOn(pageSaid: raw)
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let url = task.request.url
        let path = url?.path ?? "/"
        if url?.scheme == "meh-app" {
            guard blocksNumbers else { return missing(task) }
            answer(task, asking: ["ask": "frame", "path": path]) { found in
                (found["policy"] as? String).map { ("text/html; charset=utf-8", $0) }
            }
        } else if path == "/" || path.isEmpty {
            let page = Bundle.main.url(forResource: "conversation", withExtension: "html")
            let body = page.flatMap { try? Data(contentsOf: $0) } ?? Data("No page.".utf8)
            respond(task, status: 200, mime: "text/html; charset=utf-8", body: body, policy: nil)
        } else if path.hasPrefix("/blob/") {
            let blob = String(path.dropFirst("/blob/".count))
            answer(task, asking: ["ask": "blob", "blob": blob]) { found in
                (found["mime"] as? String).map { ($0, "default-src 'none'; sandbox") }
            }
        } else {
            missing(task)
        }
    }

    private func answer(
        _ task: any WKURLSchemeTask, asking: [String: Any],
        as kind: @escaping ([String: Any]) -> (mime: String, policy: String)?
    ) {
        let id = ObjectIdentifier(task)
        Task {
            let found = try? await gateway.askObject(asking)
            guard stopped.remove(id) == nil else { return }
            if let found, let kind = kind(found), let bytes = (found["bytes"] as? String).flatMap({ Data(base64Encoded: $0) }) {
                respond(task, status: 200, mime: kind.mime, body: bytes, policy: kind.policy)
            } else if found?["is_cleared"] as? Bool == true {
                respond(task, status: 410, mime: "text/plain", body: Data("Cleared.".utf8), policy: nil)
            } else {
                missing(task)
            }
        }
    }

    private func missing(_ task: any WKURLSchemeTask) {
        respond(task, status: 404, mime: "text/plain", body: Data("Not here.".utf8), policy: nil)
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        stopped.insert(ObjectIdentifier(task))
    }

    private func respond(_ task: any WKURLSchemeTask, status: Int, mime: String, body: Data, policy: String?) {
        guard let url = task.request.url else { return }
        var headers = [
            "Content-Type": mime,
            "X-Content-Type-Options": "nosniff",
            "Cache-Control": "no-store",
        ]
        if let policy { headers["Content-Security-Policy"] = policy }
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
        webView.load(URLRequest(url: Self.address))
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

    override func buildMenu(with builder: any UIMenuBuilder) {
        super.buildMenu(with: builder)
        let isTyping = canPerformAction(#selector(paste(_:)), withSender: nil)
        let hasSelection = canPerformAction(#selector(copy(_:)), withSender: nil)
        guard builder.system == .context, hasSelection, !isTyping else { return }
        let copy = UIAction(title: "Copy message") { [weak self] _ in self?.copiesMessage?() }
        builder.insertSibling(UIMenu(options: .displayInline, children: [copy]), beforeMenu: .standardEdit)
    }
}

struct PageView: UIViewRepresentable {
    let host: PageHost
    @Environment(Choosing.self) private var choosing

    func makeUIView(context: Context) -> WKWebView {
        host.webView
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        view.accessibilityElementsHidden = context.environment.isOutOfSight || choosing.isOpen
    }
}
