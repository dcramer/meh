import SwiftUI
import UIKit

private func trendPoint(_ points: [TrendPoint], _ index: Int, in size: CGSize) -> CGPoint? {
    guard points.indices.contains(index), let share = points[index].share else { return nil }
    let between = size.width / CGFloat(points.count)
    return CGPoint(x: between * (CGFloat(index) + 0.5), y: size.height - 4 - share * (size.height - 9))
}

private struct DrawnTrend: View {
    let points: [TrendPoint]
    let dot: Int
    let size: CGFloat
    let colour: Color
    @Environment(\.look) private var look

    var body: some View {
        Canvas { context, space in
            var line = Path()
            var previous: CGPoint?
            let fade = min(space.height, 76)
            for index in points.indices {
                guard let pt = trendPoint(points, index, in: space) else {
                    previous = nil
                    continue
                }
                if let previous {
                    context.hatchBelow(from: previous, to: pt, bottom: space.height, colour: look.quiet, fade: fade)
                    line.addLine(to: pt)
                } else {
                    line.move(to: pt)
                    line.addLine(to: CGPoint(x: pt.x + 0.01, y: pt.y))
                }
                previous = pt
            }
            context.stroke(line, with: .color(look.quiet), style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round))
            if let at = trendPoint(points, dot, in: space) {
                context.fill(
                    Path(ellipseIn: CGRect(x: at.x - size / 2, y: at.y - size / 2, width: size, height: size)),
                    with: .color(colour)
                )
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
            HatchBar(colour: look.ring)
                .clipShape(UnevenRoundedRectangle(bottomTrailingRadius: 4, topTrailingRadius: 4))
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
            .fadesWhereCut(.trailing, over: room * 0.2)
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

func panelToneColour(_ tone: PanelTone, _ look: Look) -> Color {
    switch tone {
    case .good: look.added
    case .warn: look.needsYou
    case .bad: look.failed
    case .unknown: look.quiet
    }
}

private func chartSeriesColour(_ index: Int, _ tone: PanelTone?, _ look: Look) -> Color {
    if let tone, tone != .unknown { return panelToneColour(tone, look) }
    switch index {
    case 0: return look.needsYou
    case 1: return look.news
    case 2: return look.failed
    case 3: return look.added
    default: return look.quiet
    }
}

struct PanelStats: View {
    let stats: [PanelStat]
    @Environment(\.look) private var look

    private var columns: [GridItem] {
        let count = stats.count <= 2 ? max(stats.count, 1) : (stats.count == 3 ? 3 : 2)
        return Array(repeating: GridItem(.flexible(), spacing: 1, alignment: .topLeading), count: count)
    }

    private func knownTone(_ tone: PanelTone?) -> PanelTone? {
        guard let tone, tone != .unknown else { return nil }
        return tone
    }

    private func valueColour(_ stat: PanelStat) -> Color {
        guard stat.detail.isEmpty, let tone = knownTone(stat.tone) else { return look.text }
        return panelToneColour(tone, look)
    }

    private func detailColour(_ stat: PanelStat) -> Color {
        knownTone(stat.tone).map { panelToneColour($0, look) } ?? look.quiet
    }

    var body: some View {
        LazyVGrid(columns: columns, spacing: 1) {
            ForEach(Array(stats.enumerated()), id: \.offset) { _, stat in
                VStack(alignment: .leading, spacing: 3) {
                    Text(stat.label)
                        .font(.note)
                        .foregroundStyle(look.quiet)
                        .lineLimit(1)
                    Text(stat.value)
                        .font(.sans(20, .semibold).monospacedDigit())
                        .foregroundStyle(valueColour(stat))
                        .lineLimit(1)
                    if !stat.detail.isEmpty {
                        Text(stat.detail)
                            .font(.note.monospacedDigit())
                            .foregroundStyle(detailColour(stat))
                            .lineLimit(1)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(look.panel)
            }
        }
        .background(look.line)
        .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
    }
}

struct PanelChartView: View {
    private static let height: CGFloat = 148
    private static let padY: CGFloat = 6
    private static let yAxisWidth: CGFloat = 52

    let chart: PanelChart
    @State private var selected: Int?
    @State private var plotWidth: CGFloat = 1
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private var yAxis: CGFloat { scale.holds(Self.yAxisWidth) }

    private var active: Int {
        let maxIndex = max(chart.labels.count - 1, 0)
        return min(max(selected ?? chart.last, 0), maxIndex)
    }

    private var readout: String {
        var parts: [String] = []
        if chart.labels.indices.contains(active), !chart.labels[active].isEmpty {
            parts.append(chart.labels[active])
        }
        for s in chart.series {
            if s.values.indices.contains(active) {
                parts.append(s.label.isEmpty ? s.values[active] : "\(s.label) \(s.values[active])")
            }
        }
        for marker in chart.markers where marker.at == active {
            parts.append(marker.detail.isEmpty ? marker.label : "\(marker.label): \(marker.detail)")
        }
        return parts.joined(separator: " · ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !chart.label.isEmpty || chart.series.contains(where: { !$0.label.isEmpty }) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    if !chart.label.isEmpty {
                        Text(chart.label)
                            .font(.sans(Size.control, .medium))
                            .foregroundStyle(look.text)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 4)
                    HStack(spacing: 10) {
                        ForEach(Array(chart.series.enumerated()), id: \.offset) { at, s in
                            if !s.label.isEmpty {
                                HStack(spacing: 5) {
                                    Capsule()
                                        .fill(chartSeriesColour(at, s.tone, look))
                                        .frame(width: 10, height: 2)
                                    Text(s.label)
                                        .font(.note)
                                        .foregroundStyle(look.quiet)
                                        .lineLimit(1)
                                }
                            }
                        }
                    }
                }
            }
            if !readout.isEmpty {
                Text(readout)
                    .font(.note.monospacedDigit())
                    .foregroundStyle(look.quiet)
                    .lineLimit(2)
            }
            HStack(alignment: .center, spacing: 8) {
                Canvas { context, size in
                    let count = max(chart.labels.count, 1)
                    let step = size.width / CGFloat(count)
                    let top = Self.padY
                    let bottom = size.height - Self.padY
                    let mid = (top + bottom) / 2
                    for y in [top, mid, bottom] {
                        var grid = Path()
                        grid.move(to: CGPoint(x: 0, y: y))
                        grid.addLine(to: CGPoint(x: size.width, y: y))
                        context.stroke(grid, with: .color(look.line), lineWidth: 1)
                    }
                    let guideX = step * (CGFloat(active) + 0.5)
                    for (at, s) in chart.series.enumerated() {
                        let colour = chartSeriesColour(at, s.tone, look)
                        let width: CGFloat = at == 0 ? 1.8 : 1.5
                        var path = Path()
                        var previous: CGPoint?
                        for (index, share) in s.points.enumerated() {
                            guard let share else {
                                previous = nil
                                continue
                            }
                            let pt = CGPoint(
                                x: step * (CGFloat(index) + 0.5),
                                y: bottom - CGFloat(share) * (bottom - top)
                            )
                            if let previous {
                                if at == 0 { context.hatchBelow(from: previous, to: pt, bottom: bottom, colour: colour) }
                                path.addLine(to: pt)
                            } else {
                                path.move(to: pt)
                                path.addLine(to: CGPoint(x: pt.x + 0.01, y: pt.y))
                            }
                            previous = pt
                        }
                        if at == 0 {
                            for marker in chart.markers where marker.at >= 0 && marker.at < count {
                                let x = step * (CGFloat(marker.at) + 0.5)
                                var line = Path()
                                line.move(to: CGPoint(x: x, y: top + 3))
                                line.addLine(to: CGPoint(x: x, y: bottom))
                                context.stroke(line, with: .color(look.quiet), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                                context.fill(Path(ellipseIn: CGRect(x: x - 2.5, y: top - 2.5, width: 5, height: 5)), with: .color(look.quiet))
                            }
                            var guide = Path()
                            guide.move(to: CGPoint(x: guideX, y: top))
                            guide.addLine(to: CGPoint(x: guideX, y: bottom))
                            context.stroke(guide, with: .color(look.quiet.opacity(0.35)), lineWidth: 1)
                        }
                        context.stroke(path, with: .color(colour), style: StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round))
                        if s.points.indices.contains(active), let share = s.points[active] {
                            let pt = CGPoint(
                                x: guideX,
                                y: bottom - CGFloat(share) * (bottom - top)
                            )
                            context.fill(Path(ellipseIn: CGRect(x: pt.x - 3.5, y: pt.y - 3.5, width: 7, height: 7)), with: .color(colour))
                        }
                    }
                }
                .frame(height: Self.height)
                .onGeometryChange(for: CGFloat.self, of: \.size.width) { plotWidth = $0 }
                .contentShape(Rectangle())
                .onTapGesture { scrub($0.x) }
                .gesture(SidewaysPan(moved: scrub))
                if chart.yTicks.count == 3 {
                    VStack(alignment: .trailing, spacing: 0) {
                        Text(chart.yTicks[2])
                        Spacer()
                        Text(chart.yTicks[1])
                        Spacer()
                        Text(chart.yTicks[0])
                    }
                    .font(.mono(11))
                    .foregroundStyle(look.quiet)
                    .frame(width: yAxis, height: Self.height, alignment: .trailing)
                }
            }
            if !chart.xTicks.isEmpty {
                ChartXAxis(positions: chart.xTicks.map(\.position)) {
                    ForEach(Array(chart.xTicks.enumerated()), id: \.offset) { _, tick in
                        Text(tick.label)
                            .font(.mono(11))
                            .foregroundStyle(look.quiet)
                            .lineLimit(1)
                    }
                }
                .padding(.trailing, chart.yTicks.count == 3 ? yAxis + 8 : 0)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .background(look.panel, in: RoundedRectangle(cornerRadius: Rounded.popup))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(chart.label.isEmpty ? "Chart" : chart.label)
        .accessibilityValue(readout)
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: selected = min(active + 1, max(chart.labels.count - 1, 0))
            case .decrement: selected = max(active - 1, 0)
            @unknown default: break
            }
        }
    }

    private func scrub(_ x: CGFloat) {
        let count = max(chart.labels.count, 1)
        let index = Int(x / max(plotWidth, 1) * CGFloat(count))
        selected = min(max(index, 0), count - 1)
    }
}

private struct ChartXAxis: SwiftUI.Layout {
    let positions: [Double]

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let height = subviews.map { $0.sizeThatFits(.unspecified).height }.max() ?? 0
        return CGSize(width: proposal.width ?? 0, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (index, view) in subviews.enumerated() {
            let size = view.sizeThatFits(.unspecified)
            let position = positions.indices.contains(index) ? CGFloat(positions[index]) : 0
            let rawX = bounds.minX + bounds.width * position - size.width / 2
            let clampedX = min(max(rawX, bounds.minX), max(bounds.minX, bounds.maxX - size.width))
            view.place(at: CGPoint(x: clampedX, y: bounds.minY), proposal: .init(size))
        }
    }
}
