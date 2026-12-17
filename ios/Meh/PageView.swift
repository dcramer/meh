import SwiftUI
import UIKit
import WebKit

@MainActor
final class PageHost: NSObject, WKScriptMessageHandler, WKURLSchemeHandler, WKNavigationDelegate {
    private(set) var webView: WKWebView!
    private let gateway: Gateway
    private var stopped: Set<ObjectIdentifier> = []
    private(set) var loaded = false

    static let bridge = "window.ipc = { postMessage: (said) => window.webkit.messageHandlers.ipc.postMessage(said) };"

    init(gateway: Gateway) {
        self.gateway = gateway
        super.init()
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        let controller = WKUserContentController()
        controller.addUserScript(
            WKUserScript(source: Self.bridge, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        controller.add(self, name: "ipc")
        configuration.userContentController = controller
        configuration.setURLSchemeHandler(self, forURLScheme: "meh")
        webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.isOpaque = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.allowsLinkPreview = false
        webView.accessibilityIdentifier = "Conversation"
        Drive.page = webView
        #if DEBUG
            webView.isInspectable = true
        #endif
        gateway.runPage = { [weak self] js in
            self?.webView.evaluateJavaScript(js, completionHandler: nil)
        }
        webView.load(URLRequest(url: URL(string: "meh://page/")!))
    }

    func setGround(_ look: Look) {
        webView.backgroundColor = UIColor(look.ink)
        webView.scrollView.backgroundColor = UIColor(look.ink)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let raw = message.body as? String else { return }
        if let data = raw.data(using: .utf8),
            let said = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
            said["call"] as? String == "dragged"
        {
            gateway.dragged += 1
            return
        }
        if raw.contains("\"ready\"") { loaded = true }
        gateway.passOn(pageSaid: raw)
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let url = task.request.url
        let path = url?.path ?? "/"
        if path == "/" || path.isEmpty {
            let page = Bundle.main.url(forResource: "conversation", withExtension: "html")
            let body = page.flatMap { try? Data(contentsOf: $0) } ?? Data("No page.".utf8)
            respond(task, status: 200, mime: "text/html; charset=utf-8", body: body, policy: nil)
            return
        }
        guard path.hasPrefix("/blob/"), let thread = gateway.open else {
            respond(task, status: 404, mime: "text/plain", body: Data("Not here.".utf8), policy: nil)
            return
        }
        let blob = String(path.dropFirst("/blob/".count))
        let id = ObjectIdentifier(task)
        Task {
            let found = try? await gateway.askObject(["ask": "blob", "thread": thread, "blob": blob])
            guard !stopped.contains(id) else {
                stopped.remove(id)
                return
            }
            if let found, let mime = found["mime"] as? String, let text = found["bytes"] as? String,
                let bytes = Data(base64Encoded: text)
            {
                respond(task, status: 200, mime: mime, body: bytes, policy: "default-src 'none'; sandbox")
            } else {
                respond(task, status: 404, mime: "text/plain", body: Data("Not here.".utf8), policy: nil)
            }
        }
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
        let url = action.request.url
        if url?.scheme == "meh" {
            decisionHandler(.allow)
            return
        }
        decisionHandler(.cancel)
        if let url, ["http", "https"].contains(url.scheme ?? "") {
            UIApplication.shared.open(url)
        }
    }
}

struct PageView: UIViewRepresentable {
    let host: PageHost

    func makeUIView(context: Context) -> WKWebView {
        host.webView
    }

    func updateUIView(_ view: WKWebView, context: Context) {}
}
