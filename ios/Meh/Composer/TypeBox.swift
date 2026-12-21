import SwiftUI

struct TypeBox<Act: View>: View {
    let draft: String
    let prompt: String
    let most: Int?
    let skills: SkillPicker
    @ViewBuilder let act: Act
    @Environment(\.look) private var look

    var body: some View {
        OneOrMoreLines(line: MessageField.line) {
            MessageField(draft: draft, prompt: prompt, most: most, skills: skills)
            AttachButton(draft: draft)
            act
        }
        .background {
            RoundedRectangle(cornerRadius: Size.talk / 2)
                .fill(look.raise)
                .onTapGesture { skills.focus() }
        }
    }
}

private struct OneOrMoreLines: SwiftUI.Layout {
    private static let around = (Size.talk - Size.row) / 2
    private static let beside: CGFloat = 18
    private static let above: CGFloat = 18
    private static let toButtons: CGFloat = 2

    let line: CGFloat

    private struct Sizes {
        let text: CGSize
        let buttons: [CGSize]
        let isTall: Bool
        let height: CGFloat
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let width = proposal.width, width.isFinite else {
            return CGSize(width: proposal.width ?? Size.talk, height: Size.talk)
        }
        return CGSize(width: width, height: sizes(width, proposal.height, subviews).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let its = sizes(bounds.width, bounds.height, subviews)
        let top = its.isTall ? Self.above : (bounds.height - its.text.height) / 2
        subviews[0].place(at: CGPoint(x: bounds.minX + Self.beside, y: bounds.minY + top), proposal: .init(its.text))
        let bottom = bounds.maxY - Self.around
        var right = bounds.maxX - Self.around
        for (at, size) in its.buttons.enumerated().reversed() {
            let isAttach = at == 0 && its.isTall
            let x = isAttach ? bounds.minX + Self.around : right - size.width
            subviews[at + 1].place(at: CGPoint(x: x, y: bottom), anchor: .bottomLeading, proposal: .init(size))
            right -= size.width
        }
    }

    private func sizes(_ width: CGFloat, _ height: CGFloat?, _ subviews: Subviews) -> Sizes {
        let buttons = subviews.dropFirst().map { $0.sizeThatFits(.unspecified) }
        let taken = buttons.reduce(Self.beside + Self.around) { $0 + $1.width }
        let narrow = max(width - taken, 1)
        let beside = subviews[0].sizeThatFits(.init(width: narrow, height: nil))
        guard beside.height > line * 1.5 else {
            return Sizes(text: beside, buttons: buttons, isTall: false, height: Size.talk)
        }
        let rest = Self.above + Self.toButtons + Size.row + Self.around
        let room = height.map { max($0 - rest, 0) }
        let text = subviews[0].sizeThatFits(.init(width: max(width - Self.beside * 2, 1), height: room))
        return Sizes(text: text, buttons: buttons, isTall: true, height: text.height + rest)
    }
}
