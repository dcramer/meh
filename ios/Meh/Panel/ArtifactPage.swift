import SwiftUI
import UIKit
import WebKit

struct ArtifactOrigin: Equatable, Sendable {
    let artifact: String
    let name: String
}

struct ArtifactConflict: Decodable, Equatable, Sendable {
    let reason: String
    let schemaMismatch: Bool
    let pendingCount: Int
}

struct ArtifactPromote: Decodable, Equatable, Sendable {
    let label: String
    let scopeKind: String
    let scopeId: String
}

struct ArtifactState: Decodable, Equatable, Sendable {
    let open: Bool
    let thread: String?
    let artifact: String?
    let project: String?
    let name: String?
    let icon: String?
    let version: Int?
    let scopeLabel: String?
    let isThreadScoped: Bool?
    let pinned: Bool?
    let archived: Bool?
    let deleted: Bool?
    let loading: Bool?
    let error: String?
    let inspecting: Bool?
    let inspectingAgent: String?
    let evalPaused: Bool?
    let conflict: ArtifactConflict?
    let promote: ArtifactPromote?
    let pinPromoteOptions: [ArtifactPromote]?
}

@MainActor
@Observable
final class ArtifactPageController {
    static let name = "artifact"
    private static let keepsHostFor = Duration.seconds(60)

    struct Confirmation {
        let number: Int
        let question: String
        let button: String
    }

    var state: ArtifactState?
    fileprivate(set) var confirmation: Confirmation?
    @ObservationIgnored private var host: PageHost?
    @ObservationIgnored private weak var container: ArtifactPageContainer?
    @ObservationIgnored private var closing: Task<Void, Never>?
    @ObservationIgnored private weak var gateway: Gateway?

    func start(gateway: Gateway) {
        self.gateway = gateway
    }

    func handle(data: Data) {
        if let decoded = Gateway.read(ArtifactState.self, from: data) {
            state = decoded.open ? decoded : nil
        }
    }

    func handle(confirm said: [String: Any]) {
        guard let number = said["number"] as? Int, let question = said["question"] as? String else {
            confirmation = nil
            return
        }
        confirmation = Confirmation(number: number, question: question, button: said["button"] as? String ?? "Open link")
    }

    func answer(_ asked: Confirmation, _ yes: Bool) {
        confirmation = nil
        gateway?.tell(["ask": "answer_artifact_confirmation", "number": asked.number, "yes": yes])
    }

    func open(thread: String?, artifact: String) {
        var payload: [String: Any] = ["ask": "open_artifact", "artifact": artifact]
        if let thread { payload["thread"] = thread }
        gateway?.tell(payload)
    }

    func pin(artifact: String, pinned: Bool) {
        gateway?.tell(["ask": "pin_artifact", "artifact": artifact, "pinned": pinned])
    }

    func closePanel() {
        gateway?.tell(["ask": "close_artifact"])
        state = nil
    }

    func setVisible(_ on: Bool) {
        gateway?.tell(["ask": "artifact_visible", "on": on])
    }

    func resolveConflict(retryMine: Bool) {
        gateway?.tell(["ask": "artifact_resolve_conflict", "retry_mine": retryMine])
    }

    func reload() {
        gateway?.tell(["ask": "artifact_reload"])
    }

    func stopEval() {
        gateway?.tell(["ask": "artifact_stop_eval"])
    }

    func resumeEval() {
        gateway?.tell(["ask": "artifact_resume_eval"])
    }

    func snapshot(evalId: String) {
        guard let webView = host?.webView else {
            gateway?.tell(["ask": "artifact_snapshot", "eval_id": evalId, "error": "artifact webview is not mounted"])
            return
        }
        let cfg = WKSnapshotConfiguration()
        let bounds = webView.bounds.size
        let maxPoints = max(bounds.width, bounds.height)
        if maxPoints > 0 && bounds.width > 0 {
            let displayScale = max(webView.traitCollection.displayScale, 1.0)
            let maxPixels = maxPoints * displayScale
            if maxPixels > 1280 {
                let targetPointsW = max(1.0, bounds.width * (1280.0 / maxPixels))
                cfg.snapshotWidth = NSNumber(value: Double(targetPointsW))
            }
        }
        webView.takeSnapshot(with: cfg) { [weak self] image, error in
            guard let self else { return }
            if let error {
                self.gateway?.tell(["ask": "artifact_snapshot", "eval_id": evalId, "error": error.localizedDescription])
                return
            }
            guard let image else {
                self.gateway?.tell(["ask": "artifact_snapshot", "eval_id": evalId, "error": "snapshot returned no image"])
                return
            }
            let maxBytes = 512 * 1024
            let maxDim: CGFloat = 1280
            let origPixelW = max(1, image.size.width * image.scale)
            let origPixelH = max(1, image.size.height * image.scale)
            var scale = min(1.0, maxDim / max(origPixelW, origPixelH))
            var png: Data? = nil
            for _ in 0..<6 {
                let targetSize = CGSize(
                    width: max(1, floor(origPixelW * scale)),
                    height: max(1, floor(origPixelH * scale))
                )
                let candidate: Data?
                if scale >= 1.0 && image.scale == 1.0 {
                    candidate = image.pngData()
                } else {
                    let format = UIGraphicsImageRendererFormat()
                    format.scale = 1
                    let renderer = UIGraphicsImageRenderer(size: targetSize, format: format)
                    let rendered = renderer.image { _ in
                        image.draw(in: CGRect(origin: .zero, size: targetSize))
                    }
                    candidate = rendered.pngData()
                }
                if let bytes = candidate, bytes.count <= maxBytes, targetSize.width <= maxDim, targetSize.height <= maxDim {
                    png = bytes
                    break
                }
                scale *= 0.75
            }
            guard let png else {
                self.gateway?.tell(["ask": "artifact_snapshot", "eval_id": evalId, "error": "artifact screenshot exceeds maximum size"])
                return
            }
            self.gateway?.tell([
                "ask": "artifact_snapshot",
                "eval_id": evalId,
                "png_base64": png.base64EncodedString(),
            ])
        }
    }

    func recreateWeb() {
        closing?.cancel()
        host?.webView.removeFromSuperview()
        host?.close()
        host = nil
        if let current = container, let gateway {
            let fresh = PageHost(gateway: gateway, of: Self.name)
            host = fresh
            fresh.setGround(current.look)
            current.hold(fresh.webView)
        }
    }

    func manage(action: String, version: Int? = nil, expectedVersion: Int? = nil, scopeKind: String? = nil, scopeId: String? = nil) {
        var payload: [String: Any] = ["ask": "artifact_manage", "action": action]
        if let version { payload["version"] = version }
        if let expectedVersion { payload["expected_version"] = expectedVersion }
        if let scopeKind { payload["scope_kind"] = scopeKind }
        if let scopeId { payload["scope_id"] = scopeId }
        gateway?.tell(payload)
    }

    fileprivate func attach(to new: ArtifactPageContainer, _ look: Look) {
        guard let gateway else { return }
        closing?.cancel()
        let its = host ?? PageHost(gateway: gateway, of: Self.name)
        host = its
        its.setGround(look)
        if container !== new { container?.freeze() }
        container = new
        new.hold(its.webView)
        setVisible(true)
    }

    fileprivate func detach(_ old: ArtifactPageContainer) {
        guard container === old else { return }
        setVisible(false)
        old.freeze()
        container = nil
        closing = Task { [weak self] in
            try? await Task.sleep(for: Self.keepsHostFor)
            if !Task.isCancelled { self?.closeHost() }
        }
    }

    func disconnect() {
        state = nil
        closeHost()
    }

    private func closeHost() {
        closing?.cancel()
        container?.clear()
        host?.close()
        (host, container) = (nil, nil)
    }
}

struct ArtifactWebView: UIViewRepresentable {
    let controller: ArtifactPageController
    let isSeen: Bool
    @Environment(\.look) private var look
    @Environment(Choosing.self) private var choosing: Choosing?
    @Environment(ThreadCard.self) private var card: ThreadCard?

    private var isBehindAMenu: Bool { choosing?.isOpen == true || card?.isOpen == true && card?.showsAll != true }

    func makeUIView(context: Context) -> ArtifactPageContainer { ArtifactPageContainer(controller, look) }

    func updateUIView(_ view: ArtifactPageContainer, context: Context) {
        (view.isSeen, view.look) = (isSeen && !isBehindAMenu, look)
        view.update()
    }

    static func dismantleUIView(_ view: ArtifactPageContainer, coordinator: ()) {
        view.isSeen = false
        view.update()
    }
}

final class ArtifactPageContainer: UIView {
    var isSeen = false
    var look: Look
    private let controller: ArtifactPageController
    private var snapshot: UIView?

    init(_ controller: ArtifactPageController, _ look: Look) {
        (self.controller, self.look) = (controller, look)
        super.init(frame: .zero)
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
        if window != nil && isSeen { controller.attach(to: self, look) } else { controller.detach(self) }
    }

    func hold(_ view: UIView) {
        snapshot?.removeFromSuperview()
        snapshot = nil
        for existing in subviews where existing !== view {
            existing.removeFromSuperview()
        }
        guard view.superview !== self else { return }
        view.frame = bounds
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(view)
    }

    func freeze() {
        guard let shown = subviews.last, shown !== snapshot, let copy = shown.snapshotView(afterScreenUpdates: false) else { return }
        copy.frame = bounds
        copy.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(copy)
        snapshot = copy
    }

    func clear() {
        snapshot?.removeFromSuperview()
        snapshot = nil
    }
}

struct ArtifactPage: View {
    let thread: String?
    let artifactId: String
    let initialName: String
    let buttons: PanelButtons?
    let back: () -> Void
    var onStartThread: ((String?) -> Void)? = nil
    @State private var showPinPromote = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var state: ArtifactState? {
        guard let current = gateway.artifact.state, current.artifact == artifactId else { return nil }
        return current
    }

    private var title: String {
        state?.name ?? (initialName.isEmpty ? "Artifact" : initialName)
    }

    var body: some View {
        VStack(spacing: 0) {
            PanelHeader(title: title, subtitle: state?.scopeLabel, back: back) {
                if thread == nil, state?.deleted != true, let onStartThread {
                    PlainButton(words: "Start a thread") {
                        onStartThread(state?.project)
                    }
                    .fixedSize()
                }
                if let current = state, current.deleted != true {
                    Menu {
                        if let version = current.version, version > 1 {
                            Button("Restore version \(version - 1)") {
                                gateway.artifact.manage(action: "restore_version", version: version - 1, expectedVersion: version)
                            }
                        }
                        if let promote = current.promote {
                            Button(promote.label) {
                                gateway.artifact.manage(action: "promote", scopeKind: promote.scopeKind, scopeId: promote.scopeId)
                            }
                        }
                        if current.pinned == true {
                            Button("Unpin from sidebar") {
                                gateway.artifact.pin(artifact: artifactId, pinned: false)
                            }
                        } else if current.isThreadScoped != true {
                            Button("Pin to sidebar") {
                                gateway.artifact.pin(artifact: artifactId, pinned: true)
                            }
                        } else if !(current.pinPromoteOptions ?? []).isEmpty {
                            Button("Pin to sidebar") {
                                showPinPromote = true
                            }
                        }
                        Button("Reload") { gateway.artifact.reload() }
                        if current.evalPaused == true {
                            Button("Resume inspection") { gateway.artifact.resumeEval() }
                        } else {
                            Button("Pause inspection") { gateway.artifact.stopEval() }
                        }
                        if current.archived == true {
                            Button("Restore artifact") { gateway.artifact.manage(action: "restore_archived") }
                        } else {
                            Button("Archive") { gateway.artifact.manage(action: "archive") }
                        }
                    } label: {
                        Icon(name: "ellipsis", size: 18)
                            .foregroundStyle(look.quiet)
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("Artifact actions")
                }
                if let buttons { buttons }
            }
            if state?.inspecting == true {
                let agent = state?.inspectingAgent
                let label = (agent?.isEmpty == false) ? "\(agent!) inspecting" : "Agent inspecting"
                banner(label) {
                    PlainButton(words: "Stop") { gateway.artifact.stopEval() }
                }
            } else if state?.evalPaused == true {
                banner("Inspection paused") {
                    PlainButton(words: "Resume") { gateway.artifact.resumeEval() }
                }
            }
            if state?.archived == true {
                banner("Archived artifact") {
                    PlainButton(words: "Restore") { gateway.artifact.manage(action: "restore_archived") }
                }
            } else if let conflict = state?.conflict {
                banner(conflict.schemaMismatch ? "Updated to a newer structure" : "Updated elsewhere") {
                    HStack(spacing: 8) {
                        PlainButton(words: "Use latest") { gateway.artifact.resolveConflict(retryMine: false) }
                        if !conflict.schemaMismatch {
                            PlainButton(words: "Retry mine") { gateway.artifact.resolveConflict(retryMine: true) }
                        }
                    }
                }
            }
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(look.ink)
        .alert(
            gateway.artifact.confirmation?.question ?? "",
            isPresented: Binding(
                get: { gateway.artifact.confirmation != nil },
                set: { shown in
                    if !shown {
                        Task { @MainActor in
                            if let asked = gateway.artifact.confirmation {
                                gateway.artifact.answer(asked, false)
                            }
                        }
                    }
                }
            ),
            presenting: gateway.artifact.confirmation
        ) { asked in
            Button(asked.button) { gateway.artifact.answer(asked, true) }
            Button("Cancel", role: .cancel) { gateway.artifact.answer(asked, false) }
        }
        .confirmationDialog(
            "Promote before pinning?",
            isPresented: $showPinPromote,
            titleVisibility: .visible
        ) {
            ForEach(state?.pinPromoteOptions ?? [], id: \.label) { opt in
                Button(opt.label) {
                    gateway.artifact.manage(action: "promote_and_pin", scopeKind: opt.scopeKind, scopeId: opt.scopeId)
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Thread artifacts stay inside one thread. Promote “\(title)” to keep it in the sidebar.")
        }
        .onAppear { gateway.artifact.open(thread: thread, artifact: artifactId) }
        .onDisappear { gateway.artifact.closePanel() }
    }

    @ViewBuilder
    private var content: some View {
        if state?.deleted == true {
            Text("This artifact was deleted")
                .font(.control)
                .foregroundStyle(look.quiet)
                .padding(24)
        } else if let err = state?.error {
            VStack(spacing: 12) {
                FailedLine(words: err)
                PlainButton(words: "Retry") { gateway.artifact.reload() }
            }
            .padding(24)
        } else {
            ZStack {
                ArtifactWebView(controller: gateway.artifact, isSeen: true)
                if state == nil || state?.loading == true {
                    ProgressView()
                        .tint(look.quiet)
                }
            }
        }
    }

    private func banner<Actions: View>(_ text: String, @ViewBuilder actions: () -> Actions) -> some View {
        HStack(spacing: 10) {
            Text(text)
                .font(.note)
                .foregroundStyle(look.text)
                .lineLimit(2)
            Spacer(minLength: 8)
            actions()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(look.raise)
    }
}
