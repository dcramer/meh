import SwiftUI

struct Dock: View {
    private static let besideTheMap: CGFloat = 6

    let picture: LivePicture
    let small: Still?
    let isTyping: Bool
    let types: (Bool) -> Void
    let takesPicture: () -> Void

    private var glass: Glass { picture.glass }

    var body: some View {
        HStack(spacing: 0) {
            if !glass.modes.isEmpty {
                IconSegments(
                    choices: glass.modes.map { ($0, $0.icon, $0.name) },
                    chosen: Binding { glass.mode } set: { mode in
                        if mode != .interact { types(false) }
                        picture.does("switches", ["to": mode.rawValue])
                    })
            }
            GeometryReader { space in
                if let small, !glass.looks {
                    PictureMap(small: small, sees: glass.sees, room: space.size.width - Self.besideTheMap * 2) {
                        picture.does("points_on_the_map", $0)
                    }
                    .frame(width: space.size.width, height: space.size.height)
                }
            }
            if glass.mode == .interact {
                IconButton(icon: "keyboard", name: isTyping ? "Hide the keyboard" : "Type", isOn: isTyping) { types(!isTyping) }
            } else if glass.canFollow {
                IconButton(icon: "locate-fixed", name: "Follow the agent", isOn: glass.follows) { picture.does("follows") }
            }
            IconButton(icon: "scan", name: "Fit to screen", isOn: glass.seesAll) { picture.does("sees_all") }
            IconButton(icon: "camera", name: "Add an image to your message", action: takesPicture)
        }
        .padding(.horizontal, 6)
        .frame(height: 60)
    }
}

private struct PictureMap: View {
    private static let most = CGSize(width: 76, height: 44)

    let small: Still
    let sees: GlassDrawn.Part?
    let room: CGFloat
    let points: ([String: Any]) -> Void
    @State private var isPointing = false
    @Environment(\.look) private var look

    private var size: CGSize {
        let by = min(min(Self.most.width, room) / small.size.width, Self.most.height / small.size.height)
        return CGSize(width: small.size.width * by, height: small.size.height * by)
    }

    var body: some View {
        let size = size
        let tones = Tones(look)
        Small(still: small)
            .overlay {
                if let sees {
                    let part = CGRect(
                        x: sees.x * size.width, y: sees.y * size.height, width: sees.width * size.width, height: sees.height * size.height)
                    let seen = RoundedRectangle(cornerRadius: 3)
                    ZStack(alignment: .topLeading) {
                        Path { path in
                            path.addRect(CGRect(origin: .zero, size: size))
                            path.addRoundedRect(in: part, cornerSize: CGSize(width: 3, height: 3))
                        }
                        .fill(Color(tones.dark).opacity(0.62), style: FillStyle(eoFill: true))
                        seen.strokeBorder(Color(tones.light), lineWidth: 1.5)
                            .frame(width: part.width, height: part.height)
                            .offset(x: part.minX, y: part.minY)
                    }
                }
            }
            .frame(width: size.width, height: size.height)
            .clipShape(RoundedRectangle(cornerRadius: 4))
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { drag in
                        points([
                            "is": isPointing ? "moves" : "begins",
                            "x": drag.location.x / size.width, "y": drag.location.y / size.height,
                        ])
                        isPointing = true
                    }
                    .onEnded { _ in isPointing = false }
            )
            .accessibilityElement()
            .accessibilityLabel("Map")
            .named("Map")
    }
}

private struct Small: UIViewRepresentable {
    let still: Still

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        view.layer.contents = still.contents
    }
}
