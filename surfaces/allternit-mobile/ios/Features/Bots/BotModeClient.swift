import Foundation

// -----------------------------------------------------------------------------
// Bot Mode REST surface — every endpoint the PWA's Bot Mode reads that the
// existing clients (AgentClient, ThreadsClient, BotEventsClient,
// BotDesktopClient, AgentChatClient) don't already cover. Paths mirror the
// web exactly (allternit-ai src/lib/bots/*, src/lib/computers-*.ts,
// src/lib/gateway/api.ts) and go through `APIClient.shared` so the relay /
// direct routing is the same as every other platform client.
// -----------------------------------------------------------------------------

// MARK: - Models

/// `GET /api/v1/bot-projects` row (lib/bots/bot-projects.ts BotProjectSummary).
struct BotProjectSummary: Decodable, Identifiable, Hashable, Sendable {
    struct Counts: Decodable, Hashable, Sendable {
        var waiting: Int = 0
        var working: Int = 0
        var queued: Int = 0
        var idle: Int = 0
        var resolved: Int = 0

        init() {}

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            waiting = try c.decodeIfPresent(Int.self, forKey: .waiting) ?? 0
            working = try c.decodeIfPresent(Int.self, forKey: .working) ?? 0
            queued = try c.decodeIfPresent(Int.self, forKey: .queued) ?? 0
            idle = try c.decodeIfPresent(Int.self, forKey: .idle) ?? 0
            resolved = try c.decodeIfPresent(Int.self, forKey: .resolved) ?? 0
        }

        enum CodingKeys: String, CodingKey { case waiting, working, queued, idle, resolved }
    }

    let id: String
    let title: String
    let description: String?
    let botIds: [String]
    let counts: Counts
    let lastActivityAt: String?
    let archived: Bool
    let favorite: Bool

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? "Untitled project"
        description = try c.decodeIfPresent(String.self, forKey: .description)
        botIds = try c.decodeIfPresent([String].self, forKey: .botIds) ?? []
        counts = try c.decodeIfPresent(Counts.self, forKey: .counts) ?? Counts()
        lastActivityAt = try c.decodeIfPresent(String.self, forKey: .lastActivityAt)
        archived = try c.decodeIfPresent(Bool.self, forKey: .archived) ?? false
        favorite = try c.decodeIfPresent(Bool.self, forKey: .favorite) ?? false
    }

    enum CodingKeys: String, CodingKey {
        case id, title, description, botIds, counts, lastActivityAt, archived, favorite
    }
}

private struct BotProjectListResponse: Decodable {
    let projects: [BotProjectSummary]
}

/// One member of a bot group chat (lib/bots/group-chat.types.ts).
struct GroupChatMember: Codable, Hashable, Sendable, Identifiable {
    var botId: String
    var displayName: String
    var handle: String
    var source: String
    var providerId: String?

    var id: String { botId }
}

/// One line of a group chat's log.
struct GroupChatMessage: Codable, Hashable, Sendable, Identifiable {
    var id: String
    /// "user" | "bot"
    var from: String
    var botId: String?
    var displayName: String?
    var text: String
    var timestamp: String
    var threadId: String?
}

/// A group chat room as the app uses it — decoded from the server's
/// `BotGroupRecord` (cmd/allternit-api/src/bot_group_routes.rs), whose
/// members and log ride as JSON strings.
struct BotGroupChat: Identifiable, Hashable, Sendable {
    var id: String
    var name: String
    var image: String?
    var members: [GroupChatMember]
    var log: [GroupChatMessage]
    var createdAt: String
    var updatedAt: String
}

/// Wire shape of `/api/v1/bot-groups` (snake_case keys on the struct itself).
private struct BotGroupRecord: Codable {
    let id: String
    let name: String
    let image: String?
    let members_json: String
    let log_json: String
    let created_at: String
    let updated_at: String
}

/// `GET /api/v1/gateway/bots/:id/channels` row (lib/gateway/api.ts BotChannel).
struct BotChannel: Decodable, Identifiable, Hashable, Sendable {
    let accountId: String
    let provider: String
    let displayName: String?
    let handle: String?
    let state: String
    let enabled: Bool
    let isDefault: Bool

    var id: String { accountId }

    var label: String {
        if let displayName, !displayName.isEmpty { return displayName }
        return provider.prefix(1).uppercased() + provider.dropFirst()
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        accountId = try c.decode(String.self, forKey: .accountId)
        provider = try c.decodeIfPresent(String.self, forKey: .provider) ?? "channel"
        displayName = try c.decodeIfPresent(String.self, forKey: .displayName)
        handle = try c.decodeIfPresent(String.self, forKey: .handle)
        state = try c.decodeIfPresent(String.self, forKey: .state) ?? "unknown"
        enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled) ?? false
        isDefault = try c.decodeIfPresent(Bool.self, forKey: .isDefault) ?? false
    }

    enum CodingKeys: String, CodingKey {
        case accountId, provider, displayName, handle, state, enabled, isDefault
    }
}

private struct BotChannelListResponse: Decodable {
    let channels: [BotChannel]
}

/// `GET /api/v1/computers` row (lib/computers-api.ts Computer), subsetted.
struct ComputerRecord: Decodable, Identifiable, Hashable, Sendable {
    // Local provenance only. Never decode a route supplied by a screen host.
    var screenRoute: ComputerScreenRoute? = nil
    let id: String
    let kind: String
    let provider: String
    let status: String
    let name: String
    let os: String?
    let botId: String?
    let host: String?
    /// The provider's own id for it. A bot's desktop names the computer by this one.
    let nativeId: String?
    let cpuCores: Int?
    let memoryMb: Int?
    let diskMb: Int?
    /// Seconds without use before it sleeps; nil = never.
    var idleTimeoutSecs: Int?

    var isRunning: Bool { status == "running" }

    var kindLabel: String {
        switch kind {
        case "local": return "This network"
        case "byo_vps": return "Your server"
        case "managed": return "Cloud"
        case "byoc": return "Your cloud"
        case "cloud_desktop": return "Cloud desktop"
        default: return kind
        }
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? "managed"
        provider = try c.decodeIfPresent(String.self, forKey: .provider) ?? ""
        status = try c.decodeIfPresent(String.self, forKey: .status) ?? "unknown"
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? "Computer"
        os = try c.decodeIfPresent(String.self, forKey: .os)
        botId = try c.decodeIfPresent(String.self, forKey: .botId)
        host = try c.decodeIfPresent(String.self, forKey: .host)
        nativeId = try c.decodeIfPresent(String.self, forKey: .nativeId)
        cpuCores = try c.decodeIfPresent(Int.self, forKey: .cpuCores)
        memoryMb = try c.decodeIfPresent(Int.self, forKey: .memoryMb)
        diskMb = try c.decodeIfPresent(Int.self, forKey: .diskMb)
        idleTimeoutSecs = try c.decodeIfPresent(Int.self, forKey: .idleTimeoutSecs)
    }

    enum CodingKeys: String, CodingKey {
        case id, kind, provider, status, name, os, host
        case botId = "bot_id", nativeId = "native_id"
        case cpuCores = "cpu_cores", memoryMb = "memory_mb", diskMb = "disk_mb"
        case idleTimeoutSecs = "idle_timeout_secs"
    }
}

/// A saved copy of a computer (`GET computers/:id/snapshots`).
struct ComputerCopy: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let createdAt: String

    enum CodingKeys: String, CodingKey {
        case id
        case createdAt = "created_at"
    }
}

private struct ComputerCopiesResponse: Decodable {
    let snapshots: [ComputerCopy]
}

private struct ComputerListResponse: Decodable {
    let computers: [ComputerRecord]
}

/// `GET /api/v1/computers/:id/status` (computer_embed.rs).
struct ComputerViewStatus: Decodable, Sendable {
    struct WS: Decodable, Sendable {
        let vnc: String
        /// The screen as H.264. Only a Mac that can send it now has this; older servers never do.
        var stream: String? = nil
        /// Why a Mac that could offer `stream` doesn't: `turned_off` or `permission_needed`.
        var streamOff: String? = nil
        /// Where the Mac listens for `stream` on the person's private network.
        var direct: Direct? = nil
    }

    /// Optional and only a hint, so an address this app can't use reads as none
    /// and never fails the rest of the status.
    struct Direct: Decodable, Sendable {
        let address: ScreenDirectAddress?

        private enum Keys: String, CodingKey { case host, port }

        init(from decoder: Decoder) throws {
            guard let fields = try? decoder.container(keyedBy: Keys.self),
                  let host = try? fields.decode(String.self, forKey: .host),
                  let port = try? fields.decode(Int.self, forKey: .port) else { address = nil; return }
            address = ScreenDirectAddress(host: host, port: port)
        }
    }
    let id: String
    let status: String
    let name: String?
    let ws: WS
}

/// Control lease (computer_control_lease.rs; lib/computers-control.ts).
struct ComputerControlHolder: Decodable, Hashable, Sendable {
    let kind: String
    let id: String
    let label: String?
    let deviceId: String?

    enum CodingKeys: String, CodingKey {
        case kind, id, label
        case deviceId = "device_id"
    }

    var displayLabel: String {
        if let label, !label.isEmpty { return label }
        switch kind {
        case "agent": return "An agent"
        case "session": return "A session"
        case "bot": return "A bot"
        default: return "Someone"
        }
    }
}

struct ComputerControlLease: Decodable, Hashable, Sendable {
    let computerId: String
    let holder: ComputerControlHolder
    let expiresAt: String?
    let acquiredAt: String?

    enum CodingKeys: String, CodingKey {
        case acquiredAt = "acquired_at"
        case holder
        case computerId = "computer_id"
        case expiresAt = "expires_at"
    }
}

struct ComputerControlState: Decodable, Sendable {
    let control: ComputerControlLease?
    let guarded_renewal: Bool?
    let guarded_release: Bool?
}

private struct ComputerControlTakeResponse: Decodable {
    let control: ComputerControlLease?
}

private struct ComputerWSTokenResponse: Decodable {
    let token: String
    let computer_id: String?
    let read_only: Bool?
}

// MARK: - Client

final class BotModeClient: @unchecked Sendable {
    static let shared = BotModeClient()

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    // MARK: Threads (thread_routes.rs)

    /// Every bot's threads (the Threads page + rail waiting badge).
    func listAllThreads() async throws -> [BotThread] {
        let response: BotThreadListResponse = try await client.get(path: "threads?includeResolved=true")
        return response.threads.filter { !$0.incognito }
    }

    /// A bot project's threads (project home).
    func listProjectThreads(projectId: String) async throws -> [BotThread] {
        let response: BotThreadListResponse = try await client.get(
            path: "threads?projectId=\(Self.query(projectId))&includeResolved=true"
        )
        return response.threads.filter { !$0.incognito }
    }

    func approveThread(id: String) async throws {
        try await client.post(path: "threads/\(Self.escape(id))/approve", body: EmptyBody())
        ProductActivity.track("approval.answered", ["decision": "approve"])
    }

    /// Closes a task thread as done (web threads.ts `threadApi.resolve`).
    func resolveThread(id: String) async throws {
        struct Body: Encodable { let status = "done" }
        try await client.post(path: "threads/\(Self.escape(id))/resolve", body: Body())
    }

    func declineThread(id: String) async throws {
        try await client.post(path: "threads/\(Self.escape(id))/decline", body: EmptyBody())
    }

    // MARK: Bot projects

    func listBotProjects() async throws -> [BotProjectSummary] {
        let response: BotProjectListResponse = try await client.get(path: "bot-projects")
        return response.projects
    }

    /// Makes a bot project (a cowork project tagged `kind: bots`; web
    /// bot-projects.ts `createBotProject`) and returns its id.
    func createBotProject(title: String) async throws -> String {
        struct Body: Encodable {
            let title: String
            let metadata = #"{"kind":"bots"}"#
        }
        struct Created: Decodable {
            struct Project: Decodable { let id: String }
            let project: Project?
            let id: String?
        }
        let created: Created = try await client.post(path: "cowork/projects", body: Body(title: title))
        guard let id = created.project?.id ?? created.id else {
            throw URLError(.cannotParseResponse)
        }
        return id
    }

    /// Hands the main bot a request in a project (web coordinator.ts
    /// `sendToCoordinator`: `POST /api/v1/projects/:id/messages`).
    /// `attachments` are already-uploaded refs; omitted from the JSON when empty.
    func sendToCoordinator(projectId: String, text: String, workdir: String? = nil, attachments: [AttachmentRef]? = nil) async throws {
        struct Body: Encodable {
            let text: String
            let workdir: String?
            let attachments: [AttachmentRef]?
        }
        try await client.post(path: "projects/\(Self.escape(projectId))/messages",
                              body: Body(text: text, workdir: workdir, attachments: attachments?.isEmpty == false ? attachments : nil))
    }

    /// Batched send: `POST projects/:id/messages` with `batch: true`. The server answers
    /// 202 `{userMessage, batchId}` and plans after a short quiet; a `working` message
    /// then appears in the project's messages.
    func sendToCoordinatorBatched(projectId: String, text: String, workdir: String? = nil) async throws -> ProjectBatchAck {
        struct Body: Encodable {
            let text: String
            let batch: Bool
            let workdir: String?
        }
        return try await client.gapRequest("POST", path: "projects/\(Self.escape(projectId))/messages",
                                           body: Body(text: text, batch: true, workdir: workdir))
    }

    // MARK: Group chats (bot_group_routes.rs)

    func listGroups() async throws -> [BotGroupChat] {
        let rows: [BotGroupRecord] = try await client.get(path: "bot-groups")
        let decoder = JSONDecoder()
        return rows.map { row in
            BotGroupChat(
                id: row.id,
                name: row.name,
                image: row.image,
                members: (try? decoder.decode([GroupChatMember].self, from: Data(row.members_json.utf8))) ?? [],
                log: (try? decoder.decode([GroupChatMessage].self, from: Data(row.log_json.utf8))) ?? [],
                createdAt: row.created_at,
                updatedAt: row.updated_at
            )
        }
    }

    /// Upsert — the server keeps the last 80 log lines the web sends.
    func saveGroup(_ group: BotGroupChat) async throws {
        let encoder = JSONEncoder()
        let members = String(data: try encoder.encode(group.members), encoding: .utf8) ?? "[]"
        let log = String(data: try encoder.encode(Array(group.log.suffix(80))), encoding: .utf8) ?? "[]"
        try await client.put(path: "bot-groups", body: BotGroupRecord(
            id: group.id,
            name: group.name,
            image: group.image,
            members_json: members,
            log_json: log,
            created_at: group.createdAt,
            updated_at: group.updatedAt
        ))
    }

    func deleteGroup(id: String) async throws {
        try await client.delete(path: "bot-groups/\(Self.escape(id))")
    }

    // MARK: Memory (cowork memory, scoped by bot)

    // The bot's saved list comes from MemoryHubClient.listSaved(botId:) (GET /memory/saved?bot=).

    func addMemory(botId: String, content: String, type: String = "fact", source: String = "user") async throws {
        try await client.post(path: "cowork/memory", body: AddMemoryBody(bot: botId, content: content, type: type, source: source))
    }

    func forgetMemory(id: String) async throws {
        try await client.delete(path: "cowork/memory/\(Self.escape(id))")
    }

    // MARK: Channels (gateway)

    func listChannels(botId: String) async throws -> [BotChannel] {
        let response: BotChannelListResponse = try await client.get(path: "gateway/bots/\(Self.escape(botId))/channels")
        return response.channels
    }

    func setChannel(botId: String, accountId: String, enabled: Bool) async throws {
        try await client.put(
            path: "gateway/bots/\(Self.escape(botId))/channels/\(Self.escape(accountId))",
            body: SetChannelBody(enabled: enabled)
        )
    }

    // MARK: Main chat session

    /// Creates a bot chat session with Bot Mode metadata — the same shape as
    /// the web's `createCanonicalChat` (`botCanonicalFor`) or a bot thread
    /// session. The metadata bag is string-valued on iOS.
    func createBotSession(botId: String, botName: String, name: String,
                          metadata: [String: String]) async throws -> AgentSession {
        var bag = metadata
        bag["isBot"] = "true"
        bag["agentId"] = botId
        bag["botName"] = botName
        let body = CreateAgentSessionRequest(
            name: name,
            originSurface: "chat",
            sessionMode: "agent",
            agentId: botId,
            agentName: botName,
            metadata: bag
        )
        return try await client.post(path: "agent-sessions", body: body)
    }

    /// Stores the bot's greeting as the chat's first message, from the bot,
    /// without a model turn (web bot-greeting.ts `persistBotGreeting`):
    /// `POST /api/v1/agent-sessions/:id/messages` role assistant + noReply,
    /// labelled `source: "bot-greeting"`.
    func storeGreeting(sessionId: String, text: String) async throws {
        struct Body: Encodable {
            let text: String
            let role = "assistant"
            let noReply = true
            let metadata = ["source": "bot-greeting"]
        }
        try await client.post(path: "agent-sessions/\(Self.query(sessionId))/messages", body: Body(text: text))
    }

    /// Sends the person's own message into a session and starts the turn
    /// (web native-agent-api.ts `sessionApi.sendMessage(id, { text })`:
    /// `POST /api/v1/agent-sessions/:id/messages`). Returns once the
    /// message is accepted; the reply streams in the chat.
    /// `source` says where it was typed when that isn't the chat ("steer": while watching the bot's computer).
    func sendUserMessage(sessionId: String, text: String, attachments: [AttachmentRef]? = nil, source: String? = nil) async throws {
        /// `time_zone` (IANA name): the runtime answers in the user's local time.
        struct Metadata: Encodable { let time_zone: String }
        struct Body: Encodable { let text: String; let source: String?; let metadata: Metadata; let attachments: [AttachmentRef]? }
        try await client.post(path: "agent-sessions/\(Self.query(sessionId))/messages",
                              body: Body(text: text, source: source, metadata: Metadata(time_zone: TimeZone.current.identifier),
                                         attachments: attachments?.isEmpty == false ? attachments : nil))
    }

    // MARK: Pause all bots (runtime `GET`/`PUT /api/v1/bots/pause`)

    /// `{"paused": bool, "since": <unix seconds|null>, "by": <string|null>}`.
    struct BotPauseState: Decodable, Sendable, Equatable {
        let paused: Bool
        let since: Double?
        let by: String?
    }

    func botPauseState() async throws -> BotPauseState {
        let request = try await client.authorizedRequest(path: "bots/pause")
        return try await pauseRoundTrip(request)
    }

    /// `by` is "shortcut" for App Intents, "control" for the Control Center toggle.
    func setBotPaused(_ paused: Bool, by: String = "shortcut") async throws -> BotPauseState {
        struct Body: Encodable { let paused: Bool; let by: String }
        var request = try await client.authorizedRequest(path: "bots/pause", method: "PUT")
        request.httpBody = try JSONEncoder().encode(Body(paused: paused, by: by))
        return try await pauseRoundTrip(request)
    }

    private func pauseRoundTrip(_ request: URLRequest) async throws -> BotPauseState {
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        do { return try JSONDecoder().decode(BotPauseState.self, from: data) }
        catch { throw APIError.decoding(error) }
    }

    // MARK: Computers (computer_routes.rs / computer_embed.rs / computer_ws.rs)

    func listComputers(botId: String? = nil) async throws -> [ComputerRecord] {
        let path = botId.map { "computers?bot_id=\(Self.query($0))" } ?? "computers"
        let response: ComputerListResponse = try await client.get(path: path)
        return response.computers
    }

    func startComputer(id: String) async throws {
        try await client.post(path: "computers/\(Self.escape(id))/start", body: EmptyBody())
        ProductActivity.track("computer.started", ["kind": "cloud"])
    }

    /// Sleep after `secs` without use (60 to 86400), or never when nil.
    func setIdleTimeout(computerId: String, secs: Int?) async throws {
        var request = try await client.authorizedRequest(path: "computers/\(Self.escape(computerId))", method: "PATCH")
        // "Never" is an explicit null.
        request.httpBody = Data("{\"idle_timeout_secs\":\(secs.map(String.init) ?? "null")}".utf8)
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data, method: "PATCH")
    }

    /// Newest first. An answer without a list throws, so it never reads as "no copies".
    func copies(computerId: String) async throws -> [ComputerCopy] {
        let response: ComputerCopiesResponse = try await client.get(path: "computers/\(Self.escape(computerId))/snapshots")
        return response.snapshots.sorted {
            (ComputerSetup.date($0.createdAt) ?? .distantPast) > (ComputerSetup.date($1.createdAt) ?? .distantPast)
        }
    }

    func makeCopy(computerId: String) async -> ComputerCopyAnswer {
        await sendCopyWork(path: "computers/\(Self.escape(computerId))/snapshots", body: #"{"stateful":false}"#)
    }

    /// The disk goes back to that copy and everything newer is lost.
    func goBack(computerId: String, copyId: String) async -> ComputerCopyAnswer {
        await sendCopyWork(path: "computers/\(Self.escape(computerId))/snapshots/\(Self.escape(copyId))/restore", body: "{}")
    }

    private func sendCopyWork(path: String, body: String) async -> ComputerCopyAnswer {
        // Failing here means nothing was sent.
        guard var request = try? await client.authorizedRequest(path: path, method: "POST") else { return .refused(nil) }
        request.httpBody = Data(body.utf8)
        // Copying a disk can take minutes.
        request.timeoutInterval = 600
        guard let (data, response) = try? await client.send(request, once: true) else { return .unknown }
        return .read(status: (response as? HTTPURLResponse)?.statusCode, data: data)
    }

    func viewStatus(computerId: String) async throws -> ComputerViewStatus {
        try await client.get(path: "computers/\(Self.escape(computerId))/status")
    }

    func controlState(computerId: String) async throws -> ComputerControlState {
        try await client.get(path: "computers/\(Self.escape(computerId))/control")
    }

    /// Takes the control lease for this device. The device id header is what
    /// the web interceptor adds so control lands on this device
    /// (computer_routes.rs `user_holder`). Returns the lease's `acquired_at`.
    @discardableResult
    func takeControl(computerId: String, renewing acquisition: String? = nil) async throws -> String? {
        let query = acquisition.map { "?renew=" + Self.query($0) } ?? ""
        var request = try await client.authorizedRequest(
            path: "computers/\(Self.escape(computerId))/control/take" + query, method: "POST"
        )
        request.httpBody = Data("{}".utf8)
        request.setValue(Self.deviceId, forHTTPHeaderField: "x-allternit-device-id")
        request.setValue("ios", forHTTPHeaderField: "x-allternit-device-platform")
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
        return (try? JSONDecoder().decode(ComputerControlTakeResponse.self, from: data))?.control?.acquiredAt
    }

    func releaseControl(computerId: String, acquiredAt: String? = nil) async throws {
        let query = acquiredAt.map { "?acquired_at=" + Self.query($0) } ?? ""
        var request = try await client.authorizedRequest(
            path: "computers/\(Self.escape(computerId))/control/release" + query, method: "POST"
        )
        request.httpBody = Data("{}".utf8)
        request.setValue(Self.deviceId, forHTTPHeaderField: "x-allternit-device-id")
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
    }

    /// Mints a short-lived VNC token. Full control is only granted to the
    /// lease holder; everyone else watches read-only (server-enforced).
    func vncToken(computerId: String, readOnly: Bool) async throws -> String {
        var request = try await client.authorizedRequest(
            path: "computers/\(Self.escape(computerId))/ws-token", method: "POST"
        )
        request.httpBody = try JSONEncoder().encode(WSTokenBody(purpose: "vnc", read_only: readOnly))
        request.setValue(Self.deviceId, forHTTPHeaderField: "x-allternit-device-id")
        request.setValue("ios", forHTTPHeaderField: "x-allternit-device-platform")
        let (data, http) = try await client.send(request)
        try client.validate(http, data: data)
        let response = try JSONDecoder().decode(ComputerWSTokenResponse.self, from: data)
        guard response.computer_id == nil || response.computer_id == computerId,
              !response.token.isEmpty else { throw APIError.invalidResponse }
        if !readOnly && response.read_only == true {
            throw APIError.httpError(statusCode: 403, message: "Control changed. Reopen the screen to watch.")
        }
        return response.token
    }

    // MARK: Helpers

    /// A stable per-install device id for the control lease holder (kept in
    /// UserDefaults so it is readable off the main actor).
    static var deviceId: String {
        let key = "allternit-bot-mode-device-id"
        if let existing = UserDefaults.standard.string(forKey: key) { return existing }
        let fresh = UUID().uuidString
        UserDefaults.standard.set(fresh, forKey: key)
        return fresh
    }

    private struct EmptyBody: Encodable {}

    private struct AddMemoryBody: Encodable {
        let bot: String
        let content: String
        let type: String
        let source: String
    }

    private struct SetChannelBody: Encodable {
        let enabled: Bool
    }

    private struct WSTokenBody: Encodable {
        let purpose: String
        let read_only: Bool
    }

    static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
    }

    static func query(_ value: String) -> String {
        var allowed = CharacterSet.urlQueryAllowed
        allowed.remove(charactersIn: "&=+?")
        return value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value
    }
}

// MARK: - Files on bot sends

/// Uploads composer attachments for the bot routes that take `attachments`
/// (`POST /api/v1/projects/:id/messages`, `/agent-sessions/:id/messages`, and
/// the group chat's `/api/agent-chat`): each file goes to `POST /api/v1/uploads`
/// and the send carries the returned refs. A failed upload throws, so the
/// caller keeps the files and the text.
@MainActor
enum BotAttachmentUpload {
    /// Mirrors the server's `MAX_MESSAGE_ATTACHMENTS`
    /// (cmd/allternit-api gizzi_chat_stream.rs): it drops files past this many
    /// without saying so, so the app stops the send instead.
    nonisolated static let maxMessageAttachments = 10

    enum Failure: LocalizedError {
        case tooMany
        case uploadFailed(String)

        var errorDescription: String? {
            switch self {
            case .tooMany: return "You can send up to \(BotAttachmentUpload.maxMessageAttachments) files at once."
            case .uploadFailed(let name): return "Couldn't upload \(name)."
            }
        }
    }

    /// Makes the composer's store upload each file as soon as it is attached.
    static func bind(_ store: AttachmentStore) {
        let client = AgentChatClient()
        store.bind(AttachmentUploader(upload: { name, mediaType, data in
            try await client.upload(name: name, mediaType: mediaType, dataBase64: data.base64EncodedString()).url
        }))
    }

    /// The refs for `staged`, in order: reuses finished uploads, waits for ones in flight.
    static func refs(for staged: [StagedAttachment], store: AttachmentStore) async throws -> [AttachmentRef] {
        guard staged.count <= maxMessageAttachments else { throw Failure.tooMany }
        var refs: [AttachmentRef] = []
        for item in staged {
            let url: String
            do {
                if store.isBound {
                    url = try await store.uploadedURL(for: item)
                } else {
                    url = try await AgentChatClient().upload(name: item.filename, mediaType: item.mediaType,
                                                             dataBase64: item.data.base64EncodedString()).url
                }
            } catch {
                if Task.isCancelled { throw CancellationError() }
                throw Failure.uploadFailed(item.filename)
            }
            refs.append(AttachmentRef(url: url, dataBase64: nil, mediaType: item.mediaType, name: item.filename))
        }
        return refs
    }
}
