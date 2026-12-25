import SwiftUI

struct ChoiceMarkView: View {
    let mark: ChoiceMark
    var size: CGFloat = 18

    var body: some View {
        if let icon = mark.icon {
            Icon(name: icon, size: size)
        } else if let full = mark.full, let of = mark.of {
            Bars(full: full, of: of).frame(width: size, height: size)
        } else {
            Color.clear.frame(width: size, height: size)
        }
    }
}

private struct Bars: View {
    let full: Int
    let of: Int

    var body: some View {
        Canvas { canvas, size in
            let wide = size.width / 8
            let most = CGFloat(max(of - 1, 1))
            for at in 0..<of {
                let part = CGFloat(at) / most
                let high = size.height * (0.25 + 0.55 * part)
                let bar = CGRect(
                    x: (size.width - wide) * part, y: size.height * 0.9 - high, width: wide, height: high)
                canvas.opacity = at < full ? 1 : 0.35
                canvas.fill(Path(roundedRect: bar, cornerRadius: wide / 2), with: .foreground)
            }
        }
        .accessibilityHidden(true)
    }
}

struct ChoiceRow: View {
    static let height: CGFloat = 46

    let mark: ChoiceMark
    let name: String
    let says: String
    let isChosen: Bool
    let isRefused: Bool
    let ground: Color
    let inset: CGFloat
    let keepsMark: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    init(choice: Choice, ground: Color, inset: CGFloat = 12, keepsMark: Bool = false, action: @escaping () -> Void) {
        (mark, name, says) = (choice.mark, choice.name, choice.says)
        (isChosen, isRefused) = (choice.isChosen, choice.isRefused)
        (self.ground, self.inset, self.keepsMark, self.action) = (ground, inset, keepsMark, action)
    }

    init(line: PickLine, ground: Color, action: @escaping () -> Void) {
        (mark, name, says, isChosen, isRefused) = (line.mark, line.name, "", line.isChosen, false)
        (self.ground, inset, keepsMark, self.action) = (ground, 12, false, action)
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 11) {
                if keepsMark || mark.icon != nil || mark.full != nil {
                    ChoiceMarkView(mark: mark)
                        .foregroundStyle(isChosen ? look.text : look.quiet)
                        .opacity(isRefused ? 0.6 : 1)
                }
                NameAndMore(name: name, says: says)
                    .foregroundStyle(isRefused ? look.quiet : look.text)
                if isChosen { Icon(name: "check", size: 14).foregroundStyle(look.quiet) }
            }
            .inChoiceRow(inset: inset)
            .background(isChosen ? ground : .clear, in: RoundedRectangle(cornerRadius: Rounded.card))
        }
        .buttonStyle(Press())
        .disabled(isRefused)
        .accessibilityLabel([name, says].filter { !$0.isEmpty }.joined(separator: ", "))
        .accessibilityAddTraits(isChosen ? .isSelected : [])
        .named(name)
    }
}

struct ChoiceLine: View {
    let mark: ChoiceMark
    let name: String
    let says: String
    let inset: CGFloat
    let action: () -> Void
    @Environment(\.textScale) private var scale
    @Environment(\.look) private var look

    init(mark: ChoiceMark, name: String, says: String, inset: CGFloat = 12, action: @escaping () -> Void) {
        (self.mark, self.name, self.says, self.inset, self.action) = (mark, name, says, inset, action)
    }

    init(icon: String, name: String, says: String, inset: CGFloat = 12, action: @escaping () -> Void) {
        self.init(mark: ChoiceMark(icon: icon, full: nil, of: nil), name: name, says: says, inset: inset, action: action)
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 11) {
                ChoiceMarkView(mark: mark).foregroundStyle(look.quiet)
                if scale.isLarge {
                    NameAndMore(name: name, says: says).foregroundStyle(look.text)
                } else {
                    Text(name).font(.threadTitle).foregroundStyle(look.text).fixedSize()
                    Text(says)
                        .font(.reading)
                        .foregroundStyle(look.quiet)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet)
            }
            .lineLimitIfUsual()
            .inChoiceRow(inset: inset)
        }
        .buttonStyle(Press())
        .accessibilityLabel([name, says].filter { !$0.isEmpty }.joined(separator: ", "))
        .named(name)
    }
}

struct CardLine<Mark: View>: View {
    let name: String
    var says = ""
    var opens = false
    var isBelow = false
    let action: () -> Void
    @ViewBuilder let mark: Mark
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 11) {
                mark.foregroundStyle(look.quiet)
                NameAndMore(name: name, says: says, isBelow: isBelow).foregroundStyle(look.text)
                if opens { Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet) }
            }
            .inChoiceRow(inset: 12)
        }
        .buttonStyle(Press())
        .accessibilityLabel([name, says].filter { !$0.isEmpty }.joined(separator: ", "))
        .named(name)
    }
}

struct ChoiceHead: View {
    let name: String
    let closes: Bool
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            HStack(spacing: 11) {
                Icon(name: closes ? "x" : "chevron-left", size: 18).foregroundStyle(look.quiet)
                Text(name).font(.sans(Size.threadTitle, .semibold)).foregroundStyle(look.text)
                Spacer(minLength: 0)
            }
            .inChoiceRow(inset: 12)
        }
        .buttonStyle(Press())
        .accessibilityLabel(closes ? "\(name), close" : "\(name), back")
        .named(closes ? "Close" : "Back")
    }
}

private struct NameAndMore: View {
    let name: String
    let says: String
    var isBelow = false
    @Environment(\.look) private var look

    var body: some View {
        Group {
            if isBelow {
                below
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 11) {
                        Text(name).font(.threadTitle)
                        Spacer(minLength: 0)
                        if !says.isEmpty { Text(says).font(.reading).foregroundStyle(look.quiet) }
                    }
                    below
                }
            }
        }
        .multilineTextAlignment(.leading)
        .lineLimitIfUsual()
    }

    private var below: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(name).font(.threadTitle)
            if !says.isEmpty { Text(says).font(.note).foregroundStyle(look.quiet) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private extension View {
    func inChoiceRow(inset: CGFloat) -> some View {
        padding(.horizontal, inset).holdsText(ChoiceRow.height).contentShape(Rectangle())
    }
}
