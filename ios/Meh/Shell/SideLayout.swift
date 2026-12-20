import SwiftUI

struct SideLayout: Equatable {
    static let margin: CGFloat = 12
    static let gap: CGFloat = 8
    static let besideCrease: CGFloat = 4
    static let outerCorner: CGFloat = 48
    private static let topLineOpen: CGFloat = 44
    private static let topLineClosed: CGFloat = 36
    private static let ofList: CGFloat = 0.375
    private static let ofThread: CGFloat = 0.43

    let width: CGFloat
    let safeTop: CGFloat
    let edge: HorizontalEdge
    let isOpen: Bool
    let crease: ClosedRange<CGFloat>?
    let shown: [Step]

    init(
        width: CGFloat, safeTop: CGFloat, edge: HorizontalEdge, isOpen: Bool, crease: Crease?, trail: Trail,
        listHidden: Bool
    ) {
        self.width = width
        self.safeTop = safeTop
        self.edge = edge
        self.isOpen = isOpen
        if case .down(let crease) = crease, isOpen { self.crease = crease } else { self.crease = nil }
        let steps = trail.shown(isOpen ? 2 : 1)
        shown = isOpen && listHidden && self.crease == nil ? steps.filter { $0 != .threads } : steps
    }

    var isFolded: Bool { crease != nil }
    var sheets: ClosedRange<CGFloat> {
        guard isOpen else { return 0...width }
        return edge == .leading ? 0...(width - Self.margin) : Self.margin...width
    }

    func isSheet(_ step: Step) -> Bool { isOpen && step != .threads }

    func top(of step: Step) -> CGFloat { isSheet(step) ? max(Self.margin - safeTop, 0) : 0 }

    func topLine(in step: Step) -> CGFloat {
        (isOpen ? Self.topLineOpen : Self.topLineClosed) - safeTop - top(of: step)
    }

    func span(of step: Step) -> ClosedRange<CGFloat> {
        guard isOpen else { return 0...width }
        if step == .threads { return 0...listEnd }
        guard let first = shown.first, shown.count == 2 else { return sheets }
        let end = first == .threads ? listEnd : threadEnd
        if step == first { return sheets.lowerBound...end }
        return (crease.map { $0.upperBound + Self.besideCrease } ?? end + Self.gap)...sheets.upperBound
    }

    private var listEnd: CGFloat {
        if let crease { return crease.lowerBound - Self.besideCrease }
        return min(max(width * Self.ofList, Layout.sidebar.lowerBound), Layout.sidebar.upperBound)
    }

    private var threadEnd: CGFloat {
        if let crease { return crease.lowerBound - Self.besideCrease }
        let both = sheets.upperBound - sheets.lowerBound - Self.gap
        return sheets.lowerBound + (both * Self.ofThread).rounded()
    }
}

struct SidePane<Content: View>: View {
    let step: Step
    let side: SideLayout
    let isTyping: Bool
    @ViewBuilder let content: Content
    @Environment(\.look) private var look

    private var isSheet: Bool { side.isSheet(step) }
    private var isShown: Bool { side.shown.contains(step) }

    var body: some View {
        let span = side.span(of: step)
        let width = span.upperBound - span.lowerBound
        let column = Column.within(width)
        content
            .environment(\.isSheet, isSheet)
            .environment(\.topLine, side.topLine(in: step))
            .environment(\.isOutOfSight, !isShown)
            .environment(\.column, column)
            .padding(.bottom, step == .threads || isTyping ? 0 : -column.besideGround)
            .frame(width: width)
            .mask {
                Cut(corners: corners(of: span), beyond: isSheet ? 0 : 1000).ignoresSafeArea(.container, edges: .bottom)
            }
            .background {
                if isSheet {
                    Cut(corners: corners(of: span)).fill(look.ink).ignoresSafeArea(.container, edges: .bottom)
                }
            }
            .padding(.top, side.top(of: step))
            .offset(x: span.lowerBound - (side.isOpen && step == .threads && !isShown ? width : 0))
            .opacity(isShown ? 1 : 0)
            .allowsHitTesting(isShown)
            .accessibilityHidden(!isShown)
    }

    private func corners(of span: ClosedRange<CGFloat>) -> RectangleCornerRadii {
        guard isSheet else { return RectangleCornerRadii() }
        let isFirst = side.edge == .trailing && span.lowerBound == side.sheets.lowerBound
        return RectangleCornerRadii(
            topLeading: isFirst ? SideLayout.outerCorner : Rounded.frame, bottomLeading: Rounded.frame,
            bottomTrailing: Rounded.frame, topTrailing: Rounded.frame)
    }
}

private struct Cut: Shape {
    let corners: RectangleCornerRadii
    var beyond: CGFloat = 0

    func path(in rect: CGRect) -> Path {
        UnevenRoundedRectangle(cornerRadii: corners).path(in: rect.insetBy(dx: -beyond, dy: -beyond))
    }
}
