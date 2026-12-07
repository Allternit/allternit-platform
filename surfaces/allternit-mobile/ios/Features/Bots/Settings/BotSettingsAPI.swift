import Foundation

// Bot settings hub data (Shell IA 1I1-4; web allternit-ai src/lib/bots/bot-settings-api.ts).
//   GET      /api/v1/bots/:bot_id/triggers     (platform #3757)
//   GET|PUT  /api/v1/bots/:bot_id/abilities    (platform #3760)
//   GET|PUT  /api/v1/agents/:id/behavior       (platform #3762)
// Every load ends in one plain state: ready, signed out (401/403), not on this
// runtime yet (404 / 428 / 503 runtime_unavailable from an older runtime), or failed.

enum BotLoad<T> {
    case loading
    case ready(T)
    case signedOut
    case unavailable
    case failed(String)

    var value: T? {
        if case .ready(let v) = self { return v }
        return nil
    }

    static func failure(_ error: Error) -> BotLoad<T> {
        if case APIError.httpError(let status, let message) = error {
            if status == 401 || status == 403 { return .signedOut }
            if status == 404 || status == 428 { return .unavailable }
            if status == 503, (message ?? "").contains("runtime_unavailable") { return .unavailable }
        }
        return .failed(error.localizedDescription)
    }
}

// MARK: - Triggers

struct BotTrigger: Decodable, Identifiable, Hashable {
    enum Kind: String, CaseIterable { case schedule, webhook, connectorEvent = "connector_event" }

    var kind: String
    var id: String
    var name: String
    var status: String
    var lastFiredAt: String?
    var errorReason: String?
    var cron: String?
    var nextRunAt: String?
    var source: String?
    var event: String?

    var key: String { "\(kind):\(id)" }
}

// MARK: - Abilities + permission level

enum BotPermissionLevel: String, CaseIterable, Identifiable {
    case ask, lowRisk = "low_risk", all
    var id: String { rawValue }

    /// A bot with no stored level runs at low_risk: how every bot ran before levels.
    static let `default`: BotPermissionLevel = .lowRisk

    var label: String {
        switch self {
        case .ask: return "Ask every time"
        case .lowRisk: return "Allow low-risk"
        case .all: return "Allow all"
        }
    }

    var line: String {
        switch self {
        case .ask: return "Safest. Every send, change and run waits for you."
        case .lowRisk: return "Searching, reading and drafting run on their own. Sending, paying, deleting and running code ask first."
        case .all: return "Nothing asks. Use on a bot that works in its own sandbox."
        }
    }
}

struct BotAbilities: Decodable {
    struct Connector: Decodable, Hashable { var id: String; var name: String?; var status: String? }
    struct MCPServer: Decodable, Hashable { var id: String; var name: String?; var bound: Bool? }
    struct Tools: Decodable { var allowed: [String]?; var permissions: [String: String]? }

    var connectors: [Connector]
    var mcpServers: [MCPServer]
    var bindingCount: Int
    var skills: [String]
    var plugins: [String]
    var tools: [String]
    var permissionLevel: BotPermissionLevel

    private enum CodingKeys: String, CodingKey {
        case connectors, skills, plugins, tools
        case mcpServers = "mcp_servers", bindings = "connector_bindings", permissionLevel = "permission_level"
    }

    private struct AnyDecodable: Decodable {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        connectors = (try? c.decodeIfPresent([Connector].self, forKey: .connectors)) ?? []
        mcpServers = (try? c.decodeIfPresent([MCPServer].self, forKey: .mcpServers)) ?? []
        bindingCount = ((try? c.decodeIfPresent([AnyDecodable].self, forKey: .bindings)) ?? nil)?.count ?? 0
        skills = (try? c.decodeIfPresent([String].self, forKey: .skills)) ?? []
        plugins = (try? c.decodeIfPresent([String].self, forKey: .plugins)) ?? []
        tools = ((try? c.decodeIfPresent(Tools.self, forKey: .tools)) ?? nil)?.allowed ?? []
        let raw = (try? c.decodeIfPresent(String.self, forKey: .permissionLevel)) ?? nil
        permissionLevel = raw.flatMap(BotPermissionLevel.init(rawValue:)) ?? .default
    }

    /// The hub row's value: "No limits" or "n added" (web BotSettingsHub).
    var addedCount: Int { connectors.count + skills.count + plugins.count + tools.count + bindingCount }
}

/// PUT body: only the fields being changed.
struct BotAbilitiesPatch: Encodable {
    var connectors: [String]?
    var skills: [String]?
    var plugins: [String]?
    var permissionLevel: String?

    private enum CodingKeys: String, CodingKey { case connectors, skills, plugins, permissionLevel = "permission_level" }
}

// MARK: - Behavior

enum BehaviorStop: String, CaseIterable { case less, `default`, more }

enum BehaviorField: String, CaseIterable, Identifiable {
    case warmth, enthusiasm, headers, emoji
    var id: String { rawValue }

    var label: String {
        switch self {
        case .warmth: return "Warmth"
        case .enthusiasm: return "Enthusiasm"
        case .headers: return "Headers and lists"
        case .emoji: return "Emoji"
        }
    }
    // Words match web BEHAVIOR_CONTROLS (MemoryBehaviorView), used by the
    // bot's Behavior and by Settings › Memory › Behavior.
    var less: String {
        switch self {
        case .warmth: return "Cooler"
        case .enthusiasm: return "Calmer"
        case .headers: return "Fewer"
        case .emoji: return "Less"
        }
    }
    var more: String {
        switch self {
        case .warmth: return "Warmer"
        case .enthusiasm: return "Livelier"
        case .headers, .emoji: return "More"
        }
    }
    /// The status line's words ("Fewer lists", "No emoji").
    var lessShort: String {
        switch self {
        case .headers: return "Fewer lists"
        case .emoji: return "No emoji"
        default: return less
        }
    }
    var moreShort: String {
        switch self {
        case .headers: return "More lists"
        case .emoji: return "More emoji"
        default: return more
        }
    }
    func word(_ stop: BehaviorStop) -> String {
        switch stop {
        case .less: return less
        case .more: return more
        case .default: return "Default"
        }
    }
}

struct BotBehavior: Decodable {
    var stops: [BehaviorField: BehaviorStop]
    var instructions: String
    /// The bot sets something of its own (`style`); false = it inherits Gizzi.
    var setsOwn: Bool

    private struct Effective: Decodable {
        var warmth: String?; var enthusiasm: String?; var headers: String?; var emoji: String?; var instructions: String?
    }
    private enum CodingKeys: String, CodingKey { case effective, style }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let own = (try? c.decodeIfPresent(Effective.self, forKey: .style)) ?? nil
        setsOwn = [own?.warmth, own?.enthusiasm, own?.headers, own?.emoji].contains { ($0 ?? "default") != "default" }
            || !(own?.instructions ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let e = (try? c.decodeIfPresent(Effective.self, forKey: .effective)) ?? nil
        func stop(_ raw: String?) -> BehaviorStop { raw.flatMap(BehaviorStop.init(rawValue:)) ?? .default }
        stops = [.warmth: stop(e?.warmth), .enthusiasm: stop(e?.enthusiasm), .headers: stop(e?.headers), .emoji: stop(e?.emoji)]
        instructions = e?.instructions ?? ""
    }

    func stop(_ field: BehaviorField) -> BehaviorStop { stops[field] ?? .default }
}

// MARK: - Client

enum BotSettingsClient {
    private static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))) ?? id
    }

    private static func put<T: Decodable, B: Encodable>(_ path: String, body: B) async throws -> T {
        let client = APIClient.shared
        var request = try await client.authorizedRequest(path: path, method: "PUT")
        request.httpBody = try JSONEncoder().encode(body)
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
        do { return try JSONDecoder().decode(T.self, from: data) } catch { throw APIError.decoding(error) }
    }

    static func triggers(botId: String) async throws -> [BotTrigger] {
        struct Envelope: Decodable {
            var triggers: [BotTrigger]?
        }
        let r: Envelope = try await APIClient.shared.get(path: "bots/\(escape(botId))/triggers")
        return r.triggers ?? []
    }

    private struct AbilitiesEnvelope: Decodable { var abilities: BotAbilities }

    static func abilities(botId: String) async throws -> BotAbilities {
        let r: AbilitiesEnvelope = try await APIClient.shared.get(path: "bots/\(escape(botId))/abilities")
        return r.abilities
    }

    static func saveAbilities(botId: String, _ patch: BotAbilitiesPatch) async throws -> BotAbilities {
        let r: AbilitiesEnvelope = try await put("bots/\(escape(botId))/abilities", body: patch)
        return r.abilities
    }

    static func behavior(botId: String) async throws -> BotBehavior {
        try await APIClient.shared.get(path: "agents/\(escape(botId))/behavior")
    }

    /// Only the changed keys; anything left at Default follows the user's own Behavior.
    static func saveBehavior(botId: String, style: [String: String]) async throws -> BotBehavior {
        try await put("agents/\(escape(botId))/behavior", body: ["style": style])
    }
}
