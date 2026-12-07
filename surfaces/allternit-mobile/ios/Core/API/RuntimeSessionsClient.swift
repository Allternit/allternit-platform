import Foundation

/// Client for allternit-api's runtime session routes
/// (`cmd/allternit-api/src/runtime_sessions.rs`, under `/api/v1`; contract
/// CONTRACT-mcp-runtimes.md section B). A runtime session is the card a
/// runtime (Claude Code, Codex, ...) shows in a transcript.
///
/// Goes through `APIClient.shared`'s relay-aware routing like the other
/// platform clients. Owner-authed server-side. A runtime that cannot start is
/// not an HTTP error: the session comes back with `state == "connect"` and a
/// `connect` block the card renders.
final class RuntimeSessionsClient: @unchecked Sendable {
    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    /// `POST /runtime-sessions`: start, or bring back the host's session on that runtime.
    func start(runtimeId: String, host: RuntimeSessionHost, cwd: String? = nil,
               driver: String? = nil, terminalId: String? = nil) async throws -> RuntimeSessionStart {
        try await client.post(
            path: "runtime-sessions",
            body: StartBody(runtimeId: runtimeId, host: host, cwd: cwd, driver: driver, terminalId: terminalId)
        )
    }

    /// `GET /runtime-sessions?host=<sessionId>`: every card of a chat, newest first.
    func list(hostSessionId: String) async throws -> [RuntimeSession] {
        let res: RuntimeSessionList = try await client.get(
            path: "runtime-sessions?host=\(Self.query(hostSessionId))"
        )
        return res.sessions
    }

    /// `GET /runtime-sessions/:id`.
    func get(id: String) async throws -> RuntimeSession {
        let res: RuntimeSessionEnvelope = try await client.get(path: "runtime-sessions/\(Self.escape(id))")
        return res.session
    }

    /// `PATCH /runtime-sessions/:id` `{ look }`: terminal | desktop.
    func setLook(id: String, look: String) async throws {
        try await client.patch(path: "runtime-sessions/\(Self.escape(id))", body: LookBody(look: look))
    }

    /// `POST /runtime-sessions/:id/send` `{ text }` (202): to the attached terminal, else a headless turn.
    /// Returns the stored user message's id (`userMessageId`, contract decision on a runtime send).
    @discardableResult
    func send(id: String, text: String) async throws -> RuntimeSessionSendResult {
        try await client.post(path: "runtime-sessions/\(Self.escape(id))/send", body: SendBody(text: text))
    }

    /// `POST /runtime-sessions/:id/stop`: stops the turn; the session goes idle, never away.
    func stop(id: String) async throws {
        try await client.post(path: "runtime-sessions/\(Self.escape(id))/stop")
    }

    /// `GET /runtime-sessions/:id/events?after=&wait=`: long poll.
    func events(id: String, after: Int = 0, wait: Int = 25) async throws -> RuntimeSessionEvents {
        try await client.get(path: "runtime-sessions/\(Self.escape(id))/events?after=\(after)&wait=\(wait)")
    }

    /// The server's own record of one approval (contract 4d), read by `approvalId` from the events feed.
    /// The host confirm for `runtime_session_respond` draws from this and never from the card's words.
    /// Nil when it is not in the feed.
    func approval(sessionId: String, approvalId: String) async throws -> RuntimeSessionApproval? {
        let events = try await events(id: sessionId, after: 0, wait: 0)
        return events.items.reversed().compactMap(\.approval).first { $0.approvalId == approvalId }
    }

    /// `POST /runtime-sessions/:id/terminal` `{ cols, rows }`: attach (starts the real CLI with resume).
    func attachTerminal(id: String, cols: Int, rows: Int) async throws -> String {
        let res: AttachResponse = try await client.post(
            path: "runtime-sessions/\(Self.escape(id))/terminal",
            body: AttachBody(cols: cols, rows: rows)
        )
        return res.terminalId
    }

    /// `DELETE /runtime-sessions/:id/terminal`: graceful close; the session stays.
    func detachTerminal(id: String) async throws {
        try await client.delete(path: "runtime-sessions/\(Self.escape(id))/terminal")
    }

    // MARK: - Request bodies

    private struct StartBody: Encodable {
        let runtimeId: String
        let host: RuntimeSessionHost
        let cwd: String?
        let driver: String?
        let terminalId: String?
    }
    private struct LookBody: Encodable { let look: String }
    private struct SendBody: Encodable { let text: String }
    private struct AttachBody: Encodable { let cols: Int; let rows: Int }
    private struct AttachResponse: Decodable { let terminalId: String }
    private struct RuntimeSessionList: Decodable { let sessions: [RuntimeSession] }
    private struct RuntimeSessionEnvelope: Decodable { let session: RuntimeSession }

    private static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
    }

    /// Query values are percent-encoded here: `APIClient.authorizedRequest(path:)`
    /// treats a `?query` suffix as already encoded.
    private static func query(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? value
    }
}

// MARK: - Models (contract section B + deltas D-f, D-states)

/// `host`: the chat the card lives in. `kind`: chat | bot_thread | project_thread | code.
/// The 202 body of `POST /runtime-sessions/:id/send`.
struct RuntimeSessionSendResult: Decodable, Sendable {
    let userMessageId: String?
}

struct RuntimeSessionHost: Codable, Equatable, Sendable {
    var sessionId: String
    var kind: String
}

/// `POST /runtime-sessions` answer.
struct RuntimeSessionStart: Decodable, Sendable {
    var session: RuntimeSession
    var resumed: Bool

    private enum CodingKeys: String, CodingKey { case session, resumed }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        session = try c.decode(RuntimeSession.self, forKey: .session)
        resumed = ((try? c.decodeIfPresent(Bool.self, forKey: .resumed)) ?? nil) ?? false
    }
}

/// The `connect` block of a session in state `connect`.
struct RuntimeSessionConnect: Decodable, Equatable, Sendable {
    struct Action: Decodable, Equatable, Sendable {
        /// install | sign_in | connect_computer | launch | none, and for a vendor bot
        /// connect_account | pick_agent | relaunch_app
        var kind: String
        var url: String?
    }
    struct Preview: Decodable, Equatable, Sendable {
        var label: String?
        var image: String?
    }
    /// not_installed | not_signed_in | no_computer | launch_only | refused, and for a vendor bot
    /// not_connected | pick_agent | host_offline | app_not_running | no_plan
    var reason: String
    var message: String
    var action: Action?
    var preview: Preview?
}

struct RuntimeSessionBanner: Decodable, Equatable, Sendable {
    var version: String?
    var model: String?
    var plan: String?
    var cwd: String?
}

/// `avatar` of a gateway session (contract 4b): `official` | `fighter` | `<packId>/<spriteId>`.
/// The official icon is a corner badge whenever `choice` is not `official`.
struct RuntimeSessionAvatar: Decodable, Equatable, Sendable {
    var choice: String
    var badge: Bool

    private enum CodingKeys: String, CodingKey { case choice, badge }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        choice = ((try? c.decodeIfPresent(String.self, forKey: .choice)) ?? nil) ?? "official"
        badge = ((try? c.decodeIfPresent(Bool.self, forKey: .badge)) ?? nil) ?? (choice != "official")
    }
}

/// `gateway` of a vendor-bot session (contract 4b); the fields the app reads.
struct RuntimeSessionGateway: Decodable, Equatable, Sendable {
    var pack: String?
    var adapterId: String?
    var agentName: String?
    /// exact | best_effort | read_only
    var guarantee: String?
    var verified: String?

    private enum CodingKeys: String, CodingKey { case pack, adapterId, agentName, guarantee, verified }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        pack = (try? c.decodeIfPresent(String.self, forKey: .pack)) ?? nil
        adapterId = (try? c.decodeIfPresent(String.self, forKey: .adapterId)) ?? nil
        agentName = (try? c.decodeIfPresent(String.self, forKey: .agentName)) ?? nil
        guarantee = (try? c.decodeIfPresent(String.self, forKey: .guarantee)) ?? nil
        verified = (try? c.decodeIfPresent(String.self, forKey: .verified)) ?? nil
    }
}

/// `window` of a vendor-bot session: whether the Live window look exists and takes input.
struct RuntimeSessionWindow: Decodable, Equatable, Sendable {
    var available: Bool
    var inputSupported: Bool

    private enum CodingKeys: String, CodingKey { case available, input }
    private struct Input: Decodable { var supported: Bool? }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        available = ((try? c.decodeIfPresent(Bool.self, forKey: .available)) ?? nil) ?? false
        inputSupported = (((try? c.decodeIfPresent(Input.self, forKey: .input)) ?? nil)?.supported) ?? false
    }
}

/// An `approval` item (contract 4d). Human-only: only the owner's tap on the host confirm answers it.
struct RuntimeSessionApproval: Equatable, Sendable {
    struct Option: Decodable, Equatable, Sendable {
        var id: String
        var label: String
        /// approve | approve_always | deny
        var kind: String?
    }
    var approvalId: String
    /// allow3 | askfirst | approve | handoff
    var variant: String?
    var title: String?
    var detail: String?
    var what: String?
    var options: [Option]
    /// pending | approved | denied | cancelled | expired
    var status: String?
}

/// A `handoff` item (contract 4d): one bot-to-bot link, drawn as a strip row.
struct RuntimeSessionHandoff: Equatable, Sendable, Identifiable {
    struct Peer: Decodable, Equatable, Sendable {
        var runtimeSessionId: String?
        var name: String
    }
    var seq: Int
    var linkId: String
    /// out | in
    var direction: String
    var peer: Peer
    /// sent | delivered | read | answered | failed (last receipt)
    var state: String
    var flagged: Int
    var traceId: String?
    var taskId: String?

    var id: String { linkId }

    /// "Sent to Muse · Delivered", or "Held for you" for a flagged payload (nothing was sent).
    var line: String {
        let to = direction == "out"
        if flagged > 0 { return "\(to ? "To" : "From") \(peer.name) · Held for you. Nothing was sent" }
        let label = ["sent": "Sent", "delivered": "Delivered", "read": "Read", "answered": "Answered", "failed": "Failed"][state] ?? state.capitalized
        return "\(to ? "Sent to" : "From") \(peer.name) · \(label)"
    }

    /// One row per link: the newest item of each `linkId` wins.
    static func latest(_ items: [RuntimeSessionItem]) -> [RuntimeSessionHandoff] {
        var byLink: [String: RuntimeSessionHandoff] = [:]
        for h in items.compactMap(\.handoff) where (byLink[h.linkId]?.seq ?? -1) <= h.seq { byLink[h.linkId] = h }
        return byLink.values.sorted { $0.seq < $1.seq }
    }
}

/// One runtime session (a card). Lenient: only `id` is required.
struct RuntimeSession: Decodable, Identifiable, Equatable, Sendable {
    var id: String
    var runtimeId: String
    var name: String
    var host: RuntimeSessionHost?
    var sessionId: String?
    /// idle | live | connect | ...
    var state: String
    var connect: RuntimeSessionConnect?
    /// headless | terminal
    var driver: String
    var terminalId: String?
    var resumable: Bool
    var vendorSessionId: String?
    /// native | acp_load | none
    var resume: String?
    var look: String
    var looks: [String]
    var banner: RuntimeSessionBanner?
    var seq: Int
    var anchorSeq: Int
    var createdAt: String?
    var lastActiveAt: String?
    /// Vendor-bot sessions only (`driver == "gateway"`, contract 4b).
    var avatar: RuntimeSessionAvatar?
    var gateway: RuntimeSessionGateway?
    var window: RuntimeSessionWindow?

    /// A vendor bot's card (a gateway lane), not a CLI runtime.
    var isVendorBot: Bool { driver == "gateway" || gateway != nil }

    private enum CodingKeys: String, CodingKey {
        case id, runtimeId, name, host, sessionId, state, connect, driver, terminalId, resumable
        case vendorSessionId, resume, look, looks, banner, seq, anchorSeq, createdAt, lastActiveAt
        case avatar, gateway, window
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        runtimeId = ((try? c.decodeIfPresent(String.self, forKey: .runtimeId)) ?? nil) ?? ""
        name = ((try? c.decodeIfPresent(String.self, forKey: .name)) ?? nil) ?? runtimeId
        host = (try? c.decodeIfPresent(RuntimeSessionHost.self, forKey: .host)) ?? nil
        sessionId = (try? c.decodeIfPresent(String.self, forKey: .sessionId)) ?? nil
        state = ((try? c.decodeIfPresent(String.self, forKey: .state)) ?? nil) ?? "idle"
        connect = (try? c.decodeIfPresent(RuntimeSessionConnect.self, forKey: .connect)) ?? nil
        driver = ((try? c.decodeIfPresent(String.self, forKey: .driver)) ?? nil) ?? "headless"
        terminalId = (try? c.decodeIfPresent(String.self, forKey: .terminalId)) ?? nil
        resumable = ((try? c.decodeIfPresent(Bool.self, forKey: .resumable)) ?? nil) ?? false
        vendorSessionId = (try? c.decodeIfPresent(String.self, forKey: .vendorSessionId)) ?? nil
        resume = (try? c.decodeIfPresent(String.self, forKey: .resume)) ?? nil
        look = ((try? c.decodeIfPresent(String.self, forKey: .look)) ?? nil) ?? "terminal"
        looks = ((try? c.decodeIfPresent([String].self, forKey: .looks)) ?? nil) ?? ["terminal"]
        banner = (try? c.decodeIfPresent(RuntimeSessionBanner.self, forKey: .banner)) ?? nil
        seq = ((try? c.decodeIfPresent(Int.self, forKey: .seq)) ?? nil) ?? 0
        anchorSeq = ((try? c.decodeIfPresent(Int.self, forKey: .anchorSeq)) ?? nil) ?? 0
        createdAt = (try? c.decodeIfPresent(String.self, forKey: .createdAt)) ?? nil
        lastActiveAt = (try? c.decodeIfPresent(String.self, forKey: .lastActiveAt)) ?? nil
        avatar = (try? c.decodeIfPresent(RuntimeSessionAvatar.self, forKey: .avatar)) ?? nil
        gateway = (try? c.decodeIfPresent(RuntimeSessionGateway.self, forKey: .gateway)) ?? nil
        window = (try? c.decodeIfPresent(RuntimeSessionWindow.self, forKey: .window)) ?? nil
    }
}

/// One transcript item. `kind`: user | step | text | approval | task | handoff | note | notice (more may come).
struct RuntimeSessionItem: Decodable, Identifiable, Equatable, Sendable {
    var seq: Int
    var kind: String
    var text: String?
    var tool: String?
    var arg: String?
    var result: String?
    /// running | done | error
    var status: String?
    var isFinal: Bool?
    /// `approval` items (contract 4d).
    var approvalId: String?
    var variant: String?
    var title: String?
    var detail: String?
    var what: String?
    var options: [RuntimeSessionApproval.Option]?
    /// `handoff` items (contract 4d).
    var linkId: String?
    var direction: String?
    var peer: RuntimeSessionHandoff.Peer?
    var receiptStates: [String]?
    var flagged: Int?
    var traceId: String?
    var taskId: String?

    var id: Int { seq }

    /// This item as an approval; nil for any other kind.
    var approval: RuntimeSessionApproval? {
        guard kind == "approval", let approvalId else { return nil }
        return RuntimeSessionApproval(approvalId: approvalId, variant: variant, title: title, detail: detail,
                                      what: what, options: options ?? [], status: status)
    }

    /// This item as a handoff; nil for any other kind.
    var handoff: RuntimeSessionHandoff? {
        guard kind == "handoff", let linkId, let peer else { return nil }
        return RuntimeSessionHandoff(seq: seq, linkId: linkId, direction: direction ?? "out", peer: peer,
                                     state: receiptStates?.last ?? "sent", flagged: flagged ?? 0,
                                     traceId: traceId, taskId: taskId)
    }

    private enum CodingKeys: String, CodingKey { case seq, kind, text, tool, arg, result, status
        case isFinal = "final"
        case approvalId, variant, title, detail, what, options
        case linkId, direction, peer, receipts, screened, traceId, taskId
    }
    private struct Receipt: Decodable { var state: String? }
    private struct Screened: Decodable { var flagged: Int? }

    /// A handoff item rebuilt from its row (the strip keeps rows, merges them with fresh items).
    init(handoff h: RuntimeSessionHandoff) {
        seq = h.seq
        kind = "handoff"
        linkId = h.linkId
        direction = h.direction
        peer = h.peer
        receiptStates = [h.state]
        flagged = h.flagged
        traceId = h.traceId
        taskId = h.taskId
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        seq = ((try? c.decodeIfPresent(Int.self, forKey: .seq)) ?? nil) ?? 0
        kind = ((try? c.decodeIfPresent(String.self, forKey: .kind)) ?? nil) ?? "text"
        text = (try? c.decodeIfPresent(String.self, forKey: .text)) ?? nil
        tool = (try? c.decodeIfPresent(String.self, forKey: .tool)) ?? nil
        arg = (try? c.decodeIfPresent(String.self, forKey: .arg)) ?? nil
        result = (try? c.decodeIfPresent(String.self, forKey: .result)) ?? nil
        status = (try? c.decodeIfPresent(String.self, forKey: .status)) ?? nil
        isFinal = (try? c.decodeIfPresent(Bool.self, forKey: .isFinal)) ?? nil
        approvalId = (try? c.decodeIfPresent(String.self, forKey: .approvalId)) ?? nil
        variant = (try? c.decodeIfPresent(String.self, forKey: .variant)) ?? nil
        title = (try? c.decodeIfPresent(String.self, forKey: .title)) ?? nil
        detail = (try? c.decodeIfPresent(String.self, forKey: .detail)) ?? nil
        what = (try? c.decodeIfPresent(String.self, forKey: .what)) ?? nil
        options = (try? c.decodeIfPresent([RuntimeSessionApproval.Option].self, forKey: .options)) ?? nil
        linkId = (try? c.decodeIfPresent(String.self, forKey: .linkId)) ?? nil
        direction = (try? c.decodeIfPresent(String.self, forKey: .direction)) ?? nil
        peer = (try? c.decodeIfPresent(RuntimeSessionHandoff.Peer.self, forKey: .peer)) ?? nil
        receiptStates = ((try? c.decodeIfPresent([Receipt].self, forKey: .receipts)) ?? nil)?.compactMap(\.state)
        flagged = ((try? c.decodeIfPresent(Screened.self, forKey: .screened)) ?? nil)?.flagged
        traceId = (try? c.decodeIfPresent(String.self, forKey: .traceId)) ?? nil
        taskId = (try? c.decodeIfPresent(String.self, forKey: .taskId)) ?? nil
    }
}

/// With `driver == "terminal"`: the pane engine's visible rows.
struct RuntimeSessionScreen: Decodable, Equatable, Sendable {
    var rows: [String]
    var cols: Int?
    /// `[row, col]`
    var cursor: [Int]?
}

/// `GET /runtime-sessions/:id/events` answer (and the SSE payload).
struct RuntimeSessionEvents: Decodable, Sendable {
    var seq: Int
    var state: String
    var driver: String
    var terminalId: String?
    var items: [RuntimeSessionItem]
    var screen: RuntimeSessionScreen?

    private enum CodingKeys: String, CodingKey { case seq, state, driver, terminalId, items, screen }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        seq = ((try? c.decodeIfPresent(Int.self, forKey: .seq)) ?? nil) ?? 0
        state = ((try? c.decodeIfPresent(String.self, forKey: .state)) ?? nil) ?? "idle"
        driver = ((try? c.decodeIfPresent(String.self, forKey: .driver)) ?? nil) ?? "headless"
        terminalId = (try? c.decodeIfPresent(String.self, forKey: .terminalId)) ?? nil
        items = ((try? c.decodeIfPresent([RuntimeSessionItem].self, forKey: .items)) ?? nil) ?? []
        screen = (try? c.decodeIfPresent(RuntimeSessionScreen.self, forKey: .screen)) ?? nil
    }
}
