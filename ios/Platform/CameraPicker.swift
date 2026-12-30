import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct CameraPicker: View {
    let picked: (UIImage) -> Void
    let cancelled: () -> Void

    var body: some View {
        #if targetEnvironment(macCatalyst)
            Color.clear.onAppear(perform: cancelled)
        #else
            SystemCameraPicker(picked: picked, cancelled: cancelled)
                .ignoresSafeArea()
                .background(Color.black.ignoresSafeArea())
        #endif
    }
}

#if !targetEnvironment(macCatalyst)
    private struct SystemCameraPicker: UIViewControllerRepresentable {
        let picked: (UIImage) -> Void
        let cancelled: () -> Void

        func makeCoordinator() -> Coordinator {
            Coordinator(picked: picked, cancelled: cancelled)
        }

        func makeUIViewController(context: Context) -> UIImagePickerController {
            let picker = UIImagePickerController()
            picker.sourceType = .camera
            picker.mediaTypes = [UTType.image.identifier]
            picker.cameraCaptureMode = .photo
            picker.delegate = context.coordinator
            return picker
        }

        func updateUIViewController(_ picker: UIImagePickerController, context: Context) {
            context.coordinator.picked = picked
            context.coordinator.cancelled = cancelled
        }

        @MainActor
        final class Coordinator: NSObject, UIImagePickerControllerDelegate, UINavigationControllerDelegate {
            var picked: (UIImage) -> Void
            var cancelled: () -> Void
            private var finished = false

            init(picked: @escaping (UIImage) -> Void, cancelled: @escaping () -> Void) {
                self.picked = picked
                self.cancelled = cancelled
            }

            func imagePickerController(
                _ picker: UIImagePickerController,
                didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
            ) {
                guard !finished else { return }
                finished = true
                if let image = info[.originalImage] as? UIImage {
                    picked(image)
                } else {
                    cancelled()
                }
            }

            func imagePickerControllerDidCancel(_ picker: UIImagePickerController) {
                guard !finished else { return }
                finished = true
                cancelled()
            }
        }
    }
#endif
