import SafariServices
import SwiftUI

struct SignInPage: View {
    let url: URL
    let done: () -> Void

    var body: some View {
        Browser(url: url, done: done)
            .ignoresSafeArea()
            .interactiveDismissDisabled()
    }
}

private struct Browser: UIViewControllerRepresentable {
    let url: URL
    let done: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(done: done) }

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let browser = SFSafariViewController(url: url)
        browser.dismissButtonStyle = .cancel
        browser.delegate = context.coordinator
        return browser
    }

    func updateUIViewController(_ browser: SFSafariViewController, context: Context) {}

    @MainActor
    final class Coordinator: NSObject, @preconcurrency SFSafariViewControllerDelegate {
        private let done: () -> Void

        init(done: @escaping () -> Void) { self.done = done }

        func safariViewControllerDidFinish(_ browser: SFSafariViewController) { done() }
    }
}
