import Foundation

struct ModelChoice: Codable, Equatable, Hashable, Sendable {
    let model: String
    let effort: String?

    var said: [String: String] {
        var said = ["model": model]
        said["effort"] = effort
        return said
    }
}

struct ChoicePick: Codable, Equatable, Hashable, Sendable {
    let kind: String
    let project: String?
    let device: String?
    let profile: String?
    let choice: ModelChoice?

    var said: [String: Any] {
        var said: [String: Any] = ["kind": kind]
        said["project"] = project
        said["device"] = device
        said["profile"] = profile
        said["choice"] = choice?.said
        return said
    }
}

struct ChoiceMark: Decodable, Equatable, Sendable {
    let projectIcon: ProjectIcon?
    let icon: String?
    let full: Int?
    let of: Int?
}

struct Choice: Decodable, Equatable, Identifiable, Sendable {
    let mark: ChoiceMark
    let name: String
    let says: String
    let isRefused: Bool
    let isChosen: Bool
    let pick: ChoicePick
    var id: ChoicePick { pick }
}

struct AllOfThem: Decodable, Equatable, Sendable {
    let name: String
    let title: String
    let search: String
    let count: Int
    let rows: [Choice]
}

struct TurnsOn: Codable, Equatable, Identifiable, Sendable {
    let key: String
    let name: String
    var id: String { key }
}

struct ChoiceList: Decodable, Equatable, Identifiable, Sendable {
    let name: String
    let mark: ChoiceMark
    let says: String
    let rows: [Choice]
    let all: AllOfThem?
    let lists: [ChoiceList]
    let turnsOn: TurnsOn?
    var id: String { name }
}

struct StartUnder: Decodable, Equatable, Sendable {
    let mark: ChoiceMark?
    let name: String
}

struct StartTitle: Decodable, Equatable, Sendable {
    let name: String
    let mark: ChoiceMark?
    let under: [StartUnder]
    let said: String
}

struct StartChoices: Decodable, Equatable, Sendable {
    let project: String?
    let title: StartTitle?
    let lists: [ChoiceList]
    let notice: String?
}

struct ThreadModels: Decodable, Sendable {
    let menus: [ChoiceList]
    let threads: [String: Int]

    var each: [String: ChoiceList] {
        threads.compactMapValues { menus.indices.contains($0) ? menus[$0] : nil }
    }
}
