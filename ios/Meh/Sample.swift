import Foundation

enum Mark: Sendable {
    case needsYou
    case running
    case waiting
    case paused
    case failed
    case done
    case idle

    var said: String {
        switch self {
        case .needsYou: ", needs you"
        case .running: ", running"
        case .waiting: ", waiting"
        case .paused: ", paused"
        case .failed: ", failed"
        case .done: ", done"
        case .idle: ""
        }
    }
}

struct ThreadRow: Identifiable, Sendable {
    let id: String
    let title: String
    let mark: Mark
    var detail = ""
    var news: String?
}

struct Section: Identifiable, Sendable {
    let id: String
    let name: String
    let rows: [ThreadRow]
}

enum Said: Sendable {
    case you(String)
    case step(String)
    case agent(String)
    case question(String, choices: [String])
}

struct Conversation: Sendable {
    let thread: ThreadRow
    let project: String
    let worker: String
    let events: [Said]
}

enum Sample {
    static let sections = [
        Section(id: "now", name: "Now", rows: [
            ThreadRow(id: "sqlx", title: "Bump sqlx to 0.9", mark: .needsYou, detail: "meh", news: "Commit the query data?"),
            ThreadRow(id: "preview", title: "Deploy preview for the docs", mark: .failed, detail: "site", news: "cargo test failed"),
            ThreadRow(id: "pairing", title: "Fix the flaky pairing test", mark: .running, detail: "meh"),
        ]),
        Section(id: "meh", name: "meh", rows: [
            ThreadRow(id: "pin", title: "Drag a thread to pin it", mark: .waiting, detail: "until 17:40"),
            ThreadRow(id: "iphone", title: "Start the iPhone app", mark: .idle),
            ThreadRow(id: "release", title: "Release 0.4", mark: .done, detail: "#488"),
        ]),
        Section(id: "site", name: "site", rows: [
            ThreadRow(id: "worktrees", title: "Write about worktrees", mark: .paused, detail: "until 19:00"),
            ThreadRow(id: "plates", title: "Draw the pocket plate", mark: .idle, detail: "#491"),
        ]),
        Section(id: "dotfiles", name: "dotfiles", rows: [
            ThreadRow(id: "zsh", title: "Move zsh config to XDG", mark: .idle),
        ]),
    ]

    static let open = Conversation(
        thread: sections[0].rows[0],
        project: "meh",
        worker: "atlas",
        events: [
            .you("Bump sqlx to 0.9"),
            .step("Edited Cargo.toml"),
            .step("Ran cargo build, which failed"),
            .agent("sqlx 0.9 checks queries against saved query data when it can't reach a database. Your CI builds offline, so it needs that data in the repo."),
            .question("Your CI uses offline mode. Commit the query data?", choices: ["Yes", "No, use a database in CI", "Show me the diff first"]),
        ]
    )
}
