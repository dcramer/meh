import SwiftUI

struct BesideOrBelow<First: View, Second: View>: View {
    var alignment = VerticalAlignment.center
    var spacing: CGFloat = 0
    var least: CGFloat = 0
    var isApart = true
    @ViewBuilder let first: First
    @ViewBuilder let second: Second
    @Environment(\.textScale) private var scale

    var body: some View {
        if scale.isLarge {
            ViewThatFits(in: .horizontal) {
                beside
                VStack(alignment: .leading, spacing: 6) {
                    first
                    second
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else {
            beside
        }
    }

    private var beside: some View {
        HStack(alignment: alignment, spacing: spacing) {
            first
            if isApart { Spacer(minLength: least).layoutPriority(-1) }
            second
        }
    }
}

struct SideBySide<Content: View>: View {
    let spacing: CGFloat
    @ViewBuilder let content: Content
    @Environment(\.textScale) private var scale

    var body: some View {
        if scale.isLarge {
            ViewThatFits(in: .horizontal) {
                beside
                VStack(spacing: spacing) { content }
            }
        } else {
            beside
        }
    }

    private var beside: some View { HStack(spacing: spacing) { content } }
}

struct InALine<Content: View>: View {
    let spacing: CGFloat
    @ViewBuilder let content: Content
    @Environment(\.textScale) private var scale

    var body: some View {
        if scale.isLarge {
            Wrapping(gap: spacing, between: 1) { content }
        } else {
            HStack(spacing: spacing) { content }
        }
    }
}
