enum AccessRevoked: String, Codable, Sendable {
    case blocked
    case removed
}

struct ArchiveQuestion: Decodable, Hashable, Sendable {
    var button: String
    var text: String
    var title: String
}

enum ArtifactMenuAction: Decodable, Hashable, Sendable {
    case open
    case ask
    case pin(pinned: Bool)
    case moveTo(thread: String)
    case archive
    case restore
    case rename
    case settings
    case showHistory
    case viewSource
    case exportHtml
    case reload
    case pauseInspection
    case resumeInspection
    case delete
    case openExtension(extensionId: String)
    case openThread(thread: String)
    case submenu(groups: [[ArtifactMenuItem]])

    private enum Key: CodingKey {
        case extensionId, groups, pinned, thread, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "open": self = .open
        case "ask": self = .ask
        case "pin":
            self = .pin(
                pinned: try its.decode(Bool.self, forKey: .pinned)
            )
        case "move_to":
            self = .moveTo(
                thread: try its.decode(String.self, forKey: .thread)
            )
        case "archive": self = .archive
        case "restore": self = .restore
        case "rename": self = .rename
        case "settings": self = .settings
        case "show_history": self = .showHistory
        case "view_source": self = .viewSource
        case "export_html": self = .exportHtml
        case "reload": self = .reload
        case "pause_inspection": self = .pauseInspection
        case "resume_inspection": self = .resumeInspection
        case "delete": self = .delete
        case "open_extension":
            self = .openExtension(
                extensionId: try its.decode(String.self, forKey: .extensionId)
            )
        case "open_thread":
            self = .openThread(
                thread: try its.decode(String.self, forKey: .thread)
            )
        case "submenu":
            self = .submenu(
                groups: try its.decode([[ArtifactMenuItem]].self, forKey: .groups)
            )
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "ArtifactMenuAction has no \(type)")
        }
    }
}

struct ArtifactMenuItem: Decodable, Hashable, Sendable {
    var action: ArtifactMenuAction
    var icon: String
    var isDestructive: Bool
    var name: String
}

enum ArtifactOverflowAction: Decodable, Hashable, Sendable {
    case showMore(count: Int)
    case showLess
    case showAll(total: Int)

    private enum Key: CodingKey {
        case count, total, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "show_more":
            self = .showMore(
                count: try its.decode(Int.self, forKey: .count)
            )
        case "show_less": self = .showLess
        case "show_all":
            self = .showAll(
                total: try its.decode(Int.self, forKey: .total)
            )
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "ArtifactOverflowAction has no \(type)")
        }
    }
}

struct CleanedUp: Decodable, Hashable, Sendable {
    var freed: String
    var threads: [LoadThread]
}

struct ClientSwitch: Decodable, Hashable, Sendable {
    var detail: String
    var on: Bool
    var scope: String
    var title: String
}

struct DeviceAction: Decodable, Hashable, Sendable {
    var command: DeviceCommand
    var device: String
    var label: String
}

enum DeviceCommand: Decodable, Hashable, Sendable {
    case settle(question: String)
    case suspend
    case resume
    case remove

    private enum Key: CodingKey {
        case question, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "settle":
            self = .settle(
                question: try its.decode(String.self, forKey: .question)
            )
        case "suspend": self = .suspend
        case "resume": self = .resume
        case "remove": self = .remove
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "DeviceCommand has no \(type)")
        }
    }
}

struct DeviceInfo: Decodable, Hashable, Sendable {
    var agentNames: String
    var agents: [String]
    var canChangeScopes: Bool
    var canManage: Bool
    var canRename: Bool
    var gateway: Bool
    var graphics: String?
    var icon: String
    var id: String
    var installingAgents: [String]
    var isOnline: Bool
    var isShort: Bool
    var kind: String?
    var mark: RowState?
    var name: String
    var needs: [DeviceNeed]
    var release: String
    var removal: DeviceRemoval
    var says: String
    var state: String
    var suspended: Bool
    var switches: [ClientSwitch]
    var system: String
    var tags: [String]
    var worker: Bool
    var you: Bool
}

struct DeviceList: Decodable, Hashable, Sendable {
    var devices: [DeviceInfo]
    var isOld: Bool
    var says: String
}

struct DeviceLoad: Decodable, Hashable, Sendable {
    var beside: String?
    var device: String
    var isOld: Bool
    var meters: [LoadMeter]
    var opensOn: LoadKind
    var report: LoadDetails?
    var whyNone: String?
}

struct DeviceNeed: Decodable, Hashable, Sendable {
    var actions: [DeviceAction]
    var signIn: SignInButton?
    var state: RowState
    var words: String
}

struct DeviceRemoval: Decodable, Hashable, Sendable {
    var commands: [String]
    var says: String
}

struct DiskPart: Decodable, Hashable, Sendable {
    var name: String
    var share: Double
    var size: String
}

struct FoundGroup: Decodable, Hashable, Sendable {
    var found: [FoundItem]
    var name: String
}

struct FoundItem: Decodable, Hashable, Sendable {
    var age: String?
    var detail: String
    var isArchived: Bool
    var mark: FoundMark
    var message: FoundMessage?
    var place: FoundPlace
    var title: String
}

enum FoundMark: Decodable, Hashable, Sendable {
    case icon(name: String)
    case project(icon: ProjectIcon)
    case state(isWorking: Bool, state: RowState)

    private enum Key: CodingKey {
        case icon, isWorking, name, state, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "icon":
            self = .icon(
                name: try its.decode(String.self, forKey: .name)
            )
        case "project":
            self = .project(
                icon: try its.decode(ProjectIcon.self, forKey: .icon)
            )
        case "state":
            self = .state(
                isWorking: try its.decode(Bool.self, forKey: .isWorking),
                state: try its.decode(RowState.self, forKey: .state)
            )
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "FoundMark has no \(type)")
        }
    }
}

struct FoundMessage: Decodable, Hashable, Sendable {
    var icon: String?
    var parts: [FoundPart]
    var seq: Int
    var words: [String]
}

struct FoundPart: Decodable, Hashable, Sendable {
    var isFound: Bool
    var text: String
}

enum FoundPlace: Decodable, Hashable, Sendable {
    case thread(id: String)
    case project(id: String)
    case artifact(id: String, name: String)
    case newThread
    case newSpace
    case settings(page: SettingsPage)
    case profile(id: String)
    case device(id: String)
    case connector(id: String)
    case skillSource(from: String)
    case notifications
    case page(extensionId: String, page: String?, project: String?)

    private enum Key: CodingKey {
        case extensionId, from, id, name, page, project, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "thread":
            self = .thread(
                id: try its.decode(String.self, forKey: .id)
            )
        case "project":
            self = .project(
                id: try its.decode(String.self, forKey: .id)
            )
        case "artifact":
            self = .artifact(
                id: try its.decode(String.self, forKey: .id),
                name: try its.decode(String.self, forKey: .name)
            )
        case "new_thread": self = .newThread
        case "new_space": self = .newSpace
        case "settings":
            self = .settings(
                page: try its.decode(SettingsPage.self, forKey: .page)
            )
        case "profile":
            self = .profile(
                id: try its.decode(String.self, forKey: .id)
            )
        case "device":
            self = .device(
                id: try its.decode(String.self, forKey: .id)
            )
        case "connector":
            self = .connector(
                id: try its.decode(String.self, forKey: .id)
            )
        case "skill_source":
            self = .skillSource(
                from: try its.decode(String.self, forKey: .from)
            )
        case "notifications": self = .notifications
        case "page":
            self = .page(
                extensionId: try its.decode(String.self, forKey: .extensionId),
                page: try its.decodeIfPresent(String.self, forKey: .page),
                project: try its.decodeIfPresent(String.self, forKey: .project)
            )
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "FoundPlace has no \(type)")
        }
    }
}

struct GatewayStatus: Decodable, Hashable, Sendable {
    var accessRevoked: AccessRevoked?
    var address: String?
    var gateway: String?
    var gatewayKey: String?
    var lastHeardMs: Int?
    var outboxWaiting: Int
    var standing: Standing
    var you: String?
}

struct HiddenRows: Decodable, Hashable, Sendable {
    var says: String
    var state: RowState
}

struct LastOpen: Decodable, Hashable, Sendable {
    var isCovered: Bool
    var thread: String?
}

struct LoadDay: Decodable, Hashable, Sendable {
    var hasData: Bool
    var scale: LoadScale
    var split: LoadSplit?
    var steps: [LoadStep?]
    var threads: LoadThreads
    var times: [String]
    var title: String
}

struct LoadDetails: Decodable, Hashable, Sendable {
    var cleaned: CleanedUp?
    var cpu: LoadDay
    var disk: LoadDisk
    var hasThreads: Bool
    var memory: LoadDay
}

struct LoadDisk: Decodable, Hashable, Sendable {
    var ofUsed: String
    var parts: [DiskPart]
    var threads: LoadThreads
    var title: String
    var total: String
}

enum LoadKind: String, Codable, Sendable {
    case cpu
    case memory
    case disk
}

struct LoadMeter: Decodable, Hashable, Sendable {
    var isShort: Bool
    var kind: LoadKind
    var name: String
    var needsYou: Bool
    var note: String
    var percent: Int
    var value: String
}

struct LoadScale: Decodable, Hashable, Sendable {
    var bottom: String
    var middle: String
    var top: String
}

struct LoadSplit: Decodable, Hashable, Sendable {
    var others: String?
    var threads: String?
}

struct LoadStep: Decodable, Hashable, Sendable {
    var others: Double
    var threads: Double
}

struct LoadThread: Decodable, Hashable, Sendable {
    var about: String
    var says: String
    var thread: String
    var title: String
}

struct LoadThreads: Decodable, Hashable, Sendable {
    var heading: String
    var lines: [LoadThread]
    var none: String
}

enum MoveDirection: String, Codable, Sendable {
    case up
    case down
}

struct PhoneView: Decodable, Hashable, Sendable {
    var artifactGlyphs: [String]
    var devices: DeviceList
    var last: LastOpen?
    var pageGroups: [SidebarPageGroup]
    var pages: [SidebarPage]
    var pinnedArtifacts: [PinnedArtifact]
    var projects: [ProjectInfo]
    var sections: [SidebarSection]
    var threads: [String: ThreadInfo]
    var unpinnedPagesUnread: UnreadTone?
    var waiting: [String]
}

struct PinnedArtifact: Decodable, Hashable, Sendable {
    var icon: String
    var id: String
    var menu: [[ArtifactMenuItem]]
    var name: String
}

enum ProjectIcon: Decodable, Hashable, Sendable {
    case tile(glyph: String?, image: ProjectImage?, label: String, tint: Int)
    case chat

    private enum Key: CodingKey {
        case glyph, image, label, tint, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "tile":
            self = .tile(
                glyph: try its.decodeIfPresent(String.self, forKey: .glyph),
                image: try its.decodeIfPresent(ProjectImage.self, forKey: .image),
                label: try its.decode(String.self, forKey: .label),
                tint: try its.decode(Int.self, forKey: .tint)
            )
        case "chat": self = .chat
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "ProjectIcon has no \(type)")
        }
    }
}

struct ProjectImage: Decodable, Hashable, Sendable {
    var fadesOnDark: Bool
    var fadesOnLight: Bool
    var sum: String
}

struct ProjectInfo: Decodable, Hashable, Sendable {
    var id: String
    var name: String
}

struct PullRequest: Decodable, Hashable, Sendable {
    var icon: String
    var isOpen: Bool
    var number: Int
    var says: String
    var status: String
    var title: String
    var tone: Tone
    var url: String
}

struct PullRequests: Decodable, Hashable, Sendable {
    var each: [PullRequest]
    var icon: String
    var says: String
    var tone: Tone
    var words: String
}

struct RowMove: Decodable, Hashable, Sendable {
    var direction: MoveDirection
    var words: String
}

enum RowState: String, Codable, Sendable {
    case needsYou = "needs_you"
    case failed
    case unread
    case working
    case later
    case quiet
}

struct SearchResults: Decodable, Hashable, Sendable {
    var empty: String?
    var groups: [FoundGroup]
    var note: String?
    var typed: String
}

enum SettingsPage: String, Codable, Sendable {
    case general
    case devices
    case profiles
    case connectors
    case skills
    case extensions
}

struct SidebarArtifact: Decodable, Hashable, Sendable {
    var hasErrors: Bool
    var icon: String
    var id: String
    var menu: [[ArtifactMenuItem]]
    var name: String
}

struct SidebarPage: Decodable, Hashable, Sendable {
    var by: String?
    var extensionId: String
    var icon: String
    var id: String
    var isPinned: Bool
    var name: String
    var page: String?
    var project: String?
    var unread: UnreadTone?
}

struct SidebarPageGroup: Decodable, Hashable, Sendable {
    var name: String
    var pages: [SidebarPage]
}

struct SidebarRow: Decodable, Hashable, Sendable {
    var adopters: [String]
    var aloud: String
    var artifactOverflow: ArtifactOverflowAction?
    var artifacts: [SidebarArtifact]
    var asks: String?
    var detail: String
    var id: String
    var isForYou: Bool
    var isWorking: Bool
    var moves: [RowMove]
    var pr: PullRequests?
    var projectIcon: ProjectIcon
    var showsArtifacts: Bool
    var state: RowState
    var thread: String
    var title: String
    var totalArtifacts: Int
}

struct SidebarSection: Decodable, Hashable, Sendable {
    var hides: HiddenRows?
    var id: String
    var isFolded: Bool
    var name: String
    var rows: [SidebarRow]
}

struct SignInButton: Decodable, Hashable, Sendable {
    var label: String
    var to: String
}

struct SpaceInfo: Decodable, Hashable, Sendable {
    var deviceIcon: String
    var deviceName: String
    var deviceState: String
    var hasBegun: Bool
    var isOnline: Bool
    var notice: String?
    var picksItsModel: Bool
    var unavailable: String?
}

enum Standing: Decodable, Hashable, Sendable {
    case unpaired
    case connecting
    case online
    case offline(isUpdating: Bool, trouble: String, why: String?)
    case suspended(why: String)
    case removed(why: String)
    case tooOld(trouble: String, why: String)

    private enum Key: CodingKey {
        case isUpdating, trouble, type, why
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "unpaired": self = .unpaired
        case "connecting": self = .connecting
        case "online": self = .online
        case "offline":
            self = .offline(
                isUpdating: try its.decode(Bool.self, forKey: .isUpdating),
                trouble: try its.decode(String.self, forKey: .trouble),
                why: try its.decodeIfPresent(String.self, forKey: .why)
            )
        case "suspended":
            self = .suspended(
                why: try its.decode(String.self, forKey: .why)
            )
        case "removed":
            self = .removed(
                why: try its.decode(String.self, forKey: .why)
            )
        case "too_old":
            self = .tooOld(
                trouble: try its.decode(String.self, forKey: .trouble),
                why: try its.decode(String.self, forKey: .why)
            )
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "Standing has no \(type)")
        }
    }
}

struct ThreadArtifactItem: Decodable, Hashable, Sendable {
    var hasErrors: Bool
    var icon: String
    var id: String
    var isArchived: Bool
    var menu: [[ArtifactMenuItem]]
    var name: String
}

struct ThreadArtifactsSheet: Decodable, Hashable, Sendable {
    var artifacts: [ThreadArtifactItem]
    var thread: String
    var title: String
}

struct ThreadInfo: Decodable, Hashable, Sendable {
    var asksToArchive: ArchiveQuestion?
    var canStop: Bool
    var hasExpired: Bool
    var inAnotherProject: Bool
    var isOnline: Bool
    var isThere: Bool
    var menu: [[ThreadMenuItem]]
    var modelName: String
    var parent: String?
    var parentTitle: String?
    var pr: PullRequests?
    var profile: String
    var profileIcon: String?
    var profileName: String?
    var profileSays: String?
    var projectIcon: String
    var projectName: String
    var projectTile: ProjectIcon?
    var prompt: String
    var space: SpaceInfo?
    var title: String
    var top: String?
    var usageSays: String?
    var workerIcon: String
    var workerName: String
    var workerState: String
}

enum ThreadMenuAction: Decodable, Hashable, Sendable {
    case stop
    case pin(pinned: Bool)
    case markRead
    case markUnread
    case detach
    case restore
    case archive
    case rename
    case setGoal
    case promoteToSpace

    private enum Key: CodingKey {
        case pinned, type
    }

    init(from decoder: any Decoder) throws {
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {
        case "stop": self = .stop
        case "pin":
            self = .pin(
                pinned: try its.decode(Bool.self, forKey: .pinned)
            )
        case "mark_read": self = .markRead
        case "mark_unread": self = .markUnread
        case "detach": self = .detach
        case "restore": self = .restore
        case "archive": self = .archive
        case "rename": self = .rename
        case "set_goal": self = .setGoal
        case "promote_to_space": self = .promoteToSpace
        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: "ThreadMenuAction has no \(type)")
        }
    }
}

struct ThreadMenuItem: Decodable, Hashable, Sendable {
    var action: ThreadMenuAction
    var icon: String
    var name: String
}

enum Tone: String, Codable, Sendable {
    case quiet
    case open
    case failed
    case queued
    case merged
}

enum UnreadTone: String, Codable, Sendable {
    case bad
    case warn
    case good
    case news
}
