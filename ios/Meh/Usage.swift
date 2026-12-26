import SwiftUI

struct Usage: Codable, Sendable {
    struct Profile: Codable, Identifiable, Sendable {
        let id: String
        let name: String
        let account: String
        let icon: String
        let left: String
        let windows: [Window]
        let note: String?
        let says: String
        let days: [Day]
    }

    struct Window: Codable, Equatable, Sendable {
        let name: String
        let left: Double?
        let low: Bool
        let resets: String
    }

    struct Day: Codable, Sendable {
        let name: String
        let tokens: Double
        let said: String
    }

    let period: String
    let profiles: [Profile]
    let says: String
    let isKnown: Bool
    let days: [Day]
}

struct ProfileHead: View {
    let profile: Usage.Profile
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 12) {
            Icon(name: profile.icon, size: 24).foregroundStyle(look.code)
            VStack(alignment: .leading, spacing: 1) {
                Text(profile.name).font(.sans(Size.body, .semibold)).foregroundStyle(look.text)
                Text(profile.account).font(.control).foregroundStyle(look.quiet).lineLimitIfUsual()
            }
        }
    }
}

struct Meters: View {
    let windows: [Usage.Window]
    @Environment(\.textScale) private var scale

    var body: some View {
        LazyVGrid(
            columns: [GridItem(.adaptive(minimum: scale.holds(130)), spacing: 20, alignment: .top)],
            alignment: .leading, spacing: 14
        ) {
            ForEach(windows, id: \.name) { LimitMeter(window: $0) }
        }
    }
}

struct LimitMeter: View {
    let window: Usage.Window
    @Environment(\.look) private var look

    private var left: String? { window.left.map { "\(Int($0.rounded()))% left" } }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            BesideOrBelow(spacing: 8) {
                Text(window.name).font(.control).foregroundStyle(look.quiet).lineLimitIfUsual()
            } second: {
                if let left {
                    Text(left).font(.sans(Size.control, .semibold)).foregroundStyle(look.text).fixedSize()
                }
            }
            if let share = window.left {
                GeometryReader { space in
                    Capsule().fill(look.raise3)
                        .overlay(alignment: .leading) {
                            Capsule()
                                .fill(window.low ? look.text : look.quiet)
                                .frame(width: space.size.width * min(max(share / 100, 0), 1))
                        }
                }
                .frame(height: 6)
                .animation(Motion.usual, value: share)
            }
            if !window.resets.isEmpty {
                Text(window.resets)
                    .font(.note)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([window.name, left, window.resets].compactMap(\.self).joined(separator: ", "))
    }
}

struct FollowsUsage: ViewModifier {
    let by: String
    @Environment(Gateway.self) private var gateway

    func body(content: Content) -> some View {
        content
            .onAppear { gateway.tell(["ask": "usage", "by": by, "on": true]) }
            .onDisappear { gateway.tell(["ask": "usage", "by": by, "on": false]) }
    }
}

struct UsedByDay: View {
    let period: String
    let says: String
    let days: [Usage.Day]

    var body: some View {
        RowGroup(title: period) {
            Panel { Total(says: says, days: days) }
        }
    }
}

private struct Total: View {
    let says: String
    let days: [Usage.Day]
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private static let tallest: CGFloat = 56

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(says)
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
            if most > 0 { chart }
        }
        .padding(.vertical, 6)
        .named("Total")
    }

    private var most: Double { days.map(\.tokens).max() ?? 0 }

    private var chart: some View {
        let peak = days.firstIndex { $0.tokens == most }
        let edge: HorizontalAlignment = !scale.isLarge ? .center : peak.map { $0 * 2 < days.count } == true ? .leading : .trailing
        return VStack(spacing: 6) {
            HStack(alignment: .bottom, spacing: 4) {
                ForEach(Array(days.enumerated()), id: \.offset) { at, day in
                    VStack(alignment: edge, spacing: 2) {
                        if at == peak {
                            Text(day.said).font(.note).foregroundStyle(look.quiet).fixedSize()
                        }
                        UnevenRoundedRectangle(topLeadingRadius: 3, topTrailingRadius: 3)
                            .fill(look.bar)
                            .frame(height: max(Self.tallest * day.tokens / most, 2))
                    }
                    .frame(minWidth: 0, maxWidth: .infinity, alignment: Alignment(horizontal: edge, vertical: .center))
                }
            }
            HStack {
                Text(days.first?.name ?? "")
                Spacer()
                Text(days.last?.name ?? "")
            }
            .font(.note)
            .foregroundStyle(look.quiet)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            "Tokens per day: " + days.map { "\($0.said) on \($0.name)" }.joined(separator: ", "))
    }
}
