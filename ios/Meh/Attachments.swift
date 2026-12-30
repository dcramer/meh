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

struct StillAttaching: LocalizedError {
    var errorDescription: String? { "Still attaching a file. Give it a second." }
}

struct Brought {
    let name: String
    let at: URL
}

private struct PickedVideo: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { received in
            let ext = received.file.pathExtension.isEmpty ? "mov" : received.file.pathExtension
            return Self(url: try Brought.copy(received.file, ext))
        }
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
        return type?.conforms(to: .image) == true || type?.conforms(to: .audiovisualContent) == true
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
            if Camera.canTakePhoto { Button("Take photo", action: takePhoto) }
            Button("Photos") { picksPhotos = true }
            Button("Files") { picksFiles = true }
            if UIPasteboard.general.hasImages { Button("Paste picture", action: paste) }
        } label: {
            Icon(name: "paperclip", size: Size.iconAlone)
                .foregroundStyle(look.quiet)
                .frame(width: Size.row, height: Size.row)
                .contentShape(Rectangle())
        }
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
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
        gateway.attach(picked, to: draft) { item in
            let types = item.supportedContentTypes
            let isVideo = !types.contains { $0.conforms(to: .image) }
                && types.contains { $0.conforms(to: .movie) || $0.conforms(to: .video) }
            if isVideo, let video = try await item.loadTransferable(type: PickedVideo.self) {
                defer { try? FileManager.default.removeItem(at: video.url) }
                return try await Brought.file(at: video.url, name: "video.\(video.url.pathExtension)")
            }
            return try await item.loadTransferable(type: Data.self).flatMap { Brought.picture($0) }
        }
    }

    private func take(_ urls: [URL]) {
        gateway.attach(urls, to: draft) { try await Brought.file(at: $0) }
    }
}

extension Gateway {
    private static let mostFailuresTold = 3

    func attach<One: Sendable>(
        _ picked: [One], to draft: String, _ read: @escaping @Sendable (One) async throws -> Brought?
    ) {
        let epoch = gatewayEpoch
        Task {
            await arrives(in: draft) { set in
                var failures: [String] = []
                for one in picked {
                    let failure: String
                    do {
                        if let file = try await Task.detached(operation: { try await read(one) }).value {
                            try await attach(file, to: draft, of: set)
                            continue
                        }
                        failure = "Couldn't read that attachment."
                    } catch {
                        failure = error.localizedDescription
                    }
                    if !failures.contains(failure) {
                        failures.append(failure)
                        if failures.count <= Self.mostFailuresTold, gatewayEpoch == epoch {
                            toast(.failed, failure)
                        }
                    }
                }
            }
        }
    }
}

struct AttachedRow: View {
    let draft: String
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        if let all = gateway.attached[draft], !all.isEmpty {
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    ForEach(all) { AttachedCard(file: $0, draft: draft) }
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

    var body: some View {
        HStack(spacing: 8) {
            if let picture {
                Image(uiImage: picture)
                    .resizable()
                    .scaledToFill()
                    .frame(width: Self.side, height: Self.side)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.card - 5))
                    .accessibilityHidden(true)
            } else if !hasLooked, Thumbnail.isThere(for: file.name) {
                Color.clear.frame(width: Self.side, height: Self.side)
            } else {
                Icon(name: "file").foregroundStyle(look.quiet)
            }
            Text(file.name)
                .font(.control)
                .foregroundStyle(look.text)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: scale.holds(180))
                .fixedSize()
            IconButton(icon: "x", name: "Remove \(file.name)") { gateway.detach(file, from: draft) }
        }
        .padding(.leading, 5)
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
        .task(id: file) {
            if let path = file.path { picture = await Thumbnail.of(path) }
            hasLooked = true
        }
    }
}
