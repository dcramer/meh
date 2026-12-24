import SwiftUI

struct PanelRowView: View {
    let on: OnPanel
    let row: PanelRow
    @Environment(\.look) private var look

    var body: some View {
        let opens = on.follows(row)
        HStack(spacing: 0) {
            if let opens {
                Button(action: opens) { inside(opens: true) }
                    .buttonStyle(Press())
                    .disabled(on.waits)
                    .named(row.title)
            } else {
                inside(opens: false)
            }
            if !row.buttons.isEmpty {
                HStack(spacing: 8) {
                    ForEach(Array(row.buttons.enumerated()), id: \.offset) { _, button in
                        PanelButtonView(on: on, button: button).fixedSize()
                    }
                }
                .padding(.trailing, 16)
            }
        }
        .background(look.panel)
    }

    private func inside(opens: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 12) {
                if let state = row.state {
                    StateMark(state: state, working: row.working)
                } else if let icon = row.icon {
                    Icon(name: icon.asset, size: 15)
                        .foregroundStyle(colour(of: icon))
                        .frame(width: 18)
                        .accessibilityHidden(icon.says == nil)
                        .accessibilityLabel(icon.says ?? "")
                }
                words
                if let counts = row.counts { Counts(of: [counts]).font(.mono(Size.note)) }
                if opens, !row.trend.isEmpty { SmallTrend(points: row.trend, last: row.last) }
                if !row.says.isEmpty {
                    Text(row.says).font(.control.monospacedDigit()).foregroundStyle(look.text).lineLimit(1).fixedSize()
                }
                if opens { Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet) }
            }
            if !opens, !row.trend.isEmpty { BigTrend(title: row.title, points: row.trend, last: row.last) }
        }
        .padding(.leading, 16 + CGFloat(row.indent) * 14)
        .padding(.trailing, row.buttons.isEmpty ? 16 : 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, minHeight: 60, alignment: .leading)
        .contentShape(Rectangle())
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.title)
                .font(row.mono ? .code : .sans(Size.control, .semibold))
                .foregroundStyle(look.text)
                .lineLimit(1)
                .truncationMode(row.mono ? .middle : .tail)
            if !row.detail.isEmpty {
                Text(row.detail).font(.note).foregroundStyle(look.quiet).lineLimit(3)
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
