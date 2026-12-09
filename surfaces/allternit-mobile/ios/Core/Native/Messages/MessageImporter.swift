import Foundation

/// One message ready to store: validated and normalized, still plaintext,
/// only ever in memory.
struct MessageImportRecord: Sendable, Equatable {
    /// Normalized chat key from the shortcut (a handle or chat identifier).
    /// Never leaves the phone: the store keys chats by a keyed hash of it.
    let conversationKey: String
    let conversationTitle: String?
    let isGroup: Bool
    let service: MessageService
    let isContact: Bool
    let sourceId: String?
    let date: Date
    let fromMe: Bool
    let sender: String
    let body: String
    let attachments: [MessageAttachmentRef]
    /// The how-many-th identical message (same chat, second, side, sender and
    /// text) in this payload; only used when there is no source id.
    var tieBreaker: Int = 0

    /// Title for a chat the shortcut did not name (sealed like any title).
    var fallbackTitle: String { isGroup || fromMe ? conversationKey : sender }
}

/// Takes what the import Shortcut hands the app (a JSON string, a JSON file,
/// or both) and writes it to the `MessageStore`.
///
/// - Overlap window: the shortcut asks for messages since `windowStart()`
///   (the cursor minus 15 minutes), so a late-arriving message is not missed;
///   re-imported ones are recognized and skipped.
/// - Dedupe: by the shortcut's source id when it has one, otherwise by a
///   fingerprint plus a tie-breaker (see `MessageImportRecord.tieBreaker`).
/// - Bounded atomic batches: at most `batchSize` messages per transaction,
///   oldest first. A batch with any malformed message is rejected whole and
///   nothing after it is written, so the cursor never moves past a gap.
/// - The receipt carries counts only. No text, sender or handle is logged
///   or returned, and rejection reasons name a position, not content.
///
/// Payload shape (P0 confirms the real field names; aliases are accepted):
/// `{"version":1,"mode":"manual|automation","messages":[{"id","conversation",
/// "conversation_title","is_group","service","date","from_me","sender","body",
/// "is_contact","attachments":[{"id","type","bytes"}]}]}` or a bare array.
struct MessageImporter {
    static let batchSize = 500
    static let maxMessages = 20_000
    static let maxPayloadBytes = 32 * 1024 * 1024
    static let maxBodyBytes = 64 * 1024
    static let maxFieldChars = 512
    static let overlap: TimeInterval = 15 * 60

    let store: MessageStore

    init(store: MessageStore = .shared) {
        self.store = store
    }

    /// Where the shortcut's next "find messages since" should start.
    func windowStart() throws -> Date? {
        try store.syncState().cursor.map { $0.addingTimeInterval(-Self.overlap) }
    }

    /// Shortcut entry point: text, a file, or both (both are imported).
    func importPayload(text: String?, file: Data?, mode: MessageSyncMode = .manual) throws -> MessageImportReceipt {
        var parts: [Data] = []
        if let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { parts.append(Data(text.utf8)) }
        if let file, !file.isEmpty { parts.append(file) }
        guard !parts.isEmpty else { throw MessageStoreError.payloadUnreadable("nothing was received") }
        var rows: [[String: Any]] = []
        var payloadMode: MessageSyncMode?
        for part in parts {
            let parsed = try Self.parse(part)
            rows += parsed.rows
            payloadMode = payloadMode ?? parsed.mode
        }
        return try importRows(rows, mode: payloadMode ?? mode)
    }

    func importPayload(_ data: Data, mode: MessageSyncMode = .manual) throws -> MessageImportReceipt {
        let parsed = try Self.parse(data)
        return try importRows(parsed.rows, mode: parsed.mode ?? mode)
    }

    // MARK: - Steps

    private func importRows(_ rows: [[String: Any]], mode: MessageSyncMode) throws -> MessageImportReceipt {
        guard rows.count <= Self.maxMessages else { throw MessageStoreError.payloadTooLarge }
        var receipt = MessageImportReceipt(received: rows.count)

        // Validate every row; keep the position for an honest, content-free reason.
        var items: [(position: Int, result: Result<MessageImportRecord, RowError>)] = rows.enumerated().map {
            ($0.offset, Self.record(from: $0.element))
        }
        // Oldest first; rows with no usable date go first, so they block the
        // batch they are in before anything newer is written.
        items.sort { a, b in
            switch (a.result, b.result) {
            case (.success(let x), .success(let y)): return x.date != y.date ? x.date < y.date : a.position < b.position
            case (.failure, .success): return true
            case (.success, .failure): return false
            case (.failure, .failure): return a.position < b.position
            }
        }
        Self.assignTieBreakers(&items)

        var start = 0
        var batchIndex = 0
        while start < items.count {
            let slice = items[start..<min(start + Self.batchSize, items.count)]
            var batch: [MessageImportRecord] = []
            var failure: (Int, RowError)?
            for item in slice {
                switch item.result {
                case .success(let record): batch.append(record)
                case .failure(let error): if failure == nil { failure = (item.position, error) }
                }
            }
            if let failure {
                receipt.rejectedBatch = batchIndex
                receipt.rejectedReason = "message \(failure.0 + 1): \(failure.1.reason)"
                break
            }
            let result = try store.ingest(batch)
            receipt.added += result.added
            receipt.duplicates += result.duplicates
            receipt.batchesCommitted += 1
            start += Self.batchSize
            batchIndex += 1
        }
        // Fresh only when the whole payload went in.
        if receipt.rejectedBatch == nil { try store.recordSync(mode: mode) }
        receipt.cursor = try store.syncState().cursor
        return receipt
    }

    private static func assignTieBreakers(_ items: inout [(position: Int, result: Result<MessageImportRecord, RowError>)]) {
        var seen: [String: Int] = [:]
        for i in items.indices {
            guard case .success(var record) = items[i].result, record.sourceId == nil else { continue }
            let key = [record.conversationKey, String(Int64(record.date.timeIntervalSince1970.rounded(.down))),
                       record.fromMe ? "1" : "0", record.sender, record.body].joined(separator: "\u{1F}")
            record.tieBreaker = seen[key, default: 0]
            seen[key] = record.tieBreaker + 1
            items[i].result = .success(record)
        }
    }

    // MARK: - Parsing

    struct RowError: Error, Equatable {
        let reason: String
    }

    static func parse(_ data: Data) throws -> (rows: [[String: Any]], mode: MessageSyncMode?) {
        guard data.count <= maxPayloadBytes else { throw MessageStoreError.payloadTooLarge }
        let object: Any
        do {
            object = try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])
        } catch {
            throw MessageStoreError.payloadUnreadable("not JSON")
        }
        if let array = object as? [Any] {
            return (try rows(array), nil)
        }
        if let dict = object as? [String: Any] {
            let mode = (dict["mode"] as? String).flatMap(MessageSyncMode.init(rawValue:))
            if let array = dict["messages"] as? [Any] { return (try rows(array), mode) }
            // A single message object.
            if dict["body"] != nil || dict["text"] != nil || dict["date"] != nil { return ([dict], mode) }
            throw MessageStoreError.payloadUnreadable("no messages list")
        }
        // A JSON string holding JSON (Shortcuts sometimes double-encodes).
        if let text = object as? String, let inner = text.data(using: .utf8), inner != data {
            return try parse(inner)
        }
        throw MessageStoreError.payloadUnreadable("no messages list")
    }

    private static func rows(_ array: [Any]) throws -> [[String: Any]] {
        // A non-object row stays a row so its batch is rejected, not silently dropped.
        array.map { $0 as? [String: Any] ?? ["__invalid": true] }
    }

    static func record(from row: [String: Any]) -> Result<MessageImportRecord, RowError> {
        if row["__invalid"] != nil { return .failure(RowError(reason: "not an object")) }
        guard let date = MessageTime.parse(first(row, ["date", "sent_at", "timestamp", "date_sent"])) else {
            return .failure(RowError(reason: "missing or unreadable date"))
        }
        let fromMeValue = first(row, ["from_me", "is_from_me", "outgoing", "is_sent"])
        guard let fromMe = bool(fromMeValue) ?? (fromMeValue == nil ? false : nil) else {
            return .failure(RowError(reason: "from_me is not true or false"))
        }
        let rawSender = string(first(row, ["sender", "from", "handle", "author"]))
        let sender = fromMe ? "me" : (rawSender ?? "")
        guard fromMe || !sender.isEmpty else { return .failure(RowError(reason: "missing sender")) }
        guard sender.count <= maxFieldChars else { return .failure(RowError(reason: "sender too long")) }

        let rawKey = string(first(row, ["conversation", "conversation_id", "chat", "chat_id", "chat_identifier", "thread"]))
            ?? (fromMe ? nil : rawSender)
        guard let rawKey, let key = normalizeKey(rawKey) else { return .failure(RowError(reason: "missing conversation")) }
        guard key.count <= maxFieldChars else { return .failure(RowError(reason: "conversation too long")) }

        let attachments: [MessageAttachmentRef]
        if let list = row["attachments"] {
            guard let array = list as? [Any] else { return .failure(RowError(reason: "attachments is not a list")) }
            var refs: [MessageAttachmentRef] = []
            for (i, item) in array.enumerated() {
                guard let a = item as? [String: Any] else { return .failure(RowError(reason: "attachment \(i + 1) is not an object")) }
                let id = string(first(a, ["id", "guid", "name", "filename"])) ?? "\(i)"
                let type = string(first(a, ["type", "mime", "uti"])) ?? "file"
                let bytes = (first(a, ["bytes", "size"]) as? NSNumber)?.intValue ?? 0
                refs.append(MessageAttachmentRef(id: String(id.prefix(maxFieldChars)), type: String(type.prefix(100)), bytes: max(0, bytes)))
            }
            attachments = refs
        } else {
            attachments = []
        }

        let bodyValue = first(row, ["body", "text", "content", "message"])
        let body: String
        if let text = bodyValue as? String {
            body = text
        } else if bodyValue == nil || bodyValue is NSNull, !attachments.isEmpty {
            body = ""
        } else {
            return .failure(RowError(reason: "missing text"))
        }
        guard body.utf8.count <= maxBodyBytes else { return .failure(RowError(reason: "text too long")) }

        let serviceText = (string(row["service"]) ?? "imessage").lowercased()
        let service: MessageService = ["sms", "mms", "rcs"].contains(serviceText) ? .sms : .imessage
        let title = string(first(row, ["conversation_title", "chat_title", "title", "display_name", "name"]))
            .map { String($0.prefix(maxFieldChars)) }
        let sourceId = string(first(row, ["id", "guid", "source_id", "message_id"])).map { String($0.prefix(maxFieldChars)) }

        return .success(MessageImportRecord(
            conversationKey: key, conversationTitle: title,
            isGroup: bool(first(row, ["is_group", "group"])) ?? false,
            service: service,
            isContact: bool(first(row, ["is_contact", "contact", "known_sender"])) ?? false,
            sourceId: sourceId, date: date, fromMe: fromMe, sender: sender, body: body, attachments: attachments))
    }

    /// Phone numbers lose their punctuation (keeping a leading +); anything
    /// else (emails, chat identifiers) is trimmed and lowercased.
    static func normalizeKey(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let phoneChars = CharacterSet(charactersIn: "+0123456789 -().")
        if trimmed.unicodeScalars.allSatisfy(phoneChars.contains) {
            let digits = trimmed.filter(\.isNumber)
            guard !digits.isEmpty else { return nil }
            return (trimmed.hasPrefix("+") ? "+" : "") + digits
        }
        return trimmed.lowercased()
    }

    private static func first(_ row: [String: Any], _ keys: [String]) -> Any? {
        for key in keys {
            if let value = row[key], !(value is NSNull) { return value }
        }
        return nil
    }

    private static func string(_ value: Any?) -> String? {
        if let s = value as? String {
            let t = s.trimmingCharacters(in: .whitespacesAndNewlines)
            return t.isEmpty ? nil : t
        }
        if let n = value as? NSNumber, !MessageTime.isBoolean(n) { return n.stringValue }
        return nil
    }

    private static func bool(_ value: Any?) -> Bool? {
        if let n = value as? NSNumber { return n.intValue != 0 }
        if let s = (value as? String)?.lowercased() {
            if ["true", "yes", "1"].contains(s) { return true }
            if ["false", "no", "0"].contains(s) { return false }
        }
        return nil
    }
}
