import CryptoKit
import Foundation

/// Handles (phone numbers, Apple IDs) the Shortcut found in Contacts. Only
/// salted-free SHA-256 digests of the normalized handle are kept, in a
/// protected file, so the list cannot be read back as plaintext. The importer
/// uses it to mark a chat as "in your contacts".
final class MessageContactHandles: @unchecked Sendable {
    static let shared = MessageContactHandles()

    private let lock = NSLock()
    private let url: URL

    init(directory: URL? = nil) {
        let base = directory ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        url = base.appendingPathComponent("native-bridge-contact-handles.json")
    }

    static func normalize(_ handle: String) -> String {
        let trimmed = handle.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if trimmed.contains("@") { return trimmed }
        let digits = trimmed.filter { $0.isNumber }
        return digits.count == 10 ? "1" + digits : digits
    }

    private static func digest(_ handle: String) -> String {
        SHA256.hash(data: Data(normalize(handle).utf8)).map { String(format: "%02x", $0) }.joined()
    }

    /// Replaces the stored set. Returns how many distinct handles were kept.
    @discardableResult
    func replace(with handles: [String]) throws -> Int {
        let digests = Set(handles.map(Self.normalize).filter { !$0.isEmpty }.map(Self.digest))
        let data = try JSONEncoder().encode(digests.sorted())
        lock.lock(); defer { lock.unlock() }
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        return digests.count
    }

    func contains(_ handle: String) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard let data = try? Data(contentsOf: url),
              let list = try? JSONDecoder().decode([String].self, from: data) else { return false }
        return list.contains(Self.digest(handle))
    }

    /// Accepts a JSON array of strings, an array of objects with a "handle",
    /// "phone" or "email" field, or plain text with one handle per line.
    static func parseHandles(_ data: Data) -> [String] {
        if let any = try? JSONSerialization.jsonObject(with: data) {
            if let strings = any as? [String] { return strings }
            if let rows = any as? [[String: Any]] {
                return rows.flatMap { row in ["handle", "phone", "email"].compactMap { row[$0] as? String } }
            }
        }
        return String(decoding: data, as: UTF8.self)
            .split(whereSeparator: { $0 == "\n" || $0 == "," }).map(String.init)
    }
}
