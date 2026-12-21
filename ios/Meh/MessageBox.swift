import SwiftUI

struct MessageBox<Act: View>: View {
    let draft: String
    let prompt: String
    var most: Int?
    let skills: SkillPicker
    let models: Models?
    var isJoined = false
    let choose: (String, ModelChoice) -> Void
    @ViewBuilder let act: Act
    @Environment(\.column) private var column
    @Environment(\.bottomLine) private var bottomLine
    @Environment(\.look) private var look

    private var ground: UnevenRoundedRectangle {
        let top = isJoined ? 0 : Rounded.frame
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: Rounded.frame,
            bottomTrailingRadius: Rounded.frame, topTrailingRadius: top)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            AttachedRow(draft: draft)
            MessageField(draft: draft, prompt: prompt, most: most, skills: skills)
                .padding(.horizontal, 18)
                .padding(.top, 15)
                .padding(.bottom, 5)
            HStack(spacing: 0) {
                AttachButton(draft: draft)
                if let models { ModelMenu(models: models, choose: choose) }
                Spacer(minLength: 0)
                TalkButton(draft: draft, skills: skills)
                act
            }
            .padding(.leading, 5)
            .padding(.trailing, 3)
            .padding(.bottom, 7)
        }
        .background(look.raise, in: ground)
        .overlay(alignment: .top) {
            if isJoined { Rectangle().fill(look.line).frame(height: 1) }
        }
        .accessibilityElement(children: .contain)
        .named("Message box")
        .belowSkills(skills)
        .padding(.horizontal, column.besideGround)
        .padding(.top, isJoined ? 0 : 6)
        .padding(.bottom, bottomLine ?? column.besideGround)
    }
}
