import AVFoundation
import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct Attached: Identifiable, Equatable {
    let id: String
    let name: String
    let path: String?

    static func all(_ said: Any?) -> [Attached] {
        (said as? [[String: Any]] ?? []).compactMap { file in
            guard let id = file["id"] as? String, let name = file["name"] as? String else { return nil }
            return Attached(id: id, name: name, path: file["path"] as? String)
        }
    }
}

struct PendingAttachment: Identifiable, Equatable {
    let id: UUID
    let name: String
    let isMedia: Bool
    var progress: Int?
}

struct StillAttaching: LocalizedError {
    var errorDescription: String? { "Still attaching a file. Try again in a moment." }
}

struct Brought: Sendable {
    let name: String
    let at: URL
}

private struct PickedVideo: Transferable, Sendable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { received in
            let ext = received.file.pathExtension.isEmpty ? "mov" : received.file.pathExtension
            return Self(url: try Brought.copy(received.file, ext))
        }
    }
}

private final class TransferBox: @unchecked Sendable {
    private let lock = NSLock()
    private var progress: Progress?
    private var observation: NSKeyValueObservation?
    private var cancelled = false

    func attach(_ progress: Progress, onProgress: @escaping @Sendable (Int?) -> Void) {
        let observation = progress.observe(\.fractionCompleted, options: [.new]) { item, _ in
            guard item.totalUnitCount > 0, item.fractionCompleted > 0 else { return }
            let percent = min(max(Int((item.fractionCompleted * 100).rounded()), 1), 99)
            onProgress(percent)
        }
        let shouldCancel: Bool = lock.withLock {
            self.progress = progress
            self.observation = observation
            return self.cancelled
        }
        if shouldCancel { progress.cancel() }
    }

    func finish() {
        lock.withLock {
            observation?.invalidate()
            observation = nil
            progress = nil
        }
    }

    func cancel() {
        let active: Progress? = lock.withLock {
            cancelled = true
            observation?.invalidate()
            observation = nil
            let current = progress
            progress = nil
            return current
        }
        active?.cancel()
    }
}

private func loadWithProgress<T: Transferable & Sendable>(
    _ item: PhotosPickerItem,
    as type: T.Type,
    onProgress: @escaping @Sendable (Int?) -> Void
) async throws -> T? {
    try Task.checkCancellation()
    let box = TransferBox()
    return try await withTaskCancellationHandler {
        try await withCheckedThrowingContinuation { continuation in
            let progress = item.loadTransferable(type: type) { result in
                box.finish()
                continuation.resume(with: result)
            }
            box.attach(progress, onProgress: onProgress)
        }
    } onCancel: {
        box.cancel()
    }
}

extension Brought {
    private static let longestSide = 2048

    static func picture(_ original: Data, name: String = "photo.jpg") -> Brought? {
        guard let source = CGImageSourceCreateWithData(original as CFData, nil),
            let image = small(source, longestSide),
            let data = UIImage(cgImage: image).jpegData(compressionQuality: 0.85)
        else { return nil }
        let at = fresh("jpg")
        guard (try? data.write(to: at)) != nil else { return nil }
        return Brought(name: name, at: at)
    }

    static func picture(_ copied: UIImage, name: String = "photo.jpg") -> Brought? {
        copied.jpegData(compressionQuality: 1).flatMap { picture($0, name: name) }
    }

    static func video(at url: URL, name: String) async throws -> Brought {
        guard let smaller = try await compressVideo(at: url) else { throw TooBig(name: name) }
        guard try size(smaller) <= mostBytes else {
            try? FileManager.default.removeItem(at: smaller)
            throw TooBig(name: name)
        }
        let stem = URL(fileURLWithPath: name).deletingPathExtension().lastPathComponent
        return Brought(name: (stem.isEmpty ? "video" : stem) + ".mp4", at: smaller)
    }

    static func file(at url: URL, name: String? = nil) async throws -> Brought {
        let isOurs = url.startAccessingSecurityScopedResource()
        defer { if isOurs { url.stopAccessingSecurityScopedResource() } }
        let name = name ?? url.lastPathComponent
        let type = UTType(filenameExtension: url.pathExtension)
        guard try size(url) <= mostBytes else {
            let isVideo = type?.conforms(to: .movie) == true || type?.conforms(to: .video) == true
            guard isVideo else { throw TooBig(name: name) }
            return try await video(at: url, name: name)
        }
        if type?.conforms(to: .heic) == true,
            let picture = picture(try Data(contentsOf: url), name: url.deletingPathExtension().lastPathComponent + ".jpg")
        {
            return picture
        }
        return Brought(name: name, at: try copy(url, url.pathExtension))
    }

    static func copy(_ url: URL, _ ext: String) throws -> URL {
        let copy = fresh(ext)
        try FileManager.default.copyItem(at: url, to: copy)
        return copy
    }

    private static func fresh(_ ext: String) -> URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension(ext)
    }

    private static func size(_ url: URL) throws -> Int {
        try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
    }

    private static let mostBytes = 20 * 1024 * 1024

    struct TooBig: LocalizedError {
        let name: String
        var errorDescription: String? { "Couldn't attach \(name): the limit is 20 MB." }
    }

    private static func compressVideo(at url: URL) async throws -> URL? {
        let destination = fresh("mp4")
        guard let session = AVAssetExportSession(asset: AVURLAsset(url: url), presetName: AVAssetExportPresetMediumQuality)
        else { return nil }
        session.shouldOptimizeForNetworkUse = true
        do {
            try await session.export(to: destination, as: .mp4)
            return destination
        } catch {
            try? FileManager.default.removeItem(at: destination)
            return nil
        }
    }
}

private func small(_ source: CGImageSource, _ side: Int) -> CGImage? {
    let options: [CFString: Any] = [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: side,
    ]
    return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
}

enum Thumbnail {
    private static let side = 120

    static func isThere(for name: String) -> Bool {
        let type = UTType(filenameExtension: URL(fileURLWithPath: name).pathExtension)
        return type?.conforms(to: .image) == true
            || type?.conforms(to: .movie) == true
            || type?.conforms(to: .video) == true
    }

    static func of(_ path: String) async -> UIImage? {
        let url = URL(fileURLWithPath: path)
        if let source = CGImageSourceCreateWithURL(url as CFURL, nil), let picture = small(source, side) {
            return UIImage(cgImage: picture)
        }
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: url))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: side, height: side)
        return (try? await generator.image(at: .zero).image).map { UIImage(cgImage: $0) }
    }
}

private struct CameraTarget: Identifiable {
    let id = UUID()
    let draft: String
}

struct AttachButton: View {
    let draft: String
    @State private var cameraTarget: CameraTarget?
    @State private var asksCamera = false
    @State private var picksPhotos = false
    @State private var picksFiles = false
    @State private var photos: [PhotosPickerItem] = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        Menu {
            if Camera.canTakePhoto { Button("Camera", action: takePhoto) }
            Button("Photos") { picksPhotos = true }
            Button("Files") { picksFiles = true }
            if UIPasteboard.general.hasImages { Button("Paste image", action: paste) }
        } label: {
            Icon(name: "paperclip", size: Size.iconAlone)
                .foregroundStyle(look.quiet)
                .frame(width: Size.row, height: Size.row)
                .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(Press())
        .accessibilityLabel("Attach files")
        .named("Attach files")
        .fullScreenCover(item: $cameraTarget) { target in
            CameraPicker { image in
                cameraTarget = nil
                gateway.attach([image], to: target.draft) { Brought.picture($0) }
            } cancelled: {
                cameraTarget = nil
            }
            .coversToasts()
        }
        .photosPicker(isPresented: $picksPhotos, selection: $photos, matching: .any(of: [.images, .videos]))
        .fileImporter(isPresented: $picksFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { picked in
            do { take(try picked.get()) } catch { gateway.toast(.failed, error.localizedDescription) }
        }
        .onChange(of: photos) {
            let picked = photos
            photos = []
            if !picked.isEmpty { take(picked) }
        }
    }

    private func takePhoto() {
        guard cameraTarget == nil, !asksCamera else { return }
        if Camera.isDenied {
            gateway.toast(
                .cant,
                "meh can't use the camera.",
                more: "Check Camera in Settings, under Privacy & Security."
            )
            return
        }
        let targetDraft = draft
        asksCamera = true
        Task {
            defer { asksCamera = false }
            if await Camera.ask() == .allowed, draft == targetDraft {
                cameraTarget = CameraTarget(draft: targetDraft)
            }
        }
    }

    private func paste() {
        let pictures = UIPasteboard.general.images ?? []
        gateway.attach(pictures, to: draft) { Brought.picture($0) }
    }

    private func take(_ picked: [PhotosPickerItem]) {
        gateway.attach(
            picked,
            to: draft,
            describe: { item in
                let types = item.supportedContentTypes
                let isVideo = !types.contains { $0.conforms(to: .image) }
                    && types.contains { $0.conforms(to: .movie) || $0.conforms(to: .video) }
                return (isVideo ? "video.mp4" : "photo.jpg", true)
            },
            read: { item, onProgress in
                let types = item.supportedContentTypes
                let isVideo = !types.contains { $0.conforms(to: .image) }
                    && types.contains { $0.conforms(to: .movie) || $0.conforms(to: .video) }
                if isVideo, let video = try await loadWithProgress(item, as: PickedVideo.self, onProgress: onProgress) {
                    defer { try? FileManager.default.removeItem(at: video.url) }
                    onProgress(nil)
                    return try await Brought.file(at: video.url, name: "video.\(video.url.pathExtension)")
                }
                return try await loadWithProgress(item, as: Data.self, onProgress: onProgress)
                    .flatMap { Brought.picture($0) }
            }
        )
    }

    private func take(_ urls: [URL]) {
        gateway.attach(
            urls,
            to: draft,
            describe: { url in
                let name = url.lastPathComponent
                return (name.isEmpty ? "attachment" : name, Thumbnail.isThere(for: name))
            },
            read: { url, _ in try await Brought.file(at: url) }
        )
    }
}

extension Gateway {
    private static let mostFailuresTold = 3

    func attach<One: Sendable>(
        _ picked: [One],
        to draft: String,
        name: String = "photo.jpg",
        isMedia: Bool = true,
        _ read: @escaping @Sendable (One) async throws -> Brought?
    ) {
        attach(picked, to: draft, describe: { _ in (name, isMedia) }, read: { one, _ in try await read(one) })
    }

    func attach<One: Sendable>(
        _ picked: [One],
        to draft: String,
        describe: (One) -> (name: String, isMedia: Bool),
        read: @escaping @Sendable (One, @escaping @Sendable (Int?) -> Void) async throws -> Brought?
    ) {
        guard !picked.isEmpty else { return }
        let epoch = gatewayEpoch
        let queued = picked.map { one -> (PendingAttachment, One) in
            let info = describe(one)
            return (PendingAttachment(id: UUID(), name: info.name, isMedia: info.isMedia, progress: nil), one)
        }
        let version = beginPending(queued.map(\.0), in: draft)
        Task {
            var failures: [String] = []
            for (pending, one) in queued {
                guard isPending(pending.id, in: draft) else { continue }
                let id = pending.id
                let onProgress: @Sendable (Int?) -> Void = { [weak gateway = self] percent in
                    Task { @MainActor [weak gateway] in
                        gateway?.updatePendingProgress(id, in: draft, progress: percent)
                    }
                }
                let worker = Task.detached(operation: { try await read(one, onProgress) })
                setPendingCancel(id, in: draft) { worker.cancel() }
                let failure: String?
                do {
                    let brought = try await worker.value
                    guard isPending(id, in: draft) else {
                        if let brought { try? FileManager.default.removeItem(at: brought.at) }
                        continue
                    }
                    if let file = brought {
                        let attachedId = try await attach(file, to: draft, of: version)
                        if let attachedId, !isPending(id, in: draft) {
                            detach(fileId: attachedId, from: draft)
                        }
                        failure = nil
                    } else {
                        failure = "Couldn't read that attachment."
                    }
                } catch is CancellationError {
                    failure = nil
                } catch {
                    let nsError = error as NSError
                    let isUserCancel = nsError.domain == NSCocoaErrorDomain && nsError.code == NSUserCancelledError
                    failure = isUserCancel || !isPending(id, in: draft) ? nil : error.localizedDescription
                }
                let wasPending = isPending(id, in: draft)
                finishPending(id, in: draft)
                if wasPending, let failure, !failures.contains(failure) {
                    failures.append(failure)
                    if failures.count <= Self.mostFailuresTold, gatewayEpoch == epoch {
                        toast(.failed, failure)
                    }
                }
            }
        }
    }
}

struct AttachedRow: View {
    let draft: String
    @Environment(Gateway.self) private var gateway

    var body: some View {
        let all = gateway.attached[draft] ?? []
        let pending = gateway.pendingAttachments[draft] ?? []
        if !all.isEmpty || !pending.isEmpty {
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    ForEach(all) { AttachedCard(file: $0, draft: draft) }
                    ForEach(pending) { PendingAttachedCard(item: $0, draft: draft) }
                }
            }
            .scrollIndicators(.hidden)
        }
    }
}

private struct AttachedCard: View {
    private static let side: CGFloat = 34

    let file: Attached
    let draft: String
    @State private var picture: UIImage?
    @State private var hasLooked = false
    @Environment(Gateway.self) private var gateway
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var isMedia: Bool { Thumbnail.isThere(for: file.name) }

    var body: some View {
        Group {
            if isMedia && (picture != nil || !hasLooked) {
                HStack(spacing: 2) {
                    Group {
                        if let picture {
                            Image(uiImage: picture)
                                .resizable()
                                .scaledToFill()
                        } else {
                            look.raise
                        }
                    }
                    .frame(width: Self.side, height: Self.side)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.card - 5))
                    .accessibilityHidden(true)
                    IconButton(icon: "x", name: "Remove \(file.name)") { gateway.detach(file, from: draft) }
                }
                .padding(.leading, 5)
            } else {
                HStack(spacing: 8) {
                    Icon(name: "file").foregroundStyle(look.quiet)
                    Text(file.name)
                        .font(.control)
                        .foregroundStyle(look.text)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: scale.holds(180))
                        .fixedSize()
                    IconButton(icon: "x", name: "Remove \(file.name)") { gateway.detach(file, from: draft) }
                }
                .padding(.leading, 12)
            }
        }
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
        .task(id: file) {
            if isMedia, let path = file.path { picture = await Thumbnail.of(path) }
            hasLooked = true
        }
    }
}

private struct PendingAttachedCard: View {
    private static let side: CGFloat = 34

    let item: PendingAttachment
    let draft: String
    @Environment(Gateway.self) private var gateway
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        Group {
            if item.isMedia {
                HStack(spacing: 2) {
                    ZStack {
                        look.raise
                        if let progress = item.progress {
                            Ring(percent: progress, size: 16, colour: look.quiet, track: look.line)
                        } else {
                            Spinner(size: 15)
                        }
                    }
                    .frame(width: Self.side, height: Self.side)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.card - 5))
                    .accessibilityHidden(true)
                    IconButton(icon: "x", name: "Cancel \(item.name)") {
                        gateway.cancelPending(item.id, in: draft)
                    }
                }
                .padding(.leading, 5)
            } else {
                HStack(spacing: 8) {
                    Spinner(size: 15)
                        .accessibilityHidden(true)
                    Text(item.name)
                        .font(.control)
                        .foregroundStyle(look.quiet)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: scale.holds(180))
                        .fixedSize()
                    IconButton(icon: "x", name: "Cancel \(item.name)") {
                        gateway.cancelPending(item.id, in: draft)
                    }
                }
                .padding(.leading, 12)
            }
        }
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}
