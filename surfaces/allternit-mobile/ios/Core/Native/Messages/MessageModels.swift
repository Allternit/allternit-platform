import Foundation

// Native Bridge, Messages on your iPhone (plan D2, D4, D5; contract
// docs/contracts/CONTRACT-native-bridge-2026-12-04.md §4, §6).
//
// The phone is the only copy. Everything here is plaintext only in memory:
// on disk the store keeps sender, body and chat title sealed (MessageCrypto).
// Ids handed to agents are opaque keyed hashes, never phone numbers or names.

/// One message as the store hands it out (decrypted, in memory only).
struct StoredMessage: Sendable, Equatable {
    let id: String
    let conversationId: String
    let date: Date
    let fromMe: Bool
    let sender: String
    let body: String
    let attachments: [MessageAttachmentRef]
}

/// Attachment metadata only. Bytes arrive through a later import (plan I3).
struct MessageAttachmentRef: Codable, Sendable, Equatable {
    let id: String
    let type: String
    let bytes: Int
}

/// One chat as the store hands it out (title decrypted, in memory only).
struct StoredConversation: Sendable, Equatable {
    let id: String
    let title: String
    let isGroup: Bool
    let service: MessageService
    let lastMessageAt: Date?
    let messageCount: Int
    /// "Chats your agents can read": set on the iPhone only (D4).
    let shared: Bool
    /// The phone found the other side in Contacts (provenance `contact`).
    let isContact: Bool
}

enum MessageService: String, Codable, Sendable {
    case imessage, sms
}

/// What one principal may do (contract §4 `permissions.get`, §6.1).
/// `conversationIds == nil` means every chat the owner shared.
struct MessageGrant: Sendable, Equatable {
    let principal: String
    var canRead: Bool
    var canSend: Bool
    var canAttachments: Bool
    var conversationIds: [String]?
    var updatedAt: Date
    var revoked: Bool
}

/// An agent asked for access (`device.messages.access.request`). The owner
/// answers on the iPhone (plan I4); nothing is granted by the request.
struct MessageAccessRequest: Sendable, Equatable {
    let principal: String
    let scopes: [String]
    let reason: String?
    let requestedAt: Date
}

/// How the last import arrived.
enum MessageSyncMode: String, Sendable {
    case manual, automation
}

/// Freshness block (contract §3.2): stale past 15 minutes or when unknown.
struct MessageFreshness: Sendable, Equatable {
    static let staleAfter: TimeInterval = 15 * 60

    let lastSyncedAt: Date?
    let now: Date

    var ageSeconds: Int? { lastSyncedAt.map { max(0, Int(now.timeIntervalSince($0))) } }
    var stale: Bool {
        guard let lastSyncedAt else { return true }
        return now.timeIntervalSince(lastSyncedAt) > Self.staleAfter
    }

    var wire: [String: Any] {
        [
            "last_synced_at": lastSyncedAt.map(MessageTime.iso) ?? NSNull(),
            "age_s": ageSeconds.map { $0 as Any } ?? NSNull(),
            "stale": stale,
        ]
    }
}

/// The importer's answer, returned to the Shortcut. Counts only, never text.
struct MessageImportReceipt: Sendable, Equatable {
    var received: Int = 0
    var added: Int = 0
    var duplicates: Int = 0
    var batchesCommitted: Int = 0
    /// Index of the first batch that was rejected whole, if any. Later
    /// batches are not written, so the cursor never skips past a gap.
    var rejectedBatch: Int?
    var rejectedReason: String?
    var cursor: Date?

    var summary: String {
        var parts = ["received \(received)", "added \(added)", "duplicates \(duplicates)"]
        if let rejectedBatch { parts.append("batch \(rejectedBatch + 1) rejected: \(rejectedReason ?? "malformed")") }
        if let cursor { parts.append("cursor \(MessageTime.iso(cursor))") }
        return parts.joined(separator: ", ")
    }
}

enum MessageStoreError: Error, Equatable, CustomStringConvertible {
    /// Protected data is not available (the phone is locked) or the Keychain
    /// key cannot be read until first unlock.
    case locked
    case keyUnavailable(Int32)
    case sqlite(String)
    case payloadUnreadable(String)
    case payloadTooLarge
    case corrupt

    var description: String {
        switch self {
        case .locked: return "Unlock your iPhone and try again."
        case .keyUnavailable(let status): return "The message key is not available (\(status))."
        case .sqlite(let message): return "Message store error: \(message)"
        case .payloadUnreadable(let reason): return "The shortcut sent something that is not a message list: \(reason)"
        case .payloadTooLarge: return "The shortcut sent too many messages at once."
        case .corrupt: return "A stored message could not be opened."
        }
    }
}

/// RFC 3339 UTC with milliseconds and `Z` (contract §6.2), so string order is time order.
enum MessageTime {
    static func iso(_ date: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        f.timeZone = TimeZone(identifier: "UTC")
        return f.string(from: date)
    }

    static func parse(_ value: Any?) -> Date? {
        if let number = value as? NSNumber, !isBoolean(number) {
            var seconds = number.doubleValue
            // Milliseconds since 1970 when it is too big to be seconds.
            if seconds > 100_000_000_000 { seconds /= 1000 }
            return seconds > 0 ? Date(timeIntervalSince1970: seconds) : nil
        }
        guard let text = (value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
        let withFraction = ISO8601DateFormatter()
        withFraction.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = withFraction.date(from: text) { return d }
        let plain = ISO8601DateFormatter()
        plain.formatOptions = [.withInternetDateTime]
        if let d = plain.date(from: text) { return d }
        // Shortcuts' default date text, e.g. "Dec 4, 2026 at 3:00 PM".
        for format in ["MMM d, yyyy 'at' h:mm a", "MMM d, yyyy 'at' h:mm:ss a", "yyyy-MM-dd HH:mm:ss Z", "yyyy-MM-dd HH:mm:ss"] {
            let df = DateFormatter()
            df.locale = Locale(identifier: "en_US_POSIX")
            df.dateFormat = format
            if let d = df.date(from: text) { return d }
        }
        return nil
    }

    /// JSON `true`/`false` arrive as NSNumber too; tell them apart from 0/1.
    static func isBoolean(_ n: NSNumber) -> Bool { CFGetTypeID(n as CFTypeRef) == CFBooleanGetTypeID() }

    static func ms(_ date: Date) -> Int64 { Int64((date.timeIntervalSince1970 * 1000).rounded()) }
    static func date(ms: Int64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }
}
