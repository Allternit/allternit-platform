import Foundation

// The memory hub client (Shell IA 2I1-5; web allternit-ai src/lib/memory/memory-api.ts).
// Settings › Memory and the bot Memory page both go through here. Each saved
// entry carries a `store:id` ref, and the ref picks the route:
//   drive → /memory/drive/entries/:id   (PATCH, DELETE)
//   facts → /memory/v2/facts/:id        (PATCH returns the new id, DELETE)
//   bot   → /cowork/memory/:id          (PATCH, DELETE)
// Summary:  GET /memory/summary, POST …/regenerate, …/ask, …/undo  (?bot=<id> scopes to one bot)
// Reflect:  GET /reflect?period=&tz_offset_minutes=, POST /reflect/generate, DELETE /reflect
// Behavior: GET|PUT /agent-preferences `style` (yours); a bot's is BotSettingsClient.behavior.
// Regenerate, ask and generate spend model tokens on the user's brain: call
// them only from a tap.

/// One saved memory (`GET /memory/saved` row).
struct SavedMemory: Decodable, Identifiable, Equatable, Sendable {
    /// `drive`, `facts` or `bot`.
    let store: String
    var id: String
    var ref: String
    var text: String
    let createdAt: String?

    enum CodingKeys: String, CodingKey {
        case store, id, ref, text
        case createdAt = "created_at"
    }

    /// What the bot keeps under its own principal (the bot page's "About <bot>").
    var isBotOwn: Bool { store == "bot" }
}

struct MemorySummarySection: Decodable, Equatable, Sendable {
    let title: String
    let body: String

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = (try? c.decodeIfPresent(String.self, forKey: .title)) ?? ""
        body = (try? c.decodeIfPresent(String.self, forKey: .body)) ?? ""
    }
    private enum CodingKeys: String, CodingKey { case title, body }
}

/// SUMMARY.md as the runtime engine writes it.
struct MemorySummary: Decodable, Equatable, Sendable {
    let overview: String
    let sections: [MemorySummarySection]
    let updatedAt: String?
    /// The entries changed since it was written.
    let stale: Bool
    /// How many saved memories it was written from.
    let entryCount: Int

    private enum CodingKeys: String, CodingKey {
        case overview, sections, stale
        case updatedAt = "updated_at"
        case entryCount = "entry_count"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        overview = (try? c.decodeIfPresent(String.self, forKey: .overview)) ?? ""
        sections = (try? c.decodeIfPresent([MemorySummarySection].self, forKey: .sections)) ?? []
        updatedAt = try? c.decodeIfPresent(String.self, forKey: .updatedAt)
        stale = (try? c.decodeIfPresent(Bool.self, forKey: .stale)) ?? false
        entryCount = (try? c.decodeIfPresent(Int.self, forKey: .entryCount)) ?? 0
    }

    /// Nothing written: no overview and no section with text.
    var isEmpty: Bool {
        overview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !sections.contains { !$0.body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    }
}

struct MemoryAskResult: Decodable, Sendable {
    struct Change: Decodable, Sendable {
        let op: String
        let id: String
    }
    let changes: [Change]
    let undoToken: String?

    private enum CodingKeys: String, CodingKey {
        case changes
        case undoToken = "undo_token"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        changes = (try? c.decodeIfPresent([Change].self, forKey: .changes)) ?? []
        undoToken = try? c.decodeIfPresent(String.self, forKey: .undoToken)
    }
}

/// A person, project or other thing memory learned from chats (memory v2 entities; read only).
struct LearnedEntity: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let type: String?
    let summary: String?
}

// MARK: - Reflect

enum ReflectPeriod: String, CaseIterable, Identifiable, Sendable {
    case month = "30d", quarter = "90d", year = "365d"
    var id: String { rawValue }

    var label: String {
        switch self {
        case .month: return "Past month"
        case .quarter: return "Past 3 months"
        case .year: return "Past year"
        }
    }

    /// "Your past <word>".
    var word: String {
        switch self {
        case .month: return "month"
        case .quarter: return "three months"
        case .year: return "year"
        }
    }
}

struct ReflectStats: Decodable, Equatable, Sendable {
    let mostActiveDay: String?
    /// Local hour 0-23 with the most replies.
    let peakHour: Int?
    let conversations: Int?
    let daysActive: Int?

    private enum CodingKeys: String, CodingKey {
        case conversations
        case mostActiveDay = "most_active_day"
        case peakHour = "peak_hour"
        case daysActive = "days_active"
    }
}

struct ReflectPoint: Decodable, Equatable, Sendable {
    let day: String
    let value: Double
}

struct ReflectTopic: Decodable, Equatable, Sendable {
    let label: String
    let percent: Double
    let description: String?
}

struct Reflection: Decodable, Equatable, Sendable {
    let text: String
    let topics: [ReflectTopic]?
    let generatedAt: String?
    let title: String?
    let prompts: [String]?

    private enum CodingKeys: String, CodingKey {
        case text, topics, title, prompts
        case generatedAt = "generated_at"
    }
}

struct ReflectSeries: Decodable, Equatable, Sendable {
    let conversationsPerDay: [ReflectPoint]?

    private enum CodingKeys: String, CodingKey { case conversationsPerDay = "conversations_per_day" }
}

struct ReflectData: Decodable, Equatable, Sendable {
    let stats: ReflectStats?
    let series: ReflectSeries?
    let reflection: Reflection?

    /// A written reflection with text.
    var hasStory: Bool { !(reflection?.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true) }
    /// No chats in the period and nothing written: the Empty state.
    var isEmptyPeriod: Bool { (stats?.conversations ?? 0) == 0 && !hasStory }
}

// MARK: - Behavior (yours)

/// How Gizzi responds: four three-stop controls and instructions (agent-preferences `style`).
struct UserBehaviorStyle: Equatable, Sendable {
    var stops: [BehaviorField: BehaviorStop]
    var instructions: String

    func stop(_ field: BehaviorField) -> BehaviorStop { stops[field] ?? .default }

    /// The Memory page's Behavior line: "Default", or what differs.
    var line: String {
        var parts = BehaviorField.allCases.compactMap { f -> String? in
            switch stop(f) {
            case .less: return f.lessShort
            case .more: return f.moreShort
            case .default: return nil
            }
        }
        if !instructions.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { parts.append("Instructions") }
        if parts.isEmpty { return "Default" }
        return parts.count <= 2 ? parts.joined(separator: " · ") : "\(parts.count) changes"
    }
}

// MARK: - Failures

/// Every memory call ends in one plain state.
enum MemoryHubFailure: Equatable {
    case signedOut
    /// No computer paired / engine down (memory lives on the computer).
    case noEngine
    /// The runtime predates the route (404).
    case oldRuntime
    case failed(String)

    static func from(_ error: Error) -> MemoryHubFailure {
        if case APIError.httpError(let status, _) = error {
            if status == 401 || status == 403 { return .signedOut }
            if status == 404 { return .oldRuntime }
        }
        if memoryNeedsComputer(error) { return .noEngine }
        return .failed(FriendlyErrorMessage.from(error))
    }

    /// Words for an edit or forget that failed.
    static func editText(_ error: Error) -> String {
        if case APIError.httpError(let status, _) = error {
            if status == 400 { return "Memories can't hold secrets such as passwords, keys or card numbers." }
            if status == 404 { return "That memory is already gone." }
        }
        switch from(error) {
        case .signedOut: return "Sign in to Allternit to see and change your memory."
        case .noEngine: return "Memory needs a running computer or Allternit Cloud. Start one and try again."
        case .oldRuntime: return "That kind of memory can't be changed here."
        case .failed: return "Couldn't reach memory. Try again."
        }
    }
}

// MARK: - Client

enum MemoryHubClient {
    private static var client: APIClient { .shared }

    private static func botQuery(_ botId: String?, _ prefix: String = "?") -> String {
        guard let botId, !botId.isEmpty else { return "" }
        return "\(prefix)bot=\(settingsQueryValue(botId))"
    }

    private static func send<T: Decodable, B: Encodable>(_ path: String, method: String, body: B) async throws -> T {
        var request = try await client.authorizedRequest(path: path, method: method)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(body)
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data, method: method)
        do { return try JSONDecoder().decode(T.self, from: data) } catch { throw APIError.decoding(error) }
    }

    /// Split `store:id` (the id may hold colons).
    static func parseRef(_ ref: String) -> (store: String, id: String)? {
        guard let i = ref.firstIndex(of: ":"), i != ref.startIndex else { return nil }
        let store = String(ref[..<i]), id = String(ref[ref.index(after: i)...])
        guard !id.isEmpty, ["drive", "facts", "bot"].contains(store) else { return nil }
        return (store, id)
    }

    // MARK: Saved

    static func listSaved(botId: String? = nil) async throws -> [SavedMemory] {
        struct Envelope: Decodable { let entries: [SavedMemory]? }
        let r: Envelope = try await client.get(path: "memory/saved\(botQuery(botId))")
        return r.entries ?? []
    }

    /// Edit one entry in the store its ref names. Returns the (possibly new) ref:
    /// a fact edit supersedes the fact and gets a new id.
    static func editEntry(ref: String, text: String) async throws -> String {
        guard let parsed = parseRef(ref) else { throw APIError.httpError(statusCode: 400, message: "unsupported") }
        let store = parsed.store, id = parsed.id
        let seg = settingsPathSegment(id)
        switch store {
        case "bot":
            try await client.patch(path: "cowork/memory/\(seg)", body: ["content": text])
            return ref
        case "facts":
            struct Reply: Decodable { let id: String? }
            let r: Reply = try await send("memory/v2/facts/\(seg)", method: "PATCH", body: ["fact": text])
            return "facts:\(r.id ?? id)"
        default:
            try await client.patch(path: "memory/drive/entries/\(seg)", body: ["text": text])
            return ref
        }
    }

    /// Forget one entry. A 404 means it is already gone.
    static func deleteEntry(ref: String) async throws {
        guard let parsed = parseRef(ref) else { throw APIError.httpError(statusCode: 400, message: "unsupported") }
        let store = parsed.store, id = parsed.id
        let seg = settingsPathSegment(id)
        switch store {
        case "bot": try await client.delete(path: "cowork/memory/\(seg)")
        case "facts": try await client.delete(path: "memory/v2/facts/\(seg)")
        default: try await client.delete(path: "memory/drive/entries/\(seg)")
        }
    }

    /// Tell Allternit something to remember (`POST /memory/v2/retain`, explicit).
    /// Returns how many facts it made (0 = already in memory), nil when the reply has no count.
    static func remember(_ text: String) async throws -> Int? {
        struct Body: Encodable { let role = "user"; let content: String; let explicit = true }
        struct Reply: Decodable { let facts: Int? }
        let r: Reply = try await client.post(path: "memory/v2/retain", body: Body(content: text))
        return r.facts
    }

    /// People, projects and other things memory learned (read only). [] on any failure.
    static func learnedEntities(limit: Int = 50) async -> [LearnedEntity] {
        struct Envelope: Decodable { let entities: [LearnedEntity]? }
        let r: Envelope? = try? await client.get(path: "memory/v2/entities?limit=\(limit)")
        return r?.entities ?? []
    }

    // MARK: Bot memory extras

    /// Share a bot's entry with every bot (`POST /cowork/memory/:id/promote`).
    static func shareWithEveryBot(id: String) async throws {
        try await client.post(path: "cowork/memory/\(settingsPathSegment(id))/promote", body: ["scope": "global"])
    }

    /// Tidy now: merge repeats, drop stale entries.
    static func tidyBotMemory(botId: String) async throws -> (merged: Int, dropped: Int) {
        struct Reply: Decodable { let merged: Int?; let dropped: Int? }
        let r: Reply = try await client.post(path: "cowork/memory/curate", body: ["botId": botId])
        return (r.merged ?? 0, r.dropped ?? 0)
    }

    // MARK: Summary

    static func summary(botId: String? = nil) async throws -> MemorySummary {
        try await client.get(path: "memory/summary\(botQuery(botId))")
    }

    /// Spends model tokens; only from a tap.
    static func regenerate(botId: String? = nil) async throws -> MemorySummary {
        try await client.post(path: "memory/summary/regenerate\(botQuery(botId))", body: [String: String]())
    }

    /// Say what to add, change or forget; the undo token lasts 15 minutes.
    static func ask(_ text: String, botId: String? = nil) async throws -> MemoryAskResult {
        try await client.post(path: "memory/summary/ask\(botQuery(botId))", body: ["text": text])
    }

    /// A 404 means the token expired or was used.
    static func undo(token: String, botId: String? = nil) async throws {
        try await client.post(path: "memory/summary/undo\(botQuery(botId))", body: ["undo_token": token])
    }

    // MARK: Reflect

    /// Minutes east of UTC (Central time = -360).
    private static var tzOffset: Int { TimeZone.current.secondsFromGMT() / 60 }

    /// Stats and the stored reflection; no model call.
    static func reflect(_ period: ReflectPeriod) async throws -> ReflectData {
        try await client.get(path: "reflect?period=\(period.rawValue)&tz_offset_minutes=\(tzOffset)")
    }

    /// Writes a new reflection. Spends model tokens; only from a tap.
    static func generateReflect(_ period: ReflectPeriod) async throws -> ReflectData {
        struct Body: Encodable {
            let period: String
            let tzOffsetMinutes: Int
            enum CodingKeys: String, CodingKey { case period; case tzOffsetMinutes = "tz_offset_minutes" }
        }
        return try await client.post(path: "reflect/generate", body: Body(period: period.rawValue, tzOffsetMinutes: tzOffset))
    }

    /// Deletes every stored reflection.
    static func deleteReflections() async throws {
        try await client.delete(path: "reflect")
    }

    // MARK: Behavior (yours)

    private struct StyleRow: Decodable {
        var warmth: String?; var enthusiasm: String?; var headers: String?; var emoji: String?; var instructions: String?
    }
    private struct PrefsReply: Decodable { let style: StyleRow? }

    private static func style(_ r: PrefsReply) -> UserBehaviorStyle? {
        guard let s = r.style else { return nil }
        func stop(_ raw: String?) -> BehaviorStop { raw.flatMap(BehaviorStop.init(rawValue:)) ?? .default }
        return UserBehaviorStyle(
            stops: [.warmth: stop(s.warmth), .enthusiasm: stop(s.enthusiasm), .headers: stop(s.headers), .emoji: stop(s.emoji)],
            instructions: s.instructions ?? ""
        )
    }

    /// nil = the runtime predates Behavior (no `style` in the reply).
    static func userBehavior() async throws -> UserBehaviorStyle? {
        style(try await client.get(path: "agent-preferences"))
    }

    /// Only the changed keys; omitted fields keep theirs.
    static func saveUserBehavior(_ patch: [String: String]) async throws -> UserBehaviorStyle? {
        style(try await send("agent-preferences", method: "PUT", body: ["style": patch]))
    }
}
