import SwiftUI

struct UpdateLine: Codable, Identifiable, Equatable, Sendable {
    enum Stage: String, Codable, Sendable {
        case waiting, going, done
    }

    let key: String
    let logo: String
    let name: String
    let version: String?
    let status: String
    let aloud: String
    let stage: Stage
    let share: Double?
    var id: String { key }
}

enum UpdateMark: String, Codable, Sendable {
    case turning, waiting
}

struct Turning<Content: View>: View {
    var turns = true
    @ViewBuilder let content: Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isOutOfSight) private var isOutOfSight

    var body: some View {
        if turns && !reduceMotion && !isOutOfSight && !Motion.still {
            content.modifier(Turns())
        } else {
            content
        }
    }
}

private struct Turns: ViewModifier {
    @State private var isTurned = false

    func body(content: Content) -> some View {
        content
            .rotationEffect(.degrees(isTurned ? 360 : 0))
            .animation(.linear(duration: 1.6).repeatForever(autoreverses: false), value: isTurned)
            .onAppear { isTurned = true }
    }
}

struct BellUpdate: View {
    let mark: UpdateMark
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Circle().stroke(look.text.opacity(0.3), lineWidth: 2)
            if mark == .turning {
                Turning {
                    Circle()
                        .trim(from: 0, to: 0.25)
                        .stroke(look.text, lineWidth: 2)
                        .rotationEffect(.degrees(-90))
                }
            }
        }
        .frame(width: 8, height: 8)
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }
}

private struct Arrow: Shape {
    func path(in rect: CGRect) -> Path {
        let unit = rect.width / 24
        let at = { (x: CGFloat, y: CGFloat) in CGPoint(x: rect.minX + x * unit, y: rect.minY + y * unit) }
        var path = Path()
        path.addLines([at(8, 12), at(12, 8), at(16, 12)])
        path.move(to: at(12, 16))
        path.addLine(to: at(12, 8))
        return path
    }
}

private struct UpdateRing: View {
    private static let open = 0.28
    private static let wide: CGFloat = 1.4
    private static let line = StrokeStyle(lineWidth: wide, lineCap: .round, lineJoin: .round)
    private static let dashes: CGFloat = 8
    private static let dash = (Size.icon - 2 * wide) * .pi / dashes
    private static let dashed = StrokeStyle(lineWidth: wide, dash: [dash * 0.6, dash * 0.4])

    let update: UpdateLine
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Arrow().stroke(style: Self.line)
            Group {
                if update.stage == .waiting {
                    Circle().stroke(style: Self.dashed)
                } else {
                    Circle().stroke(look.raise3, lineWidth: Self.wide)
                    Turning(turns: update.share == nil) {
                        Circle()
                            .trim(from: 0, to: update.share ?? Self.open)
                            .stroke(lineWidth: Self.wide)
                            .rotationEffect(.degrees(-90))
                    }
                }
            }
            .padding(Self.wide)
        }
        .foregroundStyle(update.stage == .waiting ? look.faint : look.quiet)
        .frame(width: Size.icon, height: Size.icon)
    }
}

struct NameAndVersion: View {
    let name: String
    let version: String?
    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            Text(name)
            if let version {
                Text(version).font(.note).foregroundStyle(look.quiet).fixedSize()
            }
        }
    }
}

struct UpdateRow: View {
    let update: UpdateLine
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Icon(name: update.logo).foregroundStyle(look.quiet)
            BesideOrBelow(spacing: 10) {
                NameAndVersion(name: update.name, version: update.version)
                    .font(.control)
                    .foregroundStyle(look.text)
            } second: {
                HStack(spacing: 8) {
                    Text(update.status).font(.note).monospacedDigit()
                    if update.stage == .done {
                        Icon(name: "circle-check")
                    } else {
                        UpdateRing(update: update)
                    }
                }
            }
        }
        .lineLimitIfUsual()
        .foregroundStyle(look.quiet)
        .holdsText()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(update.aloud)
        .named(update.name)
        .modifier(InList())
    }
}
