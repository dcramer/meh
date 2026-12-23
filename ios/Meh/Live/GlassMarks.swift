import UIKit

struct Tones: Equatable {
    let light: UIColor
    let dark: UIColor
    let focus: UIColor

    init(_ look: Look) {
        light = UIColor(look.isDark ? look.text : look.ink)
        dark = UIColor(look.isDark ? look.deep : look.text)
        focus = UIColor(look.focus)
    }
}

final class GlassMarks: CALayer {
    private let dims = CAShapeLayer()
    private let lines = CAShapeLayer()
    private let rings = [CAShapeLayer(), CAShapeLayer(), CAShapeLayer(), CAShapeLayer()]
    private let around = CAShapeLayer()
    private let edge = CAShapeLayer()
    private let arrow = CAShapeLayer()

    override init() {
        super.init()
        dims.fillRule = .evenOdd
        for (layer, width) in [(lines, 2), (around, 5), (edge, 3)] as [(CAShapeLayer, CGFloat)] {
            layer.fillColor = nil
            layer.lineWidth = width
            layer.lineJoin = .round
        }
        for (at, ring) in rings.enumerated() {
            ring.fillColor = nil
            ring.lineWidth = at.isMultiple(of: 2) ? 5 : 2
        }
        ([dims, lines] + rings + [around, edge, arrow]).forEach(addSublayer)
    }

    override init(layer: Any) { super.init(layer: layer) }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("it's only made in code") }

    func look(like tones: Tones) {
        let (light, dark) = (tones.light.cgColor, tones.dark.cgColor)
        dims.fillColor = dark
        lines.strokeColor = light
        for (at, ring) in rings.enumerated() { ring.strokeColor = at.isMultiple(of: 2) ? dark : light }
        around.strokeColor = dark
        edge.strokeColor = light
        arrow.fillColor = dark
        borderColor = tones.focus.cgColor
    }

    func draw(_ drawn: GlassDrawn) {
        borderWidth = drawn.mode == .interact ? 2 : 0
        dims.path = drawn.note.map { Self.path($0.holes) }
        dims.opacity = drawn.note?.dims ?? 0
        lines.path = drawn.note.map { Self.path($0.lines) }
        let hand = drawn.agent.map { Self.path([$0.arrow]) }
        let by = drawn.agent?.by ?? 0
        for layer in [around, edge, arrow] { layer.path = hand }
        (around.opacity, edge.opacity, arrow.opacity) = (0.3 * by, by, by)
        for (at, layer) in rings.enumerated() {
            let all = drawn.agent?.rings ?? []
            guard at / 2 < all.count else {
                layer.path = nil
                continue
            }
            let ring = all[at / 2]
            let radius = ring.radius - 1
            layer.path = CGPath(
                ellipseIn: CGRect(x: ring.x - radius, y: ring.y - radius, width: radius * 2, height: radius * 2), transform: nil)
            layer.opacity = at.isMultiple(of: 2) ? 0.55 * ring.by : ring.by
        }
    }

    private static func path(_ shapes: [[[CGFloat]]]) -> CGPath {
        let path = CGMutablePath()
        for shape in shapes where shape.count > 1 {
            path.addLines(between: shape.map { CGPoint(x: $0[0], y: $0[1]) })
            path.closeSubpath()
        }
        return path
    }
}
