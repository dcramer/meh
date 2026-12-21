import SwiftUI

struct ModelChoice: Codable, Equatable, Hashable, Sendable {
    let model: String
    let effort: String?

    var said: [String: String] {
        var said = ["model": model]
        said["effort"] = effort
        return said
    }
}

struct ModelPick: Codable, Equatable, Identifiable, Sendable {
    let name: String
    let about: String
    let chosen: Bool
    let choice: ModelChoice
    var id: ModelChoice { choice }
}

struct ModelsOf: Codable, Equatable, Identifiable, Sendable {
    let profile: String
    let name: String?
    let refused: String?
    let front: [ModelPick]
    let more: [ModelPick]
    var id: String { profile }
}

struct Models: Codable, Equatable, Sendable {
    let profile: String
    let name: String
    let effort: String?
    let said: String
    let sections: [ModelsOf]
    let efforts: [ModelPick]
}

struct ThreadModels: Codable, Sendable {
    let menus: [Models]
    let threads: [String: Int]

    var each: [String: Models] {
        threads.compactMapValues { menus.indices.contains($0) ? menus[$0] : nil }
    }
}

struct ModelMenu: View {
    let models: Models
    let choose: (String, ModelChoice) -> Void
    @Environment(\.look) private var look

    var body: some View {
        Menu {
            ForEach(models.sections) { its in
                Section(its.name ?? "") { rows(of: its) }
            }
            if !models.efforts.isEmpty {
                Section {
                    Menu {
                        picks(models.efforts, of: models.profile)
                    } label: {
                        Text("Effort")
                        if let now = models.efforts.first(where: \.chosen) { Text(now.name) }
                    }
                    .named("Effort")
                }
            }
        } label: {
            HStack(spacing: 7) {
                Text(models.name).foregroundStyle(look.text)
                if let effort = models.effort {
                    Text(effort).foregroundStyle(look.quiet).layoutPriority(1)
                }
                Icon(name: "chevron-down", size: 12).foregroundStyle(look.quiet)
            }
            .font(.control)
            .lineLimit(1)
            .frame(height: Size.row)
            .contentShape(Rectangle())
        }
        .menuOrder(.fixed)
        .menuIndicator(.hidden)
        .menuStyle(.button)
        .buttonStyle(.plain)
        .accessibilityLabel("Model \(models.said)")
        .named("Model")
    }

    @ViewBuilder
    private func rows(of its: ModelsOf) -> some View {
        if let refused = its.refused {
            Button(refused) {}.disabled(true)
        } else {
            picks(its.front, of: its.profile)
            if !its.more.isEmpty {
                Menu("More models") { picks(its.more, of: its.profile) }
                    .named("More models")
            }
        }
    }

    private func picks(_ all: [ModelPick], of profile: String) -> some View {
        ForEach(all) { pick in
            Pick(name: pick.name, about: pick.about, isOn: pick.chosen) { choose(profile, pick.choice) }
        }
    }
}
