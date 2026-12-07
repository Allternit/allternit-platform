import Foundation

/// SSH hosts, vault keys and discovery on the user's own computer:
/// allternit-api's `/api/v1/ssh-connections/*`, `/api/v1/ssh-keys/*` and
/// `/api/v1/computers/discover` / `?kind=byo_vps` (platform #3700 B1, #3707 B2).
///
/// Every call goes through `InstanceConnection.runtimeAPIData`, the runtime
/// client the other allternit-api features use: Release relays it to the
/// picked computer (`/runtime-devices/:id/proxy`), DEBUG against a local
/// allternit-api goes direct. Not through `APIClient.get(path:)`: cloud-api
/// serves `/api/v1/computers/*` itself, so `computers/discover` and
/// `computers?kind=byo_vps` would never reach the computer that saved the host.
/// The same routes as web `ssh.ts` (W7) and Android `SshAddApi` (A6).
final class SSHConnectionsClient: @unchecked Sendable {
    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    // MARK: - Connections (Settings › VPS & Servers and the add sheet)

    func listConnections() async throws -> [SSHConnection] {
        try decode(try await json("GET", "ssh-connections"))
    }

    func createConnection(_ request: SSHConnectionCreateRequest) async throws -> SSHConnection {
        try decode(try await json("POST", "ssh-connections", body: try JSONEncoder().encode(request)))
    }

    func deleteConnection(id: String) async throws {
        _ = try await json("DELETE", "ssh-connections/\(Self.escape(id))")
    }

    func testConnection(_ request: SSHConnectionCreateRequest) async throws -> SSHConnectionTestResponse {
        try decode(try await json("POST", "ssh-connections/test", body: try JSONEncoder().encode(request)))
    }

    /// Connect and return the updated row. A 200 whose `status` is not
    /// `connected` (auth_failed, unreachable, host_key_changed) throws its
    /// message: it is never a success (platform #3700 GAP).
    func connect(id: String) async throws -> SSHConnection {
        let data = try await json("POST", "ssh-connections/\(Self.escape(id))/connect", body: Data("{}".utf8))
        let answer = SSHConnectAnswer(json: try? JSONSerialization.jsonObject(with: data) as? [String: Any])
        guard answer.success else { throw SSHRuntimeOff(message: answer.error ?? SSHConnectAnswer.fallback["error"]!) }
        return try decode(data)
    }

    func disconnect(id: String) async throws -> SSHConnection {
        try decode(try await json("POST", "ssh-connections/\(Self.escape(id))/disconnect", body: Data("{}".utf8)))
    }

    // MARK: - Add a computer (Shell IA I6)

    /// `POST /api/v1/ssh-connections` → the saved connection's id. With a
    /// vault key the host signs in with `key_id`; without one it is saved for
    /// password sign-in (the one-time password after auth_failed).
    func saveHost(name: String, parsed: HostParse.Parsed, keyId: String?) async throws -> String {
        var body: [String: Any] = [
            "name": name,
            "host": HostParse.hostForAPI(parsed.host),
            "port": parsed.port,
            "username": parsed.user,
            "auth_type": keyId != nil ? "key" : "password",
        ]
        if let keyId { body["key_id"] = keyId }
        let data = try await json("POST", "ssh-connections", body: try JSONSerialization.data(withJSONObject: body))
        let id = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["id"] as? String
        guard let id, !id.isEmpty else { throw SSHRuntimeOff(message: "Your computer saved nothing for this host. Try again.") }
        return id
    }

    /// `POST /api/v1/ssh-connections/:id/connect`, with `one_time_password`
    /// once after auth_failed. The password is put in this one request body
    /// and nowhere else: never stored, never logged. Never throws: a failed
    /// request is an `error` answer with its reason.
    func connectAnswer(id: String, oneTimePassword: String? = nil) async -> SSHConnectAnswer {
        do {
            var payload: [String: Any] = [:]
            if let oneTimePassword { payload["one_time_password"] = oneTimePassword }
            let data = try await json("POST", "ssh-connections/\(Self.escape(id))/connect",
                                      body: try JSONSerialization.data(withJSONObject: payload))
            return SSHConnectAnswer(json: try? JSONSerialization.jsonObject(with: data) as? [String: Any])
        } catch {
            return .failed(Self.off(error).message)
        }
    }

    /// `POST /api/v1/ssh-connections/:id/trust-host-key {fingerprint}`: pins the
    /// new host key, only if it is exactly the one the runtime saw on the last
    /// host_key_changed attempt, then connects. 200 = the normal connect answer;
    /// 409 (fingerprint_mismatch, host_key_not_seen, host_changed_since) =
    /// `.refused` with the seen / given / trusted fingerprints. Never throws.
    func trustHostKey(id: String, fingerprint: String) async -> SSHTrustResult {
        do {
            var request = try await client.authorizedRequest(path: "ssh-connections/\(Self.escape(id))/trust-host-key", method: "POST")
            request.httpBody = try JSONSerialization.data(withJSONObject: ["fingerprint": fingerprint])
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            guard let http = response as? HTTPURLResponse else { return .failed(APIError.invalidResponse.localizedDescription) }
            let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            if (200...299).contains(http.statusCode) { return .answer(SSHConnectAnswer(json: object)) }
            if http.statusCode == 409 {
                let parsed = APIErrorBody.parse(data)
                let fallback = "The key changed again, so Allternit did not trust it. Try again."
                return .refused(message: parsed.message.flatMap { $0.isEmpty ? nil : $0 } ?? fallback,
                                seen: object?["seen_fingerprint"] as? String,
                                given: object?["given_fingerprint"] as? String,
                                trusted: object?["trusted_fingerprint"] as? String)
            }
            let parsed = APIErrorBody.parse(data)
            return .failed(Self.runtimeFailure(status: http.statusCode, code: parsed.code, message: parsed.message).message)
        } catch {
            return .failed(Self.off(error).message)
        }
    }

    /// `GET /api/v1/ssh-keys`: the vault keys on that computer.
    func vaultKeys() async throws -> [SSHVaultKey] {
        let rows = Self.list(try await json("GET", "ssh-keys"), under: ["keys", "items"])
        return rows.compactMap { row in
            guard let id = row["id"] as? String else { return nil }
            return SSHVaultKey(id: id, name: (row["name"] as? String) ?? "Key")
        }
    }

    /// `POST /api/v1/ssh-keys/generate`: a new ed25519 vault key. The private
    /// key in the answer is never read.
    func createVaultKey() async throws -> SSHVaultKey? {
        let body = try JSONSerialization.data(withJSONObject: ["name": "allternit-ed25519", "type": "ed25519"])
        let row = (try? JSONSerialization.jsonObject(with: try await json("POST", "ssh-keys/generate", body: body))) as? [String: Any]
        guard let id = row?["id"] as? String else { return nil }
        return SSHVaultKey(id: id, name: (row?["name"] as? String) ?? "allternit-ed25519")
    }

    /// `GET /api/v1/ssh-keys/:id` → its public key (Copy public key).
    func publicKey(id: String) async throws -> String {
        let row = (try? JSONSerialization.jsonObject(with: try await json("GET", "ssh-keys/\(Self.escape(id))"))) as? [String: Any]
        let key = (row?["public_key"] as? String) ?? (row?["publicKey"] as? String) ?? ""
        return key.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// `GET /api/v1/computers/discover` (mDNS on that computer's network, about 2 s).
    func discover() async throws -> [SSHFoundComputer] {
        Self.list(try await json("GET", "computers/discover"), under: ["computers"]).compactMap { row in
            guard let host = row["host"] as? String else { return nil }
            return SSHFoundComputer(name: (row["name"] as? String) ?? host, host: host,
                                    port: Self.int(row["port"]) ?? HostParse.defaultPort,
                                    address: (row["addresses"] as? [Any])?.first as? String)
        }
    }

    /// `GET /api/v1/ssh-connections/config-hosts` (~/.ssh/config on that
    /// computer; never key contents).
    func configHosts() async throws -> SSHConfigHosts {
        let data = try await json("GET", "ssh-connections/config-hosts")
        let found = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["found"] as? Bool ?? false
        let hosts = Self.list(data, under: ["hosts"]).compactMap { row -> SSHConfigHost? in
            guard let alias = row["alias"] as? String, let hostname = row["hostname"] as? String else { return nil }
            return SSHConfigHost(alias: alias, hostname: hostname, user: row["user"] as? String,
                                 port: Self.int(row["port"]) ?? HostParse.defaultPort)
        }
        return SSHConfigHosts(found: found, hosts: hosts)
    }

    /// The computer's saved SSH servers (decision O5): `GET
    /// /api/v1/computers?kind=byo_vps`, provider `ssh` only. No computer, a
    /// 404 or any failure = empty: the console shows its cloud list as before.
    func savedServers() async -> [SSHSavedServer] {
        guard let data = try? await json("GET", "computers?kind=byo_vps") else { return [] }
        return Self.list(data, under: ["computers"]).compactMap(SSHSavedServer.init(row:))
    }

    // MARK: - Transport

    /// One runtime call: the body on 2xx, else `SSHRuntimeOff` in words.
    private func json(_ method: String, _ path: String, body: Data? = nil) async throws -> Data {
        var request = try await client.authorizedRequest(path: path, method: method)
        request.httpBody = body
        let answer: (Data, URLResponse)
        do {
            answer = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        } catch {
            throw Self.off(error)
        }
        let (data, response) = answer
        guard let http = response as? HTTPURLResponse else { throw SSHRuntimeOff(message: APIError.invalidResponse.localizedDescription) }
        guard (200...299).contains(http.statusCode) else {
            let parsed = APIErrorBody.parse(data)
            throw Self.runtimeFailure(status: http.statusCode, code: parsed.code, message: parsed.message)
        }
        return data
    }

    private func decode<T: Decodable>(_ data: Data) throws -> T {
        do { return try JSONDecoder().decode(T.self, from: data) } catch { throw APIError.decoding(error) }
    }

    // MARK: - Pure helpers (tested)

    static let localRuntimeOnlyCopy = "Only the Allternit app on your own computer can read its SSH config or scan its network."
    static let olderRuntimeCopy = "The Allternit app on your computer does not have this yet. Update it, then open this again."
    static let noComputerCopy = "Connect a computer first. Allternit Desktop on your computer saves and dials SSH hosts."
    static let signInCopy = "Sign in to Allternit to use this."

    /// A non-2xx runtime answer in words (W7 `localRuntimeFailure`, A6
    /// `runtimeFailure`). 404/405/501 (the B2 gate `local_runtime_only`, or a
    /// runtime without the route) and 401/403 turn a tile off: no retry.
    static func runtimeFailure(status: Int, code: String?, message: String?) -> SSHRuntimeOff {
        let words = message.flatMap { m -> String? in
            let t = m.trimmingCharacters(in: .whitespacesAndNewlines)
            return t.isEmpty || t.range(of: "^[a-z0-9_]+$", options: .regularExpression) != nil ? nil : t
        }
        switch status {
        case 404, 405, 501:
            return SSHRuntimeOff(message: code == "local_runtime_only" ? (words ?? localRuntimeOnlyCopy) : olderRuntimeCopy, turnedOff: true)
        case 401, 403:
            return SSHRuntimeOff(message: signInCopy, turnedOff: true)
        case 503:
            return SSHRuntimeOff(message: words ?? "Your computer could not do that right now.")
        default:
            return SSHRuntimeOff(message: words ?? "Your computer refused that (HTTP \(status)).")
        }
    }

    /// A thrown error as an `SSHRuntimeOff`: no computer turns tiles off.
    static func off(_ error: Error) -> SSHRuntimeOff {
        if let off = error as? SSHRuntimeOff { return off }
        if let relay = error as? RuntimeRelayError, relay == .noComputer {
            return SSHRuntimeOff(message: noComputerCopy, turnedOff: true)
        }
        return SSHRuntimeOff(message: (error as? LocalizedError)?.errorDescription ?? error.localizedDescription)
    }

    /// The rows of a list answer: a bare array, or an array under one of `keys`.
    static func list(_ data: Data, under keys: [String]) -> [[String: Any]] {
        let object = try? JSONSerialization.jsonObject(with: data)
        if let rows = object as? [[String: Any]] { return rows }
        guard let dict = object as? [String: Any] else { return [] }
        for key in keys { if let rows = dict[key] as? [[String: Any]] { return rows } }
        return []
    }

    private static func int(_ value: Any?) -> Int? {
        if let n = value as? Int { return n }
        if let n = value as? Double { return Int(n) }
        if let s = value as? String { return Int(s) }
        return nil
    }

    private static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
    }
}

// MARK: - Models

/// Why a runtime read or write did not happen, in plain words.
/// `turnedOff`: the tile it backs is disabled with this reason, no retry
/// (a 404/401, or no computer); otherwise the user can try again.
struct SSHRuntimeOff: Error, LocalizedError, Equatable, Sendable {
    let message: String
    var turnedOff: Bool = false
    var errorDescription: String? { message }
}

/// The connect answer (W7 `SSHConnectResult`, A6 `SshConnectResult`).
/// The result of Trust new key.
enum SSHTrustResult: Equatable, Sendable {
    case answer(SSHConnectAnswer)
    case refused(message: String, seen: String?, given: String?, trusted: String?)
    case failed(String)
}

struct SSHConnectAnswer: Equatable, Sendable {
    /// connected, auth_failed, unreachable, host_key_changed or error.
    let status: String
    let success: Bool
    /// Set whenever `success` is false: the runtime's message, else a plain fallback.
    let error: String?
    let message: String?
    /// The host key seen on this attempt.
    let fingerprint: String?
    /// host_key_changed: the key Allternit trusted before.
    let expectedFingerprint: String?
    /// The one-time password sign-in added the vault key to authorized_keys.
    let keyInstalled: Bool

    static let fallback: [String: String] = [
        "auth_failed": "The server refused the sign-in.",
        "unreachable": "The host did not answer.",
        "host_key_changed": "The host key is not the one seen last time, so Allternit did not sign in.",
        "error": "The server did not connect.",
    ]

    /// A 200 answer as a result. A 200 whose status is auth_failed,
    /// unreachable or host_key_changed is NOT success, and neither is an
    /// unknown status or `success: false`.
    init(json o: [String: Any]?) {
        let raw = o?["status"] as? String
        let known: Set<String> = ["connected", "auth_failed", "unreachable", "host_key_changed"]
        let outcome = raw.flatMap { known.contains($0) ? $0 : nil } ?? "error"
        let ok = outcome == "connected" && (o?["success"] as? Bool) != false
        let text = (o?["message"] as? String).flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 }
        let status = ok ? "connected" : (outcome == "connected" ? "error" : outcome)
        self.status = status
        self.success = ok
        self.message = text
        self.error = ok ? nil : (text ?? (o?["error_message"] as? String) ?? Self.fallback[status])
        self.fingerprint = o?["fingerprint"] as? String
        self.expectedFingerprint = o?["expected_fingerprint"] as? String
        self.keyInstalled = (o?["key_installed"] as? Bool) == true
    }

    private init(failed message: String) {
        status = "error"; success = false; error = message; self.message = nil
        fingerprint = nil; expectedFingerprint = nil; keyInstalled = false
    }

    /// A request that did not get a connect answer at all.
    static func failed(_ message: String) -> SSHConnectAnswer { SSHConnectAnswer(failed: message) }
}

struct SSHVaultKey: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
}

struct SSHFoundComputer: Identifiable, Equatable, Sendable {
    let name: String
    let host: String
    let port: Int
    let address: String?
    var id: String { "\(host):\(port)" }
}

struct SSHConfigHost: Identifiable, Equatable, Sendable {
    let alias: String
    let hostname: String
    let user: String?
    let port: Int
    var id: String { alias }
}

struct SSHConfigHosts: Equatable, Sendable {
    let found: Bool
    let hosts: [SSHConfigHost]
}

/// A runtime `computers` row for a host saved over SSH (kind byo_vps,
/// provider ssh; `native_id` = the ssh connection id).
struct SSHSavedServer: Equatable, Sendable {
    let id: String
    let name: String
    let host: String?
    let status: String
    let os: String?
    let region: String?
    let nativeId: String?

    /// Nil for any row that is not a live saved SSH server.
    init?(row o: [String: Any]) {
        guard o["kind"] as? String == "byo_vps", o["provider"] as? String == "ssh",
              o["status"] as? String != "deleted", let id = o["id"] as? String, !id.isEmpty else { return nil }
        self.id = id
        host = (o["host"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        name = (o["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? host ?? "Your server"
        status = (o["status"] as? String) ?? ""
        os = (o["os"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        region = o["region"] as? String
        nativeId = (o["native_id"] as? String).flatMap { $0.isEmpty || $0 == id ? nil : $0 }
    }
}
