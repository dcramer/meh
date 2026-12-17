import SwiftUI

extension EnvironmentValues {
    @Entry var look: Look = .dark
}

enum Motion {
    static let still = Shot.asked != nil
    static let quick = curve(0.12)
    static let usual = curve(0.2)
    static let slow = curve(0.48)

    private static func curve(_ seconds: Double) -> Animation? {
        still ? nil : .timingCurve(0.2, 0.8, 0.2, 1, duration: seconds)
    }
}

extension View {
    func named(_ name: String) -> some View {
        accessibilityIdentifier(name)
    }
}

struct IconButton: View {
    let symbol: String
    let name: String
    let action: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 17, weight: .regular))
                .foregroundStyle(look.quiet)
                .frame(width: Size.row, height: Size.row)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name)
        .named(name)
    }
}

struct StateMark: View {
    let state: RowState
    @Environment(\.look) private var look
    @State private var breathing = false

    var body: some View {
        Group {
            switch state {
            case .needsYou: dot(look.needsYou)
            case .failed: dot(look.failed)
            case .unread: dot(look.news)
            case .working:
                ZStack {
                    Circle().stroke(look.faint, lineWidth: 1.5).frame(width: 10, height: 10)
                    Circle()
                        .fill(look.quiet)
                        .frame(width: 4, height: 4)
                        .opacity(breathing ? 0.25 : 1)
                        .onAppear {
                            guard !Motion.still else { return }
                            withAnimation(.easeInOut(duration: 1.2).repeatForever()) { breathing = true }
                        }
                }
            case .later:
                Circle()
                    .stroke(look.faint, style: StrokeStyle(lineWidth: 1.5, dash: [2, 2]))
                    .frame(width: 10, height: 10)
            case .quiet: Color.clear
            }
        }
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }

    private func dot(_ colour: Color) -> some View {
        Circle().fill(colour).frame(width: 8, height: 8)
    }
}

struct MarkView: View {
    let mark: Mark
    @Environment(\.look) private var look
    @State private var turned = false

    var body: some View {
        Group {
            switch mark {
            case .needsYou:
                Circle().fill(look.needsYou).frame(width: 8, height: 8)
            case .running:
                Circle()
                    .trim(from: 0, to: 0.75)
                    .stroke(look.news, style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
                    .frame(width: 11, height: 11)
                    .rotationEffect(.degrees(turned ? 360 : 0))
                    .onAppear {
                        guard !Motion.still else { return }
                        withAnimation(.linear(duration: 1.6).repeatForever(autoreverses: false)) { turned = true }
                    }
            case .failed: symbol("xmark", look.failed)
            case .done: symbol("checkmark", look.faint)
            case .paused: symbol("pause", look.faint)
            case .waiting: symbol("clock", look.faint)
            case .idle: Color.clear
            }
        }
        .frame(width: 16, height: 16)
    }

    private func symbol(_ name: String, _ colour: Color) -> some View {
        Image(systemName: name)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(colour)
    }
}
