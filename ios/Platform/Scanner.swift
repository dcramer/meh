import AVFoundation
import SwiftUI
import UIKit
import UniformTypeIdentifiers

#if !targetEnvironment(macCatalyst)
    import VisionKit
#endif

enum Camera {
    case allowed
    case refused
    case missing

    @MainActor
    static var isThere: Bool {
        #if targetEnvironment(macCatalyst)
            false
        #else
            DataScannerViewController.isSupported
        #endif
    }

    @MainActor
    static var canTakePhoto: Bool {
        #if targetEnvironment(macCatalyst)
            false
        #else
            UIImagePickerController.isSourceTypeAvailable(.camera)
                && UIImagePickerController.availableMediaTypes(for: .camera)?.contains(UTType.image.identifier) == true
        #endif
    }

    static var isDenied: Bool {
        let status = AVCaptureDevice.authorizationStatus(for: .video)
        return status == .denied || status == .restricted
    }

    static func ask() async -> Camera {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: return .allowed
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: .video) ? .allowed : .refused
        default: return .refused
        }
    }
}

struct Scanner: View {
    let found: (String) -> Void

    var body: some View {
        #if targetEnvironment(macCatalyst)
            EmptyView()
        #else
            Viewfinder(found: found)
        #endif
    }
}

#if !targetEnvironment(macCatalyst)
    private struct Viewfinder: UIViewControllerRepresentable {
        let found: (String) -> Void

        func makeUIViewController(context: Context) -> DataScannerViewController {
            let scanner = DataScannerViewController(
                recognizedDataTypes: [.barcode(symbologies: [.qr])],
                qualityLevel: .balanced,
                recognizesMultipleItems: false,
                isHighFrameRateTrackingEnabled: false,
                isHighlightingEnabled: true)
            scanner.delegate = context.coordinator
            return scanner
        }

        func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {
            context.coordinator.found = found
            if !scanner.isScanning { try? scanner.startScanning() }
        }

        static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Seen) {
            scanner.stopScanning()
        }

        func makeCoordinator() -> Seen { Seen(found: found) }

        @MainActor
        final class Seen: NSObject, DataScannerViewControllerDelegate {
            var found: (String) -> Void

            init(found: @escaping (String) -> Void) {
                self.found = found
            }

            func dataScanner(
                _ dataScanner: DataScannerViewController, didAdd addedItems: [RecognizedItem],
                allItems: [RecognizedItem]
            ) {
                for case .barcode(let code) in addedItems {
                    if let text = code.payloadStringValue { found(text) }
                }
            }
        }
    }
#endif
