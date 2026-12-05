import CryptoKit
import Foundation
import Security

/// Where the store's root key comes from. Production reads the Keychain;
/// tests pass a fixed key.
protocol MessageKeyProviding: Sendable {
    func rootKey() throws -> SymmetricKey
}

/// A 256-bit root key in the Keychain, `WhenUnlockedThisDeviceOnly` (plan D5):
/// never in a backup, never on another device, unreadable while locked.
struct KeychainMessageKeyProvider: MessageKeyProviding {
    static let service = "com.allternit.nativebridge.messages"
    static let account = "store-root-key-v1"

    func rootKey() throws -> SymmetricKey {
        if let existing = try read() { return existing }
        let key = SymmetricKey(size: .bits256)
        let data = key.withUnsafeBytes { Data($0) }
        let add: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.service,
            kSecAttrAccount as String: Self.account,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecValueData as String: data,
        ]
        let status = SecItemAdd(add as CFDictionary, nil)
        if status == errSecDuplicateItem, let raced = try read() { return raced }
        if status == errSecInteractionNotAllowed { throw MessageStoreError.locked }
        guard status == errSecSuccess else { throw MessageStoreError.keyUnavailable(status) }
        return key
    }

    private func read() throws -> SymmetricKey? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.service,
            kSecAttrAccount as String: Self.account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var out: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &out)
        switch status {
        case errSecSuccess:
            guard let data = out as? Data, data.count == 32 else { throw MessageStoreError.corrupt }
            return SymmetricKey(data: data)
        case errSecItemNotFound: return nil
        case errSecInteractionNotAllowed: throw MessageStoreError.locked
        default: throw MessageStoreError.keyUnavailable(status)
        }
    }

    /// Erasing the store: forget the key so old ciphertext can never open.
    static func delete() {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(query as CFDictionary)
    }
}

/// Fixed key for tests and previews.
struct StaticMessageKeyProvider: MessageKeyProviding {
    let key: SymmetricKey
    func rootKey() throws -> SymmetricKey { key }
}

/// Seals and opens the store's private columns with AES-GCM, and derives the
/// opaque ids. Two keys come from the root by HKDF so the id hash can never
/// be used to open a sealed column, or the other way round.
struct MessageCrypto: Sendable {
    private let sealKey: SymmetricKey
    private let idKey: SymmetricKey

    init(rootKey: SymmetricKey) {
        let salt = Data("allternit.native-bridge.messages".utf8)
        sealKey = HKDF<SHA256>.deriveKey(inputKeyMaterial: rootKey, salt: salt,
                                         info: Data("seal.v1".utf8), outputByteCount: 32)
        idKey = HKDF<SHA256>.deriveKey(inputKeyMaterial: rootKey, salt: salt,
                                       info: Data("id.v1".utf8), outputByteCount: 32)
    }

    /// AES-GCM combined form (nonce + ciphertext + tag). `context` is bound as
    /// associated data (row id and column), so a sealed value moved to another
    /// row or column does not open.
    func seal(_ text: String, context: String) throws -> Data {
        let box = try AES.GCM.seal(Data(text.utf8), using: sealKey, authenticating: Data(context.utf8))
        guard let combined = box.combined else { throw MessageStoreError.corrupt }
        return combined
    }

    func open(_ sealed: Data, context: String) throws -> String {
        do {
            let box = try AES.GCM.SealedBox(combined: sealed)
            let plain = try AES.GCM.open(box, using: sealKey, authenticating: Data(context.utf8))
            return String(decoding: plain, as: UTF8.self)
        } catch {
            throw MessageStoreError.corrupt
        }
    }

    /// Keyed hash: the same input always gives the same id on this phone, and
    /// the id says nothing about the input (no phone numbers or names leave).
    func opaqueId(prefix: String, _ parts: [String]) -> String {
        // Unit separator between parts so ("ab","c") and ("a","bc") differ.
        let input = Data(parts.joined(separator: "\u{1F}").utf8)
        let mac = HMAC<SHA256>.authenticationCode(for: input, using: idKey)
        return prefix + mac.prefix(12).map { String(format: "%02x", $0) }.joined()
    }
}
