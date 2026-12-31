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

struct ArtifactMoveTarget: Decodable, Equatable, Identifiable, Sendable {
    let name: String
    let label: String
    let icon: String
    let scopeKind: String
    let scopeId: String
    var id: String { "\(scopeKind):\(scopeId)" }
}

struct ArtifactParentThread: Decodable, Equatable, Sendable {
    let thread: String
    let label: String
}

struct ArtifactDiagnosticItem: Decodable, Equatable, Identifiable, Sendable {
    let message: String
    let source: String?
    let line: Int?
    var id: String { "\(message)-\(source ?? "")-\(line ?? 0)" }
}

struct ArtifactVersionItem: Decodable, Equatable, Identifiable, Sendable {
    let version: Int
    let note: String?
    let stateSchemaVersion: Int
    let hasCheckpoint: Bool
    let when: String
    var id: Int { version }
}

struct ArtifactPreviewState: Decodable, Equatable, Sendable {
    let version: Int
    let stateSchemaVersion: Int
    let hasCheckpoint: Bool
}

struct ArtifactSourceFile: Decodable, Equatable, Identifiable, Sendable {
    let name: String
    let content: String
    var id: String { name }
}

struct ArtifactExtensionItem: Decodable, Equatable, Identifiable, Sendable {
    let ext: String
    let name: String
    let icon: String
    let says: String
    let tone: PanelTone?
    var id: String { ext }

    private enum CodingKeys: String, CodingKey {
        case ext = "extension"
        case name, icon, says, tone
    }
}

private struct ArtifactSourceHeard: Decodable {
    let artifact: String
    let files: [ArtifactSourceFile]
}

struct ArtifactState: Decodable, Equatable, Sendable {
    let open: Bool
    let thread: String?
    let artifact: String?
    let project: String?
    let name: String?
    let icon: String?
    let version: Int?
    let stateSchemaVersion: Int?
    let stateRev: Int?
    let scopeLabel: String?
    let parentThread: ArtifactParentThread?
    let isThreadScoped: Bool?
    let pinned: Bool?
    let archived: Bool?
    let deleted: Bool?
    let loading: Bool?
    let updating: Bool?
    let error: String?
    let diagnostics: [ArtifactDiagnosticItem]?
    let fixPrompt: String?
    let inspecting: Bool?
    let inspectingAgent: String?
    let evalPaused: Bool?
    let conflict: ArtifactConflict?
    let moveTargets: [ArtifactMoveTarget]?
    let pinPromoteOptions: [ArtifactPromote]?
    let versions: [ArtifactVersionItem]?
    let versionsLoading: Bool?
    let versionsError: String?
    let preview: ArtifactPreviewState?
    let previewLoading: Int?
    let extensions: [ArtifactExtensionItem]?
}

@MainActor
@Observable
final class ArtifactPageController {
    static let name = "artifact"
    private static let keepsHostFor = Duration.seconds(60)

    struct Confirmation: Identifiable {
        let number: Int
        let question: String
        let button: String
        var id: Int { number }
    }

    var state: ArtifactState?
    var sourceFiles: [ArtifactSourceFile] = []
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

    func handle(source data: Data) {
        if let decoded = Gateway.read(ArtifactSourceHeard.self, from: data) {
            sourceFiles = decoded.files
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
        guard confirmation?.number == asked.number else { return }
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

    func rename(artifact: String, name: String) {
        gateway?.tell(["ask": "rename_artifact", "artifact": artifact, "name": name])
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

    func manage(
        action: String,
        version: Int? = nil,
        expectedVersion: Int? = nil,
        expectedStateRev: Int? = nil,
        scopeKind: String? = nil,
        scopeId: String? = nil
    ) {
        var payload: [String: Any] = ["ask": "artifact_manage", "action": action]
        if let version { payload["version"] = version }
        if let expectedVersion { payload["expected_version"] = expectedVersion }
        if let expectedStateRev { payload["expected_state_rev"] = expectedStateRev }
        if let scopeKind { payload["scope_kind"] = scopeKind }
        if let scopeId { payload["scope_id"] = scopeId }
        gateway?.tell(payload)
    }

    func listVersions() {
        gateway?.tell(["ask": "artifact_list_versions"])
    }

    func previewVersion(_ version: Int?) {
        var payload: [String: Any] = ["ask": "artifact_preview_version"]
        if let version { payload["version"] = version }
        gateway?.tell(payload)
    }

    func readSource() {
        gateway?.tell(["ask": "artifact_read_source"])
    }

    func exportHtml(includeState: Bool) {
        gateway?.tell(["ask": "artifact_export_html", "include_state": includeState])
    }

    func deleteActive() {
        gateway?.tell(["ask": "artifact_delete"])
    }

    func compose(thread: String?, artifact: String, name: String, text: String? = nil) {
        gateway?.keepDrafts()
        var payload: [String: Any] = [
            "ask": "artifact_compose",
            "artifact": artifact,
            "name": name,
            "attaching_new": gateway?.isArriving(Gateway.newThread) ?? false,
            "attaching_thread": thread.flatMap { gateway?.isArriving($0) } ?? false,
        ]
        if let thread { payload["thread"] = thread }
        if let text { payload["text"] = text }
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
    var onOpenThread: ((String) -> Void)? = nil
    @State private var showPinPromote = false
    @State private var showErrorDetails = false
    @State private var showHistory = false
    @State private var showSource = false
    @State private var openExtension: ArtifactExtensionItem?
    @State private var selectedSourceFile: String?
    @State private var showExportDialog = false
    @State private var exportIncludeState = false
    @State private var showDeleteConfirm = false
    @State private var showRename = false
    @State private var pendingRestore: ArtifactVersionItem?
    @State private var restoreCandidate: ArtifactVersionItem?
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
                if state?.updating == true {
                    Text("Updating")
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(look.raise, in: Capsule())
                }
                if let current = state, current.deleted != true {
                    let exts = current.extensions ?? []
                    if let activeExt = activeToneExtension(in: exts) {
                        let label = activeExt.says.isEmpty ? activeExt.name : activeExt.says
                        let dotTone: String? = switch activeExt.tone {
                        case .bad: "bad"
                        case .warn: "warn"
                        default: nil
                        }
                        IconButton(
                            icon: activeExt.icon.isEmpty ? "globe" : activeExt.icon,
                            name: label,
                            says: label,
                            unreadTone: dotTone,
                            cutout: look.ink
                        ) {
                            openExtension = activeExt
                        }
                    }
                    Menu {
                        if gateway.canOperate {
                            Button("Ask") {
                                gateway.artifact.compose(thread: thread, artifact: artifactId, name: title)
                            }
                            Button("Rename") {
                                showRename = true
                            }
                        }
                        if thread == nil, let parent = current.parentThread, let onOpenThread {
                            Button(parent.label) {
                                onOpenThread(parent.thread)
                            }
                        }
                        ForEach(exts) { item in
                            Button(item.says.isEmpty ? item.name : item.says) {
                                openExtension = item
                            }
                        }
                        if current.pinned == true {
                            Button("Unpin from sidebar") {
                                gateway.artifact.pin(artifact: artifactId, pinned: false)
                            }
                        } else if current.archived != true {
                            if current.isThreadScoped != true {
                                Button("Pin to sidebar") {
                                    gateway.artifact.pin(artifact: artifactId, pinned: true)
                                }
                            } else if !(current.pinPromoteOptions ?? []).isEmpty {
                                Button("Pin to sidebar") {
                                    showPinPromote = true
                                }
                            }
                        }
                        let targets = current.moveTargets ?? []
                        if targets.count >= 2 {
                            Menu("Move to") {
                                ForEach(targets) { dest in
                                    Button(dest.name) {
                                        gateway.artifact.manage(action: "promote", scopeKind: dest.scopeKind, scopeId: dest.scopeId)
                                    }
                                }
                            }
                        } else if let only = targets.first {
                            Button(only.label) {
                                gateway.artifact.manage(action: "promote", scopeKind: only.scopeKind, scopeId: only.scopeId)
                            }
                        }
                        Button("Version history…") {
                            gateway.artifact.listVersions()
                            showHistory = true
                        }
                        Button("View source") {
                            gateway.artifact.readSource()
                            showSource = true
                        }
                        Button("Export HTML…") {
                            exportIncludeState = false
                            showExportDialog = true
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
                        Button("Delete…", role: .destructive) {
                            showDeleteConfirm = true
                        }
                    } label: {
                        Icon(name: "ellipsis", size: Size.iconAlone)
                            .foregroundStyle(look.quiet)
                            .frame(width: Size.row, height: Size.row)
                            .contentShape(Rectangle())
                    }
                    .menuIndicator(.hidden)
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .accessibilityLabel("Artifact actions")
                    .named("Artifact actions")
                }
                if let buttons { buttons }
            }
            if let preview = state?.preview {
                banner("Previewing v\(preview.version) · Read-only") {
                    HStack(spacing: 8) {
                        PlainButton(words: "Back to latest") {
                            gateway.artifact.previewVersion(nil)
                        }
                        PlainButton(words: "Restore…") {
                            restoreCandidate = ArtifactVersionItem(
                                version: preview.version,
                                note: nil,
                                stateSchemaVersion: preview.stateSchemaVersion,
                                hasCheckpoint: preview.hasCheckpoint,
                                when: ""
                            )
                        }
                    }
                }
            }
            if state?.preview == nil, let diags = state?.diagnostics, !diags.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(look.failed)
                            .frame(width: 7, height: 7)
                        Text(diags.count > 1 ? "\(diags[0].message) (+\(diags.count - 1) more)" : diags[0].message)
                            .font(.note)
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        Button(showErrorDetails ? "Hide" : "Details") {
                            showErrorDetails.toggle()
                        }
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        if gateway.canOperate {
                            PlainButton(words: "Fix") {
                                if let fixPrompt = state?.fixPrompt, !fixPrompt.isEmpty {
                                    gateway.artifact.compose(
                                        thread: thread,
                                        artifact: artifactId,
                                        name: title,
                                        text: fixPrompt
                                    )
                                }
                            }
                        }
                    }
                    if showErrorDetails {
                        ForEach(diags) { diag in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(diag.message)
                                    .font(.system(size: Size.fine, design: .monospaced))
                                    .foregroundStyle(look.text)
                                if let src = diag.source, !src.isEmpty {
                                    Text(diag.line.map { "\(src):\($0)" } ?? src)
                                        .font(.system(size: Size.fine, design: .monospaced))
                                        .foregroundStyle(look.quiet)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(6)
                            .background(look.ink, in: RoundedRectangle(cornerRadius: Rounded.small))
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(look.raise)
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
        .sheet(item: confirmation) { asked in
            ConfirmAction(title: asked.question, button: asked.button) { gateway.artifact.answer(asked, true) }
        }
        .sheet(isPresented: $showPinPromote) {
            ChooseAction(
                title: "Move before pinning?",
                says: "Thread artifacts stay inside one thread. Move “\(title)” first to pin it to the sidebar.",
                choices: (state?.pinPromoteOptions ?? []).map { option in
                    .init(words: option.label) {
                        gateway.artifact.manage(
                            action: "promote_and_pin", scopeKind: option.scopeKind, scopeId: option.scopeId)
                    }
                })
        }
        .sheet(isPresented: $showDeleteConfirm) {
            ConfirmAction(
                title: "Delete “\(title)”?", button: "Delete artifact",
                says: "This artifact, its version history, and saved data are gone for good.", removes: true,
                confirm: gateway.artifact.deleteActive)
        }
        .sheet(isPresented: $showRename) {
            NameDialog(title: "Rename this artifact", action: "Rename", label: "Name", initial: title) { name in
                if name != title { gateway.artifact.rename(artifact: artifactId, name: name) }
            }
        }
        .sheet(item: $restoreCandidate) { version in
            ChooseAction(
                title: "Restore version \(version.version)?", says: whatRestoringDoes(version), choices: waysToRestore(version))
        }
        .sheet(isPresented: $showHistory, onDismiss: {
            if let next = pendingRestore {
                pendingRestore = nil
                restoreCandidate = next
            }
        }) {
            NavigationStack {
                List {
                    if state?.versionsLoading == true && (state?.versions ?? []).isEmpty {
                        ProgressView()
                    } else if let err = state?.versionsError {
                        Text(err).foregroundStyle(look.failed)
                    } else {
                        ForEach(state?.versions ?? []) { ver in
                            let isCurrent = ver.version == state?.version
                            HStack {
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack(spacing: 6) {
                                        Text("v\(ver.version)").font(.headline)
                                        if isCurrent {
                                            Text("Current").font(.caption).foregroundStyle(look.quiet)
                                        }
                                    }
                                    if let note = ver.note, !note.isEmpty {
                                        Text(note).font(.subheadline)
                                    }
                                    Text(
                                        ["schema v\(ver.stateSchemaVersion)", ver.hasCheckpoint ? "checkpoint" : "", ver.when]
                                            .filter { !$0.isEmpty }
                                            .joined(separator: " · ")
                                    )
                                    .font(.caption)
                                    .foregroundStyle(look.quiet)
                                }
                                Spacer()
                                if !isCurrent {
                                    Button("Preview") {
                                        gateway.artifact.previewVersion(ver.version)
                                        showHistory = false
                                    }
                                    .buttonStyle(.bordered)
                                    Button("Restore") {
                                        pendingRestore = ver
                                        showHistory = false
                                    }
                                    .buttonStyle(.borderedProminent)
                                }
                            }
                        }
                    }
                }
                .navigationTitle("Version history")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Close") { showHistory = false }
                    }
                }
            }
        }
        .sheet(isPresented: $showSource) {
            NavigationStack {
                let files = gateway.artifact.sourceFiles
                let current = files.first(where: { $0.name == selectedSourceFile }) ?? files.first
                VStack(spacing: 0) {
                    if files.count > 1 {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 8) {
                                ForEach(files) { file in
                                    Button(file.name) {
                                        selectedSourceFile = file.name
                                    }
                                    .buttonStyle(.bordered)
                                }
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 8)
                        }
                    }
                    ScrollView {
                        Text(current?.content ?? "No source files loaded.")
                            .font(.system(size: Size.note, design: .monospaced))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(14)
                            .textSelection(.enabled)
                    }
                }
                .navigationTitle(current?.name ?? "Source")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Close") { showSource = false }
                    }
                    if let content = current?.content {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Copy") { UIPasteboard.general.string = content }
                        }
                    }
                }
            }
        }
        .sheet(isPresented: $showExportDialog) {
            ConfirmAction(title: "Export HTML", button: "Export") {
                gateway.artifact.exportHtml(includeState: exportIncludeState)
            } content: {
                DialogText(words: "Exports a standalone HTML file with local assets inlined.")
                includesSavedData
            }
        }
        .sheet(item: $openExtension) { item in
            ArtifactExtensionSheet(artifactId: artifactId, artifactName: title, item: item) {
                openExtension = nil
            }
        }
        .onAppear { gateway.artifact.open(thread: thread, artifact: artifactId) }
        .onDisappear { gateway.artifact.closePanel() }
    }

    private var confirmation: Binding<ArtifactPageController.Confirmation?> {
        let asked = gateway.artifact.confirmation
        return Binding(get: { asked }, set: { if $0 == nil, let asked { gateway.artifact.answer(asked, false) } })
    }

    private var includesSavedData: some View {
        Button {
            exportIncludeState.toggle()
        } label: {
            HStack(spacing: 14) {
                Text("Include current saved data")
                    .font(.control)
                    .foregroundStyle(look.text)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 8)
                Switch(isOn: exportIncludeState)
            }
            .holdsText()
            .contentShape(Rectangle())
        }
        .buttonStyle(Press())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Include current saved data")
        .accessibilityValue(exportIncludeState ? "On" : "Off")
        .accessibilityAddTraits([.isButton, .isToggle])
        .named("Include current saved data")
    }

    private func whatRestoringDoes(_ version: ArtifactVersionItem) -> String {
        let current = state?.stateSchemaVersion ?? 1
        let (number, schema) = (version.version, version.stateSchemaVersion)
        if schema != current, !version.hasCheckpoint {
            return "Version \(number) uses schema v\(schema) (current is v\(current)) and has no saved data checkpoint to restore."
        }
        if schema != current {
            return "Saved data schema changed (v\(schema) → v\(current)), so code-only restore isn't safe."
        }
        if version.hasCheckpoint {
            return "Restore code from v\(number) (keeping your current saved data), or restore both code and saved data from its checkpoint."
        }
        return "Restore code from v\(number). Your current saved data stays as is."
    }

    private func waysToRestore(_ version: ArtifactVersionItem) -> [DialogChoice] {
        let (latest, revision) = (state?.version, state?.stateRev)
        var ways: [DialogChoice] = []
        if version.stateSchemaVersion == state?.stateSchemaVersion ?? 1 {
            ways.append(DialogChoice(words: "Restore code only") {
                gateway.artifact.manage(action: "restore_version", version: version.version, expectedVersion: latest)
            })
        }
        if version.hasCheckpoint {
            ways.append(DialogChoice(words: "Restore code & data") {
                gateway.artifact.manage(
                    action: "restore_checkpoint", version: version.version, expectedVersion: latest,
                    expectedStateRev: revision)
            })
        }
        return ways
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

    private func activeToneExtension(in items: [ArtifactExtensionItem]) -> ArtifactExtensionItem? {
        for wanted: PanelTone in [.bad, .warn, .good] {
            if let found = items.first(where: { $0.tone == wanted }) {
                return found
            }
        }
        return nil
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

private struct ArtifactExtensionSheet: View {
    let artifactId: String
    let artifactName: String
    let item: ArtifactExtensionItem
    let close: () -> Void
    @State private var looking: Looking?
    @State private var pages = UUID()
    @Environment(Gateway.self) private var gateway

    init(artifactId: String, artifactName: String, item: ArtifactExtensionItem, close: @escaping () -> Void) {
        self.artifactId = artifactId
        self.artifactName = artifactName
        self.item = item
        self.close = close
        _looking = State(initialValue: Looking(on: Where(artifact: artifactId, extension: item.ext), name: item.name))
    }

    private var onScreen: Looks.OnScreen? {
        looking.map { .look(.init(looking: $0)) }
    }

    private var stepBack: (() -> Void)? {
        guard let steps = looking?.steps.count, steps > 1 else { return nil }
        return { looking?.keeps(first: steps - 1) }
    }

    var body: some View {
        DialogSheet(
            title: item.name, subtitle: artifactName, badge: item.icon.isEmpty ? "globe" : item.icon, scrolls: false,
            back: stepBack
        ) {
            if let current = looking {
                LooksAt(
                    looking: $looking,
                    number: current.now.number,
                    again: {
                        if let onScreen { gateway.looks.shows(onScreen, in: pages, again: true) }
                    },
                    open: { _ in },
                    isDialog: true
                ) { _, _, _ in
                    EmptyView()
                }
            }
        } footer: {
            EmptyView()
        }
        .modifier(FollowsLooks(looking: $looking, onScreen: onScreen, pages: pages, leave: close))
    }
}
