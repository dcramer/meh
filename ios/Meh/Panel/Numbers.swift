import SwiftUI
import UIKit

private struct Trend: Shape {
    let points: [TrendPoint]

    static func placed(_ points: [TrendPoint], _ index: Int, in size: CGSize) -> CGPoint? {
        guard points.indices.contains(index), let share = points[index].share else { return nil }
        let between = size.width / CGFloat(points.count)
        return CGPoint(x: between * (CGFloat(index) + 0.5), y: size.height - 4 - share * (size.height - 9))
    }

    func path(in rect: CGRect) -> Path {
        var (path, isOn) = (Path(), false)
        for index in points.indices {
            let at = Self.placed(points, index, in: rect.size)
            if let at {
                if !isOn { path.move(to: at) }
                path.addLine(to: isOn ? at : CGPoint(x: at.x + 0.01, y: at.y))
            }
            isOn = at != nil
        }
        return path
    }
}

private struct DrawnTrend: View {
    let points: [TrendPoint]
    let dot: Int
    let size: CGFloat
    let colour: Color
    @Environment(\.look) private var look

    var body: some View {
        Trend(points: points)
            .stroke(look.quiet, style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
            .overlay {
                GeometryReader { space in
                    if let at = Trend.placed(points, dot, in: space.size) {
                        Circle().fill(colour).frame(width: size, height: size).position(at)
                    }
                }
            }
    }
}

struct SmallTrend: View {
    let points: [TrendPoint]
    let last: Int
    @Environment(\.look) private var look

    var body: some View {
        DrawnTrend(points: points, dot: last, size: 7, colour: look.quiet)
            .frame(width: 84, height: 32)
            .accessibilityHidden(true)
    }
}

struct BigTrend: View {
    let title: String
    let points: [TrendPoint]
    let last: Int
    @State private var read: Int?
    @State private var width: CGFloat = 1
    @Environment(\.look) private var look

    private var at: Int { min(read ?? last, points.count - 1) }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(points[at].says)
                .font(.besideTitle.monospacedDigit())
                .foregroundStyle(look.quiet)
                .lineLimitIfUsual()
                .accessibilityHidden(true)
            DrawnTrend(points: points, dot: at, size: 9, colour: look.text)
                .frame(height: 84)
                .onGeometryChange(for: CGFloat.self, of: \.size.width) { width = $0 }
                .contentShape(Rectangle())
                .onTapGesture { reads($0.x) }
                .gesture(SidewaysPan(moved: reads))
                .accessibilityElement()
                .accessibilityLabel(title)
                .accessibilityValue(points[at].says)
                .accessibilityAdjustableAction { direction in
                    switch direction {
                    case .increment: read = min(at + 1, points.count - 1)
                    case .decrement: read = max(at - 1, 0)
                    @unknown default: break
                    }
                }
                .named("Chart of \(title)")
        }
        .padding(.top, 12)
    }

    private func reads(_ x: CGFloat) {
        let index = Int(x / max(width, 1) * CGFloat(points.count))
        read = min(max(index, 0), points.count - 1)
    }
}

private struct SidewaysPan: UIGestureRecognizerRepresentable {
    let moved: (CGFloat) -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let pan = UIPanGestureRecognizer()
        pan.maximumNumberOfTouches = 1
        pan.delegate = context.coordinator
        return pan
    }

    func handleUIGestureRecognizerAction(_ recognizer: UIPanGestureRecognizer, context: Context) {
        if [.began, .changed].contains(recognizer.state) { moved(context.converter.location(in: .local).x) }
    }

    @MainActor
    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
            let speed = pan.velocity(in: nil)
            return abs(speed.x) > abs(speed.y)
        }

        func gestureRecognizer(
            _ gestureRecognizer: UIGestureRecognizer,
            shouldBeRequiredToFailBy otherGestureRecognizer: UIGestureRecognizer
        ) -> Bool {
            otherGestureRecognizer is UIPanGestureRecognizer && !(otherGestureRecognizer is UIScreenEdgePanGestureRecognizer)
        }
    }
}

struct PanelShares: View {
    private static let row: CGFloat = 32

    let shares: [PanelShare]
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    var body: some View {
        Group { if scale.isLarge { below } else { beside } }
            .font(.control)
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
            .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.popup))
    }

    private var beside: some View {
        HStack(alignment: .top, spacing: 10) {
            column { its in label(its).frame(width: 112, height: Self.row, alignment: .leading) }
            column { its in bar(its).frame(height: Self.row) }
            column { its in
                says(its).frame(minWidth: 46, minHeight: Self.row, maxHeight: Self.row, alignment: .trailing)
            }
            .fixedSize(horizontal: true, vertical: false)
        }
        .lineLimit(1)
    }

    private var below: some View {
        VStack(spacing: 14) {
            ForEach(Array(shares.enumerated()), id: \.offset) { _, its in
                VStack(alignment: .leading, spacing: 6) {
                    BesideOrBelow(spacing: 10) { label(its) } second: { says(its) }
                    bar(its)
                }
            }
        }
    }

    private func label(_ its: PanelShare) -> some View {
        Text(its.label)
            .foregroundStyle(look.text)
            .accessibilityLabel("\(its.label), \(its.says)")
    }

    private func bar(_ its: PanelShare) -> some View {
        GeometryReader { space in
            UnevenRoundedRectangle(bottomTrailingRadius: 4, topTrailingRadius: 4)
                .fill(look.bar)
                .frame(width: max(space.size.width * (its.share ?? 0), 2))
        }
        .frame(height: 12)
        .accessibilityHidden(true)
    }

    private func says(_ its: PanelShare) -> some View {
        Text(its.says)
            .monospacedDigit()
            .foregroundStyle(look.text)
            .accessibilityHidden(true)
    }

    private func column<Cell: View>(@ViewBuilder _ cell: @escaping (PanelShare) -> Cell) -> some View {
        VStack(alignment: .trailing, spacing: 0) {
            ForEach(Array(shares.enumerated()), id: \.offset) { _, its in cell(its) }
        }
    }
}

struct PanelTable: View {
    let head: [String]
    let rows: [[String]]
    @Environment(\.textScale) private var scale

    var body: some View { MeasuredTable(head: head, rows: rows, scale: scale) }
}

private struct MeasuredTable: View {
    private static let inside: CGFloat = 16
    private static let beside: CGFloat = 10
    private static let besideWide: CGFloat = 24
    private static let belowHead: CGFloat = 6
    private static let headLetters = Lettering.note
    private static let cellLetters = Lettering.control.monospacedDigit()

    let head: [String]
    let rows: [[String]]
    private let headFace: UIFont
    private let row: CGFloat
    private let widths: [CGFloat]
    @State private var room = CGFloat.infinity
    @State private var isAtTheEnd = false
    @Environment(\.look) private var look

    init(head: [String], rows: [[String]], scale: TextScale) {
        let (headFace, cellFace) = (Self.headLetters.uiFont(at: scale), Self.cellLetters.uiFont(at: scale))
        (self.head, self.rows, self.headFace) = (head, rows, headFace)
        row = cellFace.lineHeight.rounded(.up) + 16
        widths = head.enumerated().map { column, name in
            let words = name.split(separator: " ").map { Self.width(of: String($0), headFace) }
            let cells = rows.filter { $0.indices.contains(column) }.map { Self.width(of: $0[column], cellFace) }
            return (words + cells).max() ?? 0
        }
    }

    private var all: CGFloat { widths.reduce(0, +) + Self.beside * CGFloat(widths.count - 1) + Self.inside * 2 }

    private func first(in room: CGFloat) -> CGFloat { min(widths[0], room * 0.45) }

    private var top: CGFloat {
        let shown = all <= room ? widths : [first(in: room)] + widths.dropFirst()
        let heights = zip(head, shown).map { name, width in
            (name as NSString).boundingRect(
                with: CGSize(width: width, height: .infinity), options: .usesLineFragmentOrigin,
                attributes: [.font: headFace], context: nil
            ).height.rounded(.up)
        }
        return (heights.max() ?? 0) + Self.belowHead
    }

    private static func width(of words: String, _ face: UIFont) -> CGFloat {
        (words as NSString).size(withAttributes: [.font: face]).width.rounded(.up) + 1
    }

    var body: some View {
        GeometryReader { space in
            if all <= space.size.width {
                HStack(alignment: .top, spacing: Self.beside) {
                    ForEach(head.indices, id: \.self) { at in
                        column(at, width: widths[at] + (at == 0 ? space.size.width - all : 0))
                    }
                }
                .padding(.horizontal, Self.inside)
            } else {
                wide(in: space.size.width)
            }
        }
        .onGeometryChange(for: CGFloat.self, of: \.size.width) { room = $0 }
        .frame(height: top + row * CGFloat(rows.count))
        .padding(.vertical, 14)
        .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.popup))
    }

    private func wide(in room: CGFloat) -> some View {
        HStack(alignment: .top, spacing: 4) {
            column(0, width: first(in: room)).padding(.leading, Self.inside)
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: Self.besideWide) {
                    ForEach(head.indices.dropFirst(), id: \.self) { at in column(at, width: widths[at]) }
                }
                .padding(.leading, Self.besideWide)
                .padding(.trailing, Self.inside)
            }
            .scrollIndicators(.hidden)
            .onScrollGeometryChange(for: Bool.self) { its in
                its.contentOffset.x + its.containerSize.width >= its.contentSize.width - 1
            } action: { isAtTheEnd = $1 }
            .mask {
                HStack(spacing: 0) {
                    Color.black
                    LinearGradient(
                        colors: [.black, isAtTheEnd ? .black : .clear], startPoint: .leading, endPoint: .trailing
                    )
                    .frame(width: room * 0.2)
                }
            }
        }
    }

    private func column(_ at: Int, width: CGFloat) -> some View {
        VStack(spacing: 0) {
            Text(head[at])
                .font(Self.headLetters)
                .foregroundStyle(look.quiet)
                .multilineTextAlignment(at == 0 ? .leading : .trailing)
                .frame(width: width, height: top - Self.belowHead, alignment: at == 0 ? .bottomLeading : .bottomTrailing)
                .padding(.bottom, Self.belowHead)
                .accessibilityHidden(true)
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                Text(row.indices.contains(at) ? row[at] : "")
                    .font(Self.cellLetters)
                    .foregroundStyle(look.text)
                    .lineLimit(1)
                    .frame(width: width, height: self.row, alignment: at == 0 ? .leading : .trailing)
                    .accessibilityHidden(at > 0)
                    .accessibilityLabel(at == 0 ? says(row) : "")
            }
        }
    }

    private func says(_ row: [String]) -> String {
        let more = zip(head, row).dropFirst().map { "\($0) \($1)" }
        return (row.prefix(1) + more).joined(separator: ", ")
    }
}
