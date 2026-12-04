import Foundation

/// The Agents wall's calls (PLAN section 5), all under `/api/v1/computer-agents`
/// on the user's own allternit-api, through `InstanceConnection` like
/// `ACIAgentClient` (Release goes through the runtime relay, a DEBUG build on a
/// local allternit-api goes direct).
///
/// - `GET  /computer-agents?status=&session_id=&bot_id=&computer_id=` → `{agents, breaker, counts}`
/// - `GET  /computer-agents/events` (SSE, `{type, ts, data}`)
/// - `GET  /computer-agents/:run_id/frame?w=` → PNG; `/steps` → history steps
/// - `POST /computer-agents/:run_id/stop`, `/computer-agents/stop-all {reason}`
/// - `GET  /computer-agents/breaker`, `POST /computer-agents/breaker/resume`
///
/// The OpenAPI file on feat/computer-agents-registry defines list, events, frame,
/// steps, end and ws-token; stop, stop-all and the breaker routes follow PLAN
/// section 5 until their branch lands.
final class ComputerAgentsClient: @unchecked Sendable {
    static let shared = ComputerAgentsClient()

    private let client: APIClient
    private let baseURL: URL

    init(client: APIClient = .shared, baseURL: URL = AppConfig.aciBaseURL) {
        self.client = client
        self.baseURL = baseURL
    }

    static let decoder: JSONDecoder = {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }()

    private var root: URL {
        ["v1", "computer-agents"].reduce(baseURL.deletingLastPathComponent()) { $0.appendingPathComponent($1) }
    }

    private func url(_ parts: String..., query: [URLQueryItem] = []) -> URL {
        var u = parts.reduce(root) { $0.appendingPathComponent($1) }
        if !query.isEmpty, var c = URLComponents(url: u, resolvingAgainstBaseURL: false) {
            c.queryItems = query
            u = c.url ?? u
        }
        return u
    }

    // MARK: Reads

    func list(_ filter: ComputerAgentFilter = ComputerAgentFilter()) async throws -> ComputerAgentList {
        var q = [URLQueryItem(name: "status", value: filter.scope.rawValue)]
        if let v = filter.sessionId, !v.isEmpty { q.append(URLQueryItem(name: "session_id", value: v)) }
        if let v = filter.botId, !v.isEmpty { q.append(URLQueryItem(name: "bot_id", value: v)) }
        if let v = filter.computerId, !v.isEmpty { q.append(URLQueryItem(name: "computer_id", value: v)) }
        let data = try await send(url(query: q), method: "GET")
        return try Self.decoder.decode(ComputerAgentList.self, from: data)
    }

    func steps(runId: String) async throws -> ComputerAgentSteps {
        let data = try await send(url(runId, "steps"), method: "GET")
        return try Self.decoder.decode(ComputerAgentSteps.self, from: data)
    }

    /// Where the newest redacted frame of a run lives. It needs the same auth
    /// as every call here, so load it with `frame(runId:width:)`.
    func frameURL(runId: String, width: Int = 480) -> URL {
        url(runId, "frame", query: [URLQueryItem(name: "w", value: String(width))])
    }

    /// The run's newest frame (PNG), or nil before its first snapshot (404 `no_frame`).
    func frame(runId: String, width: Int = 480) async throws -> Data? {
        do {
            return try await send(frameURL(runId: runId, width: width), method: "GET", accept: "image/png")
        } catch APIError.httpError(let status, _) where status == 404 {
            return nil
        }
    }

    func breaker() async throws -> ComputerBreaker {
        let data = try await send(url("breaker"), method: "GET")
        return try Self.decoder.decode(ComputerBreaker.self, from: data)
    }

    // MARK: Writes (owner session; the server decides)

    func stop(runId: String) async throws -> ComputerAgentStopResult {
        let data = try await send(url(runId, "stop"), method: "POST", body: Data("{}".utf8))
        return try Self.decoder.decode(ComputerAgentStopResult.self, from: data)
    }

    func stopAll(reason: String = "Stopped from iPhone") async throws -> ComputerStopAllResult {
        let body = try JSONSerialization.data(withJSONObject: ["reason": reason])
        let data = try await send(url("stop-all"), method: "POST", body: body)
        return try Self.decoder.decode(ComputerStopAllResult.self, from: data)
    }

    /// Lets agents act again. The server only accepts the person's own session.
    func resumeBreaker(computerId: String? = nil, runId: String? = nil) async throws {
        var body: [String: String] = [:]
        if let computerId { body["computer_id"] = computerId }
        if let runId { body["run_id"] = runId }
        _ = try await send(url("breaker", "resume"), method: "POST",
                           body: try JSONSerialization.data(withJSONObject: body))
    }

    // MARK: Events

    /// Owner-wide events: SSE `/computer-agents/events`. Finishes when the
    /// connection ends or the consumer is cancelled; reconnecting is the
    /// caller's job (`ComputerAgentsStore` does it). Unreadable frames and
    /// keep-alives are skipped.
    func events() -> AsyncThrowingStream<ComputerAgentEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    var request = try await client.authorizedRequest(url: url("events"))
                    request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                    request.timeoutInterval = 600
                    let (bytes, response) = try await InstanceConnection.runtimeAPIBytes(for: request, session: client.session)
                    try client.validate(response)
                    for try await line in bytes.lines {
                        try Task.checkCancellation()
                        guard line.hasPrefix("data:") else { continue }
                        let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
                        guard let data = payload.data(using: .utf8),
                              let event = ComputerAgentEvent(json: data) else { continue }
                        continuation.yield(event)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    // MARK: Plumbing

    private func send(_ url: URL, method: String, body: Data? = nil, accept: String = "application/json") async throws -> Data {
        var request = try await client.authorizedRequest(url: url, method: method)
        request.timeoutInterval = 20
        request.setValue(accept, forHTTPHeaderField: "Accept")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        return data
    }
}
