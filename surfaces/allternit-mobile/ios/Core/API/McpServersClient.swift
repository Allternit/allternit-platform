import Foundation

/// The MCP servers on the person's computer, the way the web's Settings ›
/// MCP panel finds and changes them (allternit-ai
/// src/views/settings/McpSettingsPanel.tsx over src/plugins/fileSystem.ts
/// `scanMcps` and src/plugins/capabilityWriter.ts `createMcp` /
/// `updateCapabilityMetadata` / `toggleCapabilityEnabled` / `deleteCapability`):
///
/// - Server files: one JSON file per server in `~/.allternit/mcps`,
///   `~/.agents/mcps`, `~/.codex/mcps`. These can be added, edited, turned
///   on/off and removed.
/// - Runtime config files (`~/.config/gizzi/allternit.json`,
///   `~/.claude/settings.json`, `~/.codex/config.toml`, …): listed read-only,
///   since rewriting another tool's settings file from a phone is unsafe.
///
/// Files go over allternit-api's files routes (`CapabilitiesClient`). Live
/// status and each server's tools come from gizzi-code's MCP routes
/// (cmd/gizzi-code/src/runtime/server/routes/mcp.ts, mounted at `v1/mcp`):
///
/// - `GET  v1/mcp`                     → `{ [name]: { status, error? } }`
/// - `GET  v1/mcp/tools/catalog`       → `{ descriptors: { [qualified]: { serverName, originalName, title? } } }`
/// - `POST v1/mcp/:name/connect` / `POST v1/mcp/:name/disconnect`
final class McpServersClient: @unchecked Sendable {
    static let shared = McpServersClient()

    static let serverFolders = ["~/.allternit/mcps", "~/.agents/mcps", "~/.codex/mcps"]
    /// New servers are written here (capabilityWriter `MCPS_DIR`).
    static let newServerFolder = "~/.allternit/mcps"
    static let configFiles = [
        "~/.config/allternit-shell/allternit.json",
        "~/.config/gizzi/allternit.json",
        "~/.config/gizzi-code/allternit.json",
        "~/.claude/settings.json",
        "~/.codex/config.toml",
        "~/.gemini/mcp.json",
    ]

    private let files: CapabilitiesClient
    private let gizziBaseURL: URL

    init(files: CapabilitiesClient = .shared, gizziBaseURL: URL = AppConfig.gizziCodeBaseURL) {
        self.files = files
        self.gizziBaseURL = gizziBaseURL
    }

    // MARK: - Scanning

    /// Every server, first copy of a name wins (fileSystem.ts `getMcpDedupKey`).
    /// Throws only when no folder or config file could be read at all.
    func scan() async throws -> [McpServer] {
        var servers: [McpServer] = []
        var seen = Set<String>()
        var anySucceeded = false
        var lastError: Error?

        func add(_ server: McpServer) {
            let key = server.name.trimmingCharacters(in: .whitespaces).lowercased()
            guard seen.insert(key).inserted else { return }
            servers.append(server)
        }

        for folder in Self.serverFolders {
            let entries: [CapabilitiesClient.FileEntry]
            do {
                entries = try await files.list(folder)
                anySucceeded = true
            } catch {
                lastError = error
                continue
            }
            for entry in entries where !entry.isDirectory && entry.name.hasSuffix(".json") {
                guard let text = try? await files.read(entry.path) else { continue }
                add(Self.serverFromFile(path: entry.path, fileName: entry.name, text: text, modified: entry.modifiedAt))
            }
        }

        for configPath in Self.configFiles {
            let text: String?
            do {
                text = try await files.read(configPath)
                anySucceeded = true
            } catch {
                lastError = error
                continue
            }
            guard let text else { continue }
            let found = configPath.hasSuffix(".toml")
                ? Self.serversFromToml(text, source: configPath)
                : Self.serversFromJSONConfig(text, source: configPath)
            found.forEach(add)
        }

        if !anySucceeded, let lastError { throw lastError }
        return servers.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    // MARK: - Changes (server files only)

    struct Draft: Equatable, Sendable {
        var name = ""
        var description = ""
        var command = ""
        /// One argument per line.
        var argsText = ""
        /// Comma separated.
        var tagsText = ""

        var args: [String] {
            argsText.components(separatedBy: .newlines)
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
        }

        var tags: [String] {
            tagsText.split(separator: ",")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
        }

        var isValid: Bool {
            !name.trimmingCharacters(in: .whitespaces).isEmpty
                && !command.trimmingCharacters(in: .whitespaces).isEmpty
        }

        init() {}

        init(_ server: McpServer) {
            name = server.name
            description = server.userDescription ?? ""
            command = server.command ?? ""
            argsText = server.args.joined(separator: "\n")
            tagsText = server.tags.joined(separator: ", ")
        }
    }

    /// capabilityWriter `createMcp`: `~/.allternit/mcps/<slug>.json`.
    /// Refuses to overwrite a server file that's already there.
    func create(_ draft: Draft) async throws -> String {
        let path = "\(Self.newServerFolder)/\(Self.slugify(draft.name)).json"
        if try await files.read(path) != nil {
            throw APIError.httpError(statusCode: 409, message: "A server file named \(Self.slugify(draft.name)).json already exists. Pick another name.")
        }
        let now = ISO8601DateFormatter().string(from: Date())
        let config: [String: Any] = [
            "name": draft.name.trimmingCharacters(in: .whitespaces),
            "description": draft.description.trimmingCharacters(in: .whitespacesAndNewlines),
            "command": draft.command.trimmingCharacters(in: .whitespaces),
            "args": draft.args,
            "tags": draft.tags,
            "enabled": true,
            "version": "1.0.0",
            "author": "User",
            "createdAt": now,
            "updatedAt": now,
        ]
        try await files.write(path, content: Self.jsonText(config))
        return path
    }

    /// `updateCapabilityMetadata`: rewrite the server's own file, keeping
    /// every field this form doesn't edit.
    func update(_ server: McpServer, with draft: Draft) async throws {
        guard server.isEditable else { throw Self.readOnlyError(server) }
        var config = Self.jsonObject(try await files.read(server.sourcePath))
        config["name"] = draft.name.trimmingCharacters(in: .whitespaces)
        config["description"] = draft.description.trimmingCharacters(in: .whitespacesAndNewlines)
        config["command"] = draft.command.trimmingCharacters(in: .whitespaces)
        config["args"] = draft.args
        config["tags"] = draft.tags
        config["updatedAt"] = ISO8601DateFormatter().string(from: Date())
        try await files.write(server.sourcePath, content: Self.jsonText(config))
    }

    /// `toggleCapabilityEnabled`: `enabled` + `updatedAt`, other fields kept.
    func setEnabled(_ server: McpServer, enabled: Bool) async throws {
        guard server.isEditable else { throw Self.readOnlyError(server) }
        var config = Self.jsonObject(try await files.read(server.sourcePath))
        config["enabled"] = enabled
        config["updatedAt"] = ISO8601DateFormatter().string(from: Date())
        try await files.write(server.sourcePath, content: Self.jsonText(config))
    }

    /// `deleteCapability`: removes the server's file.
    func remove(_ server: McpServer) async throws {
        guard server.isEditable else { throw Self.readOnlyError(server) }
        try await files.delete(server.sourcePath)
    }

    private static func readOnlyError(_ server: McpServer) -> Error {
        APIError.httpError(statusCode: 400, message: "\(server.name) is set in \(server.sourcePath). Change it there.")
    }

    // MARK: - Live state (gizzi-code)

    private func gizzi() async throws -> APIClient {
        try await InstanceConnection.gizziClient(for: gizziBaseURL)
    }

    /// The runtime's view of every server it has configured.
    func liveStatus() async throws -> [String: McpLiveStatus] {
        try await gizzi().get(path: "v1/mcp")
    }

    private struct CatalogBody: Decodable {
        let descriptors: [String: McpToolDescriptor]?
    }

    /// Tools by server name (lowercased).
    func tools() async throws -> [String: [McpToolDescriptor]] {
        let body: CatalogBody = try await gizzi().get(path: "v1/mcp/tools/catalog")
        var out: [String: [McpToolDescriptor]] = [:]
        for (qualified, descriptor) in body.descriptors ?? [:] {
            var tool = descriptor
            tool.qualifiedName = qualified
            out[descriptor.serverName.lowercased(), default: []].append(tool)
        }
        for key in out.keys {
            out[key]?.sort { $0.displayName.localizedCaseInsensitiveCompare($1.displayName) == .orderedAscending }
        }
        return out
    }

    func connect(_ runtimeName: String) async throws {
        try await gizzi().post(path: "v1/mcp/\(settingsPathSegment(runtimeName))/connect")
    }

    func disconnect(_ runtimeName: String) async throws {
        try await gizzi().post(path: "v1/mcp/\(settingsPathSegment(runtimeName))/disconnect")
    }

    // MARK: - Parsing

    static func serverFromFile(path: String, fileName: String, text: String, modified: String?) -> McpServer {
        let config = jsonObject(text)
        let base = fileName.hasSuffix(".json") ? String(fileName.dropLast(5)) : fileName
        let (command, args) = commandParts(config)
        let userDescription = string(config["description"])
        return McpServer(
            sourcePath: path,
            key: base,
            name: string(config["name"]) ?? base,
            userDescription: userDescription,
            command: command,
            args: args,
            url: string(config["url"]),
            tags: (config["tags"] as? [Any])?.compactMap { $0 as? String } ?? [],
            enabled: (config["enabled"] as? Bool) ?? true,
            isEditable: true,
            version: string(config["version"]),
            updatedAt: string(config["updatedAt"]) ?? modified
        )
    }

    /// `mcp` / `mcpServers` / `mcp_servers` blocks of a JSON config file.
    static func serversFromJSONConfig(_ text: String, source: String) -> [McpServer] {
        let config = jsonObject(text)
        var out: [McpServer] = []
        for containerKey in ["mcp", "mcpServers", "mcp_servers"] {
            guard let container = config[containerKey] as? [String: Any] else { continue }
            for (key, value) in container.sorted(by: { $0.key < $1.key }) {
                guard let record = value as? [String: Any] else { continue }
                let (command, args) = commandParts(record)
                out.append(McpServer(
                    sourcePath: source,
                    key: key,
                    name: displayLabel(key),
                    userDescription: string(record["description"]),
                    command: command,
                    args: args,
                    url: string(record["url"]),
                    tags: [],
                    enabled: (record["enabled"] as? Bool) ?? true,
                    isEditable: false,
                    version: string(record["version"]),
                    updatedAt: nil
                ))
            }
        }
        return out
    }

    /// `[mcp_servers.<name>]` tables of a TOML file (fileSystem.ts
    /// `parseTomlMcpSections`: single-line strings and string arrays).
    static func serversFromToml(_ text: String, source: String) -> [McpServer] {
        var out: [McpServer] = []
        var current: (key: String, values: [String: Any])?

        func flush() {
            guard let current else { return }
            let command = current.values["command"] as? String
            out.append(McpServer(
                sourcePath: source,
                key: current.key,
                name: displayLabel(current.key),
                userDescription: nil,
                command: command?.isEmpty == false ? command : nil,
                args: current.values["args"] as? [String] ?? [],
                url: current.values["url"] as? String,
                tags: [],
                enabled: true,
                isEditable: false,
                version: nil,
                updatedAt: nil
            ))
        }

        for rawLine in text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n") {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("["), line.hasSuffix("]"), !line.hasPrefix("[[") {
                flush()
                let section = String(line.dropFirst().dropLast())
                if section.hasPrefix("mcp_servers.") {
                    let key = String(section.dropFirst("mcp_servers.".count))
                    if key.isEmpty || key.contains(".") {
                        current = nil
                    } else {
                        current = (key: key, values: [String: Any]())
                    }
                } else {
                    current = nil
                }
                continue
            }
            guard current != nil, !line.isEmpty, !line.hasPrefix("#"),
                  let eq = line.firstIndex(of: "=") else { continue }
            let key = line[..<eq].trimmingCharacters(in: .whitespaces)
            let value = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            if let parsed = tomlValue(value) { current?.values[key] = parsed }
        }
        flush()
        return out
    }

    private static func tomlValue(_ raw: String) -> Any? {
        func unquote(_ s: String) -> String? {
            let t = s.trimmingCharacters(in: .whitespaces)
            guard t.count >= 2, let first = t.first, first == "\"" || first == "'", t.last == first else { return nil }
            return String(t.dropFirst().dropLast())
        }
        if let single = unquote(raw) { return single }
        if raw.hasPrefix("["), raw.hasSuffix("]") {
            return raw.dropFirst().dropLast().split(separator: ",").compactMap { unquote(String($0)) }
        }
        return nil
    }

    /// `command` may be a string (with `args`) or an array (command first).
    private static func commandParts(_ record: [String: Any]) -> (String?, [String]) {
        if let parts = record["command"] as? [Any] {
            let strings = parts.compactMap { $0 as? String }
            return (strings.first, Array(strings.dropFirst()))
        }
        let args = (record["args"] as? [Any])?.compactMap { $0 as? String } ?? []
        return (string(record["command"]), args)
    }

    static func displayLabel(_ value: String) -> String {
        let spaced = value.replacingOccurrences(of: "[_-]+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
        guard !spaced.isEmpty else { return "Unnamed" }
        return spaced.split(separator: " ").map { word in
            word.prefix(1).uppercased() + word.dropFirst()
        }.joined(separator: " ")
    }

    /// capabilityWriter `slugify`.
    static func slugify(_ value: String) -> String {
        let slug = value.lowercased()
            .replacingOccurrences(of: "[^a-z0-9]+", with: "-", options: .regularExpression)
            .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        return slug.isEmpty ? "item" : String(slug.prefix(48))
    }

    private static func jsonObject(_ text: String?) -> [String: Any] {
        guard let text, let data = text.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return object
    }

    private static func jsonText(_ object: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys])
        return String(decoding: data, as: UTF8.self)
    }

    private static func string(_ value: Any?) -> String? {
        guard let text = (value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
        return text
    }
}

/// One MCP server found on the computer.
struct McpServer: Identifiable, Equatable, Sendable {
    /// The server's own file, or the config file that lists it.
    let sourcePath: String
    /// File name without `.json`, or the config key: the runtime's name for it.
    let key: String
    let name: String
    let userDescription: String?
    let command: String?
    let args: [String]
    let url: String?
    let tags: [String]
    var enabled: Bool
    /// Only servers with their own file in an mcps folder can be changed.
    let isEditable: Bool
    let version: String?
    let updatedAt: String?

    var id: String { "\(sourcePath)#\(key)" }

    /// fileSystem.ts' fallback description: the URL or command it runs.
    var summary: String {
        if let userDescription { return userDescription }
        if let url { return url }
        if let command { return ([command] + args).joined(separator: " ") }
        return "MCP server \(key)"
    }

    /// Names the runtime might know this server by.
    var runtimeNames: [String] {
        var names = [key, name, McpServersClient.slugify(name)]
        names = names.map { $0.lowercased() }
        var seen = Set<String>()
        return names.filter { seen.insert($0).inserted }
    }
}

/// gizzi-code `MCP.Status` (runtime/tools/mcp/index.ts).
struct McpLiveStatus: Decodable, Equatable, Sendable {
    let status: String
    let error: String?

    var label: String {
        switch status {
        case "connected": return "Connected"
        case "disabled": return "Not connected"
        case "failed": return "Failed"
        case "needs_auth": return "Needs sign-in"
        case "needs_client_registration": return "Needs setup"
        default: return status.capitalized
        }
    }

    var isConnected: Bool { status == "connected" }
    var isProblem: Bool { status == "failed" || status == "needs_auth" || status == "needs_client_registration" }
}

/// gizzi-code `MCP.ToolDescriptor` (the fields the phone shows).
struct McpToolDescriptor: Decodable, Equatable, Sendable, Identifiable {
    let serverName: String
    let originalName: String
    let title: String?
    let requiresConfirmation: Bool?
    var qualifiedName: String = ""

    var id: String { qualifiedName.isEmpty ? "\(serverName)/\(originalName)" : qualifiedName }
    var displayName: String { title?.isEmpty == false ? title! : originalName }

    enum CodingKeys: String, CodingKey {
        case serverName, originalName, title, requiresConfirmation
    }
}

// MARK: - MCP 2027 UI: watches, feedback, connected apps (allternit-api `v1/mcp/*`)

struct McpSessionWatch: Decodable, Identifiable, Equatable, Sendable {
    let watchId: String
    let server: String
    let event: String
    let eventCount: Int?
    let lastEventAt: String?
    /// "live" | "webhook" | "poll"; older servers omit it (treated as poll).
    let mode: String?
    let pollMs: Int?
    let tail: [String]?
    let lineCount: Int?
    let arguments: JSONValue?
    /// Webhook watches: when the last wake fired (ISO) and why it failed, if it did. Older servers omit both.
    let lastWokeAt: String?
    let lastWakeError: String?
    /// "active" | "paused" | "lapsed" | "ended". Older servers omit all four fields below (a running watch).
    let state: String?
    /// Why a stored watch stopped: lease_expired, restart, compute_required or stopped.
    let stateReason: String?
    /// True when the server dropped events (poll batch truncated).
    let truncated: Bool?
    let resumable: Bool?
    /// When `state` last changed (ISO). Stopped rows show this; lastEventAt only when it is missing.
    let stateAt: String?
    /// Which limit stopped today's wakes: "watch", "user" or "spend"; null or absent when none did (platform #3655).
    let budgetReached: String?
    /// Events in the batch of the last wake; null before the first wake.
    let lastWakeCount: Int?
    /// This watch's effective wakes per day and how many it used today. Absent on older servers.
    let wakeLimit: Int?
    let wakesToday: Int?
    /// The chat this watch belongs to; absent on a no-chat webhook watch.
    let sessionId: String?

    var id: String { watchId }
    /// A stored row (lapsed or server-paused) that is not running.
    var isStored: Bool { state == "lapsed" || state == "paused" }
    var resolvedMode: String { mode ?? "poll" }
}

struct McpWakeLimits: Decodable, Equatable, Sendable {
    let perWatchPerDay: Int
    let perUserPerDay: Int
    let spendPerDayUsd: Double
}

/// The request behind Raise limit, same steps and caps as the web strip (ai #1640):
/// watch +20 wakes (max 1000), user +60 (max 1000), spend +$1 (max $100).
struct McpWakeLimitRaise: Equatable, Sendable {
    enum Kind: String, Sendable { case watch, user, spend }
    static let wakeStep = 20, userStep = 60, wakeMax = 1000
    static let spendStepUsd = 1.0, spendMaxUsd = 100.0

    let kind: Kind
    let path: String
    /// JSON object sent with the PUT: only the one field for this kind.
    struct Body: Encodable, Equatable, Sendable {
        var perDay: Int?
        var perUserPerDay: Int?
        var spendPerDayUsd: Double?
    }
    let body: Body
    let newValue: Double

    /// Unknown or missing kinds mean the watch's own limit (web `watch.budgetReached ?? "watch"`).
    static func kind(of budgetReached: String?) -> Kind { Kind(rawValue: budgetReached ?? "") ?? .watch }

    /// The limit currently in force, from the watch view and the user limits (web useWakeLimit defaults 1 / 60 / 20).
    static func current(kind: Kind, wakeLimit: Int?, limits: McpWakeLimits?) -> Double {
        switch kind {
        case .spend: return limits?.spendPerDayUsd ?? 1
        case .user: return Double(limits?.perUserPerDay ?? 60)
        case .watch: return Double(wakeLimit ?? limits?.perWatchPerDay ?? 20)
        }
    }

    static func atMax(kind: Kind, current: Double) -> Bool {
        kind == .spend ? current >= spendMaxUsd : current >= Double(wakeMax)
    }

    static func make(watchId: String, budgetReached: String?, current: Double) -> McpWakeLimitRaise {
        switch kind(of: budgetReached) {
        case .spend:
            let next = min(spendMaxUsd, ((current + spendStepUsd) * 100).rounded() / 100)
            return McpWakeLimitRaise(kind: .spend, path: "mcp/wake-limits", body: Body(spendPerDayUsd: next), newValue: next)
        case .user:
            let next = Double(min(wakeMax, Int(current) + userStep))
            return McpWakeLimitRaise(kind: .user, path: "mcp/wake-limits", body: Body(perUserPerDay: Int(next)), newValue: next)
        case .watch:
            let id = watchId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? watchId
            let next = Double(min(wakeMax, Int(current) + wakeStep))
            return McpWakeLimitRaise(kind: .watch, path: "mcp/watches/\(id)/wake-limit", body: Body(perDay: Int(next)), newValue: next)
        }
    }
}

/// C9 notify prefs: `{items:[{key, mode}], digestWindowSeconds}`. Same defaults as the web
/// (`event-notify-prefs.ts`): these registry keys push, everything else is a digest line.
struct EventNotifyPrefs: Codable, Equatable, Sendable {
    enum Mode: String, Codable, CaseIterable, Sendable {
        case push, digest, mute
        var label: String { rawValue.prefix(1).uppercased() + rawValue.dropFirst() }
    }
    struct Item: Codable, Equatable, Sendable { let key: String; let mode: Mode }

    var items: [Item]
    var digestWindowSeconds: Int

    static let defaultDigestWindowSeconds = 3600
    /// Web WINDOWS: 5 minutes to 24 hours.
    static let windows: [(seconds: Int, label: String)] = [
        (300, "5 minutes"), (900, "15 minutes"), (3600, "1 hour"), (21600, "6 hours"), (86400, "24 hours"),
    ]
    /// A window not in the list (set elsewhere): "2 hours", "1 hour", "45 minutes".
    static func windowText(_ seconds: Int) -> String {
        if seconds >= 3600 && seconds % 3600 == 0 {
            let h = seconds / 3600
            return h == 1 ? "1 hour" : "\(h) hours"
        }
        let m = max(1, Int((Double(seconds) / 60).rounded()))
        return m == 1 ? "1 minute" : "\(m) minutes"
    }
    private static let pushByDefault: Set<String> = [
        "mcp_event_approval", "mcp_watch_attention", "act.wake.finished", "approval.requested",
        "phone.approval.requested", "subscription.login_needed", "thread.needs_user", "agent.message.sent",
    ]
    static func defaultMode(_ key: String) -> Mode { pushByDefault.contains(key) ? .push : .digest }

    func mode(of key: String) -> Mode { items.first { $0.key == key }?.mode ?? Self.defaultMode(key) }

    /// A copy with `key` set to `mode` (its row moves to the end, as on the web).
    func setting(_ key: String, _ mode: Mode) -> EventNotifyPrefs {
        EventNotifyPrefs(items: items.filter { $0.key != key } + [Item(key: key, mode: mode)], digestWindowSeconds: digestWindowSeconds)
    }
}

struct McpWatchLine: Decodable, Identifiable, Equatable, Sendable {
    let n: Int
    let at: String?
    let text: String
    var id: Int { n }
}

struct McpConnectedApp: Identifiable, Equatable, Sendable {
    let clientId: String
    let clientName: String
    let lastUsedAt: String?
    let tools: [String]
    let approvalIds: [String]
    var id: String { clientId }
}

extension McpServersClient {
    private struct WatchesBody: Decodable { let watches: [McpSessionWatch]? }
    private struct LinesBody: Decodable { let lines: [McpWatchLine]? }
    private struct ApprovalRow: Decodable {
        let id: String
        let client: String
        let clientName: String?
        let lastUsedAt: String?
        let tools: [String]?
    }
    private struct ApprovalsBody: Decodable { let approvals: [ApprovalRow]? }
    private struct FeedbackBody: Encodable { let tool: String; let message: String? }

    /// GET mcp/watches?session_id= — the strip re-reads the list; the server holds it in memory.
    func watches(sessionId: String) async throws -> [McpSessionWatch] {
        let q = sessionId.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? sessionId
        let body: WatchesBody = try await APIClient.shared.get(path: "mcp/watches?session_id=\(q)")
        return body.watches ?? []
    }

    /// GET mcp/watches/:id/lines?after= — every line the watch has kept (ring of 500).
    func watchLines(watchId: String) async throws -> [McpWatchLine] {
        let id = watchId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? watchId
        let body: LinesBody = try await APIClient.shared.get(path: "mcp/watches/\(id)/lines?after=0")
        return body.lines ?? []
    }

    private struct StartWatchBody: Encodable {
        let server: String; let event: String; let session_id: String; let arguments: JSONValue?
    }

    /// POST mcp/watches (Resume: the saved request, a new watch id).
    func startWatch(server: String, event: String, sessionId: String, arguments: JSONValue?) async throws {
        try await APIClient.shared.post(path: "mcp/watches",
            body: StartWatchBody(server: server, event: event, session_id: sessionId, arguments: arguments))
    }

    /// POST mcp/watches/:id/resume (C4): a lapsed or paused watch starts again from its stored cursor.
    /// 409 not_resumable (ended), 422 no_bot, 409 compute_required.
    func resumeWatch(watchId: String) async throws {
        let id = watchId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? watchId
        try await APIClient.shared.post(path: "mcp/watches/\(id)/resume")
    }

    /// GET mcp/wake-limits (platform #3655): the caller's limits (defaults 20, 60, $1.00).
    func wakeLimits() async throws -> McpWakeLimits {
        try await APIClient.shared.get(path: "mcp/wake-limits")
    }

    /// Raise limit: one PUT to the route for the limit that stopped the watch (see `McpWakeLimitRaise`).
    func raiseLimit(_ raise: McpWakeLimitRaise) async throws {
        try await APIClient.shared.put(path: raise.path, body: raise.body)
    }

    /// GET events/notify-prefs (C9): how each kind of app event reaches the user.
    func eventNotifyPrefs() async throws -> EventNotifyPrefs {
        try await APIClient.shared.get(path: "events/notify-prefs")
    }

    /// PUT events/notify-prefs (C9): the whole list plus the digest window.
    func saveEventNotifyPrefs(_ prefs: EventNotifyPrefs) async throws {
        try await APIClient.shared.put(path: "events/notify-prefs", body: prefs)
    }

    func stopWatch(watchId: String) async throws {
        let id = watchId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? watchId
        try await APIClient.shared.delete(path: "mcp/watches/\(id)")
    }

    /// POST mcp/connectors/:id/feedback. Throws on 422 `feedback_unsupported`.
    func sendFeedback(connectorId: String, tool: String, message: String? = nil) async throws {
        let id = connectorId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? connectorId
        try await APIClient.shared.post(path: "mcp/connectors/\(id)/feedback", body: FeedbackBody(tool: tool, message: message))
    }

    /// GET mcp/approvals grouped by client (web `groupApprovals`).
    func connectedApps() async throws -> [McpConnectedApp] {
        let body: ApprovalsBody = try await cloudApprovals(path: "api/v1/mcp/approvals", method: "GET")
        var order: [String] = []
        var by: [String: McpConnectedApp] = [:]
        for row in body.approvals ?? [] {
            let name = (row.clientName?.isEmpty == false) ? row.clientName! : row.client
            let prior = by[row.client]
            if prior == nil { order.append(row.client) }
            let last = [prior?.lastUsedAt, row.lastUsedAt].compactMap { $0 }.max()
            var tools = prior?.tools ?? []
            for t in row.tools ?? [] where !tools.contains(t) { tools.append(t) }
            by[row.client] = McpConnectedApp(
                clientId: row.client, clientName: name, lastUsedAt: last,
                tools: tools, approvalIds: (prior?.approvalIds ?? []) + [row.id]
            )
        }
        return order.compactMap { by[$0] }
    }

    /// DELETE mcp/approvals/:id for each row of the client.
    func disconnectApp(_ app: McpConnectedApp) async throws {
        for id in app.approvalIds {
            let seg = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
            let _: EmptyApprovalsBody = try await cloudApprovals(path: "api/v1/mcp/approvals/\(seg)", method: "DELETE")
        }
    }

    private struct EmptyApprovalsBody: Decodable { init(from decoder: Decoder) throws {} }

    /// Approvals are served by cloud-api (mcp_oauth_approvals.rs), not allternit-api:
    /// go DIRECT to `AppConfig.cloudAPIBaseURL` with the Bearer, like CoworkTasksClient.
    private func cloudApprovals<T: Decodable>(path: String, method: String) async throws -> T {
        let client = APIClient.shared
        let request = try await client.authorizedRequest(url: AppConfig.cloudAPIBaseURL.appendingPathComponent(path), method: method)
        let (data, response) = try await client.session.data(for: request)
        try client.validate(response, data: data)
        do { return try JSONDecoder().decode(T.self, from: data) } catch { throw APIError.decoding(error) }
    }
}

// MARK: - MCP Events (step 4.11): watch sheet, overview, templates (contract C10, C13, C14)

/// How a watch runs: `poll` while the chat is open, `webhook` even when it is closed.
enum McpWatchDelivery: String, Codable, Sendable, CaseIterable {
    case poll, webhook
}

/// One entry of GET mcp/watches/:id/history (C10), newest first.
struct McpWatchHistoryEntry: Decodable, Equatable, Sendable, Identifiable {
    let at: String
    let kind: String
    let text: String?
    let eventCount: Int?
    let state: String?
    let stateReason: String?
    var id: String { "\(at)|\(kind)|\(text ?? "")" }

    /// The line shown: the server's text, else a plain fallback by kind (web WatchSheet).
    var line: String {
        if let text, !text.isEmpty { return text }
        switch kind {
        case "wake": return "Woke (\(eventCount ?? 1) \((eventCount ?? 1) == 1 ? "event" : "events"))"
        case "error": return "Something went wrong"
        default: return state.map { "Watch \($0)" } ?? "Changed"
        }
    }
}

/// A C8 filter from a template: `{path, op, value}`.
struct McpWhenFilter: Codable, Equatable, Sendable {
    let path: String
    let op: String
    let value: JSONValue?
}

/// POST mcp/watches body for the sheet: web `WatchRequest`.
struct McpStartWatchRequest: Encodable, Equatable, Sendable {
    let server: String
    let event: String
    let session_id: String
    var arguments: JSONValue?
    var delivery: McpWatchDelivery
    /// Webhook watches: the bot to wake; absent = just notify.
    var bot_id: String?
    var when: [McpWhenFilter]?
    var digestWindowSeconds: Int?
    var instruction: String?
}

/// One template (C13). `mode` wake = a rule that wakes a bot, watch = a watch.
struct McpEventTemplate: Decodable, Equatable, Sendable, Identifiable {
    struct Source: Decodable, Equatable, Sendable {
        let kind: String
        let connector: String?
    }
    let id: String
    let origin: String
    let author: String?
    let title: String
    let description: String
    let source: Source
    let event: String
    let mode: String
    let when: [McpWhenFilter]?
    let instruction: String
    let digestWindowSeconds: Int?

    var isOfficial: Bool { origin == "allternit" }
    /// The connector id the template reads from; `allternit` for Allternit's own events.
    var connectorId: String { source.kind == "connector" ? (source.connector ?? "allternit") : "allternit" }
    var isAllternitSource: Bool { connectorId == "allternit" }
}

/// A subscription in the overview (a rule target: an app event that wakes a bot).
struct McpEventSubscription: Decodable, Equatable, Sendable, Identifiable {
    let id: String
    let connectorId: String
    let name: String
    let botId: String?
    let status: String?
    let lastEventAt: String?
    let eventCount: Int?
}

/// A rule row in the overview.
struct McpEventRule: Decodable, Equatable, Sendable, Identifiable {
    struct Config: Decodable, Equatable, Sendable {
        let botId: String?
        let instructions: String?
        let paused: Bool?
    }
    let id: String
    let connectorId: String?
    let subscriptionId: String?
    let config: Config?
}

struct McpEventRecent: Decodable, Equatable, Sendable {
    let at: String
    let connectorId: String?
    let event: String?
    let text: String
}

/// C14: a webhook from the webhook store.
struct McpOverviewWebhook: Decodable, Equatable, Sendable, Identifiable {
    let id: String
    let name: String
    let target: String?
    let lastDeliveryAt: String?
    let status: String?
}

/// GET mcp/events/overview (C10 + C14). Every list may be missing on an older server: each decodes to [].
struct McpEventsOverview: Decodable, Equatable, Sendable {
    var subscriptions: [McpEventSubscription]
    var watches: [McpSessionWatch]
    var rules: [McpEventRule]
    var recent: [McpEventRecent]
    var webhooks: [McpOverviewWebhook]

    init(subscriptions: [McpEventSubscription] = [], watches: [McpSessionWatch] = [], rules: [McpEventRule] = [],
         recent: [McpEventRecent] = [], webhooks: [McpOverviewWebhook] = []) {
        self.subscriptions = subscriptions; self.watches = watches; self.rules = rules
        self.recent = recent; self.webhooks = webhooks
    }

    private enum CodingKeys: String, CodingKey { case subscriptions, watches, rules, recent, webhooks }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        subscriptions = (try? c.decode([McpEventSubscription].self, forKey: .subscriptions)) ?? []
        watches = (try? c.decode([McpSessionWatch].self, forKey: .watches)) ?? []
        rules = (try? c.decode([McpEventRule].self, forKey: .rules)) ?? []
        recent = (try? c.decode([McpEventRecent].self, forKey: .recent)) ?? []
        webhooks = (try? c.decode([McpOverviewWebhook].self, forKey: .webhooks)) ?? []
    }

    /// Rules that wake a bot, plus subscriptions with no rule yet.
    var wakeCount: Int { subscriptions.count }
    /// Watches that are running or paused for a reason the user can act on.
    var watchingCount: Int { subscriptions.filter { $0.status != "needs_reauth" }.count + watches.filter { $0.state != "ended" }.count }
    /// Subscriptions whose sign-in lapsed.
    var needsSignInCount: Int { subscriptions.filter { $0.status == "needs_reauth" }.count }

    /// "3 watching · 1 needs sign-in"; nil when nothing is listening.
    var summary: String? {
        guard watchingCount + needsSignInCount > 0 else { return nil }
        var parts = ["\(watchingCount) watching"]
        if needsSignInCount > 0 { parts.append("\(needsSignInCount) needs sign-in") }
        return parts.joined(separator: " · ")
    }
}

/// The trigger chip on an Automation task row (C14): App event, Allternit event, Webhook.
enum McpEventTrigger: String, Equatable, Sendable {
    case app, allternit, webhook
    var label: String {
        switch self {
        case .app: return "App event"
        case .allternit: return "Allternit event"
        case .webhook: return "Webhook"
        }
    }
    /// Allternit's own events come from the Allternit source, not a connected app.
    static func forSource(_ connectorId: String?) -> McpEventTrigger {
        guard let id = connectorId, !id.isEmpty, !id.lowercased().hasPrefix("allternit") else { return .allternit }
        return .app
    }
}

/// An event rule, watch or webhook shaped as an Automation task row (web `eventTasksFromOverview`).
struct McpEventTask: Equatable, Identifiable, Sendable {
    enum Kind: Sendable { case rule, watch, webhook }
    let key: String
    let kind: Kind
    let trigger: McpEventTrigger
    let title: String
    let sub: String
    let paused: Bool
    /// A watch's chat, when it has one (tap opens it); nil for rules, webhooks and no-chat watches.
    var sessionId: String? = nil
    var id: String { key }

    private static func snippet(_ text: String, _ max: Int) -> String {
        let t = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return t.count > max ? String(t.prefix(max - 1)) + "…" : t
    }

    static func from(_ o: McpEventsOverview?, botName: (String) -> String?) -> [McpEventTask] {
        guard let o else { return [] }
        var out: [McpEventTask] = []
        let subs = Dictionary(o.subscriptions.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        for r in o.rules {
            let sub = r.subscriptionId.flatMap { subs[$0] }
            let connector = r.connectorId ?? sub?.connectorId
            let bot = r.config?.botId.flatMap(botName)
            let instr = r.config?.instructions ?? ""
            let title = sub.map { s in (connector.map { "\(McpEventsStore.label($0)) · " } ?? "") + McpWatchStrip.eventTitle(s.name) }
                ?? (snippet(instr, 48).isEmpty ? "Event rule" : snippet(instr, 48))
            out.append(McpEventTask(
                key: "rule-\(r.id)", kind: .rule, trigger: .forSource(connector), title: title,
                sub: "Event rule · wakes \(bot ?? "a bot")" + (instr.isEmpty ? "" : " · \(snippet(instr, 50))"),
                paused: r.config?.paused ?? false))
        }
        for w in o.watches {
            let n = w.eventCount ?? 0
            out.append(McpEventTask(
                key: "watch-\(w.watchId)", kind: .watch, trigger: .forSource(w.server), title: "\(McpEventsStore.label(w.server)) · \(McpWatchStrip.eventTitle(w.event))",
                sub: "Watch · \(n) \(n == 1 ? "event" : "events") so far",
                paused: ["paused", "lapsed", "ended"].contains(w.state ?? ""),
                sessionId: (w.sessionId?.isEmpty ?? true) ? nil : w.sessionId))
        }
        for h in o.webhooks {
            out.append(McpEventTask(
                key: "webhook-\(h.id)", kind: .webhook, trigger: .webhook, title: h.name,
                sub: "Webhook · wakes \(h.target.flatMap(botName) ?? "a bot")", paused: (h.status ?? "active") != "active"))
        }
        return out
    }
}

/// The choices on the watch sheet (M8 = A): "While this chat is open" greys out when no chat is open.
struct McpWatchChoice: Equatable, Sendable {
    let delivery: McpWatchDelivery
    let title: String
    let reason: String
    let enabled: Bool

    static func choices(hasChat: Bool) -> [McpWatchChoice] {
        [
            McpWatchChoice(delivery: .poll, title: "While this chat is open",
                           reason: hasChat ? "Stops when you close the chat." : "No chat is open. Open a chat to watch only while it is open.",
                           enabled: hasChat),
            McpWatchChoice(delivery: .webhook, title: "Even when the chat is closed",
                           reason: "The app calls Allternit (a webhook), so the watch keeps going and bots wake even with no chat open. Needs an app that offers webhooks.",
                           enabled: true),
        ]
    }

    /// What is selected first: while the chat is open if there is one, else the webhook choice.
    static func initial(hasChat: Bool) -> McpWatchDelivery { hasChat ? .poll : .webhook }
}

/// Template prefill for the watch sheet: the filter, digest window and instruction ride on the start request.
extension McpStartWatchRequest {
    /// `server` is the connected app's id (a template names the app, e.g. "github", not the connector id).
    init(template t: McpEventTemplate, server: String, sessionId: String?, delivery: McpWatchDelivery, botId: String?) {
        self.init(server: server, event: t.event, session_id: sessionId ?? "", arguments: nil, delivery: delivery,
                  bot_id: delivery == .webhook ? botId : nil, when: t.when, digestWindowSeconds: t.digestWindowSeconds,
                  instruction: t.instruction)
    }
}

extension McpServersClient {
    private struct HistoryBody: Decodable { let history: [McpWatchHistoryEntry]? }
    private struct TemplatesBody: Decodable { let templates: [McpEventTemplate]? }
    private struct StartedBody: Decodable { let watch_id: String? }
    private struct ReauthBody: Decodable { let ok: Bool?; let authUrl: String? }
    private struct NoBody: Encodable {}

    /// POST mcp/watches with the sheet's choice; returns the new watch id.
    func startWatch(_ request: McpStartWatchRequest) async throws -> String? {
        let r: StartedBody = try await APIClient.shared.post(path: "mcp/watches", body: request)
        return r.watch_id
    }

    /// GET mcp/watches/:id/history (C10), newest first.
    func watchHistory(watchId: String) async throws -> [McpWatchHistoryEntry] {
        let id = watchId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? watchId
        let b: HistoryBody = try await APIClient.shared.get(path: "mcp/watches/\(id)/history")
        return b.history ?? []
    }

    /// POST mcp/connectors/:id/events/reauth (C10): `authUrl` when the user must open a sign-in page.
    func reauthEvents(connectorId: String) async throws -> URL? {
        let id = connectorId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? connectorId
        let r: ReauthBody = try await APIClient.shared.post(path: "mcp/connectors/\(id)/events/reauth", body: NoBody())
        return r.authUrl.flatMap(URL.init(string:))
    }

    /// GET mcp/events/overview (C10 + C14), webhooks filled from mcp/events/webhooks when the overview has none.
    func eventsOverview() async throws -> McpEventsOverview {
        var o: McpEventsOverview = try await APIClient.shared.get(path: "mcp/events/overview")
        if o.webhooks.isEmpty {
            struct W: Decodable { let webhooks: [McpOverviewWebhook]? }
            if let w: W = try? await APIClient.shared.get(path: "mcp/events/webhooks") { o.webhooks = w.webhooks ?? [] }
        }
        return o
    }

    /// GET mcp/events/templates (C13).
    func eventTemplates() async throws -> [McpEventTemplate] {
        let b: TemplatesBody = try await APIClient.shared.get(path: "mcp/events/templates")
        return b.templates ?? []
    }
}

extension McpServersClient {
    /// POST mcp/connectors/:id/events/subscriptions/:sid/runs/:jid/(approve|deny).
    /// Background-safe like `InboxClient.act`: sends `bearer` as given and
    /// relays to `runtimeId` (the push's own computer) when set, else the
    /// active one. 404 is not swallowed so the caller can say "already handled".
    func actOnEventRun(connector: String, subscriptionId: String, runId: String, verb: String,
                       runtimeId: String?, bearer: String) async throws {
        let seg = CharacterSet.urlPathAllowed.subtracting(["/"])
        func e(_ s: String) -> String { s.addingPercentEncoding(withAllowedCharacters: seg) ?? s }
        let client = APIClient.shared
        let path = "mcp/connectors/\(e(connector))/events/subscriptions/\(e(subscriptionId))/runs/\(e(runId))/\(verb)"
        var request = URLRequest(url: client.baseURL.appendingPathComponent(path))
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = Data("{}".utf8)
        let data: Data
        let response: URLResponse
        if let runtimeId {
            let relay = RuntimeRelayClient(session: client.session, tokenProvider: { bearer })
            (data, response) = try await relay.send(request, runtimeId: runtimeId)
        } else {
            (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        }
        try client.validate(response, data: data)
    }
}
