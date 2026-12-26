import Foundation
import SQLite3

/// The phone's only copy of the messages agents may read (plan D2, D5).
///
/// - SQLite through the system `SQLite3` module, no new dependency.
/// - Sender, body and chat title are sealed with AES-GCM (`MessageCrypto`)
///   under a Keychain key that is `WhenUnlockedThisDeviceOnly`.
/// - The file is `NSFileProtectionComplete` and excluded from backup.
///   Journal mode DELETE (no -wal/-shm files) and `secure_delete` so freed
///   pages are zeroed.
/// - Search runs on `MessageIndex`, an in-memory FTS5 index built from the
///   decrypted rows; it is dropped when the phone locks.
/// - Per-chat share flags ("Chats your agents can read") and per-principal
///   grants live here too. Only the iPhone widens them (D4).
///
/// Nothing in here logs text, senders, titles or handles.
final class MessageStore: @unchecked Sendable {
    static let shared = MessageStore(directory: MessageStore.defaultDirectory,
                                     keyProvider: KeychainMessageKeyProvider())

    static var defaultDirectory: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("NativeBridge", isDirectory: true)
    }

    let directory: URL
    var fileURL: URL { directory.appendingPathComponent("messages.sqlite") }
    /// True once anything was ever stored (opening creates the file and key).
    var exists: Bool { FileManager.default.fileExists(atPath: fileURL.path) }

    private let keyProvider: MessageKeyProviding
    private let lock = NSLock()
    private var db: MessageSQLite?
    private var crypto: MessageCrypto?
    private let index = MessageIndex()
    private var lockObserver: NSObjectProtocol?
    private var _revision = 0

    init(directory: URL, keyProvider: MessageKeyProviding) {
        self.directory = directory
        self.keyProvider = keyProvider
        lockObserver = NotificationCenter.default.addObserver(
            // UIApplication.protectedDataWillBecomeUnavailableNotification, by name so
            // this type stays free of main-actor UIKit.
            forName: Notification.Name("UIApplicationProtectedDataWillBecomeUnavailable"), object: nil, queue: nil
        ) { [weak self] _ in self?.close() }
    }

    deinit {
        if let lockObserver { NotificationCenter.default.removeObserver(lockObserver) }
    }

    /// Posted (on the importing thread) after an import added messages.
    static let didIngest = Notification.Name("MessageStore.didIngest")

    /// Bumps on every import that added a message (`read` with `wait_s` polls it).
    var revision: Int { lock.withLock { _revision } }

    /// Closes the file and drops the plaintext index. The next call reopens.
    func close() {
        lock.withLock {
            index.purge()
            db = nil
            crypto = nil
        }
    }

    /// Deletes every stored message, grant and share flag, and the key.
    func eraseAll() {
        lock.withLock {
            index.purge()
            db = nil
            crypto = nil
            try? FileManager.default.removeItem(at: directory)
            _revision += 1
        }
        if keyProvider is KeychainMessageKeyProvider { KeychainMessageKeyProvider.delete() }
    }

    // MARK: - Import (called by MessageImporter with a validated batch)

    /// Writes one batch in one transaction: all of it or none of it.
    /// Returns how many were new and how many were already stored.
    func ingest(_ batch: [MessageImportRecord]) throws -> (added: Int, duplicates: Int) {
        let result = try ingestLocked(batch)
        // After the lock is released: the send lane reads the store to check
        // new outgoing messages as evidence (contract §4).
        if result.added > 0 { NotificationCenter.default.post(name: Self.didIngest, object: self) }
        return result
    }

    private func ingestLocked(_ batch: [MessageImportRecord]) throws -> (added: Int, duplicates: Int) {
        try withOpen { db, crypto in
            var added: [StoredMessage] = []
            var duplicates = 0
            var touched: [String: MessageImportRecord] = [:]
            let now = MessageTime.ms(Date())
            try db.transaction {
                // Chats first (the last record of each chat carries its newest metadata).
                for record in batch { touched[crypto.conversationId(record.conversationKey)] = record }
                let upsert = try db.prepare("""
                    INSERT INTO conversations (id, title_sealed, is_group, service, is_contact, shared, message_count, updated_at, handle_sealed)
                    VALUES (?, ?, ?, ?, ?, 0, 0, ?, ?8)
                    ON CONFLICT(id) DO UPDATE SET
                        title_sealed = CASE WHEN ?7 = 1 THEN excluded.title_sealed ELSE conversations.title_sealed END,
                        handle_sealed = excluded.handle_sealed,
                        is_group = MAX(conversations.is_group, excluded.is_group),
                        service = excluded.service,
                        is_contact = excluded.is_contact,
                        updated_at = excluded.updated_at
                    """)
                for (cid, record) in touched {
                    let title = record.conversationTitle ?? record.fallbackTitle
                    upsert.reset()
                    upsert.bind(1, cid)
                    upsert.bind(2, try crypto.seal(title, context: "conv|\(cid)|title"))
                    upsert.bind(3, record.isGroup ? 1 : 0)
                    upsert.bind(4, record.service.rawValue)
                    upsert.bind(5, record.isContact ? 1 : 0)
                    upsert.bind(6, now)
                    upsert.bind(7, record.conversationTitle == nil ? 0 : 1)
                    // The chat's own handle, sealed: the send lane's compose
                    // sheet needs the exact recipient (D10). Never handed to agents.
                    upsert.bind(8, try crypto.seal(record.conversationKey, context: "conv|\(cid)|handle"))
                    try upsert.stepDone()
                }
                let insert = try db.prepare("""
                    INSERT OR IGNORE INTO messages (id, conversation_id, date_ms, from_me, sender_sealed, body_sealed, attachments_json, imported_at)
                    VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                    """)
                var newest: Int64 = 0
                for record in batch {
                    let cid = crypto.conversationId(record.conversationKey)
                    let mid = crypto.messageId(record)
                    let attachments = record.attachments.map {
                        MessageAttachmentRef(id: crypto.opaqueId(prefix: "a_", ["att", mid, $0.id]), type: $0.type, bytes: $0.bytes)
                    }
                    insert.reset()
                    insert.bind(1, mid)
                    insert.bind(2, cid)
                    insert.bind(3, MessageTime.ms(record.date))
                    insert.bind(4, record.fromMe ? 1 : 0)
                    insert.bind(5, try crypto.seal(record.sender, context: "msg|\(mid)|sender"))
                    insert.bind(6, try crypto.seal(record.body, context: "msg|\(mid)|body"))
                    if attachments.isEmpty {
                        insert.bindNull(7)
                    } else {
                        insert.bind(7, String(decoding: try JSONEncoder().encode(attachments), as: UTF8.self))
                    }
                    insert.bind(8, now)
                    try insert.stepDone()
                    if db.changes == 1 {
                        added.append(StoredMessage(id: mid, conversationId: cid, date: record.date, fromMe: record.fromMe,
                                                   sender: record.sender, body: record.body, attachments: attachments))
                    } else {
                        duplicates += 1
                    }
                    newest = max(newest, MessageTime.ms(record.date))
                }
                let recount = try db.prepare("""
                    UPDATE conversations SET
                        message_count = (SELECT COUNT(*) FROM messages WHERE conversation_id = ?1),
                        last_message_at = (SELECT MAX(date_ms) FROM messages WHERE conversation_id = ?1)
                    WHERE id = ?1
                    """)
                for cid in touched.keys {
                    recount.reset()
                    recount.bind(1, cid)
                    try recount.stepDone()
                }
                if newest > 0 {
                    let cursor = try db.prepare("""
                        INSERT INTO meta (key, value) VALUES ('cursor_ms', ?1)
                        ON CONFLICT(key) DO UPDATE SET value = CAST(MAX(CAST(meta.value AS INTEGER), ?1) AS TEXT)
                        """)
                    cursor.bind(1, newest)
                    try cursor.stepDone()
                }
            }
            if !added.isEmpty {
                _revision += 1
                if index.isBuilt { try? index.add(added) }
            }
            return (added.count, duplicates)
        }
    }

    /// The whole payload went in: the phone is fresh as of now.
    func recordSync(mode: MessageSyncMode, at date: Date = Date()) throws {
        try withOpen { db, _ in
            try setMeta(db, "last_synced_ms", String(MessageTime.ms(date)))
            try setMeta(db, "sync_mode", mode.rawValue)
        }
    }

    struct SyncState: Sendable, Equatable {
        let lastSyncedAt: Date?
        let cursor: Date?
        let mode: MessageSyncMode
    }

    func syncState() throws -> SyncState {
        try withOpen { db, _ in
            SyncState(lastSyncedAt: try meta(db, "last_synced_ms").flatMap(Int64.init).map(MessageTime.date(ms:)),
                      cursor: try meta(db, "cursor_ms").flatMap(Int64.init).map(MessageTime.date(ms:)),
                      mode: try meta(db, "sync_mode").flatMap(MessageSyncMode.init(rawValue:)) ?? .manual)
        }
    }

    // MARK: - Chats

    func conversations(sharedOnly: Bool) throws -> [StoredConversation] {
        try withOpen { db, crypto in
            let stmt = try db.prepare("""
                SELECT id, title_sealed, is_group, service, last_message_at, message_count, shared, is_contact
                FROM conversations \(sharedOnly ? "WHERE shared = 1" : "")
                ORDER BY COALESCE(last_message_at, 0) DESC, id ASC
                """)
            var out: [StoredConversation] = []
            while try stmt.step() { out.append(try conversation(stmt, crypto)) }
            return out
        }
    }

    func conversation(id: String) throws -> StoredConversation? {
        try withOpen { db, crypto in
            let stmt = try db.prepare("""
                SELECT id, title_sealed, is_group, service, last_message_at, message_count, shared, is_contact
                FROM conversations WHERE id = ?
                """)
            stmt.bind(1, id)
            return try stmt.step() ? try conversation(stmt, crypto) : nil
        }
    }

    /// "Chats your agents can read". Called from the iPhone's own screens only
    /// (D4): the provider never widens. Unsharing also drops the chat from search.
    func setShared(_ ids: Set<String>, _ shared: Bool) throws {
        try withOpen { db, _ in
            try db.transaction {
                let stmt = try db.prepare("UPDATE conversations SET shared = ? WHERE id = ?")
                for id in ids {
                    stmt.reset()
                    stmt.bind(1, shared ? 1 : 0)
                    stmt.bind(2, id)
                    try stmt.stepDone()
                }
            }
        }
    }

    /// The exact handle (phone number or Apple ID) of a one-to-one chat, for
    /// the send lane only (compose sheet / send shortcut recipient). nil for a
    /// group (its key is a chat id, not a recipient) or a chat imported before
    /// the handle was kept. Never returned to an agent.
    func recipientHandle(conversationId: String) throws -> String? {
        try withOpen { db, crypto in
            let stmt = try db.prepare("SELECT handle_sealed, is_group FROM conversations WHERE id = ?")
            stmt.bind(1, conversationId)
            guard try stmt.step(), !stmt.isNull(0), stmt.int64(1) == 0 else { return nil }
            return try crypto.open(stmt.blob(0), context: "conv|\(conversationId)|handle")
        }
    }

    /// The imported one-to-one chats with this number (`+` and digits),
    /// shared or not. For a task's typed numbers only: what may leave the
    /// phone from them is decided in `MessagesProvider.readTyped`.
    func conversations(withNumber number: String) throws -> [StoredConversation] {
        try conversations(sharedOnly: false).filter { chat in
            guard !chat.isGroup, let handle = try recipientHandle(conversationId: chat.id) else { return false }
            return TypedNumber.matches(handle, number)
        }
    }

    private func conversation(_ stmt: MessageStatement, _ crypto: MessageCrypto) throws -> StoredConversation {
        let id = stmt.text(0)
        return StoredConversation(
            id: id,
            title: try crypto.open(stmt.blob(1), context: "conv|\(id)|title"),
            isGroup: stmt.int64(2) == 1,
            service: MessageService(rawValue: stmt.text(3)) ?? .imessage,
            lastMessageAt: stmt.isNull(4) ? nil : MessageTime.date(ms: stmt.int64(4)),
            messageCount: Int(stmt.int64(5)),
            shared: stmt.int64(6) == 1,
            isContact: stmt.int64(7) == 1)
    }

    // MARK: - Messages

    /// Position for paging back in a chat: the oldest message already returned.
    struct PageMark: Sendable, Equatable {
        let dateMs: Int64
        let id: String
    }

    /// Newest first, strictly older than `before` when given.
    func messages(conversationId: String, before: PageMark?, limit: Int) throws -> [StoredMessage] {
        try withOpen { db, crypto in
            var sql = """
                SELECT id, conversation_id, date_ms, from_me, sender_sealed, body_sealed, attachments_json
                FROM messages WHERE conversation_id = ?
                """
            if before != nil { sql += " AND (date_ms < ? OR (date_ms = ? AND id < ?))" }
            sql += " ORDER BY date_ms DESC, id DESC LIMIT ?"
            let stmt = try db.prepare(sql)
            stmt.bind(1, conversationId)
            var i: Int32 = 2
            if let before {
                stmt.bind(2, before.dateMs)
                stmt.bind(3, before.dateMs)
                stmt.bind(4, before.id)
                i = 5
            }
            stmt.bind(i, limit)
            var out: [StoredMessage] = []
            while try stmt.step() { out.append(try message(stmt, crypto)) }
            return out
        }
    }

    func messageCount() throws -> Int {
        try withOpen { db, _ in
            let stmt = try db.prepare("SELECT COUNT(*) FROM messages")
            return try stmt.step() ? Int(stmt.int64(0)) : 0
        }
    }

    private func message(_ stmt: MessageStatement, _ crypto: MessageCrypto) throws -> StoredMessage {
        let id = stmt.text(0)
        let attachments: [MessageAttachmentRef] = stmt.isNull(6) ? [] :
            ((try? JSONDecoder().decode([MessageAttachmentRef].self, from: Data(stmt.text(6).utf8))) ?? [])
        return StoredMessage(
            id: id, conversationId: stmt.text(1), date: MessageTime.date(ms: stmt.int64(2)), fromMe: stmt.int64(3) == 1,
            sender: try crypto.open(stmt.blob(4), context: "msg|\(id)|sender"),
            body: try crypto.open(stmt.blob(5), context: "msg|\(id)|body"),
            attachments: attachments)
    }

    // MARK: - Search

    /// Builds the in-memory index on first use, then searches only `conversationIds`.
    func search(_ query: String, conversationIds: Set<String>, since: Date?, until: Date?, limit: Int) throws -> [MessageSearchHit] {
        try withOpen { db, crypto in
            if !index.isBuilt {
                let stmt = try db.prepare("""
                    SELECT id, conversation_id, date_ms, from_me, sender_sealed, body_sealed, attachments_json FROM messages
                    """)
                var all: [StoredMessage] = []
                while try stmt.step() { all.append(try message(stmt, crypto)) }
                try index.rebuild(all)
            }
            return try index.search(query, conversationIds: conversationIds, since: since, until: until, limit: limit)
        }
    }

    // MARK: - Grants (contract §4 permissions.*, §6.1)

    func grant(for principal: String) throws -> MessageGrant? {
        try withOpen { db, _ in
            let stmt = try db.prepare("""
                SELECT principal, can_read, can_send, can_attachments, conversation_ids_json, updated_at, revoked_at
                FROM grants WHERE principal = ?
                """)
            stmt.bind(1, principal)
            guard try stmt.step() else { return nil }
            let ids: [String]? = stmt.isNull(4) ? nil : (try? JSONDecoder().decode([String].self, from: Data(stmt.text(4).utf8)))
            return MessageGrant(principal: stmt.text(0), canRead: stmt.int64(1) == 1, canSend: stmt.int64(2) == 1,
                                canAttachments: stmt.int64(3) == 1, conversationIds: ids,
                                updatedAt: MessageTime.date(ms: stmt.int64(5)), revoked: !stmt.isNull(6))
        }
    }

    func saveGrant(_ grant: MessageGrant) throws {
        try withOpen { db, _ in
            let stmt = try db.prepare("""
                INSERT INTO grants (principal, can_read, can_send, can_attachments, conversation_ids_json, updated_at, revoked_at)
                VALUES (?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(principal) DO UPDATE SET
                    can_read = excluded.can_read, can_send = excluded.can_send, can_attachments = excluded.can_attachments,
                    conversation_ids_json = excluded.conversation_ids_json, updated_at = excluded.updated_at,
                    revoked_at = excluded.revoked_at
                """)
            stmt.bind(1, grant.principal)
            stmt.bind(2, grant.canRead ? 1 : 0)
            stmt.bind(3, grant.canSend ? 1 : 0)
            stmt.bind(4, grant.canAttachments ? 1 : 0)
            if let ids = grant.conversationIds {
                stmt.bind(5, String(decoding: try JSONEncoder().encode(ids), as: UTF8.self))
            } else {
                stmt.bindNull(5)
            }
            stmt.bind(6, MessageTime.ms(grant.updatedAt))
            if grant.revoked { stmt.bind(7, MessageTime.ms(grant.updatedAt)) } else { stmt.bindNull(7) }
            try stmt.stepDone()
        }
    }

    func allGrants() throws -> [MessageGrant] {
        let principals: [String] = try withOpen { db, _ in
            let stmt = try db.prepare("SELECT principal FROM grants ORDER BY principal")
            var out: [String] = []
            while try stmt.step() { out.append(stmt.text(0)) }
            return out
        }
        return try principals.compactMap { try grant(for: $0) }
    }

    // MARK: - Access requests (answered on the iPhone, plan I4)

    func addAccessRequest(_ request: MessageAccessRequest) throws {
        try withOpen { db, _ in
            let stmt = try db.prepare("""
                INSERT INTO access_requests (principal, scopes_json, reason, requested_at) VALUES (?, ?, ?, ?)
                ON CONFLICT(principal) DO UPDATE SET scopes_json = excluded.scopes_json, reason = excluded.reason,
                    requested_at = excluded.requested_at
                """)
            stmt.bind(1, request.principal)
            stmt.bind(2, String(decoding: try JSONEncoder().encode(request.scopes), as: UTF8.self))
            if let reason = request.reason { stmt.bind(3, reason) } else { stmt.bindNull(3) }
            stmt.bind(4, MessageTime.ms(request.requestedAt))
            try stmt.stepDone()
        }
    }

    func accessRequests() throws -> [MessageAccessRequest] {
        try withOpen { db, _ in
            let stmt = try db.prepare("SELECT principal, scopes_json, reason, requested_at FROM access_requests ORDER BY requested_at DESC")
            var out: [MessageAccessRequest] = []
            while try stmt.step() {
                out.append(MessageAccessRequest(
                    principal: stmt.text(0),
                    scopes: (try? JSONDecoder().decode([String].self, from: Data(stmt.text(1).utf8))) ?? [],
                    reason: stmt.isNull(2) ? nil : stmt.text(2),
                    requestedAt: MessageTime.date(ms: stmt.int64(3))))
            }
            return out
        }
    }

    func removeAccessRequest(principal: String) throws {
        try withOpen { db, _ in
            let stmt = try db.prepare("DELETE FROM access_requests WHERE principal = ?")
            stmt.bind(1, principal)
            try stmt.stepDone()
        }
    }

    // MARK: - Open

    private func withOpen<T>(_ body: (MessageSQLite, MessageCrypto) throws -> T) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        if db == nil || crypto == nil { try open() }
        guard let db, let crypto else { throw MessageStoreError.locked }
        return try body(db, crypto)
    }

    /// Opens (creating on first use) with complete file protection. Fails with
    /// `.locked` while protected data is unavailable.
    private func open() throws {
        let fm = FileManager.default
        try fm.createDirectory(at: directory, withIntermediateDirectories: true, attributes: nil)
        try Self.protect(directory)
        let key = try keyProvider.rootKey()
        let flags = SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX | Self.openFileProtectionComplete
        let conn: MessageSQLite
        do {
            conn = try MessageSQLite(path: fileURL.path, flags: flags)
        } catch MessageSQLite.OpenError.code(let code) {
            // SQLITE_AUTH / SQLITE_IOERR / SQLITE_CANTOPEN while locked.
            throw (code == SQLITE_AUTH || code == SQLITE_CANTOPEN || (code & 0xff) == SQLITE_IOERR)
                ? MessageStoreError.locked : MessageStoreError.sqlite("open failed (\(code))")
        }
        try conn.exec("PRAGMA journal_mode = DELETE")
        try conn.exec("PRAGMA secure_delete = ON")
        try conn.exec("PRAGMA temp_store = MEMORY")
        try conn.exec("PRAGMA foreign_keys = ON")
        try conn.exec(Self.schema)
        try Self.migrate(conn)
        try Self.protect(fileURL)
        db = conn
        crypto = MessageCrypto(rootKey: key)
    }

    /// `NSFileProtectionComplete` + excluded from backup, on the folder (new
    /// files such as the rollback journal inherit it) and on the file.
    private static func protect(_ url: URL) throws {
        if FileManager.default.fileExists(atPath: url.path) {
            #if targetEnvironment(simulator)
            // The Simulator has no data protection; it may refuse the attribute.
            try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: url.path)
            #else
            try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: url.path)
            #endif
        }
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        var mutable = url
        try mutable.setResourceValues(values)
    }

    /// Apple's SQLite open flag for complete protection (sqlite3.h on Apple
    /// platforms; not always exported to Swift).
    private static let openFileProtectionComplete: Int32 = 0x0010_0000

    private static let schema = """
        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', '1');
        CREATE TABLE IF NOT EXISTS conversations (
            id TEXT PRIMARY KEY,
            title_sealed BLOB NOT NULL,
            is_group INTEGER NOT NULL DEFAULT 0,
            service TEXT NOT NULL DEFAULT 'imessage',
            is_contact INTEGER NOT NULL DEFAULT 0,
            shared INTEGER NOT NULL DEFAULT 0,
            last_message_at INTEGER,
            message_count INTEGER NOT NULL DEFAULT 0,
            updated_at INTEGER NOT NULL,
            handle_sealed BLOB);
        CREATE TABLE IF NOT EXISTS messages (
            id TEXT PRIMARY KEY,
            conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
            date_ms INTEGER NOT NULL,
            from_me INTEGER NOT NULL,
            sender_sealed BLOB NOT NULL,
            body_sealed BLOB NOT NULL,
            attachments_json TEXT,
            imported_at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS messages_by_chat ON messages (conversation_id, date_ms DESC, id DESC);
        CREATE TABLE IF NOT EXISTS grants (
            principal TEXT PRIMARY KEY,
            can_read INTEGER NOT NULL,
            can_send INTEGER NOT NULL,
            can_attachments INTEGER NOT NULL,
            conversation_ids_json TEXT,
            updated_at INTEGER NOT NULL,
            revoked_at INTEGER);
        CREATE TABLE IF NOT EXISTS access_requests (
            principal TEXT PRIMARY KEY,
            scopes_json TEXT NOT NULL,
            reason TEXT,
            requested_at INTEGER NOT NULL);
        """

    /// Additive columns for stores created before they existed.
    private static func migrate(_ db: MessageSQLite) throws {
        let info = try db.prepare("PRAGMA table_info(conversations)")
        var columns: Set<String> = []
        while try info.step() { columns.insert(info.text(1)) }
        if !columns.contains("handle_sealed") {
            try db.exec("ALTER TABLE conversations ADD COLUMN handle_sealed BLOB")
        }
    }

    private func meta(_ db: MessageSQLite, _ key: String) throws -> String? {
        let stmt = try db.prepare("SELECT value FROM meta WHERE key = ?")
        stmt.bind(1, key)
        return try stmt.step() ? stmt.text(0) : nil
    }

    private func setMeta(_ db: MessageSQLite, _ key: String, _ value: String) throws {
        let stmt = try db.prepare("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        stmt.bind(1, key)
        stmt.bind(2, value)
        try stmt.stepDone()
    }
}

private extension MessageCrypto {
    func conversationId(_ key: String) -> String { opaqueId(prefix: "c_", ["conv", key]) }

    /// Source id when the shortcut gives one; otherwise a fingerprint of the
    /// message plus its tie-breaker (the how-many-th identical message in this
    /// payload), so two real "ok"s in the same second stay two rows and a
    /// re-import of the same window maps onto the same ids.
    func messageId(_ r: MessageImportRecord) -> String {
        if let source = r.sourceId { return opaqueId(prefix: "m_", ["src", r.conversationKey, source]) }
        let seconds = String(Int64(r.date.timeIntervalSince1970.rounded(.down)))
        return opaqueId(prefix: "m_", ["fp", r.conversationKey, seconds, r.fromMe ? "1" : "0", r.sender, r.body, String(r.tieBreaker)])
    }
}

// MARK: - Minimal SQLite wrapper (not thread-safe; callers hold a lock)

final class MessageSQLite {
    enum OpenError: Error { case code(Int32) }

    let handle: OpaquePointer

    init(path: String, flags: Int32) throws {
        var h: OpaquePointer?
        let rc = sqlite3_open_v2(path, &h, flags, nil)
        guard rc == SQLITE_OK, let h else {
            if let h { sqlite3_close_v2(h) }
            throw OpenError.code(rc)
        }
        handle = h
        sqlite3_extended_result_codes(h, 1)
    }

    /// A private in-memory database (the search index).
    convenience init(memory: ()) throws {
        try self.init(path: ":memory:", flags: SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_PRIVATECACHE)
    }

    deinit { sqlite3_close_v2(handle) }

    var changes: Int { Int(sqlite3_changes(handle)) }
    var lastError: String { String(cString: sqlite3_errmsg(handle)) }

    func exec(_ sql: String) throws {
        guard sqlite3_exec(handle, sql, nil, nil, nil) == SQLITE_OK else { throw MessageStoreError.sqlite(lastError) }
    }

    func prepare(_ sql: String) throws -> MessageStatement {
        var stmt: OpaquePointer?
        guard sqlite3_prepare_v2(handle, sql, -1, &stmt, nil) == SQLITE_OK, let stmt else {
            throw MessageStoreError.sqlite(lastError)
        }
        return MessageStatement(stmt, db: self)
    }

    /// BEGIN IMMEDIATE … COMMIT; any throw rolls the whole thing back.
    func transaction<T>(_ body: () throws -> T) throws -> T {
        try exec("BEGIN IMMEDIATE")
        do {
            let value = try body()
            try exec("COMMIT")
            return value
        } catch {
            try? exec("ROLLBACK")
            throw error
        }
    }
}

final class MessageStatement {
    private let stmt: OpaquePointer
    private let db: MessageSQLite
    private static let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)

    init(_ stmt: OpaquePointer, db: MessageSQLite) {
        self.stmt = stmt
        self.db = db
    }

    deinit { sqlite3_finalize(stmt) }

    func reset() {
        sqlite3_reset(stmt)
        sqlite3_clear_bindings(stmt)
    }

    func bind(_ i: Int32, _ value: String) { sqlite3_bind_text(stmt, i, value, -1, Self.transient) }
    func bind(_ i: Int32, _ value: Int64) { sqlite3_bind_int64(stmt, i, value) }
    func bind(_ i: Int32, _ value: Int) { sqlite3_bind_int64(stmt, i, Int64(value)) }
    func bind(_ i: Int32, _ value: Data) {
        _ = value.withUnsafeBytes { raw in
            sqlite3_bind_blob(stmt, i, raw.baseAddress, Int32(value.count), Self.transient)
        }
    }
    func bindNull(_ i: Int32) { sqlite3_bind_null(stmt, i) }

    /// true = a row is ready; false = done.
    func step() throws -> Bool {
        switch sqlite3_step(stmt) {
        case SQLITE_ROW: return true
        case SQLITE_DONE: return false
        default: throw MessageStoreError.sqlite(db.lastError)
        }
    }

    func stepDone() throws {
        guard sqlite3_step(stmt) == SQLITE_DONE else { throw MessageStoreError.sqlite(db.lastError) }
    }

    func isNull(_ col: Int32) -> Bool { sqlite3_column_type(stmt, col) == SQLITE_NULL }
    func int64(_ col: Int32) -> Int64 { sqlite3_column_int64(stmt, col) }
    func text(_ col: Int32) -> String {
        guard let c = sqlite3_column_text(stmt, col) else { return "" }
        return String(cString: c)
    }
    func blob(_ col: Int32) -> Data {
        let count = Int(sqlite3_column_bytes(stmt, col))
        guard count > 0, let p = sqlite3_column_blob(stmt, col) else { return Data() }
        return Data(bytes: p, count: count)
    }
}
