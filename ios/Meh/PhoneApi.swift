enum AccessRevoked: String, Codable, Sendable {
    case blocked
    case removed
}

struct CleanedUp: Decodable, Hashable, Sendable {
    let freed: String
    let threads: [LoadThread]
}

struct ClientSwitch: Decodable, Hashable, Sendable {
    let detail: String
    let on: Bool
    let scope: String
    let title: String
}

struct DeviceAction: Decodable, Hashable, Sendable {
    let command: DeviceCommand
    let device: String
    let label: String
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
    let agentNames: String
    let agents: [String]
    let canChangeScopes: Bool
    let canManage: Bool
    let canRename: Bool
    let gateway: Bool
    let graphics: String?
    let icon: String
    let id: String
    let installingAgents: [String]
    let isOnline: Bool
    let isShort: Bool
    let kind: String?
    let mark: RowState?
    let name: String
    let needs: [DeviceNeed]
    let release: String
    let removal: DeviceRemoval
    let says: String
    let state: String
    let suspended: Bool
    let switches: [ClientSwitch]
    let system: String
    let tags: [String]
    let worker: Bool
    let you: Bool
}

struct DeviceList: Decodable, Hashable, Sendable {
    let devices: [DeviceInfo]
    let isOld: Bool
    let says: String
}

struct DeviceLoad: Decodable, Hashable, Sendable {
    let beside: String?
    let device: String
    let isOld: Bool
    let meters: [LoadMeter]
    let opensOn: LoadKind
    let report: LoadDetails?
    let whyNone: String?
}

struct DeviceNeed: Decodable, Hashable, Sendable {
    let actions: [DeviceAction]
    let signIn: SignInButton?
    let state: RowState
    let words: String
}

struct DeviceRemoval: Decodable, Hashable, Sendable {
    let commands: [String]
    let says: String
}

struct DiskPart: Decodable, Hashable, Sendable {
    let name: String
    let share: Double
    let size: String
}

struct GatewayStatus: Decodable, Hashable, Sendable {
    let accessRevoked: AccessRevoked?
    let address: String?
    let gateway: String?
    let gatewayKey: String?
    let lastHeardMs: Int?
    let outboxWaiting: Int
    let standing: Standing
    let you: String?
}

struct LoadDay: Decodable, Hashable, Sendable {
    let hasData: Bool
    let scale: LoadScale
    let split: LoadSplit?
    let steps: [LoadStep?]
    let threads: LoadThreads
    let times: [String]
    let title: String
}

struct LoadDetails: Decodable, Hashable, Sendable {
    let cleaned: CleanedUp?
    let cpu: LoadDay
    let disk: LoadDisk
    let hasThreads: Bool
    let memory: LoadDay
}

struct LoadDisk: Decodable, Hashable, Sendable {
    let ofUsed: String
    let parts: [DiskPart]
    let threads: LoadThreads
    let title: String
    let total: String
}

enum LoadKind: String, Codable, Sendable {
    case cpu
    case memory
    case disk
}

struct LoadMeter: Decodable, Hashable, Sendable {
    let isShort: Bool
    let kind: LoadKind
    let name: String
    let needsYou: Bool
    let note: String
    let percent: Int
    let value: String
}

struct LoadScale: Decodable, Hashable, Sendable {
    let bottom: String
    let middle: String
    let top: String
}

struct LoadSplit: Decodable, Hashable, Sendable {
    let others: String?
    let threads: String?
}

struct LoadStep: Decodable, Hashable, Sendable {
    let others: Double
    let threads: Double
}

struct LoadThread: Decodable, Hashable, Sendable {
    let about: String
    let says: String
    let thread: String
    let title: String
}

struct LoadThreads: Decodable, Hashable, Sendable {
    let heading: String
    let lines: [LoadThread]
    let none: String
}

enum RowState: String, Codable, Sendable {
    case needsYou = "needs_you"
    case failed
    case unread
    case working
    case later
    case quiet
}

struct SignInButton: Decodable, Hashable, Sendable {
    let label: String
    let to: String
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
