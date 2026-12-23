import SwiftUI
import UIKit

struct PanelPicture: View {
    let on: OnPanel
    let path: String
    let name: String
    let mark: String
    let isAlone: Bool
    @State private var data: Data?
    @State private var trouble: String?
    @Environment(Gateway.self) private var gateway

    var body: some View {
        Group {
            if let data {
                PanelImage(data: data, name: name, isAlone: isAlone)
            } else if let trouble {
                PanelFailure(words: trouble, again: on.again).padding(isAlone ? Layout.margin : 0)
            } else {
                ProgressView().frame(maxWidth: .infinity, minHeight: Size.row, maxHeight: isAlone ? .infinity : nil)
            }
        }
        .task(id: mark) { await load() }
    }

    private func load() async {
        trouble = nil
        do {
            let answer = try await gateway.askObject(["ask": "picture", "thread": on.thread, "path": path])
            data = (answer["image"] as? String).flatMap { Data(base64Encoded: $0) } ?? Data()
        } catch {
            if !Task.isCancelled { (data, trouble) = (nil, error.localizedDescription) }
        }
    }
}

struct PanelImage: View {
    private static let highest: CGFloat = 480

    let data: Data
    let name: String
    let isAlone: Bool

    var body: some View {
        if let image = UIImage(data: data) {
            if isAlone {
                ZoomableImage(image: image, name: name)
            } else {
                Image(uiImage: image).resizable().scaledToFit().frame(maxHeight: Self.highest)
                    .accessibilityLabel(name)
            }
        } else {
            FailedLine(words: "Couldn't read that picture.").padding(isAlone ? Layout.margin : 0)
        }
    }
}

private struct ZoomableImage: UIViewRepresentable {
    let image: UIImage
    let name: String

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
        view.isAccessibilityElement = true
        view.accessibilityTraits = .image
        view.accessibilityLabel = name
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
        context.coordinator.imageView?.accessibilityLabel = name
    }

    final class Coordinator: NSObject, UIScrollViewDelegate {
        weak var imageView: UIImageView?
        func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }
    }
}
