import Combine
import Foundation
import SwiftUI

/// View-side chat message. Assistant messages accumulate streamed text,
/// reasoning ("thinking"), a tool-call status line, and typed artifact
/// attachments — all driven by `AgentChatEvent` frames from the agent-chat
/// stream.
struct MessageRecord: Identifiable, Equatable, Sendable {
    /// Latest known state of the most recent tool call (rendered as a status line).
    struct ToolStatus: Equatable, Sendable {
        enum State: Equatable, Sendable {
            case running
            case done
            case failed
        }

        var toolName: String
        var text: String
        var state: State
        /// Wall-clock start, for the elapsed-time readout once done/failed —
        /// nil for tool statuses restored from history (no live timing).
        var startedAt: Date? = nil
        /// Set once state leaves .running. Only elapsed time is shown, never
        /// a token/byte count — the wire protocol (AgentChatEvent) doesn't
        /// carry tool result size, and fabricating one would be dishonest.
        var elapsed: TimeInterval? = nil
    }

    /// Client-side-measured performance readout for a completed assistant
    /// reply, rendered as an inline footer (PocketPal-inspired). This is
    /// wall-clock timing plus an approximate
    /// token count (chars/4, the common rule-of-thumb for English text) —
    /// not real inference-engine stats the way a local llama.cpp run would
    /// have. `~` prefixes in the UI make the approximation explicit rather
    /// than presenting it as precise.
    struct PerfStats: Equatable, Sendable {
        /// Time from request sent to the first content delta arriving.
        var timeToFirstToken: TimeInterval
        /// Time from the first content delta to the finish frame.
        var generationDuration: TimeInterval
        /// chars/4 estimate — not a real tokenizer count.
        var approxTokenCount: Int

        var approxTokensPerSecond: Double {
            generationDuration > 0 ? Double(approxTokenCount) / generationDuration : 0
        }
    }

    var id: String
    let role: String // "user" | "assistant" | "system"
    var content: String
    var reasoning: String = ""
    var codeBrain: String? = nil
    var codeRuntime: String? = nil
    var codeTransition: String? = nil
    var isStreaming: Bool = false
    var toolStatus: ToolStatus? = nil
    /// The run's one-line status ("phase - note") from `session_status`
    /// frames. Set while busy, cleared on idle and when the stream ends.
    var busyLine: String? = nil
    /// Every tool call of the reply, for the tool calls rail and the agent
    /// run tree (Features/RunTree).
    var toolCalls: [ToolCallRecord] = []
    /// Questions the agent asked during this reply, answered in place
    /// (Features/Decisions QuestionCardView).
    var questions: [AgentQuestionRequest] = []
    /// Permissions the agent waited on during this reply.
    var permissions: [AgentPermissionAsk] = []
    /// MCP task and question ids from this reply (latest state lives in
    /// McpTasksStore; drawn only when the `mcp.tasks` flag is on).
    var mcpTaskIds: [String] = []
    var mcpFormIds: [String] = []
    var artifacts: [ArtifactRecord] = []
    /// Persisted `runtime_card` anchors (contract D-g): the built-in runtime card
    /// each one draws, in order. Chat, bot and project transcripts share this.
    var runtimeCards: [RuntimeCardAnchor] = []
    /// Structured stream/transport failure rendered as an inline error card
    /// (ChatErrorCardView) instead of raw backend text in the bubble.
    var error: ChatError? = nil
    /// Set once, when the stream finishes normally — nil while streaming
    /// and nil for messages loaded from history (no live timing to derive
    /// it from).
    var perfStats: PerfStats? = nil
    /// What the run reported in its finish frame, for the Code prompt's
    /// usage line. nil for messages loaded from history.
    var runUsage: CodeRunUsage? = nil
    /// Local-only record of a finished voice-mode session (Phase 7b),
    /// rendered as the "Voice chat ended · Ns" card (VoiceSummaryCardView).
    /// Never sent to or loaded from the backend — the row is a feed-local
    /// marker, like the local-only 👍/👎 feedback.
    var voiceSummary: VoiceSummary? = nil
    /// When the message was written: the server's timestamp for history,
    /// creation time for messages made on this device (the Office panel's thread).
    var createdAt: Date = Date()
    /// Memories the reply used or changed (`metadata.memoryRefs`), for the
    /// "Used memory (n)" chip (MemoryRefsChip). Empty for user messages.
    var memoryRefs: [MemoryRef] = []
}

/// Parameters for the NEXT session create, pushed from the view whenever
/// the app mode or composer agent state changes. Mode/toggle are
/// composer-level (pre-session only), so the context only ever affects
/// sessions created after the change — it never mutates a live session.
struct SessionContext: Equatable, Sendable {
    /// "chat" | "cowork" — the app mode's `origin_surface`.
    var originSurface: String = "chat"
    /// "regular" | "agent" — "agent" when the agent pill is on.
    var sessionMode: String = "regular"
    /// Selected registry agent (nil = backend default agent). Also sent on
    /// the agent-chat body: the bridge composes the persona, workspace
    /// files (SOUL.md/STYLE.md), and response-style preferences
    /// SERVER-SIDE from it (v1_routes.rs agent_chat_bridge) — clients
    /// never inject prompts themselves.
    var agentId: String? = nil
    var agentName: String? = nil
    /// Selected bottom-deck tile, sent as `metadata.agentModeId`.
    var agentModeId: String? = nil
    /// Selected cowork project, sent as `metadata.projectId` so the backend
    /// stamps the session for project grouping (ProjectStore selection).
    var projectId: String? = nil
    /// Incognito chat (Phase 6), sent as `metadata.ephemeral` — ephemeral
    /// sessions are excluded from history and purged on abort server-side.
    var ephemeral: Bool = false
    /// Onboarding work-profile answer (Phase 10), sent as
    /// `metadata.persona` — mirrors how projectId/agentModeId are carried.
    var persona: String? = nil
    /// The composer's permission pill (ChatPermissionMode raw value), sent as
    /// `metadata.permissionMode`.
    var permissionMode: String? = nil
}

/// Send-path failures with user-meaningful messages (surfaced via the
/// composer's transient banner through `localizedDescription`).
enum ChatEditError: LocalizedError {
    case notSynced
    var errorDescription: String? { "This message hasn't synced yet. Try again in a moment." }
}

enum ChatSendError: LocalizedError {
    case attachmentUploadFailed(String)

    var errorDescription: String? {
        switch self {
        case .attachmentUploadFailed(let name):
            return "Couldn't upload \(name). Check the connection and try again."
        }
    }
}

/// One location fix waiting for the next send (UserLocationCard sets it, the
/// send path takes it). Expires after two minutes so a stale fix never rides a later turn.
@MainActor
enum PendingClientLocation {
    private static var value: (loc: AgentChatClient.ClientLocation, at: Date)?
    static func set(_ loc: AgentChatClient.ClientLocation) { value = (loc, Date()) }
    static func take() -> AgentChatClient.ClientLocation? {
        defer { value = nil }
        guard let v = value, Date().timeIntervalSince(v.at) < 120 else { return nil }
        return v.loc
    }
}

@MainActor
final class ChatViewModel: ObservableObject {    @Published var messages: [MessageRecord] = [] {
        didSet { if !branches.isEmpty, !isStreaming { remapEditedVersions() } }
    }
    @Published var isStreaming: Bool = false {
        didSet { ReviewPromptStore.shared.streamingChanged(owner: self, streaming: isStreaming) }
    }
    /// Earlier versions of edited turns, from `GET agent-sessions/:id/branches`.
    private var branches: [MessageBranch] = []
    /// User message id → its earlier versions (newest first), for the
    /// "Edited" chip. Remapped by position whenever the feed changes.
    @Published private(set) var editedVersions: [String: [MessageBranch]] = [:]
    /// Set by an edit-resend so the branch list reloads once its reply lands.
    private var reloadBranchesAfterStream = false
    let verifiedResults = PassthroughSubject<AgentChatEvent.VerifiedResult, Never>()
    private var shownVerifications = Set<String>()
    @Published var currentSessionId: String? = nil
    /// The session `ensureSessionId` made for this model (nil when it joined an existing one).
    private(set) var createdSession: AgentSession? = nil
    /// True only during the first message's session-create POST; the
    /// composer disables send on it so a slow create can't double-send.
    @Published var isCreatingSession: Bool = false
    /// Dismissible banner text for load/send failures (shown at the top of
    /// the feed); nil hides the banner.
    @Published var transientError: String? = nil
    /// Failed-send draft handed back to the composer (the message never
    /// reached the backend); ChatView restores it into `inputText`.
    @Published var codeSelections: [CodeSelection] = []
    @Published var codeQuote: String?
    @Published var draftToRestore: String? = nil
    /// The failed send's staged files, handed back with `draftToRestore`
    /// (set first, so a view reading both on the draft change sees them).
    /// The composer's screen puts them back with `AttachmentStore.restore(_:)`
    /// and sets this to nil.
    @Published var attachmentsToRestore: [StagedAttachment]? = nil
    /// Set when a send came back `no_brain`: ChatView opens the model picker.
    @Published var needsBrainPick: Bool = false
    /// Set when a send hits a locked Allternit Cloud model (before sending,
    /// D9) or the server refuses it for credits (402): ChatView shows the sheet.
    @Published var cloudCreditsRequest: CloudCreditsRequest? = nil
    @Published private(set) var freeSwitch: FreeSwitch?
    private var switchAnswer: AsyncStream<Bool>.Continuation?

    func answerFreeSwitch(_ allow: Bool) {
        switchAnswer?.yield(allow)
        switchAnswer?.finish()
        switchAnswer = nil
        freeSwitch = nil
    }

    private func confirmFreeSwitch(_ destination: FreeSwitch, assistantId: String) async -> Bool {
        guard streamingMessageId == assistantId, switchAnswer == nil, !Task.isCancelled else { return false }
        let (answers, continuation) = AsyncStream<Bool>.makeStream()
        switchAnswer = continuation
        freeSwitch = destination
        defer {
            continuation.finish()
            if freeSwitch == destination { freeSwitch = nil; switchAnswer = nil }
        }
        for await approved in answers {
            return approved && !Task.isCancelled && streamingMessageId == assistantId
        }
        return false
    }

    /// The chat's session client: the app's current computer, or, for a
    /// thread bound to a computer (Start anywhere), that computer directly.
    let guidance = GuidanceStore()
    private var guidanceStartup: (id: String, mode: GuidanceMode)?
    private var guidanceNextDirectory: String?
    private var pendingStartBinding: (id: String, binding: StartBinding, explicit: Bool)?

    /// Uses the normal new-session flow; never archives, deletes or rewrites the old session.
    func startNewGuidanceSession(mode: GuidanceMode, navigate: (() -> Void)? = nil) {
        guard !isStreaming, !isCreatingSession else { return }
        let target = guidance.currentTarget
        let bound = SessionStartStore.shared.binding(for: currentSessionId)
        let previousClient = chatClient
        navigate?()
        startNewSession()
        GuidanceDraft.shared.mode = mode
        if let runtime = bound?.runtimeId ?? target.flatMap({ RuntimeRelayClient.runtimeId(in: $0.baseURL) }),
           let directory = bound?.folder ?? target?.directory {
            SessionStartStore.shared.choose(.computer(runtime), chatId: nil)
            SessionStartStore.shared.pickFolder(.path(directory))
            if let permission = bound.flatMap({ ChatPermissionMode(rawValue: $0.mode) }) {
                ChatPermissionStore.shared.choose(permission, sessionId: nil)
            }
        } else if let target {
            GuidanceDraft.shared.nextDirectTarget = target
            chatClient = AgentChatClient(client: APIClient(baseURL: target.baseURL.appendingPathComponent("api/v1"),
                                                          tokenProvider: { try await AuthManager.shared.getToken() }),
                                         streamBaseURL: target.baseURL)
            guidanceNextDirectory = target.directory
        } else {
            chatClient = previousClient
        }
    }

    func selectGuidance(_ mode: GuidanceMode) async {
        let id = currentSessionId
        if let pending = guidanceStartup, pending.id == id { guidanceStartup = (pending.id, mode) }
        await guidance.select(mode)
    }

    func refreshGuidance() async {
        guard let id = currentSessionId, !guidance.busy else { return }
        do {
            let target = try await chatClient.guidanceTarget(sessionId: id, binding: SessionStartStore.shared.binding(for: id))
            try Task.checkCancellation()
            guard currentSessionId == id else { return }
            await guidance.refresh(target)
        } catch is CancellationError { } catch {
            guard currentSessionId == id, !guidance.busy else { return }
            guidance.unavailable("Guidance unavailable. \(error.localizedDescription)")
        }
    }

    private func prepareInitialGuidance(sessionId: String) async throws {
        if let pending = pendingStartBinding, pending.id == sessionId {
            try await chatClient.updateSessionBinding(sessionId: sessionId, binding: pending.binding,
                                                      permissionMode: pending.binding.mode, explicit: pending.explicit)
            pendingStartBinding = nil
        }
        guard let pending = guidanceStartup, pending.id == sessionId else { return }
        let target = try await chatClient.guidanceTarget(sessionId: sessionId, binding: SessionStartStore.shared.binding(for: sessionId))
        try await guidance.initialize(target, mode: pending.mode)
        guidanceStartup = nil
    }

    private var chatClient: AgentChatClient
    private let defaultChatClient: AgentChatClient

    /// The composer store whose files upload as soon as they are attached
    /// (`bind(_:)`). Rebound whenever `chatClient` changes computer.
    private weak var boundStore: AttachmentStore?
    /// The model the composer will send with, for the early-upload rule.
    private var uploadModelId: (@MainActor () -> String?)?
    /// True while a send waits on its uploads: backgrounding does not cancel it.
    private var sendIsUploading = false
    /// The app went to the background while a send was uploading; the usual
    /// background settle runs when it comes back.
    private var backgroundedWhileUploading = false

    /// Current composer mode/agent context for the next session create —
    /// set by ChatView from the mode/agent stores (see SessionContext).
    var sessionContext = SessionContext()

    /// The in-flight assistant message, when a stream is active (kept across
    /// backgrounding so the foreground reconcile can settle its state).
    private var streamingMessageId: String? = nil
    private var streamTask: Task<Void, Never>? = nil

    // MARK: - Streaming throttle (Enchanted pattern)
    //
    // Per-token deltas are appended to these buffers; a ~50ms coalescing task
    // flushes them into `messages` so SwiftUI re-renders at most ~20x/sec
    // instead of once per token. Low-frequency events (tool status, artifacts)
    // are applied to the message immediately.
    private var pendingText: String = ""
    private var pendingReasoning: String = ""
    private var flushTask: Task<Void, Never>? = nil
    private static let flushIntervalNs: UInt64 = 50_000_000

    // MARK: - Perf stats timing (client-side wall clock — see MessageRecord.PerfStats)

    /// Set right before the stream request goes out; nil once consumed by
    /// finishStreaming so a retried/new message doesn't inherit stale timing.
    private var streamRequestStartedAt: Date? = nil
    /// Set on the first content delta of the current stream.
    private var streamFirstDeltaAt: Date? = nil

    init(apiClient: APIClient = .shared) {
        self.defaultChatClient = AgentChatClient(client: apiClient)
        self.chatClient = defaultChatClient
    }

    // MARK: - Sessions

    /// Temporary-chat mode (ChatGPT parity): the conversation works as/// normal — streaming still needs a backing agent-session — but the
    /// backing record is DELETEd the moment the chat is left, so nothing
    /// lands in history. Any `currentSessionId` seen while this is true was
    /// created inside temporary mode (loading a history chat clears it).
    @Published var isTemporaryChat = false

    /// Incognito chat (Phase 6, Claude parity): the next session create is
    /// stamped `metadata.ephemeral` so the backend excludes it from history
    /// and purges it on abort. Starting a normal new chat or loading a
    /// history conversation clears this.
    @Published var isIncognito = false

    func toggleTemporaryChat() {
        let wasTemporary = isTemporaryChat
        startNewSession()
        isTemporaryChat = !wasTemporary
    }

    /// Phase 7b: files the "Voice chat ended · Ns" card into the feed when a
    /// voice-mode session ends. The voice conversation itself already went
    /// through `sendMessage`, so only the summary marker is appended. The
    /// row is LOCAL-ONLY (like the 👍/👎 feedback) — the backend has no
    /// summary-card message type, so a history reload drops it.
    func appendVoiceSummary(durationSeconds: Int, results: [LiveRunSnapshot.Result]? = nil) {
        // The call's Live result cards ride along (the voice model parks them on end).
        let cards = results ?? pendingLiveResults
        pendingLiveResults = []
        messages.append(MessageRecord(
            id: UUID().uuidString,
            role: "system",
            content: "",
            voiceSummary: VoiceSummary(durationSeconds: durationSeconds, results: cards)
        ))
    }

    /// Starts a fresh chat; `ephemeral: true` enters incognito mode (the
    /// ghost-button path), the default false exits it.
    func startNewSession(ephemeral: Bool = false) {
        stopStreaming(cancelBrowserImage: false)
        discardTemporaryBackingSession()
        transientError = nil
        messages = []
        branches = []
        editedVersions = [:]
        guidance.reset()
        guidanceStartup = nil
        pendingStartBinding = nil
        guidanceNextDirectory = nil
        currentSessionId = nil
        SessionStartStore.shared.currentBinding = nil
        pinChat(to: nil)
        hasLocalPersonTurns = false
        resetPlanThread()
        isIncognito = ephemeral
        sessionContext.ephemeral = ephemeral
    }

    func loadSession(_ sessionId: String) {
        if currentSessionId == sessionId, browserImageTask != nil { return }
        stopStreaming(cancelBrowserImage: false)
        // A thread started on a picked computer keeps talking to it
        // (binding.sessionId on binding.runtimeId), whatever computer the
        // app picks for other chats.
        let binding = SessionStartStore.shared.binding(for: sessionId)
        SessionStartStore.shared.currentBinding = binding
        pinChat(to: binding)
        // Opening a real conversation exits temporary mode.
        discardTemporaryBackingSession()
        isTemporaryChat = false
        // …and incognito mode — a history chat is never ephemeral.
        isIncognito = false
        sessionContext.ephemeral = false
        transientError = nil
        guidance.reset()
        guidanceStartup = nil
        pendingStartBinding = nil
        guidanceNextDirectory = nil
        currentSessionId = sessionId
        messages = []
        branches = []
        editedVersions = [:]
        hasLocalPersonTurns = false
        resetPlanThread()

        // Local outputs are visible immediately, even if the old runtime is offline.
        messages = ACILocalImageStore.shared.messages(sessionId: sessionId)
        if ACILocalImageStore.isLocal(sessionId) {
            hasLocalPersonTurns = true
            return
        }
        if PlanThreadClient.isThreadId(sessionId) {
            loadPlanThread(sessionId)
            return
        }

        Task { [weak self] in
            guard let self else { return }
            do {
                // GET /api/v1/agent-sessions/:id/messages → bare array
                let records = try await chatClient.listMessages(sessionId: sessionId)
                // Ignore stale responses if the user switched sessions mid-flight.
                guard self.currentSessionId == sessionId else { return }
                self.messages = self.historyRows(records)
                self.refreshLocalImageTurns()
                await self.loadBranches()
            } catch {
                self.transientError = "Couldn't load the conversation: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    /// Best-effort DELETE of a temporary chat's backing session so it never
    /// shows in history. Failures are swallowed — worst case the record
    /// survives as an ordinary (empty-looking) history row.
    private func discardTemporaryBackingSession() {
        guard isTemporaryChat, let sessionId = currentSessionId else { return }
        Task {
            try? await APIClient.shared.delete(path: "agent-sessions/\(sessionId)")
        }
    }

    /// Maps a wire message to the view model. The backend's `content` may
    /// already include reasoning text (it also ships separately in
    /// `thinking`) — mirrored as-is, like the web's `mapBackendMessage`.
    ///
    /// Reconstructs artifact cards from `metadata.parts` so file/URL
    /// attachments survive history loads and foreground reconciles.
    private func historyRows(_ records: [AgentSessionMessage]) -> [MessageRecord] {
        var brain: String?
        var runtime: String?
        return records.map { record in
            var row = Self.mapRecord(record)
            guard sessionContext.originSurface == "code", record.role == "assistant" else { return row }
            row.codeBrain = record.metadata?.modelId
            row.codeRuntime = record.metadata?.runtimeId
            var changes: [String] = []
            if let old = brain, let next = row.codeBrain, old != next { changes.append("Brain · " + old + " → " + next) }
            if let old = runtime, let next = row.codeRuntime, old != next { changes.append("Runtime · " + old + " → " + next) }
            brain = row.codeBrain ?? brain
            runtime = row.codeRuntime ?? runtime
            row.codeTransition = changes.isEmpty ? nil : changes.joined(separator: " · ")
            return row
        }
    }

    nonisolated private static func mapRecord(_ record: AgentSessionMessage) -> MessageRecord {
        let parts = record.metadata?.parts ?? []
        // File parts by index, so a reply's `file:msg:<id>:<n>` citation
        // finds its attachment (FileCitationChip).
        CitationAttachments.record(messageId: record.id, parts: parts)
        var tools = ToolCallRecord.fromHistory(parts)
        // Engine pictures (`source.uri` = `tool-call://<callID>`) fold onto their call's card, not a chip.
        let artifacts = parts
            .filter { $0.type == "file" }
            .filter { part in
                guard let src = part.sourceUri, src.hasPrefix("tool-call://"), let url = part.url, !url.isEmpty,
                      let i = tools.firstIndex(where: { $0.id == String(src.dropFirst("tool-call://".count)) }) else { return true }
                tools[i].attachedImageURL = url
                return false
            }
            .map { ArtifactRecord(part: $0, messageId: record.id) }
        // The gateway's `[Tool name]` placeholder lines duplicate the tool chips; drop them.
        let content = tools.isEmpty ? record.content : record.content
            .replacingOccurrences(of: #"(?m)^[ \t]*\[Tool [^\]\n]*\][ \t]*\r?\n?"#, with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return MessageRecord(
            id: record.id,
            role: record.role,
            content: content,
            reasoning: record.thinking ?? "",
            toolCalls: tools,
            artifacts: artifacts,
            runtimeCards: parts.compactMap(RuntimeCardAnchor.init(part:)),
            createdAt: parseTimestamp(record.timestamp) ?? Date(),
            memoryRefs: Array((record.metadata?.memoryRefs ?? []).prefix(10))
        )
    }

    /// The API's ISO 8601 timestamps, with or without fractional seconds.
    nonisolated private static func parseTimestamp(_ value: String) -> Date? {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = formatter.date(from: value) { return date }
        formatter.formatOptions = [.withInternetDateTime]
        return formatter.date(from: value)
    }

    /// Creates the backing agent session on first send
    /// (POST /api/v1/agent-sessions → `ses_*` record), stamped with the
    /// current mode (`origin_surface`) and agent state (`session_mode`,
    /// selected agent / tile).
    private func ensureSessionId() async throws -> String {
        if let id = currentSessionId {
            return id
        }

        if let target = GuidanceDraft.shared.nextDirectTarget {
            chatClient = AgentChatClient(client: APIClient(baseURL: target.baseURL.appendingPathComponent("api/v1"),
                                                          tokenProvider: { try await AuthManager.shared.getToken() }),
                                         streamBaseURL: target.baseURL)
            guidanceNextDirectory = target.directory
        }
        let defaultName: String
        switch sessionContext.originSurface {
        case "cowork": defaultName = "New Cowork"
        case "code": defaultName = "New Code Thread"
        default: defaultName = "New Chat"
        }

        let session = try await chatClient.createSession(
            name: defaultName,
            originSurface: sessionContext.originSurface,
            sessionMode: sessionContext.sessionMode,
            agentId: sessionContext.agentId,
            agentName: sessionContext.agentName,
            agentModeId: sessionContext.agentModeId,
            projectId: sessionContext.projectId,
            ephemeral: sessionContext.ephemeral,
            persona: sessionContext.persona,
            permissionMode: sessionContext.permissionMode,
            // A chat without a bot runs on the composer's picked runtime.
            extraMetadata: sessionContext.agentId == nil
                ? ChatRuntimeStore.shared.sessionMetadata(in: RuntimeRegistryStore.shared.runtimes)
                : [:],
            workingDirectory: guidanceNextDirectory
        )
        guidanceNextDirectory = nil
        GuidanceDraft.shared.nextDirectTarget = nil
        currentSessionId = session.id
        createdSession = session
        guidanceStartup = GuidanceDraft.shared.isExplicit ? (session.id, GuidanceDraft.shared.mode) : nil
        return session.id
    }

    // MARK: - The open editor (the agent's pane_artifact tool)

    /// Standing instructions while this chat sits beside an open editor. They
    /// replace the studio session's stored ones, which predate the editor.
    var editorSystemPrompt: String? = nil

    /// The bot project this thread belongs to. Its folder and project block
    /// go on every send, read live so a folder change reaches the next
    /// message (mode-session-store `workdir` + resolveProjectContext).
    var threadProjectId: String? = nil

    /// Matches gizzi's PaneArtifact.TIMEOUT_MS: older requests have already failed there.
    private static let paneArtifactTimeout: TimeInterval = 120

    /// Runs the session agent's requests for this screen and sends each
    /// answer back, until the task is cancelled: pane_artifact requests
    /// through `run` (only where an editor is open), and pane_render requests
    /// (media_generate images and videos, artifact_check) through
    /// NativePaneRenderer on every chat screen. Same contract as the web's
    /// pane-artifact and pane-render bridges: a request runs at most once, and
    /// never once the agent has stopped waiting. `onProblem` is told what the
    /// model can't tell the person itself, when the answer can't get back or
    /// the stream is down.
    func servePaneArtifactRequests(
        sessionId: String,
        run: (@MainActor (PaneArtifactRequest) async -> PaneArtifactResult)?,
        onProblem: @escaping @MainActor (String) -> Void
    ) async {
        var sessions: Set<String> = [sessionId]
        var handled: Set<String> = []
        var cursor: String? = nil
        var failures = 0
        var warned = false
        while !Task.isCancelled {
            do {
                for try await event in chatClient.sessionSyncEvents(since: cursor) {
                    switch event {
                    case .connected:
                        failures = 0
                        warned = false
                        if !Task.isCancelled, isChatVisible, pendingBrowserImage == nil, !ACIBrowserImageJob.shared.isBusy,
                           let pending = try? await chatClient.pendingPaneRenders(),
                           let request = pending.first(where: { $0.kind == .browserImage && $0.sessionId == currentSessionId }) {
                            let limit = min(request.timeoutMs ?? 600_000, 600_000) / 1000
                            if request.time.map({ Date().timeIntervalSince1970 - $0 / 1000 <= limit }) == true,
                               NativePaneRenderer.shared.take(request.requestId) {
                                browserConsentEpoch = ACIBrowserImageJob.shared.epoch
                                browserOrigin = request.sessionId
                                browserReplyClient = chatClient
                                pendingBrowserImage = request
                                autoConfirmBrowserImage()
                            }
                        }
                    case .cursor(let id):
                        cursor = id
                    case .modelSwitch(let event):
                        TerminalModelStore.shared.handle(event)
                    case .handedOff(let from, let to):
                        if sessions.contains(from) { sessions.insert(to) }
                    case .paneRender(let request):
                        guard !Task.isCancelled, sessions.contains(request.sessionId) else { continue }
                        let limit = (request.timeoutMs ?? 60_000) / 1000
                        if let time = request.time, Date().timeIntervalSince1970 - time / 1000 > limit { continue }
                        if request.kind == .browserImage {
                            guard request.sessionId == currentSessionId, isChatVisible, pendingBrowserImage == nil, !ACIBrowserImageJob.shared.isBusy,
                                  NativePaneRenderer.shared.take(request.requestId) else { continue }
                            browserConsentEpoch = ACIBrowserImageJob.shared.epoch
                            browserOrigin = request.sessionId
                            browserReplyClient = chatClient
                            pendingBrowserImage = request
                            autoConfirmBrowserImage()
                            continue
                        }
                        guard NativePaneRenderer.shared.take(request.requestId) else { continue }
                        Task { [chatClient] in
                            let result = await NativePaneRenderer.shared.run(request, client: chatClient)
                            await Self.sendPaneRenderReply(request, result: result, client: chatClient, onProblem: onProblem)
                        }
                    case .paneArtifact(let request):
                        guard let run, sessions.contains(request.sessionId), handled.insert(request.requestId).inserted else { continue }
                        if let time = request.time, Date().timeIntervalSince1970 - time / 1000 > Self.paneArtifactTimeout { continue }
                        Task { [chatClient] in
                            let result = await run(request)
                            await Self.sendPaneArtifactReply(request, result: result, client: chatClient, onProblem: onProblem)
                        }
                    }
                }
            } catch is CancellationError {
                return
            } catch let error as URLError where error.code == .cancelled {
                return
            } catch {
                failures += 1
                // Between turns a dropped stream goes unnoticed; during one, the
                // agent is about to wait out its timeout on a file it can't reach.
                if failures >= 3, isStreaming, !warned {
                    warned = true
                    onProblem("The agent can't reach the open file right now. Check your connection.")
                }
            }
            try? await Task.sleep(for: .seconds(min(2 * (failures + 1), 15)))
        }
    }

    private static func sendPaneRenderReply(
        _ request: PaneRenderRequest,
        result: PaneRenderResult,
        client: AgentChatClient,
        onProblem: @MainActor (String) -> Void
    ) async {
        // Claim conflicts belong to the existing executor. Never post an unowned refusal.
        guard request.kind != .browserImage || result.executorId != nil else { return }
        for attempt in 1...3 {
            do {
                let accepted = try await client.replyPaneRender(requestId: request.requestId, result: result)
                if !accepted, request.kind == .browserImage { onProblem("The image request is no longer waiting. Check the ACI ChatGPT conversation before starting another image.") }
                return
            } catch {
                if attempt == 3 {
                    onProblem("The agent didn't get the render: \(FriendlyErrorMessage.from(error.localizedDescription))")
                    return
                }
                try? await Task.sleep(for: .seconds(attempt))
            }
        }
    }

    private static func sendPaneArtifactReply(
        _ request: PaneArtifactRequest,
        result: PaneArtifactResult,
        client: AgentChatClient,
        onProblem: @MainActor (String) -> Void
    ) async {
        for attempt in 1...3 {
            do {
                try await client.replyPaneArtifact(requestId: request.requestId, result: result)
                return
            } catch {
                if attempt == 3 {
                    onProblem("The agent didn't get the editor's answer: \(FriendlyErrorMessage.from(error.localizedDescription))")
                    return
                }
                try? await Task.sleep(for: .seconds(attempt))
            }
        }
    }

    // MARK: - Sending & streaming

    /// `runtimeModelId` is the composer pill's catalog id ("provider/model");
    /// nil lets the backend pick its default model. `effort` is the
    /// reasoning-effort selection for effort-capable models. `attachments`
    /// are the composer's staged files — each is uploaded
    /// (`POST /api/v1/uploads`) before the stream starts and referenced from
    /// the agent-chat body; an upload failure fails the send.
    func sendMessage(_ text: String, attachments: [StagedAttachment] = [], runtimeModelId: String? = nil, effort: String? = nil, enrich: Bool = true, clientLocation: AgentChatClient.ClientLocation? = nil, personInitiated: Bool = false, imageMode: Bool = false) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isStreaming, !isCreatingSession else { return }

        // Product activity: ids and counts only, never the text.
        ProductActivity.track("chat.sent", ["model_id": runtimeModelId ?? ModelStore.shared.selectedModelId ?? "", "count": 1])
        for attachment in attachments { ProductActivity.track("attachment.added", ["kind": ProductActivity.attachmentKind(attachment.mediaType)]) }

        let userMessageId = UUID().uuidString
        messages.append(MessageRecord(id: userMessageId, role: "user", content: trimmed))
        // Image or Artifact mode: the raw text rides along as `image_prompt`, and
        // is what a device browser-image request must start with.
        let imagePrompt: String? = imageMode && personInitiated && (1...16000).contains(trimmed.utf16.count) ? trimmed : nil
        if imagePrompt != nil { lastImageModeText = trimmed }

        // The UI shows the user's original text; prefixes (web search, style)
        // are injected only into the stream payload (ChatComposer.tsx parity).
        let streamText = AppModelContextStore.shared.wrap(enrich ? ToolOptionsStore.shared.enrichedText(trimmed) : trimmed)
        // A card's Share location parks the fix in PendingClientLocation, then sends a
        // short message; this send picks it up (once, and only while it is fresh).
        let location = clientLocation ?? PendingClientLocation.take()
        // Start anywhere: a new plain chat with a picked computer starts a
        // real session there first (the + sheet's Computer + Folder rows).
        let start = SessionStartStore.shared
        if sessionContext.agentId == nil, start.pickedRuntimeId != nil,
           start.pickApplies(to: currentSessionId, hasMessages: messages.count > 1),
           start.binding(for: currentSessionId) == nil {
            startOnPickedComputer(text: trimmed, streamText: streamText, attachments: attachments, runtimeModelId: runtimeModelId,
                                  effort: effort, userMessageId: userMessageId, clientLocation: location,
                                  personInitiated: personInitiated, imagePrompt: imagePrompt)
            return
        }
        startStream(text: streamText, runtimeModelId: runtimeModelId, effort: effort, stagedAttachments: attachments, userMessageId: userMessageId, clientLocation: location, personInitiated: personInitiated, imagePrompt: imagePrompt)
    }

    /// Starts (or brings back) the host chat's session on a runtime and anchors its card
    /// in the thread. Creates the chat first when it has no session yet.
    private func startAndAnchorRuntime(_ runtimeId: String) async throws -> RuntimeSession {
        let hostId = try await ensureSessionId()
        let kind: String
        if sessionContext.agentId != nil { kind = "bot_thread" }
        else if sessionContext.projectId != nil { kind = "project_thread" }
        else if sessionContext.originSurface == "code" { kind = "code" }
        else { kind = "chat" }
        let started = try await RuntimeSessionsClient().start(runtimeId: runtimeId, host: RuntimeSessionHost(sessionId: hostId, kind: kind))
        let session = started.session
        let anchor = RuntimeCardAnchor(session: session)
        let alreadyAnchored = messages.contains { m in m.runtimeCards.contains { c in c.runtimeSessionId == anchor.runtimeSessionId && c.anchorSeq == anchor.anchorSeq } }
        if !alreadyAnchored {
            messages.append(MessageRecord(id: UUID().uuidString, role: "assistant", content: "", runtimeCards: [anchor]))
        }
        return session
    }

    /// Opening a runtime from Apps › Runtimes: a new chat that shows the runtime's card at once
    /// (a `connect` state shows the connect card), before any message is sent.
    func startRuntimeCard(runtimeId: String, onStarted: @escaping (AgentSession?) -> Void,
                          onFailed: @escaping (String) -> Void) {
        guard !isCreatingSession else { return }
        isCreatingSession = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            defer { self.isCreatingSession = false }
            do {
                _ = try await self.startAndAnchorRuntime(runtimeId)
                onStarted(self.createdSession)
            } catch {
                onFailed(error.localizedDescription)
            }
        }
    }

    /// Contract E: a message to a runtime (after @ a runtime, or a bot thread
    /// whose bot runs on one). Starts or brings back the host chat's runtime
    /// session, then sends. A `connect` answer shows the card's connect state
    /// (the card reads it from the session) and sends nothing, so it is never an error.
    func sendToRuntime(_ text: String, runtimeId: String, onStarted: ((AgentSession?) -> Void)? = nil,
                       onFailed: ((String) -> Void)? = nil) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isStreaming, !isCreatingSession else { return }
        let userMessageId = UUID().uuidString
        messages.append(MessageRecord(id: userMessageId, role: "user", content: trimmed))
        isCreatingSession = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            defer { self.isCreatingSession = false }
            do {
                let session = try await self.startAndAnchorRuntime(runtimeId)
                onStarted?(self.createdSession)
                guard session.state != "connect" else { return }
                // The server stored the user's text as an ordinary message: swap the
                // optimistic bubble to the stored id so a reload never shows it twice.
                let sent = try await RuntimeSessionsClient().send(id: session.id, text: trimmed)
                if let stored = sent.userMessageId, stored != userMessageId,
                   let i = self.messages.firstIndex(where: { $0.id == userMessageId }) {
                    self.messages[i].id = stored
                }
            } catch {
                self.messages.removeAll { $0.id == userMessageId }
                self.draftToRestore = trimmed
                self.transientError = error.localizedDescription
                onFailed?(error.localizedDescription)
            }
        }
    }

    /// The first message on a picked computer (Start anywhere, plan step 18).
    /// Gizzi (`allternit`) → an engine session in that folder; this chat then
    /// streams to it on the usual path (approval cards and Stop as today).
    /// Any other CLI → a pane terminal started with the message as its
    /// prompt; the thread shows that terminal's composer (ChatView).
    /// A refusal puts the text back and shows the computer's message + action.
    private func startOnPickedComputer(text: String, streamText: String, attachments: [StagedAttachment], runtimeModelId: String?,
                                       effort: String?, userMessageId: String, clientLocation: AgentChatClient.ClientLocation?,
                                       personInitiated: Bool, imagePrompt: String?) {
        let store = SessionStartStore.shared
        let chipRuntime = ChatRuntimeStore.shared.runtimeId
        let promptInStart = SessionStartClient.contractRuntime(chipRuntime) != "allternit"
        // Sent only when picked by hand for this chat; else the computer's own default applies.
        let explicitMode = ChatPermissionStore.shared.explicitMode(for: currentSessionId)
        let priorSessionId = currentSessionId
        transientError = nil
        attachmentsToRestore = nil
        draftToRestore = nil
        isCreatingSession = true
        streamTask = Task { [weak self] in
            guard let self else { return }
            do {
                let binding = try await store.startPicked(chipRuntimeId: chipRuntime, explicitMode: explicitMode, prompt: promptInStart ? text : nil)
                let chatSessionId: String
                if binding.kind == .engine, let engineSession = binding.sessionId {
                    // The engine session IS the chat's session on that computer:
                    // later turns, approvals and Stop go to it, never a second one.
                    chatSessionId = engineSession
                    self.pinChat(to: binding)
                    self.currentSessionId = engineSession
                    store.bind(binding, chatSessionIds: [engineSession])
                    self.guidanceStartup = GuidanceDraft.shared.isExplicit ? (engineSession, GuidanceDraft.shared.mode) : nil
                } else {
                    chatSessionId = try await self.ensureSessionId()
                    // External CLIs already received their own prompt; Guidance is unsupported.
                    self.guidanceStartup = nil
                }
                // The pick is cleared here: it was for this first message only.
                store.bind(binding, chatSessionIds: [chatSessionId] + (priorSessionId.map { [$0] } ?? []))
                let mode = ChatPermissionMode(rawValue: binding.mode) ?? .ask
                ChatPermissionStore.shared.bind(sessionId: chatSessionId, mode: mode)
                self.pendingStartBinding = (chatSessionId, binding, explicitMode != nil)
                try await self.prepareInitialGuidance(sessionId: chatSessionId)
                self.isCreatingSession = false
                if binding.kind == .engine && !promptInStart {
                    self.startStream(text: streamText, runtimeModelId: runtimeModelId, effort: effort, stagedAttachments: attachments,
                                     userMessageId: userMessageId, clientLocation: clientLocation,
                                     personInitiated: personInitiated, imagePrompt: imagePrompt)
                }
            } catch is CancellationError {
                self.isCreatingSession = false
            } catch {
                self.isCreatingSession = false
                self.messages.removeAll { $0.id == userMessageId }
                self.attachmentsToRestore = attachments.isEmpty ? nil : attachments
                self.draftToRestore = text
                self.transientError = Self.startErrorText(error, deviceName: store.name(of: store.pickedRuntimeId))
            }
        }
    }

    /// Points the chat client at a bound engine session's computer, or back
    /// at the app's current computer.
    private func pinChat(to binding: StartBinding?) {
        let previous = chatClient
        if let binding, binding.kind == .engine {
            chatClient = AgentChatClient.bound(to: binding.runtimeId)
        } else {
            chatClient = defaultChatClient
        }
        // Files uploaded to the old computer are not on the new one.
        if previous !== chatClient, let store = boundStore {
            store.bind(makeUploader())
        }
    }

    // MARK: - Upload on attach

    /// Makes `store`'s files upload to this chat's computer as soon as they
    /// are attached; Send then reuses those uploads. `modelId` is the model
    /// the composer sends with (default: ChatView's rule): a plan or Cloud
    /// direct model keeps files pending, as those sends take no uploads.
    func bind(_ store: AttachmentStore, modelId: (@MainActor () -> String?)? = nil) {
        boundStore = store
        uploadModelId = modelId
        store.bind(makeUploader())
    }

    private func makeUploader() -> AttachmentUploader {
        let client = chatClient
        return AttachmentUploader(
            upload: { name, mediaType, data in
                try await client.upload(name: name, mediaType: mediaType, dataBase64: data.base64EncodedString()).url
            },
            uploadsEarly: { [weak self] in self?.uploadsEarly() ?? false }
        )
    }

    /// False when the next Send would not upload to this chat's computer.
    private func uploadsEarly() -> Bool {
        let modelId: String?
        if let uploadModelId {
            modelId = uploadModelId()
        } else {
            let models = ModelStore.shared
            modelId = models.didManuallySelectModel || sessionContext.agentId == nil ? models.selectedModelId : nil
        }
        if let modelId, PersonModels.isPersonOnly(modelId) || routesCloudDirect(modelId) { return false }
        if ACILocalImageStore.isLocal(currentSessionId) { return false }
        let start = SessionStartStore.shared
        if sessionContext.agentId == nil, start.pickApplies(to: currentSessionId, hasMessages: messages.count > 1) {
            // "No computer": nothing uploads. A computer picked for this first
            // message: the client changes at Send, so uploads wait for it.
            if start.pick == .noComputer { return false }
            if start.pickedRuntimeId != nil, start.binding(for: currentSessionId) == nil { return false }
        }
        return true
    }

    /// The URLs Send references for `staged`, in order. A bound store reuses
    /// or awaits its uploads; otherwise each file uploads now.
    private func uploadRefs(_ staged: [StagedAttachment]) async throws -> [AttachmentRef] {
        var refs: [AttachmentRef] = []
        for attachment in staged {
            let url: String
            do {
                if let store = boundStore, store.isBound {
                    url = try await store.uploadedURL(for: attachment)
                } else {
                    url = try await chatClient.upload(name: attachment.filename, mediaType: attachment.mediaType,
                                                      dataBase64: attachment.data.base64EncodedString()).url
                }
            } catch {
                if Task.isCancelled { throw CancellationError() }
                throw ChatSendError.attachmentUploadFailed(attachment.filename)
            }
            refs.append(AttachmentRef(url: url, dataBase64: nil, mediaType: attachment.mediaType, name: attachment.filename))
        }
        return refs
    }

    /// The inline line for a failed start: the computer's message + action,
    /// or a plain line when it could not be reached.
    nonisolated static func startErrorText(_ error: Error, deviceName: String?) -> String {
        if let start = error as? StartSessionError { return start.inline }
        if let relay = error as? RuntimeRelayError, relay == .unreachable {
            let name = deviceName ?? "That computer"
            return "\(name) is asleep or offline. Open + › Computer and use a cloud computer, or try again when it wakes."
        }
        return plainErrorText(error)
    }

    /// The live voice session, if any (set by VoiceHost); `control` events go to it.
    weak var voiceModel: VoiceModeViewModel?
    /// Live result cards from the call that just ended, taken by `appendVoiceSummary`.
    var pendingLiveResults: [LiveRunSnapshot.Result] = []

    /// Error-card "Retry": drops the failed assistant placeholder and
    /// re-streams the last sent text WITHOUT re-appending the user bubble
    /// (it's still in the feed above the error card). Attachments ride along
    /// as their already-uploaded refs — no second upload round-trip.
    func retryFailedMessage(_ assistantId: String, runtimeModelId: String?, effort: String? = nil) {
        guard let last = lastSent, !isStreaming, !isCreatingSession else { return }
        messages.removeAll { $0.id == assistantId }
        // Refs are nil when the uploads never finished: Send's upload runs again.
        startStream(text: last.text,
                    runtimeModelId: runtimeModelId ?? last.runtimeModelId,
                    effort: effort ?? last.effort,
                    stagedAttachments: last.attachmentRefs == nil ? last.staged : [],
                    preparedRefs: last.attachmentRefs)
    }

    /// Error-card "Use Allternit credits for this message": the same retry,
    /// once, on the given Allternit Cloud model. Only runs on a tap.
    func resendOnCloudModel(_ assistantId: String, cloudModelId: String, effort: String? = nil) {
        guard ModelStore.cloudAlias(cloudModelId) != nil else { return }
        retryFailedMessage(assistantId, runtimeModelId: cloudModelId, effort: effort)
    }

    // MARK: - Regenerate & edit-resend (Phase 8)

    /// The most recent assistant/user message ids — drive the action bar's
    /// retry button and the user bubble's Edit affordance.
    var lastAssistantMessageId: String? {
        messages.last(where: { $0.role == "assistant" })?.id
    }

    var lastUserMessageId: String? {
        messages.last(where: { $0.role == "user" })?.id
    }

    /// Action-bar "Retry" on a SUCCESSFUL reply (Claude parity): removes the
    /// last assistant message and re-streams the last user text through the
    /// same `startStream` path as `retryFailedMessage`. The text comes from
    /// `lastSent` when the reply was streamed this run; for
    /// history-loaded conversations it falls back to the last user bubble.
    func regenerateLastResponse(runtimeModelId: String?, effort: String? = nil) {
        guard !isStreaming, !isCreatingSession,
              let assistantIndex = messages.lastIndex(where: { $0.role == "assistant" }) else { return }
        let lastUserText = messages[..<assistantIndex].last(where: { $0.role == "user" })?.content
        let text = lastSent?.text ?? lastUserText
        guard let text, !text.isEmpty else { return }
        // Attachment refs only apply when re-streaming the message that
        // carried them (this run's lastSent).
        let sameMessage = lastSent?.text == text
        let refs = sameMessage ? lastSent?.attachmentRefs : []
        let staged = sameMessage && refs == nil ? (lastSent?.staged ?? []) : []
        messages.remove(at: assistantIndex)
        startStream(text: text,
                    runtimeModelId: runtimeModelId ?? lastSent?.runtimeModelId,
                    effort: effort ?? lastSent?.effort,
                    stagedAttachments: staged,
                    preparedRefs: refs)
    }

    /// Edit-resend: the user edited the LAST user bubble and hit send.
    /// Reverts the server conversation back to that message
    /// (`POST agent-sessions/:id/revert {messageId}`), then truncates the feed
    /// and re-sends the new text. If the revert can't be done (no server id for
    /// the message, or the call fails) nothing is resent and a visible error
    /// is shown: resending on top of the old turn would duplicate it.
    ///
    /// `attachments` are any newly-staged files in the composer while editing.
    /// Original attachments from the message being edited are not currently
    /// repopulated into the composer; this preserves at least the new ones.
    func resendEditedMessage(_ messageId: String, newText: String, attachments: [StagedAttachment] = [], runtimeModelId: String?, effort: String? = nil) {
        guard !isStreaming, !isCreatingSession,
              let index = messages.firstIndex(where: { $0.id == messageId }) else { return }
        // A chat with the person's own plan lives on this phone only: cut the
        // feed back to that message and send the new text.
        if currentSessionId == nil, PersonModels.isPersonOnly(runtimeModelId) || ModelStore.shared.routesDirect(runtimeModelId) {
            messages.removeSubrange(index...)
            sendMessage(ToolOptionsStore.shared.enrichedText(newText), attachments: attachments, runtimeModelId: runtimeModelId, effort: effort, enrich: false, personInitiated: true)
            return
        }
        guard let sessionId = currentSessionId else {
            transientError = "Couldn't edit this message: the chat isn't saved yet."
            return
        }
        isCreatingSession = true  // blocks a second send while the revert runs
        Task { [weak self] in
            guard let self else { return }
            defer { self.isCreatingSession = false }
            do {
                let serverId = try await self.serverMessageId(for: messageId, localIndex: index, sessionId: sessionId)
                try await self.chatClient.revert(sessionId: sessionId, messageId: serverId)
            } catch {
                self.transientError = "Couldn't edit this message: \(FriendlyErrorMessage.from(error.localizedDescription)) Your edit was not sent."
                return
            }
            guard self.currentSessionId == sessionId,
                  let current = self.messages.firstIndex(where: { $0.id == messageId }) else { return }
            self.messages.removeSubrange(current...)
            self.reloadBranchesAfterStream = true
            self.isCreatingSession = false
            // Re-apply active composer prefixes to the edited resend.
            let enriched = ToolOptionsStore.shared.enrichedText(newText)
            self.sendMessage(enriched, attachments: attachments, runtimeModelId: runtimeModelId, effort: effort, enrich: false, personInitiated: true)
        }
    }

    /// The server id of a user bubble. Bubbles sent on this device carry a
    /// local UUID until the feed reloads; match those by their position among
    /// the user messages of the server transcript.
    private func serverMessageId(for messageId: String, localIndex: Int, sessionId: String) async throws -> String {
        if messageId.hasPrefix("msg_") { return messageId }
        let ordinal = messages[..<localIndex].filter { $0.role == "user" }.count
        let records = try await chatClient.listMessages(sessionId: sessionId)
        let users = records.filter { $0.role == "user" }
        guard ordinal < users.count else { throw ChatEditError.notSynced }
        return users[ordinal].id
    }

    /// Reloads the edited-turn history and maps it onto the feed.
    func loadBranches() async {
        guard let sessionId = currentSessionId else { return }
        let loaded = (try? await chatClient.branches(sessionId: sessionId)) ?? []
        guard currentSessionId == sessionId else { return }
        branches = loaded
        remapEditedVersions()
    }

    private func remapEditedVersions() {
        let transcript = messages.map { EditHistory.Entry(id: $0.id, role: $0.role, date: $0.createdAt) }
        editedVersions = EditHistory.map(branches: branches, transcript: transcript)
    }

    /// The last user text actually handed to the stream — the retry source.
    /// Set before uploads, so a retry after an upload failure has the files:
    /// `attachmentRefs` is nil until they are uploaded, then `staged` is unused.
    private var lastSent: (text: String, runtimeModelId: String?, effort: String?, attachmentRefs: [AttachmentRef]?, staged: [StagedAttachment])? = nil

    /// Shared send path: optimistic assistant placeholder + stream task.
    /// `userMessageId` is the optimistic user bubble created by the caller
    /// (nil on retry — the bubble is already in the feed); the
    /// never-landed rollback removes it along with the placeholder.
    /// `stagedAttachments` are uploaded first; `preparedRefs` skips the
    /// upload step (retry of an already-uploaded send).
    private func startStream(text trimmed: String, runtimeModelId: String?, effort: String? = nil, stagedAttachments: [StagedAttachment] = [], preparedRefs: [AttachmentRef]? = nil, userMessageId: String? = nil, clientLocation: AgentChatClient.ClientLocation? = nil, personInitiated: Bool = false, imagePrompt: String? = nil) {
        // A locked Allternit Cloud model (D9): nothing is sent; the text goes
        // back to the composer and the credits sheet opens. The 402 is the backstop.
        if let modelId = runtimeModelId, ModelStore.shared.isCloudLocked(modelId) {
            if let userMessageId {
                messages.removeAll { $0.id == userMessageId }
                attachmentsToRestore = stagedAttachments.isEmpty ? nil : stagedAttachments
                draftToRestore = ToolOptionsStore.shared.strippedText(trimmed)
            }
            cloudCreditsRequest = CloudCreditsGate.request(modelId: modelId, reason: nil)
            return
        }
        if let modelId = runtimeModelId, PersonModels.isPersonOnly(modelId) || routesCloudDirect(modelId) {
            startPersonStream(text: trimmed, modelId: modelId,
                              hasAttachments: !stagedAttachments.isEmpty || !(preparedRefs ?? []).isEmpty)
            return
        }
        // "No computer" picked for this chat: only plan chats run.
        if sessionContext.agentId == nil, SessionStartStore.shared.pick == .noComputer,
           SessionStartStore.shared.pickApplies(to: currentSessionId, hasMessages: messages.count > 1) {
            if let userMessageId {
                messages.removeAll { $0.id == userMessageId }
                attachmentsToRestore = stagedAttachments.isEmpty ? nil : stagedAttachments
                draftToRestore = ToolOptionsStore.shared.strippedText(trimmed)
            }
            transientError = "This chat has no computer. Pick a plan model, or pick a computer in + › Computer."
            return
        }
        if ACILocalImageStore.isLocal(currentSessionId) {
            transientError = "This image history is on your iPhone. Choose ChatGPT for text chat, or start a new chat for this model."
            return
        }
        transientError = nil
        attachmentsToRestore = nil
        draftToRestore = nil

        let assistantId = UUID().uuidString
        messages.append(MessageRecord(id: assistantId, role: "assistant", content: "", isStreaming: true))

        isStreaming = true
        streamingMessageId = assistantId
        let uploadsFirst = preparedRefs == nil && !stagedAttachments.isEmpty
        // Set before the uploads, so the error card can retry an upload failure.
        lastSent = (trimmed, runtimeModelId, effort, preparedRefs ?? (uploadsFirst ? nil : []), stagedAttachments)
        // A send waiting on uploads keeps running in the background until the
        // message is out (its first frame), so leaving the app doesn't lose it.
        let sendTime = uploadsFirst ? BackgroundUploadTime(name: "Send message") : nil

        streamTask = Task { [weak self] in
            defer { sendTime?.end() }
            guard let self else { return }
            var streamFailed = false
            // Files that stay with the sent message; a pristine failure hands them back instead.
            var releasesUploads = true
            defer { if releasesUploads, uploadsFirst { self.boundStore?.release(stagedAttachments.map(\.id)) } }
            // True only while the first message's session-create POST is in
            // flight — the composer disables send on it (double-send guard).
            self.isCreatingSession = self.currentSessionId == nil
            do {
                // Upload staged attachments before streaming: reuse what the
                // composer already uploaded, wait for uploads in flight, upload
                // the rest. An upload failure fails the send — never silently
                // drop the files and send a text-only message the user didn't
                // ask for.
                var attachmentRefs = preparedRefs ?? []
                if uploadsFirst {
                    self.sendIsUploading = true
                    do {
                        attachmentRefs = try await self.uploadRefs(stagedAttachments)
                    } catch {
                        self.sendIsUploading = false
                        throw error
                    }
                    self.sendIsUploading = false
                    if self.lastSent?.text == trimmed { self.lastSent?.attachmentRefs = attachmentRefs }
                }

                let sessionId = try await self.ensureSessionId()
                try await self.prepareInitialGuidance(sessionId: sessionId)
                self.isCreatingSession = false
                self.streamRequestStartedAt = Date()
                self.streamFirstDeltaAt = nil
                // POST /api/agent-chat — the response body IS the frame stream.
                // agentId rides along so the bridge composes persona +
                // workspace files + response-style prefs server-side.
                for try await event in self.chatClient.sendMessageStream(
                    sessionId: sessionId,
                    text: trimmed,
                    agentId: self.sessionContext.agentId,
                    // Artifact studio sessions ("Make something new") carry
                    // their standing instructions on every turn, as the web does.
                    systemPrompt: [
                        self.editorSystemPrompt ?? ArtifactStudioLauncher.shared.systemPrompt(for: sessionId),
                        self.threadProjectId.flatMap { ProjectFolderStore.shared.contextBlock(projectId: $0) },
                    ].compactMap { $0 }.joined(separator: "\n\n").nilIfBlankForChat,
                    runtimeModelId: runtimeModelId,
                    effort: effort,
                    attachments: attachmentRefs.isEmpty ? nil : attachmentRefs,
                    tools: ToolOptionsStore.shared.optionsForSend,
                    workdir: self.threadProjectId.map { ProjectFolderStore.shared.folder(for: $0)?.path ?? "" },
                    clientLocation: clientLocation,
                    personInitiated: personInitiated,
                    imagePrompt: imagePrompt,
                    skill: ServerSkillsStore.shared.pick(for: trimmed).map { AgentChatClient.SkillPick(id: $0.id, arguments: $0.arguments) }
                ) {
                    try Task.checkCancellation()
                    sendTime?.end()
                    if self.apply(event, to: assistantId) {
                        streamFailed = true
                    }
                }
                // Terminal frame arrived (finish / done / [DONE]) and the
                // stream finished.
                self.finishStreaming(messageId: assistantId)
                if !streamFailed, self.sessionContext.originSurface == "code",
                   let index = self.messages.firstIndex(where: { $0.id == assistantId }) {
                    let previous = self.messages.prefix(index).reversed()
                    let runtime = SessionStartStore.shared.binding(for: sessionId)?.runtime ?? "allternit"
                    var changes: [String] = []
                    if let brain = runtimeModelId, !brain.isEmpty,
                       let old = previous.compactMap({ $0.codeBrain }).first, old != brain {
                        changes.append("Brain · " + old + " → " + brain)
                    }
                    if let old = previous.compactMap({ $0.codeRuntime }).first, old != runtime {
                        changes.append("Runtime · " + old + " → " + runtime)
                    }
                    self.messages[index].codeBrain = runtimeModelId
                    self.messages[index].codeRuntime = runtime
                    self.messages[index].codeTransition = changes.isEmpty ? nil : changes.joined(separator: " · ")
                }
                if !streamFailed { ReviewPromptStore.shared.recordSuccessfulAnswer() }
                if streamFailed { Haptics.error() } else { Haptics.success() }
            } catch is CancellationError {
                // Local cancel (stop button / backgrounding). Whoever cancelled
                // owns the state cleanup — just don't lose buffered deltas.
                self.isCreatingSession = false
                self.flushPendingDeltas()
            } catch let error as URLError where error.code == .cancelled {
                // URLSession surfaces task cancellation as URLError.cancelled.
                self.isCreatingSession = false
                self.flushPendingDeltas()
            } catch {
                self.isCreatingSession = false
                if self.streamingMessageIsPristine(assistantId) {
                    // Nothing ever streamed back (session-create / first-byte
                    // failure): roll back the optimistic pair, hand the draft
                    // back to the composer, and surface one banner.
                    self.messages.removeAll { $0.id == assistantId || $0.id == userMessageId }
                    if uploadsFirst {
                        // The files go back with the text; their uploads are kept for the next Send.
                        releasesUploads = false
                        self.attachmentsToRestore = stagedAttachments
                    }
                    self.draftToRestore = ToolOptionsStore.shared.strippedText(trimmed)
                    if let chatError = error as? AgentChatClientError, case .noBrain = chatError {
                        // No brain chosen: keep the draft and open the picker.
                        self.transientError = AgentChatClientError.noBrainMessage
                        self.needsBrainPick = true
                    } else if isComputeGateRefusal(error) {
                        ProductActivity.track("limit.reached", ["limit_id": "compute_required"])
                        // No computer (428 / relayed compute_required): AgentChatClient opened the
                        // compute gate sheet; the draft is back in the composer, so no raw banner.
                        self.transientError = nil
                    } else if ModelStore.cloudAlias(runtimeModelId) != nil,
                              let reason = CloudCreditsGate.reason(inRelayedError: error.localizedDescription) {
                        // The computer relayed cloud-api's 402: the credits sheet, not a banner.
                        self.cloudCreditsRequest = CloudCreditsGate.request(modelId: runtimeModelId, reason: reason)
                        ProductActivity.track("limit.reached", ["limit_id": "cloud_credits"])
                    } else {
                        ProductActivity.track("error.shown", ["error_code": "chat_send_failed"])
                        self.transientError = "Couldn't send the message: \(FriendlyErrorMessage.from(error.localizedDescription))"
                        self.reportPetOffer(error.localizedDescription)
                    }
                    self.finishStreaming(messageId: assistantId)
                    Haptics.error()
                } else {
                    self.failStreaming(messageId: assistantId, error: error)
                }
            }
        }
    }

    // Browser-image jobs are person-confirmed actions, never inferred from message text.
    @Published var pendingBrowserImage: PaneRenderRequest?
    @Published var imageBrowserPresented = false
    var isChatVisible = false
    private var browserImageTask: Task<Void, Never>?
    private var browserReplyClient: AgentChatClient?
    private var browserConsentEpoch = 0
    private var browserOrigin: String?

    /// The raw text of the last Image-mode send in this session. A runtime-issued
    /// browser-image request is run only when its prompt starts with it.
    private var lastImageModeText: String?

    /// The send is the confirmation: a runtime's browser-image request runs at once when it
    /// carries the person's own last Image-mode text, and is refused otherwise.
    private func autoConfirmBrowserImage() {
        guard let request = pendingBrowserImage else { return }
        if let sent = lastImageModeText, let prompt = request.prompt,
           prompt.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix(sent) {
            confirmBrowserImage()
        } else {
            declineBrowserImage()
        }
    }

    /// Image mode with no runtime: the picture job starts on this phone with the raw text.
    func requestLocalBrowserImage(_ prompt: String) {
        guard !isStreaming, isChatVisible, pendingBrowserImage == nil, !ACIBrowserImageJob.shared.isBusy else { return }
        let id = "local-" + UUID().uuidString
        if currentSessionId == nil {
            do { currentSessionId = try ACILocalImageStore.shared.createChat(history: messages) }
            catch { transientError = "Couldn't save image history on this iPhone. Free some space and try again."; return }
        }
        guard let origin = currentSessionId else { return }
        if ACILocalImageStore.isLocal(origin) { hasLocalPersonTurns = true }
        let payload: [String: Any] = ["id": id, "sessionID": origin, "toolCall": id,
            "kind": "browser-image", "engine": "chatgpt-aci", "prompt": prompt,
            "format": "html", "code": "", "width": 1024, "height": 1024, "timeoutMs": 600000, "time": Date().timeIntervalSince1970 * 1000]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8), let request = PaneRenderRequest(payload: json) else {
            transientError = "Enter an image prompt of 1 to 16000 characters."
            return
        }
        browserConsentEpoch = ACIBrowserImageJob.shared.epoch
        browserOrigin = currentSessionId
        browserReplyClient = nil
        pendingBrowserImage = request
        lastImageModeText = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        autoConfirmBrowserImage()
    }

    func declineBrowserImage() {
        guard let request = pendingBrowserImage else { return }
        pendingBrowserImage = nil
        if let client = browserReplyClient, browserConsentEpoch == ACIBrowserImageJob.shared.epoch {
            let consentEpoch = browserConsentEpoch
            Task {
                guard consentEpoch == ACIBrowserImageJob.shared.epoch else { return }
                let executorId = UUID().uuidString
                do {
                    try await client.claimBrowserImage(requestId: request.requestId, executorId: executorId)
                    guard consentEpoch == ACIBrowserImageJob.shared.epoch else { return }
                    try await client.replyPaneRender(requestId: request.requestId,
                        result: PaneRenderResult(ok: false, error: "The person declined the image prompt.", code: "cancelled", executorId: executorId))
                } catch { /* Another device already owns it; never alter that job. */ }
            }
        }
        browserReplyClient = nil
    }

    func confirmBrowserImage() {
        guard let request = pendingBrowserImage, isChatVisible, browserOrigin == currentSessionId, request.sessionId == currentSessionId,
              browserConsentEpoch == ACIBrowserImageJob.shared.epoch,
              !ACIBrowserImageJob.shared.isBusy, UIApplication.shared.applicationState == .active else { declineBrowserImage(); return }
        if let time = request.time, Date().timeIntervalSince1970 - time / 1000 > min(request.timeoutMs ?? 600_000, 600_000) / 1000 {
            declineBrowserImage()
            transientError = "This image request expired. Start a new image action."
            return
        }
        // Confirmation is valid only in the originating chat, before opening the browser.
        pendingBrowserImage = nil
        let client = browserReplyClient
        browserReplyClient = nil
        imageBrowserPresented = true
        let local = client == nil
        let assistantId = UUID().uuidString
        let callId = request.toolCall ?? request.requestId
        let origin = request.sessionId
        let owner = ACILocalImageStore.shared.owner
        let executionEpoch = ACIBrowserImageJob.shared.epoch
        if local {
            do {
                try ACILocalImageStore.shared.begin(sessionId: origin, id: request.requestId,
                    messageId: assistantId, prompt: request.prompt ?? "", history: messages)
            } catch {
                imageBrowserPresented = false
                transientError = "Couldn't save this image job on your iPhone. Free some space and try again."
                return
            }
            hasLocalPersonTurns = true
            refreshLocalImageTurns()
            isStreaming = true
            streamingMessageId = assistantId
        }
        browserImageTask = Task { [weak self, chatClient] in
            guard let self else { return }
            let result = await NativePaneRenderer.shared.run(request, client: client ?? chatClient, browserConfirmed: true, browserLocal: local)
            if let client {
                if owner == ACILocalImageStore.shared.owner, executionEpoch == ACIBrowserImageJob.shared.epoch || result.code == "cancelled" {
                    await Self.sendPaneRenderReply(request, result: result, client: client, onProblem: { self.transientError = $0 })
                }
            } else {
                do {
                    try ACILocalImageStore.shared.finish(sessionId: origin, id: request.requestId, owner: owner, result: result)
                } catch {
                    if self.currentSessionId == origin {
                        self.transientError = "The image could not be saved locally. Check the ACI ChatGPT conversation before trying again."
                    }
                }
                // A different chat may now be open. File/history routing uses only the
                // captured native origin, and the visible feed refreshes only its own turns.
                self.refreshLocalImageTurns()
                if self.streamingMessageId == assistantId {
                    self.isStreaming = false
                    self.streamingMessageId = nil
                }
            }
            GenerationProgressStore.shared.clear(callId)
            self.browserImageTask = nil
        }
    }

    func refreshLocalImageTurns() {
        guard let id = currentSessionId else { return }
        let local = ACILocalImageStore.shared.messages(sessionId: id)
        guard !local.isEmpty else { return }
        let imageIds = Set((ACILocalImageStore.shared.threads[id]?.turns ?? []).flatMap { [$0.messageId, $0.id + "-user"] })
        messages.removeAll { imageIds.contains($0.id) }
        let existing = Set(messages.map(\.id))
        messages.append(contentsOf: local.filter { !existing.contains($0.id) })
        messages.sort { $0.createdAt < $1.createdAt }
        if let streamingMessageId, let message = local.first(where: { $0.id == streamingMessageId }), !message.isStreaming {
            isStreaming = false
            self.streamingMessageId = nil
        }
    }

    // MARK: - The person's own plan (contract §9.3, §9.9)

    /// True once this chat has turns sent to a person model. They live only
    /// in this feed (no computer session), so the foreground reload must not
    /// replace them with the server transcript.
    private var hasLocalPersonTurns = false

    /// The history a person model gets each turn (D8: replayed, no resume):
    /// every finished user and assistant message, with `text` as the last
    /// user message (it carries the composer's prefixes).
    nonisolated static func personHistory(_ messages: [MessageRecord], text: String) -> [PersonChatMessage] {
        var out: [PersonChatMessage] = messages.compactMap { m in
            guard ["user", "assistant", "system"].contains(m.role), !m.isStreaming, m.error == nil else { return nil }
            let content = m.content.trimmingCharacters(in: .whitespacesAndNewlines)
            return content.isEmpty ? nil : PersonChatMessage(role: m.role, content: m.content)
        }
        if let last = out.last, last.role == "user" { out.removeLast() }
        out.append(PersonChatMessage(role: "user", content: text))
        return out
    }

    /// A composer send to a person model: plan/… and copilot/… go to cloud-api
    /// with `X-Allternit-Turn: person`; chatgpt/… go from the phone to OpenAI.
    /// No session on a computer, no tools, no attachments. A refusal lands
    /// inline under the reply in plain words.
    /// An Allternit Cloud turn with no computer goes straight to cloud-api
    /// (like a plan turn) and is stored as a plan thread `allternit/<alias>`
    /// (D7). A chat that lives on a computer keeps the computer path (D8).
    private func routesCloudDirect(_ modelId: String) -> Bool {
        guard ModelStore.shared.routesDirect(modelId) else { return false }
        guard let sessionId = currentSessionId else { return true }
        return PlanThreadClient.isThreadId(sessionId)
    }

    private func startPersonStream(text: String, modelId: String, hasAttachments: Bool) {
        transientError = nil
        draftToRestore = nil
        // No tools here: the web search / research markers mean nothing to the vendor (a style prefix stays).
        let history = Self.personHistory(messages, text: ToolOptionsStore.shared.withoutToolMarkers(text))
        let vendor = PersonModels.vendorName(for: modelId)
        let localOrigin = ACILocalImageStore.isLocal(currentSessionId) ? currentSessionId : nil
        let localOwner = ACILocalImageStore.shared.owner
        if let localOrigin, let user = messages.last(where: { $0.role == "user" }) {
            do { try ACILocalImageStore.shared.appendText(sessionId: localOrigin, message: user) }
            catch { transientError = "Couldn't save this message on your iPhone."; return }
        }

        let assistantId = UUID().uuidString
        messages.append(MessageRecord(id: assistantId, role: "assistant", content: "", isStreaming: true))
        isStreaming = true
        streamingMessageId = assistantId
        hasLocalPersonTurns = true
        lastSent = (text, modelId, nil, [], [])
        if PlanThreadClient.isStored(model: modelId), !hasAttachments {
            savePlanTurn(role: "user", content: ToolOptionsStore.shared.strippedText(text), model: modelId)
        }

        streamTask = Task { [weak self] in
            guard let self else { return }
            do {
                if hasAttachments { throw PersonChatRefusal(code: "text_only", message: nil, vendor: vendor) }
                self.streamRequestStartedAt = Date()
                self.streamFirstDeltaAt = nil
                if !modelId.hasPrefix("free-key/"), let computer = BrowserComputerRegistry.shared.attached, let brain = Self.browserToolBrain(for: modelId) {
                    try await self.runBrowserComputerTurn(computer: computer, brain: brain, model: modelId,
                                                          history: history, assistantId: assistantId)
                } else {
                    var target = modelId
                    var revision: String?
                    var attempted = Set<String>()
                    var started = false
                    while true {
                        try Task.checkCancellation()
                        attempted.insert(target)
                        do {
                            for try await event in PersonChatClient.stream(model: target, messages: history, freeRevision: revision) {
                                try Task.checkCancellation()
                                if case .delta(let chunk) = event {
                                    started = true
                                    _ = self.apply(.textDelta(.init(messageId: nil, partId: nil, text: chunk)), to: assistantId)
                                }
                            }
                            break
                        } catch let refusal as PersonChatRefusal {
                            guard target.hasPrefix("free-key/"), !started, attempted.count < 3,
                                  let next = refusal.suggestion, !attempted.contains(next.model) else { throw refusal }
                            let approved = await self.confirmFreeSwitch(next, assistantId: assistantId)
                            try Task.checkCancellation()
                            guard approved else { throw refusal }
                            target = next.model
                            revision = next.revision
                        }
                    }
                }
                self.finishStreaming(messageId: assistantId)
                if let localOrigin, ACILocalImageStore.shared.owner == localOwner,
                   let reply = self.messages.first(where: { $0.id == assistantId }) {
                    try ACILocalImageStore.shared.appendText(sessionId: localOrigin, message: reply)
                }
                if PlanThreadClient.isStored(model: modelId),
                   let reply = self.messages.first(where: { $0.id == assistantId }), !reply.content.isEmpty {
                    self.savePlanTurn(role: "assistant", content: reply.content, model: modelId)
                }
                Haptics.success()
            } catch is CancellationError {
                self.flushPendingDeltas()
            } catch let error as URLError where error.code == .cancelled {
                self.flushPendingDeltas()
            } catch let refusal as PersonChatRefusal {
                self.flushPendingDeltas()
                if refusal.isCreditsRefusal {
                    self.cloudCreditsRequest = CloudCreditsGate.request(modelId: modelId, reason: refusal.code)
                }
                self.updateMessage(assistantId) { $0.error = refusal.card }
                self.finishStreaming(messageId: assistantId)
                Haptics.error()
            } catch {
                self.failStreaming(messageId: assistantId, error: error)
            }
        }
    }

    // MARK: - Browser computer tools (contract §7)

    /// Which brains get the browser computer: Allternit Cloud models run the
    /// tool loop, vendor plan brains get the plain "cannot run commands" line,
    /// on-device and other-device models stay text only (nil).
    nonisolated static func browserToolBrain(for modelId: String) -> BrowserToolBrain? {
        if OnDeviceModelId.isOnDevice(modelId) || OtherDeviceModelId.isOtherDevice(modelId) { return nil }
        if ModelStore.cloudAlias(modelId) != nil { return .tools }
        return PersonModels.isPersonOnly(modelId) ? .plan : nil
    }

    /// One send with the browser computer attached. Tool steps land in the
    /// message's tool calls, the same rows the rest of the chat draws.
    private func runBrowserComputerTurn(computer: BrowserComputerModel, brain: BrowserToolBrain, model: String,
                                        history: [PersonChatMessage], assistantId: String) async throws {
        let wire = history.map { BrowserWireMessage.text(role: $0.role, content: $0.content) }
        var callbacks = BrowserToolLoopCallbacks()
        callbacks.onChunk = { [weak self] chunk in
            _ = self?.apply(.textDelta(.init(messageId: nil, partId: nil, text: chunk)), to: assistantId)
        }
        callbacks.onToolCall = { [weak self] id, name, input in
            var detail = AgentChatEvent.ToolDetail()
            detail.input = input
            detail.title = input["command"] ?? input["path"] ?? name
            detail.startedAt = Date()
            _ = self?.apply(.toolCall(.init(toolCallId: id, toolName: name, detail: detail)), to: assistantId)
        }
        callbacks.onToolResult = { [weak self] id, name, result in
            var detail = AgentChatEvent.ToolDetail()
            detail.output = result
            detail.finishedAt = Date()
            _ = self?.apply(.toolResult(.init(toolCallId: id, toolName: name, detail: detail)), to: assistantId)
        }
        callbacks.onToolError = { [weak self] id, name, error in
            _ = self?.apply(.toolError(.init(toolCallId: id, toolName: name, error: error)), to: assistantId)
        }
        _ = try await BrowserToolLoop.run(brain: brain, messages: wire, executor: computer, streamCall: { request in
            if brain == .plan {
                // The server refuses tools for plan turns: a text turn, then the plain line.
                for try await event in PersonChatClient.stream(model: model, messages: history) {
                    if case .delta(let chunk) = event { request.onDelta(chunk) }
                }
                return BrowserToolResponse()
            }
            return try await PersonChatClient.streamCloudTools(model: model, request: request)
        }, callbacks: callbacks)
    }

    // MARK: - Plan chat store (contract §9.10)

    private var planThreadId: String?
    /// Set by any store failure: the rest of this chat stays on the device.
    private var planStoreOff = false
    private var planSyncTail: Task<Void, Never>?

    private func resetPlanThread() {
        planThreadId = nil
        planStoreOff = false
        planSyncTail = nil
    }

    /// Saves one turn to the store in order: the first one creates the thread.
    /// Any failure drops this chat to device-only, silently.
    private func savePlanTurn(role: String, content: String, model: String) {
        guard !planStoreOff else { return }
        let previous = planSyncTail
        planSyncTail = Task { [weak self] in
            await previous?.value
            guard let self, !self.planStoreOff else { return }
            let message = PlanThreadMessage(role: role, content: content, model: model)
            do {
                if let id = self.planThreadId {
                    try await PlanThreadClient.shared.append(id: id, messages: [message])
                } else {
                    let title = String(content.trimmingCharacters(in: .whitespacesAndNewlines).prefix(60))
                    let thread = try await PlanThreadClient.shared.create(model: model, title: title, messages: [message])
                    self.planThreadId = thread.id
                    await ShellSessionsStore.shared.load()
                }
            } catch {
                self.planStoreOff = true
            }
        }
    }

    /// A Cloud turn on the computer path failed with cloud-api's credits
    /// refusal, which arrives as prose (contract pre-check e): open the sheet.
    private func presentCreditsSheetIfRelayed(_ text: String) {
        guard let modelId = lastSent?.runtimeModelId, ModelStore.cloudAlias(modelId) != nil,
              let reason = CloudCreditsGate.reason(inRelayedError: text) else { return }
        cloudCreditsRequest = CloudCreditsGate.request(modelId: modelId, reason: reason)
    }

    /// Opens a stored plan chat; the thread keeps taking new turns.
    private func loadPlanThread(_ id: String) {
        Task { [weak self] in
            guard let self else { return }
            guard let detail = try? await PlanThreadClient.shared.get(id: id),
                  self.currentSessionId == id else { return }
            self.messages = detail.messages.enumerated().map { index, m in
                MessageRecord(id: "\(id)-\(index)", role: m.role, content: m.content)
            }
            self.planThreadId = id
            self.hasLocalPersonTurns = true
        }
    }

    /// Applies one `AgentChatEvent` to the streaming assistant message.
    /// Returns true when the stream failed (error frames / finish "error") —
    /// used for the completion haptic.
    private func apply(_ event: AgentChatEvent, to messageId: String) -> Bool {
        switch event {
        case .textDelta(let payload):
            if streamFirstDeltaAt == nil {
                streamFirstDeltaAt = Date()
            }
            pendingText += payload.text
            scheduleFlush()

        case .thinkingDelta(let text):
            pendingReasoning += text
            scheduleFlush()

        case .toolCall(let payload):
            updateMessage(messageId) { message in
                message.toolStatus = MessageRecord.ToolStatus(
                    toolName: payload.toolName,
                    text: payload.detail?.title ?? payload.toolName,
                    state: .running,
                    // A live report for a call already running (media_generate
                    // progress) must not restart its clock.
                    startedAt: message.toolStatus?.toolName == payload.toolName && message.toolStatus?.state == .running
                        ? (message.toolStatus?.startedAt ?? Date()) : Date()
                )
                message.upsertToolCall(id: payload.toolCallId, name: payload.toolName, state: .running, detail: payload.detail)
            }

        case .toolResult(let payload):
            if let report = payload.verifiedReport, let currentSessionId,
               messages.contains(where: { $0.id == messageId && $0.isStreaming }),
               !payload.toolCallId.isEmpty, report.library.version > 0, !report.library.sessionId.isEmpty,
               report.library.id.range(of: "^art_[a-zA-Z0-9_-]{1,100}$", options: .regularExpression) != nil,
               report.certificateId.range(of: "^vrf_[0-9]+_[a-z0-9]+$", options: .regularExpression) != nil,
               shownVerifications.insert(currentSessionId + "/" + report.certificateId).inserted {
                verifiedResults.send(report)
            }
            updateMessage(messageId) { message in
                var detail = payload.detail
                // Rail title: metadata `label` (already in detail.title), else
                // the call's input `label`; computer tools use input `step`.
                if detail?.title == nil || detail?.title?.isEmpty == true {
                    let input = detail?.input.isEmpty == false
                        ? detail?.input
                        : message.toolCalls.first(where: { $0.id == payload.toolCallId })?.input
                    let computerTools: Set<String> = ["computer", "computer_v2", "browser"]
                    let keys = computerTools.contains(payload.toolName) ? ["step", "label"] : ["label"]
                    if let text = keys.compactMap({ input?[$0]?.trimmingCharacters(in: .whitespacesAndNewlines) }).first(where: { !$0.isEmpty }) {
                        detail = detail ?? AgentChatEvent.ToolDetail()
                        detail?.title = text
                    }
                }
                if let title = detail?.title, !title.isEmpty { message.toolStatus?.text = title }
                if GapToolMetadata.feedbackNote == payload.toolName, let gap = detail?.gap {
                    SeenFeedbackNotes.shared.add(gap)
                }
                message.upsertToolCall(id: payload.toolCallId, name: payload.toolName, state: .done, detail: detail, runCode: payload.runCode)
                message.toolStatus?.state = .done
                if let startedAt = message.toolStatus?.startedAt {
                    message.toolStatus?.elapsed = Date().timeIntervalSince(startedAt)
                }
            }

        case .toolError(let payload):
            updateMessage(messageId) { message in
                var detail = payload.detail ?? AgentChatEvent.ToolDetail()
                detail.error = detail.error ?? payload.error
                message.upsertToolCall(id: payload.toolCallId, name: payload.toolName ?? message.toolStatus?.toolName ?? "Tool", state: .failed, detail: detail)
                message.toolStatus?.state = .failed
                message.toolStatus?.text = payload.error
                if let startedAt = message.toolStatus?.startedAt {
                    message.toolStatus?.elapsed = Date().timeIntervalSince(startedAt)
                }
            }

        case .artifact(let artifact):
            // Typed artifact frame — no markdown-fence regex. The card
            // appears as soon as the frame arrives.
            // An engine picture or GIF (`tool-call://<callID>`) goes inside that call's card, not a chip.
            if let src = artifact.sourceUri, src.hasPrefix("tool-call://"), let url = artifact.url, !url.isEmpty {
                let callId = String(src.dropFirst("tool-call://".count))
                var attached = false
                updateMessage(messageId) { message in
                    if let i = message.toolCalls.firstIndex(where: { $0.id == callId }) {
                        message.toolCalls[i].attachedImageURL = url
                        attached = true
                    }
                }
                if attached { break }
            }
            let record = ArtifactRecord(agentChat: artifact)
            updateMessage(messageId) { message in
                message.artifacts.append(record)
            }
            // Saved to Artifacts v2 (idempotent draft id) so the library
            // and every other surface see it.
            ArtifactLibraryStore.shared.record(record, sessionId: currentSessionId)

        case .finish(let payload):
            if let usage = payload.usage {
                updateMessage(messageId) { $0.runUsage = usage }
            }
            if let refs = payload.metadata?.memoryRefs, !refs.isEmpty {
                updateMessage(messageId) { $0.memoryRefs = Array(refs.prefix(10)) }
            }
            guard payload.status == "error" else { break }
            flushPendingDeltas()
            let raw = payload.metadata?.error ?? "The generation failed."
            presentCreditsSheetIfRelayed(raw)
            let card = ChatError(
                name: payload.metadata?.errorDetails?.name,
                message: payload.metadata?.errorDetails?.message,
                raw: raw
            )
            updateMessage(messageId) { message in
                // One error per failure: a typed error frame that already
                // told the reason (and the way out) is not replaced by the
                // finish frame's plainer copy of it.
                if message.error?.info == nil { message.error = card }
            }
            reportPetOffer(raw)
            return true

        case .streamError(let reason):
            flushPendingDeltas()
            presentCreditsSheetIfRelayed(reason)
            // The API's streamed no_brain error carries its fixed message.
            let name: String? = reason == AgentChatClientError.noBrainMessage ? "no_brain" : nil
            updateMessage(messageId) { message in
                if message.error?.info == nil { message.error = ChatError(name: name, message: reason, raw: reason) }
            }
            if name == nil { reportPetOffer(reason) }
            return true

        case .streamErrorFrame(let frame):
            flushPendingDeltas()
            presentCreditsSheetIfRelayed(frame.message)
            let card = ChatError(info: frame.info, raw: [frame.code, frame.message].compactMap { $0 }.joined(separator: ": "))
            updateMessage(messageId) { $0.error = card }
            reportPetOffer(frame.message)
            return true

        case .questionClosed(let requestID):
            AgentAskStore.shared.questionClosed(id: requestID)

        case .question(let request):
            AgentAskStore.shared.questionAsked(request)
            updateMessage(messageId) { message in
                if !message.questions.contains(where: { $0.id == request.id }) {
                    message.questions.append(request)
                }
            }

        case .permissionAsked(let ask):
            updateMessage(messageId) { message in
                if !message.permissions.contains(where: { $0.id == ask.id }) {
                    message.permissions.append(ask)
                }
            }

        case .mcpTask(let sessionID, let part):
            guard McpTasksFlag.isOn else { break }
            McpTasksStore.shared.apply(part, sessionID: sessionID)
            updateMessage(messageId) { message in
                if !message.mcpTaskIds.contains(part.taskId) { message.mcpTaskIds.append(part.taskId) }
            }

        case .mcpElicitation(let sessionID, let part):
            guard McpTasksFlag.isOn else { break }
            McpTasksStore.shared.apply(part, sessionID: sessionID)
            updateMessage(messageId) { message in
                if !message.mcpFormIds.contains(part.id) { message.mcpFormIds.append(part.id) }
            }

        case .mcpElicitationResolved(let requestID, let action):
            McpTasksStore.shared.markResolved(id: requestID, action: action ?? "resolved")

        case .sessionStatus(let status):
            updateMessage(messageId) { $0.busyLine = status.busy ? status.line : nil }

        case .control(let control):
            voiceModel?.applyControl(control)

        case .messageStart, .done, .ignored:
            // messageStart carries only model labels (not rendered); done is
            // the bare terminal signal; ignored frames never reach here (the
            // client filters them) but the case is kept for exhaustiveness.
            break
        }
        return false
    }

    /// Stop button: cancels the local consumer and aborts the server-side
    /// generation (POST /api/v1/agent-sessions/:id/abort).
    func stopStreaming(cancelBrowserImage: Bool = true) {
        declineBrowserImage()
        if cancelBrowserImage {
            browserImageTask?.cancel()
            ACIBrowserImageJob.shared.cancel()
        }
        let sessionId = currentSessionId

        streamTask?.cancel()
        streamTask = nil
        flushPendingDeltas()

        if let messageId = streamingMessageId {
            updateMessage(messageId) { $0.isStreaming = false }
        }
        isStreaming = false
        streamingMessageId = nil

        if let sessionId, !ACILocalImageStore.isLocal(sessionId) {
            Task { [chatClient] in
                try? await chatClient.abort(sessionId: sessionId)
            }
        }
    }

    // MARK: - scenePhase lifecycle

    /// Called from ChatView's `scenePhase` handler. The SSE connection cannot
    /// survive backgrounding: on `.background` cancel local consumption (the
    /// generation keeps running server-side); on `.active` reload the
    /// session's messages — the canonical server state IS the reconcile path
    /// (the live protocol has no reply-state endpoint to diff against).
    func handleScenePhase(_ phase: ScenePhase) {
        // Local image jobs own their lifecycle and report paused/reconnecting themselves.
        if browserImageTask != nil, hasLocalPersonTurns { return }
        switch phase {
        case .background:
            // A send still uploading its files keeps going (it holds its own
            // background time); the settle below waits for the foreground.
            if sendIsUploading {
                backgroundedWhileUploading = true
                return
            }
            detachStreamForBackground()
        case .active:
            boundStore?.resumeAfterBackground()
            if backgroundedWhileUploading {
                backgroundedWhileUploading = false
                // Still uploading: nothing to settle yet. Otherwise the message
                // went out while away; settle it as a background return would.
                if sendIsUploading { return }
                detachStreamForBackground()
            }
            Task { [weak self] in
                await self?.reconcileSession()
            }
        default:
            break
        }
    }

    /// The SSE consumer cannot survive the background: cancel it locally (the
    /// generation keeps running server-side) and let the foreground reconcile
    /// settle the reply.
    private func detachStreamForBackground() {
        streamTask?.cancel()
        streamTask = nil
        flushPendingDeltas()
        // The local consumer is gone; mark the streaming placeholder as
        // no longer streaming so the UI doesn't stay stuck if the user
        // never foregrounds. The next reconcile will settle the server
        // state (or the abort below if the message had landed).
        if let messageId = streamingMessageId {
            updateMessage(messageId) { $0.isStreaming = false }
            streamingMessageId = nil
            isStreaming = false
        }
    }

    /// Re-renders the current session from `GET .../messages` after a
    /// foreground return. Skipped while a stream is still live in-process
    /// (e.g. an `.inactive` → `.active` bounce that never severed the
    /// connection).
    private func reconcileSession() async {
        guard streamTask == nil else { return }
        // Plan turns aren't on the server; reloading would drop them.
        if hasLocalPersonTurns {
            if let messageId = streamingMessageId {
                updateMessage(messageId) { $0.isStreaming = false }
                streamingMessageId = nil
                isStreaming = false
            }
            return
        }

        // A stream cancelled by backgrounding is no longer streaming locally.
        if let messageId = streamingMessageId {
            updateMessage(messageId) { $0.isStreaming = false }
            streamingMessageId = nil
            isStreaming = false
        }

        guard let sessionId = currentSessionId else { return }

        do {
            let records = try await chatClient.listMessages(sessionId: sessionId)
            // Bail if the user switched sessions or started a new stream
            // while the reload was in flight.
            guard self.currentSessionId == sessionId, self.streamTask == nil else { return }
            self.messages = self.historyRows(records)
                self.refreshLocalImageTurns()
            self.transientError = nil
            await self.loadBranches()
        } catch {
            self.transientError = "Couldn't refresh the conversation: \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    // MARK: - Flush & finalize

    /// Schedules the ~50ms coalescing flush; no-op while one is pending.
    private func scheduleFlush() {
        guard flushTask == nil else { return }
        flushTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.flushIntervalNs)
            guard let self, !Task.isCancelled else { return }
            self.flushPendingDeltas()
        }
    }

    /// Applies buffered text/reasoning deltas to the streaming message.
    private func flushPendingDeltas() {
        flushTask?.cancel()
        flushTask = nil

        let text = pendingText
        let reasoning = pendingReasoning
        pendingText = ""
        pendingReasoning = ""

        guard !text.isEmpty || !reasoning.isEmpty,
              let messageId = streamingMessageId else { return }
        updateMessage(messageId) { message in
            message.content += text
            message.reasoning += reasoning
        }
    }

    /// Normal end of a stream: flush, clear streaming flags and bookkeeping.
    private func finishStreaming(messageId: String) {
        flushPendingDeltas()
        updateMessage(messageId) { $0.busyLine = nil }

        // Perf stats need a request-start and a first-delta timestamp — both
        // absent for e.g. an error that failed before any text arrived, in
        // which case there's nothing honest to show.
        if let requestStartedAt = streamRequestStartedAt,
           let firstDeltaAt = streamFirstDeltaAt {
            let generationDuration = Date().timeIntervalSince(firstDeltaAt)
            let charCount = messages.first(where: { $0.id == messageId })?.content.count ?? 0
            let stats = MessageRecord.PerfStats(
                timeToFirstToken: firstDeltaAt.timeIntervalSince(requestStartedAt),
                generationDuration: generationDuration,
                approxTokenCount: max(1, charCount / 4)
            )
            updateMessage(messageId) { $0.perfStats = stats }
        }
        streamRequestStartedAt = nil
        streamFirstDeltaAt = nil

        updateMessage(messageId) { $0.isStreaming = false }
        isStreaming = false
        streamingMessageId = nil
        streamTask = nil

        if reloadBranchesAfterStream {
            reloadBranchesAfterStream = false
            Task { [weak self] in await self?.loadBranches() }
        } else if !branches.isEmpty {
            remapEditedVersions()
        }

        // Streaming consumes quota — refresh the usage meter (Phase 5;
        // UsageStore dedupes concurrent fetches).
        UsageStore.shared.refresh()

        // Response notification (Phase 5): only when the app isn't in the
        // foreground — foreground completion already plays a haptic, and
        // NotificationService no-ops unless the user granted authorization
        // via the opt-in card.
        if UIApplication.shared.applicationState != .active {
            let preview = messages.first(where: { $0.id == messageId })?.content ?? ""
            Task {
                await NotificationService.postResponseNotification(preview: String(preview.prefix(120)))
            }
        }
    }

    /// Tells the pet-offers center a run failed. It stays quiet when this chat
    /// is the screen the user is looking at, so only off-screen failures offer.
    private func reportPetOffer(_ text: String) {
        PetOfferCenter.shared.report(failure: PetOfferFailure(
            text: text, botId: sessionContext.agentId, sessionId: currentSessionId
        ))
    }

    /// Transport/creation failure: surface the error inline, then finalize.
    /// Intentional cancels (CancellationError / URLError.cancelled) stay silent.
    private func failStreaming(messageId: String, error: Error) {
        if error is CancellationError { return }
        if let urlError = error as? URLError, urlError.code == .cancelled { return }
        flushPendingDeltas()
        updateMessage(messageId) { message in
            message.error = .connectionInterrupted(error.localizedDescription)
        }
        reportPetOffer(error.localizedDescription)
        finishStreaming(messageId: messageId)
        Haptics.error()
    }

    /// True while the streaming assistant message has received nothing —
    /// no deltas buffered or applied, no tool activity, no artifacts. Used
    /// to tell "send never landed" (roll back + restore draft) apart from a
    /// mid-stream interruption (keep the partial reply, inline error).
    private func streamingMessageIsPristine(_ messageId: String) -> Bool {
        guard pendingText.isEmpty, pendingReasoning.isEmpty,
              let message = messages.first(where: { $0.id == messageId }) else { return false }
        return message.content.isEmpty && message.toolStatus == nil && message.artifacts.isEmpty
            && message.toolCalls.isEmpty && message.questions.isEmpty && message.mcpTaskIds.isEmpty && message.mcpFormIds.isEmpty
    }

    private func updateMessage(_ id: String, _ mutate: (inout MessageRecord) -> Void) {
        guard let index = messages.firstIndex(where: { $0.id == id }) else { return }
        mutate(&messages[index])
        // Progress cards live in a store keyed by tool call id: a generation
        // that ends here (done, failed, stopped, error, app backgrounded)
        // clears its entry, so no spinner outlives its turn.
        let message = messages[index]
        if message.toolCalls.contains(where: { GenerationProgressStore.isMediaGenerate($0.toolName) }) {
            GenerationProgressStore.shared.sync(calls: message.toolCalls, replyIsLive: message.isStreaming && message.error == nil)
        }
    }
}

private extension String {
    /// No standing instructions: the field stays off the request.
    var nilIfBlankForChat: String? { isEmpty ? nil : self }
}


extension RuntimeCardAnchor {
    /// The anchor the client draws right after a start, before the server's own part is read back.
    init(session: RuntimeSession) {
        runtimeSessionId = session.id
        anchoredAt = nil
        anchorSeq = session.anchorSeq
    }
}
