enum AccessRevoked: String, Decodable, Sendable {
    case blocked
    case removed
}

struct GatewayStatus: Decodable, Equatable, Sendable {
    let accessRevoked: AccessRevoked?
    let address: String?
    let gateway: String?
    let gatewayKey: String?
    let lastHeardMs: Int?
    let outboxWaiting: Int
    let standing: Standing
    let you: String?
}

enum Standing: Decodable, Equatable, Sendable {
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
