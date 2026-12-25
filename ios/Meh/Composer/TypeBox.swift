import SwiftUI

struct TypeBox<Act: View>: View {
    let draft: String
    let prompt: String
    let most: Int?
    let skills: SkillPicker
    @ViewBuilder let act: Act
    @Environment(\.look) private var look
    @Environment(\.talkSize) private var talkSize
    @Environment(\.textScale) private var scale

    var body: some View {
        OneOrMoreLines(line: MessageField.line(at: scale), talkSize: talkSize) {
            MessageField(draft: draft, prompt: prompt, most: most, skills: skills)
            GoalButton(draft: draft)
            AttachButton(draft: draft)
            act
        }
        .background {
            RoundedRectangle(cornerRadius: talkSize.height / 2)
                .fill(look.raise)
                .onTapGesture { skills.focus() }
        }
    }
}

private struct GoalButton: View {
    let draft: String
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var isOn: Bool { gateway.goals.contains(draft) }
    private var name: String { isOn ? "This is the goal" : "Make this the goal" }

    var body: some View {
        if gateway.offersGoal(draft) {
            Button { gateway.setGoal(draft, !isOn) } label: {
                Icon(name: "target", size: Size.iconAlone)
                    .foregroundStyle(isOn ? look.text : look.quiet)
                    .frame(width: Size.row, height: Size.row)
                    .background {
                        if isOn { RoundedRectangle(cornerRadius: Rounded.control).fill(look.pick).frame(width: 30, height: 30) }
                    }
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(name)
            .accessibilityAddTraits(isOn ? .isSelected : [])
            .named(name)
        }
    }
}

private struct OneOrMoreLines: SwiftUI.Layout {
    private static let beside: CGFloat = 18
    private static let toButtons: CGFloat = 2

    let line: CGFloat
    let talkSize: TalkSize

    private var above: CGFloat { (talkSize.height - line) / 2 }

    private struct Sizes {
        let text: CGSize
        let buttons: [CGSize]
        let isTall: Bool
        let height: CGFloat
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let width = proposal.width, width.isFinite else {
            return CGSize(width: proposal.width ?? talkSize.height, height: talkSize.height)
        }
        return CGSize(width: width, height: sizes(width, proposal.height, subviews).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let its = sizes(bounds.width, bounds.height, subviews)
        let top = its.isTall ? above : (bounds.height - its.text.height) / 2
        subviews[0].place(at: CGPoint(x: bounds.minX + Self.beside, y: bounds.minY + top), proposal: .init(its.text))
        let bottom = bounds.maxY - talkSize.around
        var (left, right) = (bounds.minX + talkSize.around, bounds.maxX - talkSize.around)
        for (at, size) in its.buttons.enumerated().reversed() {
            let isOnTheLeft = its.isTall && at < its.buttons.count - 1
            let x = isOnTheLeft ? left : right - size.width
            subviews[at + 1].place(at: CGPoint(x: x, y: bottom), anchor: .bottomLeading, proposal: .init(size))
            if isOnTheLeft { left += size.width } else { right -= size.width }
        }
    }

    private func sizes(_ width: CGFloat, _ height: CGFloat?, _ subviews: Subviews) -> Sizes {
        let buttons = subviews.dropFirst().map { $0.sizeThatFits(.unspecified) }
        let taken = buttons.reduce(Self.beside + talkSize.around) { $0 + $1.width }
        let narrow = max(width - taken, 1)
        let beside = subviews[0].sizeThatFits(.init(width: narrow, height: nil))
        guard beside.height > line * 1.5 else {
            return Sizes(text: beside, buttons: buttons, isTall: false, height: talkSize.height)
        }
        let rest = above + Self.toButtons + Size.row + talkSize.around
        let room = height.map { max($0 - rest, 0) }
        let text = subviews[0].sizeThatFits(.init(width: max(width - Self.beside * 2, 1), height: room))
        return Sizes(text: text, buttons: buttons, isTall: true, height: text.height + rest)
    }
}
