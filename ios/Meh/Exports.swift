import UIKit

@MainActor
final class Exports: NSObject, UIDocumentPickerDelegate {
    private var waiting: [URL] = []
    private var asking: URL?

    func save(_ file: URL) {
        waiting.append(file)
        askNext()
    }

    func clear() {
        waiting.removeAll()
    }

    private func askNext() {
        guard asking == nil, !waiting.isEmpty, let top = Self.top else { return }
        let file = waiting.removeFirst()
        asking = file
        let picker = UIDocumentPickerViewController(forExporting: [file])
        picker.delegate = self
        top.present(picker, animated: true)
    }

    private static var top: UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        var top = scenes.lazy.compactMap(\.keyWindow).first?.rootViewController
        while let over = top?.presentedViewController, !over.isBeingDismissed { top = over }
        return top
    }

    func documentPicker(_ picker: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        asking = nil
        askNext()
    }

    func documentPickerWasCancelled(_ picker: UIDocumentPickerViewController) {
        if let asking { try? FileManager.default.removeItem(at: asking.deletingLastPathComponent()) }
        asking = nil
        askNext()
    }
}
