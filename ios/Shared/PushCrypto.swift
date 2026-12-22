import CryptoKit
import Foundation

enum PushCrypto {
    private static let version: UInt8 = 1
    private static let info = Data("meh-push-v1".utf8)
    private static let alertPrefix = Data("meh-push-alert-v1\n".utf8)
    private static let paddedLength = 2048
    private static let signatureLength = 64
    private static let maxPlainLength = paddedLength - 2 - signatureLength
    private static let keyLength = 32
    private static let nonceLength = 12
    private static let tagLength = 16
    private static let sealedLength = 1 + keyLength + paddedLength + tagLength

    static func generateKey() -> Data {
        Curve25519.KeyAgreement.PrivateKey().rawRepresentation
    }

    static func publicKey(for secret: Data) -> String? {
        guard let key = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: secret) else { return nil }
        return base64urlEncode(key.publicKey.rawRepresentation)
    }

    static func open(sealed: String, secret: Data, gateway: Data) -> Data? {
        guard gateway.count == keyLength,
              let gatewayKey = try? Curve25519.Signing.PublicKey(rawRepresentation: gateway),
              let raw = base64urlDecode(sealed),
              raw.count == sealedLength,
              raw[raw.startIndex] == version,
              let privateKey = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: secret)
        else { return nil }

        let ephStart = raw.index(after: raw.startIndex)
        let ephEnd = raw.index(ephStart, offsetBy: keyLength)
        let cipherEnd = raw.index(ephEnd, offsetBy: paddedLength)
        let ephPubData = Data(raw[ephStart..<ephEnd])
        let ciphertext = Data(raw[ephEnd..<cipherEnd])
        let tag = Data(raw[cipherEnd...])

        guard let ephPub = try? Curve25519.KeyAgreement.PublicKey(rawRepresentation: ephPubData),
              let shared = try? privateKey.sharedSecretFromKeyAgreement(with: ephPub)
        else { return nil }

        let phonePubData = privateKey.publicKey.rawRepresentation
        var salt = Data(capacity: keyLength * 3)
        salt.append(ephPubData)
        salt.append(phonePubData)
        salt.append(gateway)

        let derived = shared.hkdfDerivedSymmetricKey(
            using: SHA256.self,
            salt: salt,
            sharedInfo: info,
            outputByteCount: keyLength + nonceLength
        )
        let okm = derived.withUnsafeBytes { Data($0) }
        let key = SymmetricKey(data: okm.prefix(keyLength))
        guard let nonce = try? ChaChaPoly.Nonce(data: okm.suffix(nonceLength)),
              let box = try? ChaChaPoly.SealedBox(nonce: nonce, ciphertext: ciphertext, tag: tag)
        else { return nil }

        var aad = Data(capacity: info.count + 1 + keyLength * 3)
        aad.append(info)
        aad.append(version)
        aad.append(ephPubData)
        aad.append(phonePubData)
        aad.append(gateway)

        guard let plain = try? ChaChaPoly.open(box, using: key, authenticating: aad),
              plain.count == paddedLength
        else { return nil }

        let length = Int(plain[0]) << 8 | Int(plain[1])
        guard length <= maxPlainLength else { return nil }
        let body = Data(plain[2..<(2 + length)])
        let signature = Data(plain[(2 + length)..<(2 + length + signatureLength)])

        var signed = Data(capacity: alertPrefix.count + keyLength * 2 + body.count)
        signed.append(alertPrefix)
        signed.append(ephPubData)
        signed.append(phonePubData)
        signed.append(body)
        guard gatewayKey.isValidSignature(signature, for: signed) else { return nil }
        return body
    }

    private static func base64urlEncode(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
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
