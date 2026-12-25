import Foundation
import Security

enum PushStore {
    private static let service = "tools.meh.phone.push"
    private static let secretAccount = "push-secret"
    private static let gatewayAccount = "gateway-key"
    private static let lockOffAccount = "lock-off"

    private static var accessGroup: String? {
        guard let group = Bundle.main.object(forInfoDictionaryKey: "MehKeychainGroup") as? String,
              !group.isEmpty,
              !group.contains("$(")
        else { return nil }
        return group
    }

    static func loadOrCreateSecret() -> Data {
        if let existing = read(account: secretAccount), existing.count == 32 {
            return existing
        }
        let secret = PushCrypto.generateKey()
        write(secret, account: secretAccount)
        return secret
    }

    static func loadSecret() -> Data? {
        guard let data = read(account: secretAccount), data.count == 32 else { return nil }
        return data
    }

    static func saveGatewayKey(_ base64url: String) {
        guard let data = base64urlDecode(base64url), data.count == 32 else { return }
        if read(account: gatewayAccount) == data { return }
        write(data, account: gatewayAccount)
    }

    static func loadGatewayKey() -> Data? {
        guard let data = read(account: gatewayAccount), data.count == 32 else { return nil }
        return data
    }

    static func clearGatewayKey() {
        delete(account: gatewayAccount)
    }

    static var lockMayBeOn: Bool { read(account: lockOffAccount) == nil }

    static func saveLock(isOn: Bool) {
        if isOn { return delete(account: lockOffAccount) }
        if lockMayBeOn { write(Data([1]), account: lockOffAccount) }
    }

    private static func baseQuery(account: String, useGroup: Bool) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        if useGroup, let group = accessGroup {
            query[kSecAttrAccessGroup as String] = group
        }
        return query
    }

    private static func read(account: String) -> Data? {
        if let group = accessGroup, !group.isEmpty {
            let (status, data) = readOne(account: account, useGroup: true)
            if status == errSecSuccess { return data }
            if status != errSecMissingEntitlement { return nil }
        }
        return readOne(account: account, useGroup: false).1
    }

    private static func readOne(account: String, useGroup: Bool) -> (OSStatus, Data?) {
        var query = baseQuery(account: account, useGroup: useGroup)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        return (status, result as? Data)
    }

    private static func write(_ data: Data, account: String) {
        if accessGroup != nil {
            let status = writeOne(data, account: account, useGroup: true)
            if status == errSecSuccess || status != errSecMissingEntitlement { return }
        }
        _ = writeOne(data, account: account, useGroup: false)
    }

    private static func writeOne(_ data: Data, account: String, useGroup: Bool) -> OSStatus {
        let query = baseQuery(account: account, useGroup: useGroup)
        SecItemDelete(query as CFDictionary)
        var item = query
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        item[kSecAttrSynchronizable as String] = false
        return SecItemAdd(item as CFDictionary, nil)
    }

    private static func delete(account: String) {
        if accessGroup != nil {
            SecItemDelete(baseQuery(account: account, useGroup: true) as CFDictionary)
        }
        SecItemDelete(baseQuery(account: account, useGroup: false) as CFDictionary)
    }

    private static func base64urlDecode(_ value: String) -> Data? {
        var base64 = value
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let remainder = base64.count % 4
        if remainder != 0 {
            base64.append(String(repeating: "=", count: 4 - remainder))
        }
        return Data(base64Encoded: base64)
    }
}
