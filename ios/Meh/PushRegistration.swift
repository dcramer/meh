import Foundation
import Observation
import UIKit
import UserNotifications

@MainActor
final class PushRegistration {
    static let shared = PushRegistration()

    private static let defaultRelay = "https://meh.tools/api/push"
    private static let cacheKey = "MehPushPassCache"
    private static let refreshMarginSeconds: Double = 30 * 24 * 60 * 60

    private weak var gateway: Gateway?
    private var deviceTokenHex: String?
    private var isAuthorized = false
    private var inFlight: Task<Void, Never>?
    private var lastSentSignature: String?

    private struct CachedPass: Codable {
        let token: String
        let gateway: String
        let sandbox: Bool
        let pass: String
        let exp: Double
    }

    private struct PassResponse: Codable {
        let pass: String
        let exp: Double
    }

    func start(gateway: Gateway) {
        self.gateway = gateway
        watch(gateway)
    }

    private func watch(_ gateway: Gateway) {
        withObservationTracking {
            _ = gateway.standing
            _ = gateway.gatewayKey
            _ = gateway.pushRelay
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                self?.sync()
                self?.watch(gateway)
            }
        }
        sync()
    }

    func authorizationChanged(_ allowed: Bool) {
        guard isAuthorized != allowed else { return }
        isAuthorized = allowed
        sync()
    }

    func received(deviceToken data: Data) {
        let hex = data.map { String(format: "%02x", $0) }.joined()
        guard hex != deviceTokenHex else { return }
        deviceTokenHex = hex
        sync()
    }

    func handleSilentClear(userInfo: [AnyHashable: Any]) async -> UIBackgroundFetchResult {
        if let collapse = (userInfo["aps"] as? [AnyHashable: Any])?["thread-id"] as? String {
            await removeDelivered(thread: collapse)
            return .newData
        }
        Notifications.shared.reconcileDelivered()
        return .newData
    }

    private func removeDelivered(thread: String) async {
        let center = UNUserNotificationCenter.current()
        let delivered = await center.deliveredNotifications()
        let ids = delivered.compactMap { notification -> String? in
            let content = notification.request.content
            if content.threadIdentifier == thread { return notification.request.identifier }
            if let threads = content.userInfo["threads"] as? [String], threads.contains(thread) {
                return notification.request.identifier
            }
            return nil
        }
        if !ids.isEmpty {
            center.removeDeliveredNotifications(withIdentifiers: ids)
        }
    }

    private func sync() {
        guard let gateway, Shot.asked == nil, Drive.folder == nil else { return }
        switch gateway.standing {
        case .unpaired, .removed:
            PushStore.clearGatewayKey()
            lastSentSignature = nil
            inFlight?.cancel()
            return
        case .starting:
            return
        default:
            break
        }

        guard let gatewayKey = gateway.gatewayKey else { return }
        PushStore.saveGatewayKey(gatewayKey)

        if !gateway.pushRelay || !isAuthorized {
            inFlight?.cancel()
            if lastSentSignature != "none" {
                lastSentSignature = "none"
                gateway.tell(["ask": "register_push"])
            }
            return
        }

        guard let token = deviceTokenHex else {
            UIApplication.shared.registerForRemoteNotifications()
            return
        }

        let secret = PushStore.loadOrCreateSecret()
        guard let pushPubKey = PushCrypto.publicKey(for: secret) else { return }
        let sandbox = Self.usesSandbox()
        let signature = "\(token):\(gatewayKey):\(pushPubKey):\(sandbox)"
        if lastSentSignature == signature { return }

        if let cached = loadCachedPass(),
           cached.token == token,
           cached.gateway == gatewayKey,
           cached.sandbox == sandbox,
           cached.exp - Date().timeIntervalSince1970 > Self.refreshMarginSeconds
        {
            sendRegistration(
                gateway: gateway,
                token: token,
                pass: cached.pass,
                key: pushPubKey,
                sandbox: sandbox,
                signature: signature
            )
            return
        }

        inFlight?.cancel()
        inFlight = Task { [weak self] in
            guard let response = await Self.fetchPass(token: token, gateway: gatewayKey, sandbox: sandbox),
                  !Task.isCancelled
            else { return }
            self?.saveCachedPass(
                CachedPass(token: token, gateway: gatewayKey, sandbox: sandbox, pass: response.pass, exp: response.exp)
            )
            self?.sendRegistration(
                gateway: gateway,
                token: token,
                pass: response.pass,
                key: pushPubKey,
                sandbox: sandbox,
                signature: signature
            )
        }
    }

    private func sendRegistration(
        gateway: Gateway,
        token: String,
        pass: String,
        key: String,
        sandbox: Bool,
        signature: String
    ) {
        lastSentSignature = signature
        gateway.tell([
            "ask": "register_push",
            "push": [
                "token": token,
                "pass": pass,
                "key": key,
                "sandbox": sandbox,
            ],
        ])
    }

    private static func fetchPass(token: String, gateway: String, sandbox: Bool) async -> PassResponse? {
        let base = ProcessInfo.processInfo.environment["MEH_PUSH_RELAY"] ?? defaultRelay
        guard let url = URL(string: "\(base.trimmingCharacters(in: CharacterSet(charactersIn: "/")))/v1/pass"),
              let body = try? JSONSerialization.data(withJSONObject: [
                  "token": token,
                  "gateway": gateway,
                  "sandbox": sandbox,
              ])
        else { return nil }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 10
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = body
        guard let (data, response) = try? await URLSession.shared.data(for: request),
              let http = response as? HTTPURLResponse,
              http.statusCode == 200
        else { return nil }
        return try? JSONDecoder().decode(PassResponse.self, from: data)
    }

    private func loadCachedPass() -> CachedPass? {
        guard let data = UserDefaults.standard.data(forKey: Self.cacheKey) else { return nil }
        return try? JSONDecoder().decode(CachedPass.self, from: data)
    }

    private func saveCachedPass(_ cached: CachedPass) {
        if let data = try? JSONEncoder().encode(cached) {
            UserDefaults.standard.set(data, forKey: Self.cacheKey)
        }
    }

    private static func usesSandbox() -> Bool {
        if let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
           let data = try? Data(contentsOf: url),
           let raw = String(data: data, encoding: .isoLatin1),
           let start = raw.range(of: "<plist"),
           let end = raw.range(of: "</plist>")
        {
            let xml = String(raw[start.lowerBound..<end.upperBound])
            if let plistData = xml.data(using: .utf8),
               let plist = try? PropertyListSerialization.propertyList(from: plistData, format: nil) as? [String: Any],
               let entitlements = plist["Entitlements"] as? [String: Any],
               let env = entitlements["aps-environment"] as? String
            {
                return env == "development"
            }
        }
        #if DEBUG
        return true
        #else
        return false
        #endif
    }
}
