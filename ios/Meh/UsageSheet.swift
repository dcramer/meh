import SwiftUI

struct ShowsUsage: ViewModifier {
    let openProfile: (String) -> Void
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content.sheet(isPresented: Binding(get: { gateway.showsUsage != nil }, set: { if !$0 { gateway.showsUsage = nil } })) {
            if let profile = gateway.showsUsage {
                UsageSheet(profile: profile, openProfile: openProfile)
                    .coversToasts()
                    .environment(gateway)
                    .environment(\.look, look)
            }
        }
    }
}

private struct UsageSheet: View {
    let profile: String
    let openProfile: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @Environment(Gateway.self) private var gateway
    @Environment(\.look) private var look

    private var its: Usage.Profile? { gateway.usage?.profiles.first { $0.id == profile } }
    private var others: [Usage.Profile] { gateway.usage?.profiles.filter { $0.id != profile } ?? [] }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if let its { ProfileUsage(profile: its) { open(its.id) } }
                if !others.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        OtherProfiles()
                        ForEach(others) { other in
                            ChoiceLine(icon: other.icon, name: other.name, says: other.left, inset: 0) { open(other.id) }
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.top, 24)
            .padding(.bottom, 16)
            .frame(maxWidth: Layout.form, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(look.ink.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .onAppear { gateway.tell(["ask": "usage", "by": "sheet", "on": true]) }
        .onDisappear { gateway.tell(["ask": "usage", "by": "sheet", "on": false]) }
    }

    private func open(_ id: String) {
        dismiss()
        openProfile(id)
    }
}

struct OtherProfiles: View {
    @Environment(\.look) private var look

    var body: some View {
        Text("Other profiles")
            .font(.heading)
            .foregroundStyle(look.text)
            .accessibilityAddTraits(.isHeader)
    }
}

struct ProfileUsage: View {
    let profile: Usage.Profile
    let open: () -> Void
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Button(action: open) {
                HStack(spacing: 12) {
                    ProfileHead(profile: profile)
                    Spacer(minLength: 0)
                    Icon(name: "chevron-right", size: 14).foregroundStyle(look.quiet)
                }
                .holdsText()
                .contentShape(Rectangle())
            }
            .buttonStyle(Press())
            .accessibilityElement(children: .combine)
            .named(profile.name)
            if !profile.windows.isEmpty { Meters(windows: profile.windows) }
            if let note = profile.note {
                Text(note)
                    .font(.control)
                    .foregroundStyle(look.quiet)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
