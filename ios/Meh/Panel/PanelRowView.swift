import SwiftUI

struct PanelRowView: View {
    let on: OnPanel
    let row: PanelRow
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    var body: some View {
        let opens = on.follows(row)
        VStack(alignment: .leading, spacing: 0) {
            WordsAndButtons(isBelow: scale.isLarge) {
                if let opens {
                    Button(action: opens) { inside(opens: true) }
                        .buttonStyle(Press())
                        .disabled(on.waits)
                        .named(row.title)
                } else {
                    inside(opens: false)
                }
                if !row.buttons.isEmpty {
                    Wrapping(gap: 8, isAtTheEnd: true) {
                        ForEach(Array(row.buttons.enumerated()), id: \.offset) { _, button in
                            PanelButtonView(on: on, button: button)
                        }
                    }
                    .padding(.trailing, 16)
                    .padding(.vertical, 8)
                }
            }
            if let timing = row.timing {
                WaterfallBar(timing: timing, tone: row.tone)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 10)
            }
        }
        .background(look.panel)
    }

    private func inside(opens: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                if let state = row.state {
                    StateMark(state: state, working: row.working)
                } else if let project = row.projectIcon {
                    ProjectIconView(icon: project, size: 18).accessibilityHidden(true)
                } else if let icon = row.icon {
                    Icon(name: icon.asset, size: 15)
                        .foregroundStyle(colour(of: icon))
                        .frame(width: 18)
                        .accessibilityHidden(icon.says == nil)
                        .accessibilityLabel(icon.says ?? "")
                }
                BesideOrBelow(spacing: 12, isApart: false) {
                    words
                } second: {
                    if let counts = row.counts { Counts(of: counts).font(.mono(Size.note)) }
                    if opens, !row.trend.isEmpty { SmallTrend(points: row.trend, last: row.last) }
                    if !row.says.isEmpty {
                        Text(row.says).font(.control.monospacedDigit()).foregroundStyle(look.text).lineLimit(1).fixedSize()
                    }
                }
                if opens { Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet) }
            }
            if !opens, !row.trend.isEmpty { BigTrend(title: row.title, points: row.trend, last: row.last) }
        }
        .padding(.leading, 16 + CGFloat(row.indent) * 14)
        .padding(.trailing, row.buttons.isEmpty ? 16 : 12)
        .padding(.top, 10)
        .padding(.bottom, row.timing == nil ? 10 : 6)
        .frame(maxWidth: .infinity, minHeight: row.timing == nil ? 60 : 44, alignment: .leading)
        .contentShape(Rectangle())
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                if let tone = row.tone, tone != .unknown {
                    Circle()
                        .fill(panelToneColour(tone, look))
                        .frame(width: 6, height: 6)
                }
                Text(row.title)
                    .font(row.mono ? .code : .sans(Size.control, .semibold))
                    .foregroundStyle(look.text)
                    .lineLimitIfUsual()
                    .truncationMode(row.mono ? .middle : .tail)
            }
            if !row.detail.isEmpty {
                Text(row.detail).font(.note).foregroundStyle(look.quiet).lineLimitIfUsual(3)
            }
            if let text = row.body, !text.isEmpty {
                Text(text).font(.control).foregroundStyle(look.quiet)
            }
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func colour(of icon: PanelIcon) -> Color {
        switch icon {
        case .passed: look.open
        case .failed: look.failed
        default: look.quiet
        }
    }
}

private struct WaterfallBar: View {
    let timing: PanelRowTiming
    let tone: PanelTone?
    @Environment(\.look) private var look

    private var barColour: Color {
        if let tone, tone != .unknown { return panelToneColour(tone, look) }
        return look.ring
    }

    var body: some View {
        Canvas { context, space in
            let trackWidth = max(space.width, 0)
            guard trackWidth > 0, space.height > 0 else { return }
            let clampedLeft = min(max(timing.left, 0), 1)
            let clampedWidth = min(max(timing.width, 0), 1 - clampedLeft)
            let barWidth = min(max(trackWidth * clampedWidth, 2), trackWidth)
            let barX = min(trackWidth * clampedLeft, max(trackWidth - barWidth, 0))
            let barEnd = barX + barWidth
            if barX > 0 {
                context.fill(Path(CGRect(x: 0, y: 0, width: barX, height: space.height)), with: .color(look.raise2))
            }
            if barEnd < trackWidth {
                context.fill(Path(CGRect(x: barEnd, y: 0, width: trackWidth - barEnd, height: space.height)), with: .color(look.raise2))
            }
            context.fill(Path(CGRect(x: trackWidth * 0.5, y: 0, width: 1, height: space.height)), with: .color(look.line.opacity(0.45)))
            context.hatchBar(in: CGRect(x: barX, y: 0, width: barWidth, height: space.height), colour: barColour)
        }
        .clipShape(RoundedRectangle(cornerRadius: 3))
        .frame(height: 6)
        .accessibilityHidden(true)
    }
}

private struct WordsAndButtons: SwiftUI.Layout {
    let isBelow: Bool

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let all = sizes(of: subviews, within: proposal.width)
        if isBelow { return CGSize(width: all.map(\.width).max() ?? 0, height: all.map(\.height).reduce(0, +)) }
        return CGSize(width: all.map(\.width).reduce(0, +), height: all.map(\.height).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var (x, y) = (bounds.minX, bounds.minY)
        for (view, size) in zip(subviews, sizes(of: subviews, within: bounds.width)) {
            if isBelow {
                view.place(at: CGPoint(x: bounds.maxX, y: y), anchor: .topTrailing, proposal: .init(size))
                y += size.height
            } else {
                view.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading, proposal: .init(size))
                x += size.width
            }
        }
    }

    private func sizes(of subviews: Subviews, within width: CGFloat?) -> [CGSize] {
        if isBelow { return subviews.map { $0.sizeThatFits(.init(width: width, height: nil)) } }
        let most = width.map { $0 * 0.55 + 16 }
        let buttons = subviews.dropFirst().map { $0.sizeThatFits(.init(width: most, height: nil)) }
        let left = width.map { $0 - buttons.map(\.width).reduce(0, +) }
        return [subviews[0].sizeThatFits(.init(width: left, height: nil))] + buttons
    }
}
