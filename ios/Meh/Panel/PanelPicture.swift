import SwiftUI
import UIKit

struct PanelPicture: View {
    private struct Asked: Equatable {
        let path: String
        let mark: String
    }

    let thread: String
    let path: String
    let mark: String
    let isAlone: Bool
    @State private var data: Data?
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway

    var body: some View {
        Group {
            if let data {
                PanelImage(data: data, isAlone: isAlone)
            } else if let trouble {
                FailedLine(words: trouble).padding(isAlone ? Layout.margin : 0)
            } else {
                ProgressView().frame(maxWidth: .infinity, minHeight: Size.row, maxHeight: isAlone ? .infinity : nil)
            }
        }
        .task(id: Asked(path: path, mark: mark)) { await load() }
    }

    private func load() async {
        do {
            let answer = try await gateway.askObject(["ask": "picture", "thread": thread, "path": path])
            data = (answer["image"] as? String).flatMap { Data(base64Encoded: $0) } ?? Data()
        } catch {
            if !Task.isCancelled { trouble = error.localizedDescription }
        }
    }
}

struct PanelImage: View {
    private static let highest: CGFloat = 480

    let data: Data
    let isAlone: Bool

    var body: some View {
        if let image = UIImage(data: data) {
            if isAlone {
                ZoomableImage(image: image)
            } else {
                Image(uiImage: image).resizable().scaledToFit().frame(maxHeight: Self.highest)
            }
        } else {
            FailedLine(words: "Couldn't read that picture.").padding(isAlone ? Layout.margin : 0)
        }
    }
}

private struct ZoomableImage: UIViewRepresentable {
    let image: UIImage

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UIScrollView {
        let scroll = UIScrollView()
        scroll.minimumZoomScale = 1
        scroll.maximumZoomScale = 5
        scroll.showsHorizontalScrollIndicator = false
        scroll.showsVerticalScrollIndicator = false
        scroll.delegate = context.coordinator
        let view = UIImageView(image: image)
        view.contentMode = .scaleAspectFit
        view.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            view.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            view.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            view.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
            view.heightAnchor.constraint(equalTo: scroll.frameLayoutGuide.heightAnchor),
        ])
        context.coordinator.imageView = view
        return scroll
    }

    func updateUIView(_ uiView: UIScrollView, context: Context) {
        context.coordinator.imageView?.image = image
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        weak var imageView: UIImageView?
        func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }
    }
}
