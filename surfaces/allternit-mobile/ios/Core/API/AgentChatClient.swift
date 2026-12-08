import Foundation
import UIKit

/// Composer "+" sheet tool options, sent as `metadata.tools` on every
/// agent-chat request (ToolOptionsStore is the persisted source).
struct ToolOptions: Encodable, Sendable {
    let webSearch: Bool
    let research: Bool
    /// "auto" | "on_demand" | "always" (ToolAccess raw values).
    let toolAccess: String
    /// Optional response style override: "formal" | "creative" | "technical".
    let style: String?
}

/// One composer-staged attachment in the agent-chat body. `url` is the
/// `POST /api/v1/uploads` result; `dataBase64` inlines small payloads
/// without an upload round-trip. The agent-chat bridge forwards each as
/// a gizzi `{"type":"file","url":...}` part.
struct AttachmentRef: Encodable, Sendable {
    let url: String?
    let dataBase64: String?
    let mediaType: String
    let name: String?
}

/// A session agent's pane_artifact tool call, waiting on the app that shows the
/// session's editor (gizzi `PaneArtifact.Request`; web pane-artifact-bridge.ts).
struct PaneArtifactRequest: Sendable {
    let requestId: String
    let sessionId: String
    /// When the agent asked (ms). Older than the agent's wait: already failed there.
    let time: Double?
    /// The sync event's JSON, which the editor page reads itself.
    let payload: String
}

/// The editor's answer, passed to the agent as it is (gizzi `PaneArtifact.Result`).
struct PaneArtifactResult: Codable, Sendable {
    var ok: Bool
    var artifact: String? = nil
    var text: String? = nil
    var mutated: Bool? = nil
    var image: String? = nil
    var error: String? = nil

    static func failed(_ message: String) -> PaneArtifactResult {
        PaneArtifactResult(ok: false, error: message)
    }
}

/// What the studio reads from the session sync stream.
enum SessionSyncEvent: Sendable {
    case connected
    /// The stream's position, to resume from after a reconnect.
    case cursor(String)
    case paneArtifact(PaneArtifactRequest)
    /// A media_generate render or an artifact_check for this phone to run.
    case paneRender(PaneRenderRequest)
    /// The conversation moved to a fresh session (context handoff).
    case handedOff(from: String, to: String)
    /// A Code session's terminal changed model (`session.model_switch`).
    case modelSwitch(TerminalModelSwitch)
}

private struct SessionSyncFrame: Decodable {
    let type: String
    let requestId: String?
    let sessionId: String?
    let time: Double?
    let to: String?

    enum CodingKeys: String, CodingKey {
        case type, time, to
        case requestId = "request_id"
        case sessionId = "session_id"
    }
}

/// Errors specific to the chat path.
enum AgentChatClientError: Error, LocalizedError {
    /// No gizzi-code/Fabric node is currently reachable.
    case noReachableNode
    /// The API answered 409 `{"error":"no_brain"}`: no model was named and
    /// the user never chose a default brain (there is no fallback model).
    case noBrain

    /// The API's fixed `no_brain` message (also the streamed error text).
    static let noBrainMessage = "Pick a brain first."

    var errorDescription: String? {
        switch self {
        case .noReachableNode:
            return "No reachable harness. Make sure Allternit Desktop is running or a runtime backend is paired."
        case .noBrain:
            return Self.noBrainMessage
        }
    }
}

/// Client for the agent-chat protocol.
///
/// Sessions and messages are managed by the platform gateway
/// (`POST /api/v1/agent-sessions`, `GET /api/v1/agent-sessions/:id/messages`,
/// etc.). A turn streams from `POST /api/agent-chat` on the resolved
/// computer, as on the web. If no computer resolves, the stream fails fast
/// with `AgentChatClientError.noReachableNode`.
final class AgentChatClient: ObservableObject, @unchecked Sendable {
    private let client: APIClient
    /// Set for a chat bound to one computer (Start anywhere): turns stream
    /// there instead of to the app's current computer.
    private let streamBaseURL: URL?

    init(client: APIClient = .shared, streamBaseURL: URL? = nil) {
        self.client = client
        self.streamBaseURL = streamBaseURL
    }

    /// A client for chat sessions on one computer, through the relay: the
    /// session routes, its turns and Stop all reach `runtimeId`.
    static func bound(to runtimeId: String) -> AgentChatClient {
        let relay = RuntimeRelayClient.relayBaseURL(runtimeId: runtimeId)
        return AgentChatClient(
            client: APIClient(baseURL: relay.appendingPathComponent("api/v1"),
                              tokenProvider: { try await AuthManager.shared.getToken() }),
            streamBaseURL: relay
        )
    }

    private func resolvedBaseURL() async -> URL? {
        if let streamBaseURL { return streamBaseURL }
        return await InstanceConnection.resolve()?.baseURL
    }

    /// Resolve through this chat's pinned computer. Session record IDs are native IDs on
    /// the gateway; startBinding/gizziSessionId explicitly override wrapper thread IDs.
    func guidanceTarget(sessionId: String, binding: StartBinding? = nil) async throws -> GuidanceTarget {
        if let binding {
            guard binding.kind == .engine, let id = binding.sessionId else {
                throw GuidanceFailure("External terminal session: Guidance unsupported (\(binding.runtime))")
            }
            return GuidanceTarget(baseURL: RuntimeRelayClient.relayBaseURL(runtimeId: binding.runtimeId),
                                  sessionId: id, directory: binding.folder)
        }
        guard let base = await resolvedBaseURL() else { throw GuidanceFailure("Connect a computer to use Guidance") }
        struct Record: Decodable {
            struct Metadata: Decodable {
                let directory: String?
                let gizziSessionId: String?
                let startBinding: StartBinding?
            }
            let id: String
            let metadata: Metadata?
        }
        let api = APIClient(baseURL: base.appendingPathComponent("api/v1"), tokenProvider: { try await AuthManager.shared.getToken() })
        let record: Record = try await api.get(path: "agent-sessions/\(Self.escape(sessionId))")
        if let bound = record.metadata?.startBinding {
            return try await guidanceTarget(sessionId: sessionId, binding: bound)
        }
        guard let directory = record.metadata?.directory, !directory.isEmpty else {
            throw GuidanceFailure("Guidance unavailable: native session directory is missing")
        }
        return GuidanceTarget(baseURL: base, sessionId: record.metadata?.gizziSessionId ?? record.id, directory: directory)
    }

    /// Response of `POST /api/v1/uploads` (upload_routes.rs).
    struct UploadResponse: Decodable {
        let uploadId: String
        let url: String
    }

    private struct UploadRequest: Encodable {
        let name: String
        let mediaType: String
        let dataBase64: String
    }

    // MARK: - Sessions (REST, /api/v1/agent-sessions)

    /// Creates a session; returns the `ses_*` session record.
    ///
    /// `originSurface` is the current app mode ("chat" | "cowork"),
    /// `sessionMode` is "agent" when the composer's agent pill is on
    /// (otherwise "regular"). `agentModeId` is the selected bottom-deck
    /// tile, carried as `metadata.agentModeId` like the web
    /// (mode-session-store.ts:897-905). `projectId` is the selected cowork
    /// project, carried as `metadata.projectId` — the backend stamps it onto
    /// the gizzi session so list responses can group chats by project
    /// (agent_session_routes.rs create_session). `ephemeral` marks an
    /// incognito chat (Phase 6), carried as `metadata.ephemeral`. `persona`
    /// is the onboarding work-profile answer (Phase 10), carried as
    /// `metadata.persona`.
    func createSession(name: String,
                       originSurface: String,
                       sessionMode: String,
                       agentId: String? = nil,
                       agentName: String? = nil,
                       agentModeId: String? = nil,
                       projectId: String? = nil,
                       ephemeral: Bool = false,
                       persona: String? = nil,
                       permissionMode: String? = nil,
                       extraMetadata: [String: String] = [:],
                       workingDirectory: String? = nil) async throws -> AgentSession {
        // Harness & Bots 2.0: a plain chat started on a runtime other than
        // Allternit carries `runtime` + `brainMode`/`harness` (ChatRuntimeStore).
        var metadata: [String: String] = extraMetadata
        if let agentModeId { metadata["agentModeId"] = agentModeId }
        // The composer's Auto · Ask · Read-only pill (web permission-mode.ts),
        // read by the agent-chat bridge as `permissionMode`.
        if let permissionMode { metadata["permissionMode"] = permissionMode }
        if let projectId { metadata["projectId"] = projectId }
        if let persona { metadata["persona"] = persona }
        // Incognito chats (Phase 6): carried as `metadata.ephemeral = "true"`
        // (the metadata bag is string-valued); the backend also accepts a
        // top-level bool. Ephemeral sessions are excluded from list responses
        // and purged on abort (agent_session_routes.rs create_session).
        if ephemeral { metadata["ephemeral"] = "true" }
        let body = CreateAgentSessionRequest(
            name: name,
            originSurface: originSurface,
            sessionMode: sessionMode,
            agentId: agentId,
            agentName: agentName,
            metadata: metadata.isEmpty ? nil : metadata
        )
        if let directory = workingDirectory {
            var request = try await client.authorizedRequest(path: "agent-sessions", method: "POST")
            request.setValue(directory, forHTTPHeaderField: "x-gizzi-directory")
            request.httpBody = try JSONEncoder().encode(body)
            let (data, response) = try await client.send(request)
            try client.validate(response)
            return try JSONDecoder().decode(AgentSession.self, from: data)
        }
        return try await client.post(path: "agent-sessions", body: body)
    }

    /// Merges `metadata` into a session (`PATCH /api/v1/agent-sessions/:id`,
    /// merge semantics — web native-agent-api.ts updateSession).
    /// Start anywhere: where this thread runs (`metadata.startBinding`, the
    /// web's binding.ts shape) and the permission it started with.
    func updateSessionBinding(sessionId: String, binding: StartBinding, permissionMode: String, explicit: Bool) async throws {
        struct Metadata: Encodable { let startBinding: StartBinding; let permissionMode: String; let permissionModeExplicit: Bool }
        struct Body: Encodable { let metadata: Metadata }
        try await client.patch(path: "agent-sessions/\(Self.escape(sessionId))",
                               body: Body(metadata: Metadata(startBinding: binding, permissionMode: permissionMode,
                                                             permissionModeExplicit: explicit)))
    }

    func updateSessionMetadata(sessionId: String, metadata: [String: String]) async throws {
        struct Body: Encodable { let metadata: [String: String] }
        try await client.patch(path: "agent-sessions/\(Self.escape(sessionId))", body: Body(metadata: metadata))
    }

    /// Lists all sessions (the production sidebar's history source).
    func listSessions() async throws -> [AgentSession] {
        let response: AgentSessionListResponse = try await client.get(path: "agent-sessions")
        return response.sessions
    }

    // MARK: - Agent registry (REST, /api/v1/agents)

    /// Lists registered agents — the data source for the composer's agent
    /// selector (web: agent.service.ts:67-92 → GET /api/v1/agents).
    func listAgents() async throws -> [AgentSummary] {
        let response: AgentListResponse = try await client.get(path: "agents")
        return response.agents
    }

    /// Lists the flattened runtime-model catalog (`GET /api/v1/models`, a
    /// bare array) — the composer model pill's data source.
    func listModels() async throws -> [RuntimeModel] {
        try await client.get(path: "models")
    }

    /// Lists all messages of a session (history view + foreground reconcile).
    func listMessages(sessionId: String) async throws -> [AgentSessionMessage] {
        try await client.get(path: "agent-sessions/\(Self.escape(sessionId))/messages")
    }

    /// The session's context window (`GET agent-sessions/:id/context`, gizzi
    /// `/session/:id/context`; plan limits left out). nil before the
    /// session's first turn.
    func sessionContext(sessionId: String) async throws -> SessionContextBreakdown? {
        let response: SessionContextResponse = try await client.get(path: "agent-sessions/\(Self.escape(sessionId))/context?limits=false")
        return response.breakdown
    }

    /// Everything the session delegated, newest first: background shells and
    /// subagents (`GET agent-sessions/:id/tasks`, gizzi `SessionTasks.Item`).
    func sessionTasks(sessionId: String) async throws -> [SessionTask] {
        try await client.get(path: "agent-sessions/\(Self.escape(sessionId))/tasks")
    }

    /// Stops a running background task (kills a shell, aborts a subagent).
    func cancelBackgroundTask(sessionId: String, taskId: String) async throws {
        try await client.post(path: "agent-sessions/\(Self.escape(sessionId))/background-tasks/\(Self.escape(taskId))/cancel")
    }

    /// The pull requests the session opened or pushed to
    /// (`GET agent-sessions/prs?ids=<id>` → `{ bySession: { id: [pr] } }`).
    func sessionPullRequests(sessionId: String) async throws -> [LinkedPullRequest] {
        let ids = sessionId.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? sessionId
        let response: SessionPullRequestsResponse = try await client.get(path: "agent-sessions/prs?ids=\(ids)")
        return response.bySession?[sessionId] ?? []
    }

    /// Aborts an in-flight generation server-side.
    func abort(sessionId: String) async throws {
        try await client.post(path: "agent-sessions/\(Self.escape(sessionId))/abort")
    }

    /// Conversation revert (Phase 8 edit-resend), live on the backend
    /// (agent_session_routes.rs — probed 2026-07: 200 on a valid session).
    ///
    /// The server (`RevertSessionBody`) requires `{"messageId": …}`: the
    /// message to revert back to. A bodyless POST fails and the old turn would
    /// never be reverted.
    func revert(sessionId: String, messageId: String) async throws {
        struct Body: Encodable { let messageId: String }
        try await client.post(path: "agent-sessions/\(Self.escape(sessionId))/revert", body: Body(messageId: messageId))
    }

    /// Earlier versions of edited turns (`GET agent-sessions/:id/branches`,
    /// newest first, max 20). Runtimes that predate the route answer 404:
    /// that is "no branches", not an error.
    func branches(sessionId: String) async throws -> [MessageBranch] {
        do {
            return try await client.get(path: "agent-sessions/\(Self.escape(sessionId))/branches")
        } catch let APIError.httpError(statusCode, _) where statusCode == 404 {
            return []
        }
    }

    // MARK: - Uploads (POST /api/v1/uploads)

    /// Uploads one staged attachment; returns the fetchable `{uploadId, url}`
    /// ref the agent-chat body then references.
    func upload(name: String, mediaType: String, dataBase64: String) async throws -> UploadResponse {
        try await client.post(
            path: "uploads",
            body: UploadRequest(name: name, mediaType: mediaType, dataBase64: dataBase64)
        )
    }

    // MARK: - Chat streaming

    /// Body of `POST /api/agent-chat`, the same body m.allternit.com sends
    /// (native-agent-api.ts chatApi.streamChat). `metadata.tools` carries the
    /// "+" sheet's tool options; the bridge turns `attachments` into gizzi
    /// file parts.
    private struct AgentChatRequest: Encodable {
        /// `form_factor: "phone"` tells the runtime to add its small-screen reply block.
        /// `time_zone` (IANA name) lets the runtime answer in the user's local time.
        /// `answer_cards: "widgets"` says this app draws the `writing` draft card
        /// (and lookup cards from tool results), so the runtime adds only that
        /// short card manual instead of the full answer catalog.
        /// `screen_context: "available"` says this app can answer capture_screen_context
        /// with its own view (ScreenContextResponder); sent only while the app is in front.
        /// Optional fields are omitted when nil.
        struct Metadata: Encodable { let tools: ToolOptions?; let form_factor: String?; let time_zone: String?; let screen_context: String?; let answer_cards: String?; let turn: String?; let image_prompt: String? }
        let chatId: String
        let message: String
        let agentId: String?
        let systemPrompt: String?
        let runtimeModelId: String?
        let effort: String?
        /// Fast (priority tier); the server keeps it only for models that offer it.
        let fast: Bool?
        let attachments: [AttachmentRef]?
        let metadata: Metadata?
        /// The session's working folder (its project's); "" clears it.
        let workdir: String?
        /// This turn's location (the card's Share location). Optional; omitted when nil.
        let client_location: ClientLocation?
        /// Settings → Response style → Try this style: the style to answer in, unsaved. Omitted when nil.
        let stylePreview: StylePreview?
        /// A server skill the person picked with `/<id>`. Omitted when nil.
        let skill: SkillPick?
    }

    /// `stylePreview` of a chat send: the on-screen style and custom instructions
    /// (`response_style` is a `ResponseStyle` raw value).
    struct StylePreview: Encodable, Sendable, Equatable {
        let response_style: String
        let custom_instructions: String
    }

    /// `skill: { id, arguments? }` on the turn request (MCP server skills).
    struct SkillPick: Encodable, Sendable { let id: String; let arguments: String? }

    /// `client_location` of a chat send: `at` is RFC 3339 UTC, `time_zone` IANA,
    /// `precision` is "precise" only for a precise share (omitted for approximate).
    struct ClientLocation: Codable, Sendable, Equatable {
        let lat: Double
        let lon: Double
        let accuracyM: Int
        let timeZone: String
        let at: String
        let precision: String?

        enum CodingKeys: String, CodingKey {
            case lat, lon, at, precision
            case accuracyM = "accuracy_m"
            case timeZone = "time_zone"
        }

        /// Approximate shares are rounded to 2 decimals; precise ones go as-is.
        init(lat: Double, lon: Double, accuracyM: Int, precise: Bool) {
            self.lat = precise ? lat : (lat * 100).rounded() / 100
            self.lon = precise ? lon : (lon * 100).rounded() / 100
            self.accuracyM = accuracyM
            self.timeZone = TimeZone.current.identifier
            let f = ISO8601DateFormatter()
            f.formatOptions = [.withInternetDateTime]
            self.at = f.string(from: Date())
            self.precision = precise ? "precise" : nil
        }
    }

    /// `GET /api/v1/agent-chat/style-preview`: whether this runtime can preview a
    /// response style, and how many previews are left. Same base and auth as the
    /// chat stream. A 404 or any other failure throws: the caller hides the card.
    struct StylePreviewStatus: Decodable, Sendable {
        let supported: Bool
        let remaining: Int?
        let limit: Int?
    }

    func stylePreviewStatus() async throws -> StylePreviewStatus {
        guard let baseURL = await InstanceConnection.resolve()?.baseURL else {
            throw AgentChatClientError.noReachableNode
        }
        var request = URLRequest(url: baseURL.appendingPathComponent("api/v1/agent-chat/style-preview"))
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        request.timeoutInterval = 15
        let (data, response) = try await InstanceConnection.data(for: request)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw APIError.invalidResponse
        }
        return try JSONDecoder().decode(StylePreviewStatus.self, from: data)
    }

    /// Sends `text` to the session and streams the response frames.
    ///
    /// `POST /api/agent-chat` on the resolved computer (relay, mesh or
    /// direct gizzi-code, which mounts it under `/api`); the response body is
    /// the `AgentChatEvent` SSE stream, as on the web. The session-worker
    /// invoke + events path is not used: computers answer invoke but don't
    /// serve `/v1/session-worker/sessions/:id/events` (404), so the reply
    /// never reached the phone.
    ///
    /// Throws `AgentChatClientError.noReachableNode` when no computer resolves.
    /// Only the foreground composer opts in. Helpers, replay and retry default to no marker.
    nonisolated static func personTurn(personInitiated: Bool, isForeground: Bool) -> String? {
        personInitiated && isForeground ? "person" : nil
    }

    func sendMessageStream(sessionId: String, text: String, agentId: String? = nil, systemPrompt: String? = nil, runtimeModelId: String? = nil, effort: String? = nil, attachments: [AttachmentRef]? = nil, tools: ToolOptions? = nil, workdir: String? = nil, clientLocation: ClientLocation? = nil, personInitiated: Bool = false, imagePrompt: String? = nil, stylePreview: StylePreview? = nil, skill: SkillPick? = nil) -> AsyncThrowingStream<AgentChatEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    guard let baseURL = await self.resolvedBaseURL() else {
                        throw AgentChatClientError.noReachableNode
                    }
                    var request = URLRequest(url: baseURL.appendingPathComponent("api/agent-chat"))
                    request.httpMethod = "POST"
                    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
                    request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                    if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                    }
                    // Streams are long-lived; the default 60s idle timeout
                    // would kill slow generations between frames.
                    request.timeoutInterval = 600
                    let formFactor: String? = await MainActor.run { UIDevice.current.userInterfaceIdiom == .phone ? "phone" : nil }
                    // A send from the background (an intent, a share) has no chat on
                    // screen to answer a screen context request, so no hint then.
                    let screenContext: String? = await MainActor.run { UIApplication.shared.applicationState == .active ? "available" : nil }
                    request.httpBody = try JSONEncoder().encode(AgentChatRequest(
                        chatId: sessionId,
                        message: text,
                        agentId: agentId,
                        systemPrompt: systemPrompt,
                        runtimeModelId: runtimeModelId,
                        effort: effort,
                        fast: UserDefaults.standard.bool(forKey: "allternit-model-fast") ? true : nil,
                        attachments: attachments,
                        metadata: AgentChatRequest.Metadata(tools: tools, form_factor: formFactor, time_zone: TimeZone.current.identifier, screen_context: screenContext, answer_cards: "widgets", turn: Self.personTurn(personInitiated: personInitiated, isForeground: screenContext != nil), image_prompt: Self.personTurn(personInitiated: personInitiated, isForeground: screenContext != nil) == nil ? nil : imagePrompt.flatMap { (1...16000).contains($0.utf16.count) ? $0 : nil }),
                        workdir: workdir,
                        client_location: clientLocation,
                        stylePreview: stylePreview,
                        skill: skill
                    ))

                    let (bytes, response) = try await InstanceConnection.bytes(for: request)
                    guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
                    guard (200...299).contains(http.statusCode) else {
                        if [409, 410, 428].contains(http.statusCode) {
                            var body = ""
                            for try await line in bytes.lines where body.count < 4096 { body += line }
                            if http.statusCode == 409, body.contains("\"no_brain\"") { throw AgentChatClientError.noBrain }
                            // A relayed compute-gate refusal (428, or 409/410 compute_required /
                            // free_computers_retired) is the no-computer state, not a raw error:
                            // open the gate as APIClient.validate does and carry the gate sentence,
                            // so isComputeGateRefusal holds for the send's error too.
                            if http.statusCode == 428
                                || body.range(of: #"\b(compute_required|free_computers_retired)\b"#, options: .regularExpression) != nil {
                                await MainActor.run { ComputeStatusStore.shared.noteComputeRequired(method: "POST") }
                                throw APIError.httpError(statusCode: http.statusCode, message: CalmCopy.computeRequired)
                            }
                        }
                        throw APIError.httpError(statusCode: http.statusCode, message: nil)
                    }

                    let decoder = JSONDecoder()
                    for try await line in bytes.lines {
                        try Task.checkCancellation()
                        // SSE frames are `data: {json}`; keep-alive comments
                        // and event lines are skipped.
                        guard line.hasPrefix("data: ") else { continue }
                        let payload = String(line.dropFirst(6))
                        guard !payload.isEmpty else { continue }
                        if payload == "[DONE]" { break }
                        guard let data = payload.data(using: .utf8),
                              let event = try? decoder.decode(AgentChatEvent.self, from: data) else {
                            print("agent-chat: skipping undecodable frame: \(payload)")
                            continue
                        }
                        if case .ignored = event { continue }
                        continuation.yield(event)
                        if event.isTerminal { break }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }

            // Cancelling the consumer cancels the Task, which cancels the
            // underlying URLSession stream. Server-side abort is the caller's
            // job (ChatViewModel.stopStreaming → abort(sessionId:)).
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    // MARK: - Session sync (the agent's pane_artifact requests)

    /// The session sync stream on the computer the chat runs on
    /// (`GET /api/v1/agent-sessions/sync`, served by gizzi and allternit-api),
    /// narrowed to what the studio needs. Ends or throws when the connection
    /// does; the caller reconnects with the last `.cursor`, and the server
    /// replays what was missed.
    func sessionSyncEvents(since cursor: String?) -> AsyncThrowingStream<SessionSyncEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    guard let baseURL = await self.resolvedBaseURL() else {
                        throw AgentChatClientError.noReachableNode
                    }
                    var url = baseURL.appendingPathComponent("api/v1/agent-sessions/sync")
                    if let cursor, var components = URLComponents(url: url, resolvingAgainstBaseURL: false) {
                        components.queryItems = [URLQueryItem(name: "since", value: cursor)]
                        url = components.url ?? url
                    }
                    var request = URLRequest(url: url)
                    request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                    if let cursor { request.setValue(cursor, forHTTPHeaderField: "Last-Event-ID") }
                    if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                    }
                    // An idle stream times out here and reconnects from the cursor.
                    request.timeoutInterval = 600

                    let (bytes, response) = try await InstanceConnection.bytes(for: request)
                    guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
                    guard (200...299).contains(http.statusCode) else {
                        throw APIError.httpError(statusCode: http.statusCode, message: nil)
                    }
                    continuation.yield(.connected)

                    let decoder = JSONDecoder()
                    for try await line in bytes.lines {
                        try Task.checkCancellation()
                        if line.hasPrefix("id:") {
                            let id = line.dropFirst(3).trimmingCharacters(in: .whitespaces)
                            if !id.isEmpty { continuation.yield(.cursor(id)) }
                            continue
                        }
                        // Most of this stream is every session's reply text;
                        // only these frames get decoded.
                        guard line.hasPrefix("data:"),
                              line.contains("pane_artifact_requested") || line.contains("pane_render_requested") || line.contains("handed_off") || line.contains("model_switch")
                                || ScreenContextRequest.mayMatch(line) else { continue }
                        let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                        guard let frame = try? decoder.decode(SessionSyncFrame.self, from: Data(payload.utf8)) else { continue }
                        if frame.type == "model_switch" {
                            if let event = TerminalModelSwitch.decode(frameJSON: Data(payload.utf8)) { continuation.yield(.modelSwitch(event)) }
                            continue
                        }
                        // capture_screen_context: answered here from the app's own
                        // view (ScreenContextResponder), on any chat screen running
                        // this stream; the responder takes each request once.
                        if ScreenContextRequest.frameTypes.contains(frame.type) {
                            if let request = ScreenContextRequest(payload: payload) {
                                Task { await ScreenContextResponder.shared.answer(request, client: self) }
                            }
                            continue
                        }
                        switch frame.type {
                        case "pane_artifact_requested":
                            guard let requestId = frame.requestId, let sessionId = frame.sessionId else { continue }
                            continuation.yield(.paneArtifact(PaneArtifactRequest(requestId: requestId, sessionId: sessionId, time: frame.time, payload: payload)))
                        case "pane_render_requested":
                            guard let request = PaneRenderRequest(payload: payload) else { continue }
                            continuation.yield(.paneRender(request))
                        case "handed_off":
                            guard let sessionId = frame.sessionId, let to = frame.to else { continue }
                            continuation.yield(.handedOff(from: sessionId, to: to))
                        default:
                            continue
                        }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    /// Answers a pane_artifact request on the computer that asked. allternit-api
    /// serves `/api/v1/pane-artifact`, a gizzi reached directly serves
    /// `/v1/pane-artifact`, and a relay can end at either, so the likely one
    /// goes first and a 404 tries the other. False when neither knows the
    /// request: the agent's wait already ended.
    @discardableResult
    func replyPaneArtifact(requestId: String, result: PaneArtifactResult) async throws -> Bool {
        guard let resolved = await InstanceConnection.resolve() else {
            throw AgentChatClientError.noReachableNode
        }
        let paths = ["api/v1/pane-artifact/\(requestId)/reply", "v1/pane-artifact/\(requestId)/reply"]
        for path in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(path))
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = try JSONEncoder().encode(result)
            let (_, response) = try await InstanceConnection.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            if (200...299).contains(http.statusCode) { return true }
            if http.statusCode != 404 {
                throw APIError.httpError(statusCode: http.statusCode, message: nil)
            }
        }
        return false
    }

    /// Answers a pane_render request (media_generate, artifact_check) on the
    /// computer that asked; same two routes as `replyPaneArtifact`.
    @discardableResult
    func replyPaneRender(requestId: String, result: PaneRenderResult) async throws -> Bool {
        guard let resolved = await InstanceConnection.resolve() else {
            throw AgentChatClientError.noReachableNode
        }
        let paths = ["api/v1/pane-render/\(requestId)/reply", "v1/pane-render/\(requestId)/reply"]
        for path in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(path))
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = try JSONEncoder().encode(result)
            let (_, response) = try await InstanceConnection.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            if (200...299).contains(http.statusCode) { return true }
            if http.statusCode != 404 {
                throw APIError.httpError(statusCode: http.statusCode, message: nil)
            }
        }
        return false
    }

    /// Reconcile pending browser jobs after a sync reconnect. Listing never authorizes a send.
    func pendingPaneRenders() async throws -> [PaneRenderRequest] {
        let data = try await browserPaneRequest(path: "", method: "GET", body: nil)
        guard let list = try JSONSerialization.jsonObject(with: data) as? [[String: Any]] else { throw APIError.invalidResponse }
        return list.compactMap { object in
            guard let data = try? JSONSerialization.data(withJSONObject: object), let json = String(data: data, encoding: .utf8) else { return nil }
            return PaneRenderRequest(payload: json)
        }
    }

    /// Claim only after native prompt confirmation. Progress and reply carry the same executor id.
    func claimBrowserImage(requestId: String, executorId: String) async throws {
        let data = try JSONSerialization.data(withJSONObject: ["executorId": executorId])
        let escaped = requestId.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? requestId
        _ = try await browserPaneRequest(path: "/" + escaped + "/claim", method: "POST", body: data)
    }

    private func browserPaneRequest(path: String, method: String, body: Data?) async throws -> Data {
        guard let resolved = await InstanceConnection.resolve() else { throw AgentChatClientError.noReachableNode }
        let paths = ["api/v1/pane-render", "v1/pane-render"]
        for prefix in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(prefix + path))
            request.httpMethod = method
            request.httpBody = body
            request.timeoutInterval = 10
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = try await AuthManager.shared.getToken(), !token.isEmpty { request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization") }
            let (data, response) = try await InstanceConnection.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            if (200...299).contains(http.statusCode) { return data }
            if http.statusCode != 404 { throw APIError.httpError(statusCode: http.statusCode, message: "Image job unavailable or claimed by another device.") }
        }
        throw APIError.httpError(statusCode: 404, message: "Image job is no longer pending.")
    }

    /// Tells the agent how far a pane_render request has got (stage, frame N of
    /// M, a small preview): platform #2802, `POST /pane-render/:id/progress`.
    /// Fire-and-forget by design: a failure never fails the render. False once
    /// neither route knows the request (it ended or timed out), so the caller
    /// stops reporting; true when it was taken or the network failed (try the next one).
    func postPaneRenderProgress(requestId: String, detail: GenerationProgressDetail, executorId: String? = nil) async -> Bool {
        guard let resolved = await InstanceConnection.resolve(),
              let encoded = try? JSONEncoder().encode(detail),
              var object = (try? JSONSerialization.jsonObject(with: encoded)) as? [String: Any] else { return true }
        if let executorId { object["executorId"] = executorId }
        guard let body = try? JSONSerialization.data(withJSONObject: object) else { return true }
        let paths = ["api/v1/pane-render/\(requestId)/progress", "v1/pane-render/\(requestId)/progress"]
        for path in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(path))
            request.httpMethod = "POST"
            request.timeoutInterval = 8
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = try? await AuthManager.shared.getToken(), !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = body
            guard let (_, response) = try? await InstanceConnection.data(for: request),
                  let http = response as? HTTPURLResponse else { return true }
            if (200...299).contains(http.statusCode) { return true }
            if http.statusCode != 404 { return true }
        }
        return false
    }

    /// Answers a capture_screen_context request with the app's view, on the
    /// computer that asked; same two routes as `replyPaneArtifact`. False when
    /// neither knows the request (it timed out, or another app answered first).
    @discardableResult
    func replyScreenContext(requestId: String, reply: ScreenContextReply) async throws -> Bool {
        guard let resolved = await InstanceConnection.resolve() else {
            throw AgentChatClientError.noReachableNode
        }
        let paths = ["api/v1/screen-context/\(requestId)/reply", "v1/screen-context/\(requestId)/reply"]
        for path in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(path))
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = try JSONEncoder().encode(reply)
            let (_, response) = try await InstanceConnection.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            if (200...299).contains(http.statusCode) { return true }
            if http.statusCode != 404 {
                throw APIError.httpError(statusCode: http.statusCode, message: nil)
            }
        }
        return false
    }

    /// Stores a rendered file (a native video's MP4) on the computer the chat
    /// runs on and returns its API path, like the web's mediaArtifactsApi.
    func uploadMediaArtifact(_ data: Data, mime: String) async throws -> String {
        guard let resolved = await InstanceConnection.resolve() else {
            throw AgentChatClientError.noReachableNode
        }
        let paths = ["api/v1/media/artifacts", "v1/media/artifacts"]
        for path in resolved.isRelay ? paths : paths.reversed() {
            var request = URLRequest(url: resolved.baseURL.appendingPathComponent(path))
            request.httpMethod = "POST"
            request.setValue(mime, forHTTPHeaderField: "Content-Type")
            if let token = try await AuthManager.shared.getToken(), !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            request.httpBody = data
            request.timeoutInterval = 300
            let (body, response) = try await InstanceConnection.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
            if http.statusCode == 404 { continue }
            guard (200...299).contains(http.statusCode) else {
                throw APIError.httpError(statusCode: http.statusCode, message: String(data: body, encoding: .utf8))
            }
            struct Stored: Decodable { let artifact_url: String }
            return try JSONDecoder().decode(Stored.self, from: body).artifact_url
        }
        throw APIError.httpError(statusCode: 404, message: "This computer can't store rendered files.")
    }

    /// Web uses `encodeURIComponent` on session ids (ses_* ids are already
    /// path-safe; this is parity insurance).
    private static func escape(_ sessionId: String) -> String {
        sessionId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? sessionId
    }
}


// MARK: - Edited-message history

/// One revert-and-resend: the messages the edit removed, as
/// `GET agent-sessions/:id/branches` returns them.
struct MessageBranch: Decodable, Sendable, Identifiable, Equatable {
    let id: String
    let anchorMessageId: String
    let createdAt: String
    let messages: [Message]

    struct Message: Decodable, Sendable, Identifiable, Equatable {
        let id: String
        let role: String
        let content: String
        let timestamp: String
    }
}

/// Matches branches to the turn they replaced. The resent user message gets a
/// NEW id, so the anchor id never matches the live transcript: the turn is the
/// first message after the last live message older than the anchor's time.
enum EditHistory {
    struct Entry: Equatable {
        let id: String
        let role: String
        let date: Date
    }

    static func parse(_ value: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: value) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: value)
    }

    /// `transcript` is the live feed in order. Result: user message id → its
    /// earlier versions, newest first. Branches that match no user message are
    /// dropped.
    static func map(branches: [MessageBranch], transcript: [Entry]) -> [String: [MessageBranch]] {
        var result: [String: [MessageBranch]] = [:]
        for branch in branches {
            let anchor = branch.messages.first(where: { $0.id == branch.anchorMessageId }) ?? branch.messages.first
            guard let anchor, let anchorDate = parse(anchor.timestamp) else { continue }
            let lastOlder = transcript.lastIndex(where: { $0.date < anchorDate })
            let nextIndex = lastOlder.map { $0 + 1 } ?? 0
            guard nextIndex < transcript.count, transcript[nextIndex].role == "user" else { continue }
            result[transcript[nextIndex].id, default: []].append(branch)
        }
        return result
    }
}
