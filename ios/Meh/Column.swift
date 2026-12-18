import CoreGraphics

struct Column: Equatable, Sendable {
    static let reading: CGFloat = 700
    static let narrow = Column(margin: 16, bleed: 10)
    static let wide = Column(margin: 24, bleed: 12)

    let margin: CGFloat
    let bleed: CGFloat

    static func within(_ width: CGFloat) -> Column { width <= 520 ? narrow : wide }

    var besideGround: CGFloat { margin - bleed }
}
