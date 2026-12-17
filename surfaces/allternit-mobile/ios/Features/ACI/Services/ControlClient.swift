import Foundation

/// The Control contract (platform #3912, `cmd/allternit-api/openapi/app-v1.yaml`,
/// dev doc `surfaces/docs/dev/control-contract.mdx`). Every route is
/// `x-base: api`, so it goes through the shared `APIClient` (Bearer auth and
/// runtime routing like the team routes), never the cloud host.
///
/// - `GET  control/overview`                               places, 48 health buckets, needs_attention
/// - `GET  control/requests`                               control asks, pairing asks, agent approvals
/// - `GET  control/tools`                                  connectors, MCP, secrets (names), SSH hosts, extension
/// - `POST computers/:id/control/request`                  Ask (reason, duration_secs, scopes, shared)
/// - `POST computers/:id/control/handoffs/:hid/accept`     Allow (creates a grant with `ends_at`)
/// - `POST computers/:id/control/handoffs/:hid/decline`    Decline
/// - `POST computers/:id/control/grants/:gid/stop`         Stop a grant
/// - `GET  computers/:id/session`                          lease, grant, viewers, agent version, os, uptime
/// - `POST computers/:id/wake`                             Wake on LAN through a computer in the same place
///
/// While the backend handlers are not deployed (the contract names them
/// "planned"), a route answers 404/405/501. That is `Failure.notLive`, which
/// every screen shows as a plain "on its way" line with Try again.
struct ControlClient: Sendable {
    static let shared = ControlClient()

    enum Failure: LocalizedError, Equatable {
        /// 404 / 405 / 501: Control is not on this account's server yet.
        case notLive
        /// No computer answers for the account (503 / 409 / 428, or no reply at all).
        case noComputer
        /// 403 `ask_required` or `forbidden`.
        case forbidden(String)
        case signedOut
        case server(String)

        var errorDescription: String? {
            switch self {
            case .notLive: return ControlCopy.notLive
            case .noComputer: return "Your computer isn’t answering. Open Allternit Desktop on it, then try again."
            case .forbidden(let code):
                return code == "ask_required" ? "You need to ask first." : "Your role can’t do this here."
            case .signedOut: return "Sign in to Allternit to use Control."
            case .server(let message): return message
            }
        }
    }

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    // MARK: Reads

    func overview() async throws -> ControlOverview {
        try await call("control/overview")
    }

    func requests() async throws -> [ControlRequestItem] {
        let reply: ControlRequestList = try await call("control/requests")
        return reply.requests.compactMap(\.value)
    }

    func tools() async throws -> [ControlTool] {
        let reply: ControlToolList = try await call("control/tools")
        return reply.tools.compactMap(\.value)
    }

    func session(computerId: String) async throws -> ComputerSession {
        try await call("computers/\(Self.enc(computerId))/session")
    }

    // MARK: Writes

    /// Ask to control a computer. `duration` is one of 900, 1800, 3600, 7200 seconds.
    func ask(computerId: String, reason: String, duration: ControlDuration,
             scopes: Set<ControlScope>, shared: Bool) async throws -> ControlHandoff {
        let body = AskBody(reason: reason, durationSecs: duration.rawValue,
                           scopes: ControlScope.allCases.filter(scopes.contains).map(\.rawValue), shared: shared)
        return try await call("computers/\(Self.enc(computerId))/control/request", method: "POST", body: body)
    }

    func accept(computerId: String, handoffId: String) async throws -> ControlHandoffResult {
        try await call("computers/\(Self.enc(computerId))/control/handoffs/\(Self.enc(handoffId))/accept", method: "POST", body: Empty())
    }

    func decline(computerId: String, handoffId: String) async throws -> ControlHandoffResult {
        try await call("computers/\(Self.enc(computerId))/control/handoffs/\(Self.enc(handoffId))/decline", method: "POST", body: Empty())
    }

    func stop(computerId: String, grantId: String) async throws -> ControlGrant {
        try await call("computers/\(Self.enc(computerId))/control/grants/\(Self.enc(grantId))/stop", method: "POST", body: Empty())
    }

    func wake(computerId: String, viaHostId: String? = nil) async throws -> ControlWakeResult {
        try await call("computers/\(Self.enc(computerId))/wake", method: "POST", body: WakeBody(viaHostId: viaHostId))
    }

    // MARK: Transport

    private func call<T: Decodable>(_ path: String) async throws -> T {
        let request = try await client.authorizedRequest(path: path, method: "GET")
        return try decode(try await send(request))
    }

    private func call<T: Decodable, B: Encodable>(_ path: String, method: String, body: B) async throws -> T {
        var request = try await client.authorizedRequest(path: path, method: method)
        request.httpBody = try JSONEncoder().encode(body)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        return try decode(try await send(request))
    }

    private func decode<T: Decodable>(_ data: Data) throws -> T {
        do { return try JSONDecoder().decode(T.self, from: data) }
        catch { throw Failure.server("The answer couldn’t be read. Try again.") }
    }

    private func send(_ request: URLRequest) async throws -> Data {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await client.send(request)
        } catch let error as APIError {
            if case .httpError(let status, let message) = error { throw Self.failure(status: status, data: Data(), message: message) }
            throw Failure.noComputer
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw Failure.noComputer
        }
        guard let http = response as? HTTPURLResponse else { throw Failure.server("Couldn’t load this. Try again.") }
        guard (200...299).contains(http.statusCode) else { throw Self.failure(status: http.statusCode, data: data, message: nil) }
        return data
    }

    /// One status + body as the failure every Control screen shows.
    static func failure(status: Int, data: Data, message: String?) -> Failure {
        struct Body: Decodable { let error: String?; let message: String?; let detail: String? }
        let body = try? JSONDecoder().decode(Body.self, from: data)
        switch status {
        case 404, 405, 501: return .notLive
        case 401: return .signedOut
        case 403:
            let code = body?.error ?? "forbidden"
            return .forbidden(code == "ask_required" ? code : "forbidden")
        case 409, 428, 503: return .noComputer
        default:
            if let text = body?.message ?? body?.detail ?? message, !text.isEmpty { return .server(text) }
            return .server((502...504).contains(status) ? "Your computer isn’t answering." : "Couldn’t load this. Try again.")
        }
    }

    private static func enc(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))) ?? value
    }

    private struct Empty: Encodable {}

    private struct AskBody: Encodable {
        let reason: String
        let durationSecs: Int
        let scopes: [String]
        let shared: Bool
        enum CodingKeys: String, CodingKey { case reason, scopes, shared; case durationSecs = "duration_secs" }
    }

    private struct WakeBody: Encodable {
        let viaHostId: String?
        enum CodingKeys: String, CodingKey { case viaHostId = "via_host_id" }
        func encode(to encoder: Encoder) throws {
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encodeIfPresent(viaHostId, forKey: .viaHostId)
        }
    }
}

/// Words every Control surface shares.
enum ControlCopy {
    static let notLive = "Control is on its way to your account. Your computers keep working as they do now."
    static let webControlURL = URL(string: "https://ai.allternit.com/?view=control")!
    /// The four lines of an ask, as the lock-screen card shows them.
    static func scopesLine(_ scopes: [String], shared: Bool = false) -> String {
        var parts: [String] = []
        for s in scopes {
            switch s {
            case "input": parts.append("Mouse, keyboard")
            case "terminal": parts.append("Terminal")
            case "files": parts.append("Files")
            default: break
            }
        }
        if shared { parts.append("Shared control") }
        return parts.isEmpty ? "View only" : parts.joined(separator: ", ")
    }
    static let cannotLine = "Passwords, Messages, payments"

    static func durationLine(_ secs: Int?) -> String {
        guard let secs, secs > 0 else { return "Until you stop it" }
        if secs % 3600 == 0 { return secs == 3600 ? "1 hour" : "\(secs / 3600) hours" }
        return "\(secs / 60) minutes"
    }
}

// MARK: - Wire shapes (snake_case, as the contract writes them)

enum ControlScope: String, CaseIterable, Sendable, Identifiable {
    case input, terminal, files
    var id: String { rawValue }
    var label: String {
        switch self {
        case .input: return "Mouse & keyboard"
        case .terminal: return "Terminal"
        case .files: return "Files"
        }
    }
    var icon: String {
        switch self {
        case .input: return "cursorarrow.click"
        case .terminal: return "terminal"
        case .files: return "folder"
        }
    }
}

enum ControlDuration: Int, CaseIterable, Sendable, Identifiable {
    case m15 = 900, m30 = 1800, h1 = 3600, h2 = 7200
    var id: Int { rawValue }
    var label: String {
        switch self {
        case .m15: return "15m"
        case .m30: return "30m"
        case .h1: return "1h"
        case .h2: return "2h"
        }
    }
}

struct ControlPlace: Decodable, Sendable, Identifiable, Equatable {
    let id: String
    let name: String
    let counts: [String: Int]

    /// "2 computers · 3 bots", in the contract's kind order.
    var countsLine: String {
        let order: [(String, String, String)] = [("computer", "computer", "computers"), ("bot", "bot", "bots"),
                                                 ("agent_run", "run", "runs"), ("person", "person", "people"),
                                                 ("sub", "sub", "subs"), ("phone", "phone", "phones"), ("tool", "tool", "tools")]
        let parts = order.compactMap { key, one, many -> String? in
            guard let n = counts[key], n > 0 else { return nil }
            return "\(n) \(n == 1 ? one : many)"
        }
        return parts.isEmpty ? "Nothing here yet" : parts.prefix(3).joined(separator: " · ")
    }
}

struct ControlAttention: Decodable, Sendable, Identifiable, Equatable {
    let kind: String
    let ref: String
    let title: String
    let detail: String
    let action: String
    var id: String { "\(kind):\(ref)" }
}

struct ControlOverview: Decodable, Sendable, Equatable {
    let places: [ControlPlace]
    let health: [Double]
    let needsAttention: [ControlAttention]

    enum CodingKeys: String, CodingKey { case places, health; case needsAttention = "needs_attention" }

    init(places: [ControlPlace], health: [Double], needsAttention: [ControlAttention]) {
        self.places = places; self.health = health; self.needsAttention = needsAttention
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        places = ((try? c.decode([ACILossy<ControlPlace>].self, forKey: .places)) ?? []).compactMap(\.value)
        health = (try? c.decode([Double].self, forKey: .health)) ?? []
        needsAttention = ((try? c.decode([ACILossy<ControlAttention>].self, forKey: .needsAttention)) ?? []).compactMap(\.value)
    }

    /// Total of one kind across places ("computer", "bot", …).
    func total(_ kind: String) -> Int { places.reduce(0) { $0 + ($1.counts[kind] ?? 0) } }
}

struct ControlRequestItem: Decodable, Sendable, Identifiable, Equatable {
    let kind: String            // control | pairing | agent_approval
    let id: String
    let computerId: String?
    let requesterName: String
    let requesterRole: String?
    let place: String?
    let reason: String?
    let durationSecs: Int?
    let scopes: [String]
    let askedAt: String

    enum CodingKeys: String, CodingKey {
        case kind, id, place, reason, scopes
        case computerId = "computer_id", requesterName = "requester_name", requesterRole = "requester_role"
        case durationSecs = "duration_secs", askedAt = "asked_at"
    }

    init(kind: String, id: String, computerId: String?, requesterName: String, requesterRole: String?,
         place: String?, reason: String?, durationSecs: Int?, scopes: [String], askedAt: String) {
        self.kind = kind; self.id = id; self.computerId = computerId; self.requesterName = requesterName
        self.requesterRole = requesterRole; self.place = place; self.reason = reason
        self.durationSecs = durationSecs; self.scopes = scopes; self.askedAt = askedAt
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        id = try c.decode(String.self, forKey: .id)
        computerId = try c.decodeIfPresent(String.self, forKey: .computerId)
        requesterName = (try c.decodeIfPresent(String.self, forKey: .requesterName)) ?? "Someone"
        requesterRole = try c.decodeIfPresent(String.self, forKey: .requesterRole)
        place = try c.decodeIfPresent(String.self, forKey: .place)
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        durationSecs = try c.decodeIfPresent(Int.self, forKey: .durationSecs)
        scopes = (try? c.decode([String].self, forKey: .scopes)) ?? []
        askedAt = (try c.decodeIfPresent(String.self, forKey: .askedAt)) ?? ""
    }

    /// Only a control ask on a known computer can be answered here; pairing
    /// asks and agent approvals open in their own places.
    var canAnswerHere: Bool { kind == "control" && computerId != nil }

    var title: String {
        switch kind {
        case "pairing": return "\(requesterName) wants to pair a computer"
        case "agent_approval": return "\(requesterName) needs an approval"
        default: return "\(requesterName) asks to control \(place ?? "a computer")"
        }
    }
}

struct ControlRequestList: Decodable { let requests: [ACILossy<ControlRequestItem>] }

struct ControlTool: Decodable, Sendable, Identifiable, Equatable {
    let kind: String            // connector | mcp | secret | ssh_host | extension
    let name: String
    let status: String
    let usedBy: [String]
    let lastUsedAt: String?

    enum CodingKeys: String, CodingKey { case kind, name, status; case usedBy = "used_by", lastUsedAt = "last_used_at" }

    init(kind: String, name: String, status: String, usedBy: [String], lastUsedAt: String?) {
        self.kind = kind; self.name = name; self.status = status; self.usedBy = usedBy; self.lastUsedAt = lastUsedAt
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        name = try c.decode(String.self, forKey: .name)
        status = (try c.decodeIfPresent(String.self, forKey: .status)) ?? ""
        usedBy = (try? c.decode([String].self, forKey: .usedBy)) ?? []
        lastUsedAt = try c.decodeIfPresent(String.self, forKey: .lastUsedAt)
    }

    var id: String { "\(kind):\(name)" }

    struct Group: Identifiable, Sendable {
        let kind: String
        let title: String
        var id: String { kind }
    }

    static let groups: [Group] = [
        Group(kind: "connector", title: "Connectors"), Group(kind: "mcp", title: "MCP servers"),
        Group(kind: "secret", title: "Keys and secrets"), Group(kind: "ssh_host", title: "SSH hosts"),
        Group(kind: "extension", title: "Browser extension"),
    ]
}

struct ControlToolList: Decodable { let tools: [ACILossy<ControlTool>] }

struct ControlHandoff: Decodable, Sendable, Equatable {
    let id: String
    let computerId: String
    let reason: String?
    let durationSecs: Int?
    let expiresAt: String?
    enum CodingKeys: String, CodingKey { case id, reason; case computerId = "computer_id", durationSecs = "duration_secs", expiresAt = "expires_at" }
}

struct ControlGrant: Decodable, Sendable, Equatable {
    let id: String
    let computerId: String
    let granteeKind: String
    let granteeLabel: String?
    let reason: String
    let scopes: [String]
    let shared: Bool
    let endsAt: String
    enum CodingKeys: String, CodingKey {
        case id, reason, scopes, shared
        case computerId = "computer_id", granteeKind = "grantee_kind", granteeLabel = "grantee_label", endsAt = "ends_at"
    }
}

struct ControlHolder: Decodable, Sendable, Equatable {
    let kind: String
    let id: String
    let label: String?
}

struct ControlLease: Decodable, Sendable, Equatable {
    let holder: ControlHolder
    let expiresAt: String
    enum CodingKeys: String, CodingKey { case holder; case expiresAt = "expires_at" }
}

struct ControlHandoffResult: Decodable, Sendable, Equatable {
    let handoff: ControlHandoff?
    let grant: ControlGrant?
}

struct ControlViewer: Decodable, Sendable, Equatable, Identifiable {
    let id: String
    let label: String
    let kind: String?
    init(from decoder: Decoder) throws {
        struct Raw: Decodable { let id: String?; let label: String?; let kind: String? }
        let raw = try Raw(from: decoder)
        id = raw.id ?? UUID().uuidString
        label = raw.label ?? "Someone"
        kind = raw.kind
    }
}

struct ComputerSession: Decodable, Sendable, Equatable {
    let lease: ControlLease?
    let grant: ControlGrant?
    let viewers: [ControlViewer]
    let agentVersion: String?
    let os: String?
    let uptimeSecs: Int?
    let resolution: String?

    enum CodingKeys: String, CodingKey {
        case lease, grant, viewers, os, resolution
        case agentVersion = "agent_version", uptimeSecs = "uptime_secs"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        lease = try? c.decodeIfPresent(ControlLease.self, forKey: .lease)
        grant = try? c.decodeIfPresent(ControlGrant.self, forKey: .grant)
        viewers = ((try? c.decode([ACILossy<ControlViewer>].self, forKey: .viewers)) ?? []).compactMap(\.value)
        agentVersion = try? c.decodeIfPresent(String.self, forKey: .agentVersion)
        os = try? c.decodeIfPresent(String.self, forKey: .os)
        uptimeSecs = try? c.decodeIfPresent(Int.self, forKey: .uptimeSecs)
        resolution = try? c.decodeIfPresent(String.self, forKey: .resolution)
    }
}

struct ControlWakeResult: Decodable, Sendable, Equatable {
    let sent: Bool
    let viaHostId: String?
    enum CodingKeys: String, CodingKey { case sent; case viaHostId = "via_host_id" }
}
