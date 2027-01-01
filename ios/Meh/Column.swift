import CoreGraphics

struct Column: Equatable, Sendable {
    static let reading: CGFloat = 700
    static let narrow = Column(margin: 16, padding: 10)
    static let wide = Column(margin: 24, padding: 12)

    let margin: CGFloat
    let padding: CGFloat

    static func within(_ width: CGFloat) -> Column { width <= 520 ? narrow : wide }

    var bottomGap: CGFloat { margin - padding }
}
