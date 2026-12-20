import CoreMedia
import ImageIO
import MehPhone
import UIKit
import VideoToolbox

struct Frame: Sendable {
    let bytes: Data
    let isVideo: Bool
    let size: CGSize

    init?(_ seen: MehSeen) {
        guard let bytes = seen.bytes, seen.width > 0, seen.height > 0 else { return nil }
        self.bytes = Data(bytes: bytes, count: seen.count)
        isVideo = seen.is_video
        size = CGSize(width: Int(seen.width), height: Int(seen.height))
    }
}

struct Still: @unchecked Sendable {
    enum Pixels {
        case picture(CGImage)
        case video(CVPixelBuffer)
    }

    let pixels: Pixels
    let size: CGSize

    var contents: Any? {
        switch pixels {
        case .picture(let picture): picture
        case .video(let buffer): CVPixelBufferGetIOSurface(buffer)?.takeUnretainedValue()
        }
    }

    var image: UIImage? {
        switch pixels {
        case .picture(let picture): return UIImage(cgImage: picture)
        case .video(let buffer):
            var image: CGImage?
            VTCreateCGImageFromCVPixelBuffer(buffer, options: nil, imageOut: &image)
            return image.map { UIImage(cgImage: $0) }
        }
    }
}

typealias Stills = AsyncThrowingStream<Still, any Error>

final class Film: @unchecked Sendable {
    private let queue = DispatchQueue(label: "tools.meh.film", qos: .userInteractive)
    private let shows: Stills.Continuation
    private var video = Video()

    init(_ shows: Stills.Continuation) { self.shows = shows }

    func take(_ frame: Frame) {
        queue.async { [self] in
            do {
                let pixels = try frame.isVideo ? video.decode(frame.bytes).map(Still.Pixels.video) : Self.picture(frame.bytes)
                if let pixels { shows.yield(Still(pixels: pixels, size: frame.size)) }
            } catch {
                shows.finish(throwing: error)
            }
        }
    }

    private static func picture(_ jpeg: Data) -> Still.Pixels? {
        let now = [kCGImageSourceShouldCacheImmediately: true] as CFDictionary
        return CGImageSourceCreateWithData(jpeg as CFData, nil)
            .flatMap { CGImageSourceCreateImageAtIndex($0, 0, now) }
            .map(Still.Pixels.picture)
    }
}

struct CantDecode: Error {
    let status: OSStatus

    static func check(_ status: OSStatus) throws {
        if status != noErr { throw CantDecode(status: status) }
    }
}

private final class Video {
    private struct Sets: Equatable {
        let sequence: Data
        let picture: Data
    }

    private var sets: Sets?
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?

    deinit { end() }

    func decode(_ stream: Data) throws -> CVPixelBuffer? {
        let parts = Parts(of: stream)
        if let sequence = parts.sequence, let picture = parts.picture {
            try start(Sets(sequence: sequence, picture: picture))
        }
        guard let session, let format, !parts.slices.isEmpty else { return nil }
        nonisolated(unsafe) var decoded: Result<CVPixelBuffer?, CantDecode> = .success(nil)
        let sent = VTDecompressionSessionDecodeFrame(
            session, sampleBuffer: try Self.sample(parts.slices, format), flags: [], infoFlagsOut: nil
        ) { status, _, buffer, _, _ in
            decoded = status == noErr ? .success(buffer) : .failure(CantDecode(status: status))
        }
        try CantDecode.check(sent)
        return try decoded.get()
    }

    private func start(_ sets: Sets) throws {
        guard sets != self.sets else { return }
        end()
        let format = try CMVideoFormatDescription(h264ParameterSets: [sets.sequence, sets.picture], nalUnitHeaderLength: Parts.length)
        let wants: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey: [CFString: Any](),
        ]
        try CantDecode.check(
            VTDecompressionSessionCreate(
                allocator: nil, formatDescription: format, decoderSpecification: nil,
                imageBufferAttributes: wants as CFDictionary, outputCallback: nil, decompressionSessionOut: &session))
        (self.sets, self.format) = (sets, format)
    }

    private func end() {
        if let session { VTDecompressionSessionInvalidate(session) }
        (session, sets, format) = (nil, nil, nil)
    }

    private static func sample(_ slices: Data, _ format: CMVideoFormatDescription) throws -> CMSampleBuffer {
        let block = try CMBlockBuffer(length: slices.count, flags: .assureMemoryNow)
        try slices.withUnsafeBytes { try block.replaceDataBytes(with: $0) }
        return try CMSampleBuffer(
            dataBuffer: block, formatDescription: format, numSamples: 1, sampleTimings: [], sampleSizes: [slices.count])
    }
}

private struct Parts {
    static let length = 4
    private static let start = Data([0, 0, 1])
    private static let slice: ClosedRange<UInt8> = 1...5
    private static let sequence: UInt8 = 7
    private static let picture: UInt8 = 8

    private(set) var sequence: Data?
    private(set) var picture: Data?
    private(set) var slices = Data()

    init(of stream: Data) {
        var next = stream.range(of: Self.start)
        while let from = next?.upperBound {
            next = stream.range(of: Self.start, in: from..<stream.endIndex)
            var part = stream[from..<(next?.lowerBound ?? stream.endIndex)]
            while part.last == 0 { part.removeLast() }
            guard let kind = part.first.map({ $0 & 0x1f }) else { continue }
            switch kind {
            case Self.sequence: sequence = Data(part)
            case Self.picture: picture = Data(part)
            case Self.slice:
                withUnsafeBytes(of: UInt32(part.count).bigEndian) { slices.append(contentsOf: $0) }
                slices.append(part)
            default: break
            }
        }
    }
}
