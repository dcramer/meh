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
        let used: String?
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
    let noProfiles: String
    let says: String
    let isKnown: Bool
    let days: [Day]
}

struct UsageScreen: View {
    let back: () -> Void
    let openProfile: (String) -> Void
    @State private var addingProfile = false
    @Environment(\.column) private var column
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            TopBar(title: "Usage", back: back) { EmptyView() }
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    if let usage = gateway.usage {
                        if usage.profiles.isEmpty {
                            VStack(alignment: .leading, spacing: 14) {
                                Text(usage.noProfiles)
                                    .font(.reading)
                                    .foregroundStyle(look.quiet)
                                    .fixedSize(horizontal: false, vertical: true)
                                if gateway.manages {
                                    PlainButton(words: "Add profile") { addingProfile = true }
                                        .disabled(!gateway.devices.contains { $0.worker && $0.online })
                                } else {
                                    Text("Add one in the desktop app.")
                                        .font(.control)
                                        .foregroundStyle(look.quiet)
                                }
                            }
                        } else {
                            RowGroup(title: "Profiles") {
                                ForEach(usage.profiles) { profile in
                                    Button { openProfile(profile.id) } label: {
                                        ProfileCard(profile: profile)
                                    }
                                    .buttonStyle(Press())
                                }
                            }
                            RowGroup(title: usage.period) {
                                Panel { Total(usage: usage) }
                            }
                        }
                    }
                }
                .padding(.horizontal, column.margin)
                .padding(.vertical, Layout.margin)
                .frame(maxWidth: Layout.form, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
        }
        .background(look.ink)
        .sheet(isPresented: $addingProfile) {
            AddProfileSheet { added in openProfile(added) }
        }
        .onAppear { gateway.tell(["ask": "usage", "by": "page", "on": true]) }
        .onDisappear { gateway.tell(["ask": "usage", "by": "page", "on": false]) }
    }
}

private struct ProfileCard: View {
    let profile: Usage.Profile
    @Environment(\.look) private var look

    var body: some View {
        Panel {
            VStack(alignment: .leading, spacing: 14) {
                ProfileHead(profile: profile)
                    .accessibilityElement(children: .combine)
                if !profile.windows.isEmpty { Meters(windows: profile.windows) }
                if let note = profile.note { quiet(note) }
                if let used = profile.used { quiet(used) }
            }
            .padding(.vertical, 6)
        }
        .accessibilityElement(children: .contain)
        .named(profile.name)
    }

    private func quiet(_ words: String) -> some View {
        Text(words)
            .font(.control)
            .foregroundStyle(look.quiet)
            .fixedSize(horizontal: false, vertical: true)
    }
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
            ForEach(windows, id: \.name) { Meter(window: $0) }
        }
    }
}

private struct Meter: View {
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

private struct Total: View {
    let usage: Usage
    @Environment(\.look) private var look
    @Environment(\.textScale) private var scale

    private static let tallest: CGFloat = 56

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(usage.says)
                .font(.control)
                .foregroundStyle(look.text)
                .fixedSize(horizontal: false, vertical: true)
            if most > 0 { chart }
        }
        .padding(.vertical, 6)
        .named("Total")
    }

    private var most: Double { usage.days.map(\.tokens).max() ?? 0 }

    private var chart: some View {
        let peak = usage.days.firstIndex { $0.tokens == most }
        let edge: HorizontalAlignment = !scale.isLarge ? .center : peak.map { $0 * 2 < usage.days.count } == true ? .leading : .trailing
        return VStack(spacing: 6) {
            HStack(alignment: .bottom, spacing: 4) {
                ForEach(Array(usage.days.enumerated()), id: \.offset) { at, day in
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
                Text(usage.days.first?.name ?? "")
                Spacer()
                Text(usage.days.last?.name ?? "")
            }
            .font(.note)
            .foregroundStyle(look.quiet)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            "Tokens per day: " + usage.days.map { "\($0.said) on \($0.name)" }.joined(separator: ", "))
    }
}
