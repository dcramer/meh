import SwiftUI

struct YourWords: View {
    private static let line: CGFloat = 21

    let words: String
    let most: Int?
    let correct: () -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    private var highest: CGFloat { most.map { CGFloat($0) * scale.holds(Self.line) + Bubble.over * 2 } ?? .infinity }

    private var shown: AttributedString { MessageField.withMentionNames(words, color: look.text) }

    var body: some View {
        let shown = self.shown
        Beside(highest: highest) {
            Button(action: correct) {
                ViewThatFits(in: .vertical) {
                    text(shown)
                    ScrollView { text(shown) }.defaultScrollAnchor(.bottom)
                }
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Bubble.corner))
                .clipShape(RoundedRectangle(cornerRadius: Bubble.corner))
            }
            .buttonStyle(Press())
            .accessibilityLabel("Your message, not sent yet: \(String(shown.characters))")
            .accessibilityHint("Opens the keyboard to correct it")
            .named("Your words")
        }
    }

    private func text(_ shown: AttributedString) -> some View {
        Text(shown)
            .font(.reading)
            .lineSpacing(3)
            .foregroundStyle(look.quiet)
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, Bubble.side)
            .padding(.vertical, Bubble.over)
    }
}

private struct Beside: SwiftUI.Layout {
    private static let widest = 0.8
    let highest: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let its = size(proposal, subviews)
        return CGSize(width: proposal.width.map { $0.isFinite ? $0 : its.width } ?? its.width, height: its.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let its = size(ProposedViewSize(bounds.size), subviews)
        subviews[0].place(at: CGPoint(x: bounds.maxX, y: bounds.maxY), anchor: .bottomTrailing, proposal: .init(its))
    }

    private func size(_ proposal: ProposedViewSize, _ subviews: Subviews) -> CGSize {
        let height = min(proposal.height ?? .infinity, highest)
        return subviews[0].sizeThatFits(.init(width: proposal.width.map { $0 * Self.widest }, height: height))
    }
}
