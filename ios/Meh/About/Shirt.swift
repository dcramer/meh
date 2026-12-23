import SwiftUI

struct Cloth: Decodable {
    let path: Drawn
    let width: CGFloat?
    let colour: Dye
}

struct Dye: Decodable {
    let color: Color

    init(from decoder: Decoder) throws {
        let hex = try decoder.singleValueContainer().decode(String.self)
        color = Color(hex: UInt32(hex.dropFirst(), radix: 16) ?? 0)
    }
}

struct Drawn: Decodable {
    let path: Path

    init(from decoder: Decoder) throws {
        path = Self.read(try decoder.singleValueContainer().decode(String.self))
    }

    private static func read(_ words: String) -> Path {
        var words = words.split(separator: " ")[...]
        func point() -> CGPoint {
            let sides = words.prefix(2).compactMap { Double($0) }
            words = words.dropFirst(2)
            return sides.count == 2 ? CGPoint(x: sides[0], y: sides[1]) : .zero
        }
        var path = Path()
        while let command = words.popFirst() {
            switch command {
            case "M": path.move(to: point())
            case "L": path.addLine(to: point())
            case "Q":
                let control = point()
                path.addQuadCurve(to: point(), control: control)
            case "C":
                let (first, second) = (point(), point())
                path.addCurve(to: point(), control1: first, control2: second)
            case "Z": path.closeSubpath()
            default: break
            }
        }
        return path
    }
}

struct ShirtSize: Decodable {
    let width: CGFloat
    let height: CGFloat
    let rail: CGFloat
}

struct Shirt: View {
    let cloth: [Cloth]
    let size: ShirtSize

    var body: some View {
        Canvas { canvas, _ in
            for piece in cloth {
                let colour = GraphicsContext.Shading.color(piece.colour.color)
                if let width = piece.width {
                    let line = StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round)
                    canvas.stroke(piece.path.path, with: colour, style: line)
                } else {
                    canvas.fill(piece.path.path, with: colour)
                }
            }
        }
        .frame(width: size.width, height: size.height)
        .accessibilityHidden(true)
    }
}
