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
///                                                         (409 `choose_host` lists `hosts`; resend with `via_host_id`)
/// - `GET/POST control/wake-targets`, `DELETE control/wake-targets/:id`, `POST control/wake-targets/:id/wake`
///                                                         devices with no agent (NAS, desk PC) woken through a computer
///
/// Pairing asks in `control/requests` (kind `pairing`, `phone_id`, 6-digit `code`) are answered
/// through the app's existing phone pairing decision (`AndroidPairing.decide`, cloud-api
/// `POST app-phones/:id/pair/decision`, which relays to the runtime's `phones/app/pair/:id/decision`).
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
        /// 409 `choose_host`: the place has computers on more than one network; pick one and resend with `via_host_id`.
        case chooseHost(message: String, hosts: [ControlWakeHost])

        var errorDescription: String? {
            switch self {
            case .notLive: return ControlCopy.notLive
            case .noComputer: return "Your computer isn’t answering. Open Allternit Desktop on it, then try again."
            case .forbidden(let code):
                return code == "ask_required" ? "You need to ask first." : "Your role can’t do this here."
            case .signedOut: return "Sign in to Allternit to use Control."
            case .server(let message): return message
            case .chooseHost(let message, _): return message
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

    // MARK: Wake targets (devices with no agent)

    func wakeTargets() async throws -> [ControlWakeTarget] {
        let reply: ControlWakeTargetList = try await call("control/wake-targets")
        return reply.targets.compactMap(\.value)
    }

    func addWakeTarget(placeId: String, name: String, mac: String) async throws -> ControlWakeTarget {
        try await call("control/wake-targets", method: "POST", body: WakeTargetBody(placeId: placeId, name: name, mac: mac))
    }

    func removeWakeTarget(id: String) async throws {
        let _: ControlOkReply = try await call("control/wake-targets/\(Self.enc(id))", method: "DELETE", body: Empty())
    }

    func wakeTarget(id: String, viaHostId: String? = nil) async throws -> ControlWakeResult {
        try await call("control/wake-targets/\(Self.enc(id))/wake", method: "POST", body: WakeBody(viaHostId: viaHostId))
    }

    // MARK: Transport

    private func call<T: Decodable>(_ path: String) async throws -> T {
        let request = try await client.authorizedRequest(path: path, method: "GET")
        return try decode(try await send(request))
    }

    private func call<T: Decodable, B: Encodable>(_ path: String, method: String, body: B) async throws -> T {
        var request = try await client.authorizedRequest(path: path, method: method)
        if method != "DELETE" {
            request.httpBody = try JSONEncoder().encode(body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let data = try await send(request)
        // DELETE may answer an empty 200; nothing in it is needed.
        if data.isEmpty, let empty = ControlOkReply(ok: true) as? T { return empty }
        return try decode(data)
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
        struct Body: Decodable {
            let error: String?; let message: String?; let detail: String?
            let reason: String?; let hosts: [ACILossy<ControlWakeHost>]?
        }
        let body = try? JSONDecoder().decode(Body.self, from: data)
        // Wake answers (409 / 503 / 404 via_host_not_found) carry their own code and a plain message.
        if let code = body?.error, let text = wakeMessage(code: code, reason: body?.reason, message: body?.message) {
            if code == "choose_host" {
                return .chooseHost(message: text, hosts: (body?.hosts ?? []).compactMap(\.value))
            }
            return .server(text)
        }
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

    /// The plain line for a wake refusal (contract A4), or nil when `code` is not a wake answer.
    /// The server's own message wins; these are the fallbacks for an older runtime that sends none.
    static func wakeMessage(code: String, reason: String?, message: String?) -> String? {
        let fallback: String
        switch code {
        case "choose_host": fallback = "This place has computers on more than one network. Pick the one on the same network as the device."
        case "via_host_unsuitable":
            switch reason {
            case "same_computer": fallback = "A computer can’t wake itself. Pick another computer on its network."
            case "offline": fallback = "That computer is offline, so it can’t send the wake."
            case "other_place": fallback = "That computer is in another place."
            case "no_relay": fallback = "That computer can’t send a wake. Pick one of your paired computers."
            default: fallback = "That computer is on another network."
            }
        case "via_host_not_found": fallback = "That computer isn’t in this place."
        case "no_lan_facts": fallback = "This computer hasn’t reported its network yet. Turn it on once with Allternit running, then it can be woken."
        case "no_wake_host": fallback = "No computer on that network is online to send the wake. Turn on another computer there with Allternit running."
        case "already_on": fallback = "This computer is already on."
        case "host_offline": fallback = "The computer that would send the wake isn’t connected right now. Try again."
        case "wake_failed": fallback = "The wake couldn’t be sent. Try again."
        case "invalid_mac": fallback = "That isn’t a network card address. It looks like aa:bb:cc:dd:ee:ff."
        default: return nil
        }
        if let message, !message.isEmpty { return message }
        return fallback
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

    private struct WakeTargetBody: Encodable {
        let placeId: String
        let name: String
        let mac: String
        enum CodingKeys: String, CodingKey { case name, mac; case placeId = "place_id" }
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

    /// "123 456": the six digits a pairing phone shows, grouped the way the phone shows them.
    static func pairCode(_ raw: String?) -> String? {
        let digits = (raw ?? "").filter(\.isNumber)
        guard digits.count == 6 else { return nil }
        return "\(digits.prefix(3)) \(digits.suffix(3))"
    }

    /// "23 min left", "1 h 5 min left", or "Ending now" for a grant's `ends_at`.
    static func timeLeft(_ iso: String, now: Date = Date()) -> String {
        guard let end = ACIDates.parse(iso) else { return "Time limit set" }
        let mins = Int((end.timeIntervalSince(now) / 60).rounded(.up))
        if mins <= 0 { return "Ending now" }
        if mins < 60 { return "\(mins) min left" }
        let h = mins / 60, m = mins % 60
        return m == 0 ? "\(h) h left" : "\(h) h \(m) min left"
    }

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
    /// Pairing only: the phone waiting, the code it shows (to compare), and its platform.
    let phoneId: String?
    let code: String?
    let platform: String?

    enum CodingKeys: String, CodingKey {
        case kind, id, place, reason, scopes, code, platform
        case computerId = "computer_id", requesterName = "requester_name", requesterRole = "requester_role"
        case durationSecs = "duration_secs", askedAt = "asked_at", phoneId = "phone_id"
    }

    init(kind: String, id: String, computerId: String?, requesterName: String, requesterRole: String?,
         place: String?, reason: String?, durationSecs: Int?, scopes: [String], askedAt: String,
         phoneId: String? = nil, code: String? = nil, platform: String? = nil) {
        self.kind = kind; self.id = id; self.computerId = computerId; self.requesterName = requesterName
        self.requesterRole = requesterRole; self.place = place; self.reason = reason
        self.durationSecs = durationSecs; self.scopes = scopes; self.askedAt = askedAt
        self.phoneId = phoneId; self.code = code; self.platform = platform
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
        phoneId = try? c.decodeIfPresent(String.self, forKey: .phoneId)
        code = try? c.decodeIfPresent(String.self, forKey: .code)
        platform = try? c.decodeIfPresent(String.self, forKey: .platform)
    }

    /// A control ask on a known computer, or a pairing ask with its phone and
    /// a 6-digit code to compare, is answered here. Agent approvals open in Inbox.
    var canAnswerHere: Bool {
        switch kind {
        case "control": return computerId != nil
        case "pairing": return !(phoneId ?? "").isEmpty && ControlCopy.pairCode(code) != nil
        default: return false
        }
    }

    var title: String {
        switch kind {
        case "pairing": return "\(requesterName) wants to pair with your account"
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

/// One computer a choose_host answer offers: `{id, name, subnet}`.
struct ControlWakeHost: Decodable, Sendable, Equatable, Identifiable {
    let id: String
    let name: String
    let subnet: String?

    init(id: String, name: String, subnet: String?) { self.id = id; self.name = name; self.subnet = subnet }

    init(from decoder: Decoder) throws {
        struct Raw: Decodable { let id: String; let name: String?; let subnet: String? }
        let raw = try Raw(from: decoder)
        id = raw.id; name = raw.name ?? "A computer"; subnet = raw.subnet
    }

    var networkLine: String { subnet.map { "Network \($0)" } ?? "Network not reported" }
}

/// A device with no agent (NAS, desk PC) that a computer in its place can wake.
struct ControlWakeTarget: Decodable, Sendable, Equatable, Identifiable {
    let id: String
    let placeId: String
    let name: String
    let mac: String
    enum CodingKeys: String, CodingKey { case id, name, mac; case placeId = "place_id" }
}

struct ControlWakeTargetList: Decodable { let targets: [ACILossy<ControlWakeTarget>] }

struct ControlOkReply: Decodable { let ok: Bool? }

struct ControlWakeResult: Decodable, Sendable, Equatable {
    let sent: Bool
    let viaHostId: String?
    enum CodingKeys: String, CodingKey { case sent; case viaHostId = "via_host_id" }
}
