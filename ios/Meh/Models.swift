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

struct Models: Codable, Equatable, Sendable {
    let name: String
    let effort: String?
    let said: String
    let note: String?
    let front: [ModelPick]
    let more: [ModelPick]
    let efforts: [ModelPick]
}

struct ThreadModels: Codable, Sendable {
    let menus: [Models]
    let threads: [String: Int]

    var each: [String: Models] {
        threads.compactMapValues { menus.indices.contains($0) ? menus[$0] : nil }
    }
}

struct ModelPicks: View {
    let models: Models
    let choose: (ModelChoice) -> Void

    var body: some View {
        if let note = models.note { Text(note) }
        picks(models.front)
        if !models.more.isEmpty {
            Menu("More models") { picks(models.more) }
                .named("More models")
        }
        if !models.efforts.isEmpty {
            Menu {
                picks(models.efforts)
            } label: {
                Text("Effort")
                if let now = models.efforts.first(where: \.chosen) { Text(now.name) }
            }
            .named("Effort")
        }
    }

    private func picks(_ all: [ModelPick]) -> some View {
        ForEach(all) { pick in
            Pick(name: pick.name, about: pick.about, isOn: pick.chosen) { choose(pick.choice) }
        }
    }
}
