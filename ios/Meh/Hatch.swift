import SwiftUI

extension GraphicsContext {
    private mutating func hatch(in rect: CGRect, with shading: Shading) {
        var x = floor((rect.minX - 1 - rect.maxY * 0.5) / 4) * 4
        var lines = Path()
        while x <= rect.maxX - rect.minY * 0.5 + 1 {
            lines.move(to: CGPoint(x: x + rect.minY * 0.5, y: rect.minY))
            lines.addLine(to: CGPoint(x: x + rect.maxY * 0.5, y: rect.maxY))
            x += 4
        }
        stroke(lines, with: shading, lineWidth: 1.15)
    }

    func hatchBar(in rect: CGRect, colour: Color, vertical: Bool = false) {
        var context = self
        context.clip(to: Path(rect))
        let (cap, body) = rect.divided(atDistance: 2, from: vertical ? .minYEdge : .maxXEdge)
        context.fill(Path(cap), with: .color(colour))
        context.clip(to: Path(body))
        context.hatch(in: body, with: .color(colour))
    }

    func hatchBelow(from a: CGPoint, to b: CGPoint, bottom: CGFloat, colour: Color) {
        guard b.x > a.x else { return }
        var area = Path()
        area.addLines([a, b, CGPoint(x: b.x, y: bottom), CGPoint(x: a.x, y: bottom)])
        area.closeSubpath()
        var context = self
        context.clip(to: area, style: FillStyle(antialiased: false))
        let slope = (b.y - a.y) / (b.x - a.x)
        let dy = 76 / (1 + slope * slope)
        let end = CGPoint(x: a.x - slope * dy, y: a.y + dy)
        let gradient = Gradient(colors: [colour.opacity(0.65), colour.opacity(0)])
        context.hatch(in: area.boundingRect, with: .linearGradient(gradient, startPoint: a, endPoint: end))
    }
}

struct HatchBar: View {
    let colour: Color
    var vertical = false

    var body: some View {
        Canvas { context, size in
            context.hatchBar(in: CGRect(origin: .zero, size: size), colour: colour, vertical: vertical)
        }
    }
}

struct HatchMeter: View {
    let percent: Double
    let colour: Color
    let track: Color
    var minimum: CGFloat = 0

    var body: some View {
        GeometryReader { space in
            Capsule().fill(track)
                .overlay(alignment: .leading) {
                    HatchBar(colour: colour)
                        .frame(width: percent > 0 ? max(minimum, space.size.width * min(percent / 100, 1)) : 0)
                }
                .clipShape(Capsule())
        }
    }
}
