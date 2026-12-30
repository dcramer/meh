import SwiftUI

private let pitch: CGFloat = 2
private let hatchWidth: CGFloat = 0.7
private let edge: CGFloat = 1
private let toneCount = 6
let chartLineWidth: CGFloat = 1.2

private func chance(_ i: Double, _ j: Double) -> CGFloat {
    let n = sin(i * 12.9898 + j * 78.233) * 43_758.547
    return CGFloat(n - n.rounded(.down))
}

private struct Hatching {
    private var tones = [Path](repeating: Path(), count: toneCount)
    private var ends = [CGPoint?](repeating: nil, count: toneCount)

    mutating func push(_ from: CGPoint, _ to: CGPoint, ink: CGFloat) {
        let tone = min(max(Int((ink * CGFloat(toneCount)).rounded(.up)), 1), toneCount) - 1
        if ends[tone] != from { tones[tone].move(to: from) }
        tones[tone].addLine(to: to)
        ends[tone] = to
    }

    func draw(in context: GraphicsContext, colour: Color) {
        for (tone, lines) in tones.enumerated() where !lines.isEmpty {
            context.stroke(lines, with: .color(colour.opacity(Double(tone + 1) / Double(toneCount))), lineWidth: hatchWidth)
        }
    }
}

extension GraphicsContext {
    func hatchBar(in rect: CGRect, colour: Color, vertical: Bool = false) {
        guard rect.width > 0, rect.height > 0 else { return }
        var hatching = Hatching()
        let first = Int(((rect.minX - rect.maxY * 0.5) / pitch).rounded(.up))
        let last = Int(((rect.maxX - rect.minY * 0.5) / pitch).rounded(.down))
        for index in first...max(first, last) {
            let offset = CGFloat(index) * pitch
            let from = max((rect.minX - offset) * 2, rect.minY)
            var to = min((rect.maxX - offset) * 2, rect.maxY)
            if !vertical, rect.height >= 12, index.isMultiple(of: 2) {
                to = min(to, rect.minY + rect.height * (0.45 + 0.4 * chance(Double(index), 2)))
            }
            guard to > from else { continue }
            var ink: CGFloat = 0.75
            if vertical {
                ink = (index.isMultiple(of: 3) ? 0.6 : 1) * (1 - 0.62 * (from - rect.minY) / rect.height)
            }
            hatching.push(CGPoint(x: offset + from * 0.5, y: from), CGPoint(x: offset + to * 0.5, y: to), ink: ink)
        }
        var context = self
        context.clip(to: Path(rect))
        hatching.draw(in: context, colour: colour)
        context.fill(Path(rect.divided(atDistance: edge, from: .minYEdge).slice), with: .color(colour))
        context.fill(
            Path(rect.divided(atDistance: edge, from: .maxXEdge).slice), with: .color(colour.opacity(vertical ? 0.9 : 1))
        )
    }

    func hatchBelow(_ points: [CGPoint?], bottom: CGFloat, colour: Color) {
        let segments = zip(points, points.dropFirst()).compactMap { a, b -> (a: CGPoint, b: CGPoint)? in
            guard let a, let b, b.x > a.x else { return nil }
            return (a, b)
        }
        guard let start = segments.first?.a.x, let end = segments.last?.b.x else { return }
        let top = segments.reduce(bottom) { min($0, $1.a.y, $1.b.y) }
        let first = Int(((start - bottom * 0.5) / pitch).rounded(.up))
        let last = Int(((end - top * 0.5) / pitch).rounded(.down))
        let rows = Int(((bottom - top) / pitch).rounded(.up))
        var hatching = Hatching()
        for index in first...max(first, last) {
            let roll = chance(Double(index), 1)
            var shaded: Bool?
            var previous: CGPoint?
            var at = 0
            for row in 0...max(rows, 0) {
                let y = min(top + CGFloat(row) * pitch, bottom)
                let x = CGFloat(index) * pitch + y * 0.5
                while at < segments.count, segments[at].b.x < x { at += 1 }
                guard at < segments.count, segments[at].a.x <= x else {
                    shaded = nil
                    previous = nil
                    continue
                }
                let (a, b) = segments[at]
                let ridge = a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x)
                guard ridge <= y else {
                    shaded = nil
                    previous = nil
                    continue
                }
                let slope = (b.y - a.y) / (b.x - a.x)
                let isSteeperThanHatch = slope >= 2
                let isShaded = isSteeperThanHatch || (shaded ?? (slope > 0))
                shaded = isShaded
                let depth = (y - ridge) / max(bottom - ridge, 0.001)
                let reach = isShaded ? 0.62 + 0.3 * roll : 0.16 + 0.16 * roll
                guard depth <= reach, isShaded || index.isMultiple(of: 3) else {
                    previous = nil
                    continue
                }
                let point = CGPoint(x: x, y: y)
                if let previous {
                    hatching.push(previous, point, ink: (isShaded ? 0.85 : 0.6) * (1 - 0.7 * depth))
                }
                previous = point
            }
        }
        hatching.draw(in: self, colour: colour)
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
    var minimum: CGFloat = 2

    var body: some View {
        GeometryReader { space in
            ZStack(alignment: .bottomLeading) {
                colour.opacity(0.5).frame(height: edge)
                HatchBar(colour: colour)
                    .frame(width: percent > 0 ? max(minimum, space.size.width * min(percent / 100, 1)) : 0)
            }
        }
    }
}
