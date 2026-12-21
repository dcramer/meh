import SwiftUI

struct YourWords: View {
    private static let line: CGFloat = 21
    private static let above: CGFloat = 9

    let words: String
    let most: Int?
    let correct: () -> Void
    @Environment(\.look) private var look

    private var highest: CGFloat { most.map { CGFloat($0) * Self.line + Self.above * 2 } ?? .infinity }

    var body: some View {
        Beside(highest: highest) {
            Button(action: correct) {
                ViewThatFits(in: .vertical) {
                    text
                    ScrollView { text }.defaultScrollAnchor(.bottom)
                }
                .background(look.raise2, in: RoundedRectangle(cornerRadius: Rounded.popup))
                .clipShape(RoundedRectangle(cornerRadius: Rounded.popup))
            }
            .buttonStyle(Press())
            .accessibilityLabel("Your message, not sent yet: \(words)")
            .accessibilityHint("Opens the keyboard to correct it")
            .named("Your words")
        }
    }

    private var text: some View {
        Text(words)
            .font(.reading)
            .lineSpacing(3)
            .foregroundStyle(look.quiet)
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 14)
            .padding(.vertical, Self.above)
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
