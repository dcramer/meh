import AVFoundation
import ImageIO
import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

struct Attached: Identifiable {
    let id = UUID()
    let name: String
    let data: Data
    let picture: UIImage?

    var said: [String: String] { ["name": name, "data": data.base64EncodedString()] }
}

private struct PickedVideo: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .movie) { received in
            let ext = received.file.pathExtension.isEmpty ? "mov" : received.file.pathExtension
            let copy = FileManager.default.temporaryDirectory
                .appendingPathComponent(UUID().uuidString)
                .appendingPathExtension(ext)
            try FileManager.default.copyItem(at: received.file, to: copy)
            return Self(url: copy)
        }
    }
}

extension Attached {
    private static let longestSide = 2048
    private static let preview = 120

    static func picture(_ original: Data, name: String = "photo.jpg") -> Attached? {
        guard let source = CGImageSourceCreateWithData(original as CFData, nil),
            let image = small(source, longestSide),
            let data = UIImage(cgImage: image).jpegData(compressionQuality: 0.85)
        else { return nil }
        return Attached(name: name, data: data, picture: small(source, preview).map { UIImage(cgImage: $0) })
    }

    static func picture(_ copied: UIImage, name: String = "photo.jpg") -> Attached? {
        copied.jpegData(compressionQuality: 1).flatMap { picture($0, name: name) }
    }

    static func file(_ data: Data, name: String) -> Attached {
        let source = CGImageSourceCreateWithData(data as CFData, nil)
        return Attached(
            name: name, data: data, picture: source.flatMap { small($0, preview) }.map { UIImage(cgImage: $0) })
    }

    static func video(at url: URL, name: String) async throws -> Attached {
        let bytes = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        if bytes <= mostBytes {
            let data = try Data(contentsOf: url)
            return Attached(name: name, data: data, picture: await videoPreview(at: url))
        }
        guard let smaller = try await compressVideo(at: url) else { throw TooBig(name: name) }
        defer { try? FileManager.default.removeItem(at: smaller) }
        let compressedBytes = try smaller.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        guard compressedBytes <= mostBytes else { throw TooBig(name: name) }
        let data = try Data(contentsOf: smaller)
        let stem = URL(fileURLWithPath: name).deletingPathExtension().lastPathComponent
        let mp4 = (stem.isEmpty ? "video" : stem) + ".mp4"
        return Attached(name: mp4, data: data, picture: await videoPreview(at: smaller))
    }

    static func file(at url: URL) async throws -> Attached {
        let isOurs = url.startAccessingSecurityScopedResource()
        defer { if isOurs { url.stopAccessingSecurityScopedResource() } }
        let name = url.lastPathComponent
        let type = UTType(filenameExtension: url.pathExtension)
        if type?.conforms(to: .movie) == true || type?.conforms(to: .video) == true {
            return try await video(at: url, name: name)
        }
        let bytes = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        guard bytes <= mostBytes else { throw TooBig(name: name) }
        let data = try Data(contentsOf: url)
        if type?.conforms(to: .heic) == true,
            let picture = picture(data, name: url.deletingPathExtension().lastPathComponent + ".jpg")
        {
            return picture
        }
        return file(data, name: name)
    }

    private static let mostBytes = 20 * 1024 * 1024

    struct TooBig: LocalizedError {
        let name: String
        var errorDescription: String? { "Couldn't attach \(name): the limit is 20 MB." }
    }

    private static func videoPreview(at url: URL) async -> UIImage? {
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: url))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: preview, height: preview)
        guard let frame = try? await generator.image(at: .zero).image else { return nil }
        return UIImage(cgImage: frame)
    }

    private static func compressVideo(at url: URL) async throws -> URL? {
        let destination = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("mp4")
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

    private static func small(_ source: CGImageSource, _ side: Int) -> CGImage? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: side,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}

struct AttachButton: View {
    let draft: String
    @State private var picksPhotos = false
    @State private var picksFiles = false
    @State private var photos: [PhotosPickerItem] = []
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        Menu {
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
        .photosPicker(isPresented: $picksPhotos, selection: $photos, matching: .any(of: [.images, .videos]))
        .fileImporter(isPresented: $picksFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { picked in
            do { take(try picked.get()) } catch { gateway.trouble = error.localizedDescription }
        }
        .onChange(of: photos) {
            let picked = photos
            photos = []
            if !picked.isEmpty { take(picked) }
        }
    }

    private func paste() {
        let pictures = UIPasteboard.general.images ?? []
        gateway.attach(to: draft) { pictures.map { Attached.picture($0) } }
    }

    private func take(_ picked: [PhotosPickerItem]) {
        gateway.attach(to: draft) {
            var all: [Attached?] = []
            for item in picked {
                let types = item.supportedContentTypes
                let isVideo = !types.contains { $0.conforms(to: .image) }
                    && types.contains { $0.conforms(to: .movie) || $0.conforms(to: .video) }
                if isVideo, let video = try await item.loadTransferable(type: PickedVideo.self) {
                    defer { try? FileManager.default.removeItem(at: video.url) }
                    let ext = video.url.pathExtension.isEmpty ? "mov" : video.url.pathExtension
                    all.append(try await Attached.video(at: video.url, name: "video.\(ext)"))
                } else {
                    let data = try await item.loadTransferable(type: Data.self)
                    all.append(data.flatMap { Attached.picture($0) })
                }
            }
            return all
        }
    }

    private func take(_ urls: [URL]) {
        gateway.attach(to: draft) {
            var all: [Attached?] = []
            for url in urls {
                all.append(try await Attached.file(at: url))
            }
            return all
        }
    }
}

extension Gateway {
    func attach(to draft: String, _ read: @escaping @Sendable () async throws -> [Attached?]) {
        Task {
            do {
                let all = try await Task.detached(operation: read).value
                attached[draft, default: []] += all.compactMap(\.self)
                if all.contains(where: { $0 == nil }) { trouble = "Couldn't read that attachment." }
            } catch {
                trouble = error.localizedDescription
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
                    ForEach(all) { card($0) }
                }
            }
            .scrollIndicators(.hidden)
        }
    }

    private func card(_ one: Attached) -> some View {
        HStack(spacing: 8) {
            if let picture = one.picture {
                Image(uiImage: picture)
                    .resizable()
                    .scaledToFill()
                    .frame(width: 34, height: 34)
                    .clipShape(RoundedRectangle(cornerRadius: Rounded.card - 5))
                    .accessibilityHidden(true)
            } else {
                Icon(name: "file").foregroundStyle(look.quiet)
            }
            Text(one.name)
                .font(.control)
                .foregroundStyle(look.text)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: 180)
                .fixedSize()
            IconButton(icon: "x", name: "Remove \(one.name)") {
                gateway.attached[draft]?.removeAll { $0.id == one.id }
            }
        }
        .padding(.leading, 5)
        .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.card))
    }
}
