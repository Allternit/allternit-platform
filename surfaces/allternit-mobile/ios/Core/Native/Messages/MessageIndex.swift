import Foundation
import SQLite3

/// One search hit (contract §4 `device.messages.search`).
struct MessageSearchHit: Sendable, Equatable {
    let conversationId: String
    let messageId: String
    let date: Date
    let fromMe: Bool
    let sender: String
    let snippet: String
}

/// Full-text search over decrypted messages, in memory only (plan D5).
///
/// FTS5 cannot index ciphertext, so this index holds plaintext and must never
/// touch disk: it lives in a private `:memory:` database with
/// `temp_store = MEMORY`, is rebuilt from the sealed rows on first use, and is
/// dropped when protected data goes away (the phone locks). Not thread-safe:
/// `MessageStore` calls it under its own lock.
final class MessageIndex {
    private var db: MessageSQLite?
    private(set) var isBuilt = false

    /// Drops the index and its plaintext.
    func purge() {
        db = nil
        isBuilt = false
    }

    func rebuild(_ messages: [StoredMessage]) throws {
        purge()
        let fresh = try MessageSQLite(memory: ())
        try fresh.exec("PRAGMA temp_store = MEMORY")
        try fresh.exec("""
            CREATE VIRTUAL TABLE fts USING fts5(
                body, sender UNINDEXED, mid UNINDEXED, cid UNINDEXED, date_ms UNINDEXED, from_me UNINDEXED,
                tokenize = 'unicode61 remove_diacritics 2')
            """)
        db = fresh
        try add(messages)
        isBuilt = true
    }

    /// Adds rows just imported (only when built; otherwise the next search
    /// builds from the store anyway).
    func add(_ messages: [StoredMessage]) throws {
        guard let db, !messages.isEmpty else { return }
        try db.transaction {
            let stmt = try db.prepare("INSERT INTO fts(body, sender, mid, cid, date_ms, from_me) VALUES (?, ?, ?, ?, ?, ?)")
            for m in messages {
                stmt.reset()
                stmt.bind(1, m.body)
                stmt.bind(2, m.sender)
                stmt.bind(3, m.id)
                stmt.bind(4, m.conversationId)
                stmt.bind(5, MessageTime.ms(m.date))
                stmt.bind(6, m.fromMe ? 1 : 0)
                try stmt.stepDone()
            }
        }
    }

    func remove(conversationId: String) throws {
        guard let db else { return }
        let stmt = try db.prepare("DELETE FROM fts WHERE cid = ?")
        stmt.bind(1, conversationId)
        try stmt.stepDone()
    }

    /// Newest first. `conversationIds` is the caller's allowed set and is
    /// always applied; an empty set returns nothing.
    func search(_ query: String, conversationIds: Set<String>, since: Date?, until: Date?, limit: Int) throws -> [MessageSearchHit] {
        guard let db, !conversationIds.isEmpty, let match = Self.matchExpression(query) else { return [] }
        let placeholders = Array(repeating: "?", count: conversationIds.count).joined(separator: ",")
        var sql = """
            SELECT cid, mid, date_ms, from_me, sender, snippet(fts, 0, '', '', '…', 16)
            FROM fts WHERE fts MATCH ? AND cid IN (\(placeholders))
            """
        if since != nil { sql += " AND CAST(date_ms AS INTEGER) >= ?" }
        if until != nil { sql += " AND CAST(date_ms AS INTEGER) <= ?" }
        sql += " ORDER BY CAST(date_ms AS INTEGER) DESC LIMIT ?"
        let stmt = try db.prepare(sql)
        var i: Int32 = 1
        stmt.bind(i, match); i += 1
        for id in conversationIds.sorted() { stmt.bind(i, id); i += 1 }
        if let since { stmt.bind(i, MessageTime.ms(since)); i += 1 }
        if let until { stmt.bind(i, MessageTime.ms(until)); i += 1 }
        stmt.bind(i, Int64(limit))
        var hits: [MessageSearchHit] = []
        while try stmt.step() {
            hits.append(MessageSearchHit(
                conversationId: stmt.text(0), messageId: stmt.text(1),
                date: MessageTime.date(ms: stmt.int64(2)), fromMe: stmt.int64(3) == 1,
                sender: stmt.text(4), snippet: stmt.text(5)))
        }
        return hits
    }

    /// Turns what a person or agent typed into a safe FTS5 expression: every
    /// word quoted (so `AND`, `"`, `*`, `:` are plain text) and matched as a
    /// prefix, all words required. nil when nothing searchable is left.
    static func matchExpression(_ query: String) -> String? {
        let words = query
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }
            .prefix(32)
        guard !words.isEmpty else { return nil }
        return words.map { "\"\($0)\"*" }.joined(separator: " ")
    }
}
