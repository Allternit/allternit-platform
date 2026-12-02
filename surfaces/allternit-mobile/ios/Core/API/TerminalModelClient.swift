import Foundation

/// A model named by the terminal-model contract (platform #3470): either a
/// "provider/model" string or `{providerID, modelID}`.
struct TerminalModelRef: Decodable, Equatable, Sendable {
    var providerID: String
    var modelID: String

    var label: String { providerID.isEmpty ? modelID : "\(providerID) · \(modelID)" }

    init(providerID: String, modelID: String) {
        self.providerID = providerID
        self.modelID = modelID
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let s = try? c.decode(String.self) {
            let parts = s.split(separator: "/", maxSplits: 1).map(String.init)
            self.init(providerID: parts.count == 2 ? parts[0] : "", modelID: parts.last ?? s)
            return
        }
        let o = try decoder.container(keyedBy: Keys.self)
        let provider = try o.decodeIfPresent(String.self, forKey: .providerID) ?? ""
        let model = try o.decodeIfPresent(String.self, forKey: .modelID) ?? ""
        self.init(providerID: provider, modelID: model)
    }

    private enum Keys: String, CodingKey { case providerID, modelID }
}

/// One `session.model_switch` event, as the `model_switch` stream frame.
struct TerminalModelSwitch: Decodable, Equatable, Sendable {
    enum Status: String, Decodable, Sendable { case pending, confirmed, unsupported, failed }
    enum Origin: String, Decodable, Sendable { case surface, terminal }

    var sessionID: String?
    var switchID: String?
    var from: TerminalModelRef?
    var to: TerminalModelRef?
    var status: Status
    var origin: Origin?
    var error: String?

    /// The frame's fields sit at the top level or under `properties`/`payload`.
    static func decode(frameJSON data: Data) -> TerminalModelSwitch? {
        let decoder = JSONDecoder()
        if let top = try? decoder.decode(TerminalModelSwitch.self, from: data) { return top }
        guard let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        for key in ["properties", "payload", "data"] {
            if let inner = obj[key], let d = try? JSONSerialization.data(withJSONObject: inner),
               let event = try? decoder.decode(TerminalModelSwitch.self, from: d) { return event }
        }
        return nil
    }
}

/// `GET/POST v1/session/:id/terminal/model`.
struct TerminalModelState: Decodable, Equatable, Sendable {
    var attached: Bool?
    var canSwitch: Bool
    var current: TerminalModelRef?
    var pending: TerminalModelSwitch?
}

private struct TerminalModelPick: Encodable {
    let providerID: String
    let modelID: String
}

/// Same base URL and auth as the other `v1/session/...` calls (see `SessionDiffClient`).
final class TerminalModelClient: @unchecked Sendable {
    private let endpointBaseURL: URL

    init(baseURL: URL = AppConfig.gizziCodeBaseURL) {
        self.endpointBaseURL = baseURL
    }

    private func client() async throws -> APIClient {
        try await InstanceConnection.gizziClient(for: endpointBaseURL)
    }

    private static func path(_ id: String) -> String {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
        return "v1/session/\(escaped)/terminal/model"
    }

    func state(sessionID: String) async throws -> TerminalModelState {
        try await client().get(path: Self.path(sessionID))
    }

    func switchModel(sessionID: String, providerID: String, modelID: String) async throws -> TerminalModelState {
        try await client().post(path: Self.path(sessionID), body: TerminalModelPick(providerID: providerID, modelID: modelID))
    }
}

/// What the Code sheet and chip show for a terminal session's brain. Only an
/// explicit pick switches; the chip says "Switching…" until a `confirmed`
/// frame for that switchID arrives.
@MainActor
final class TerminalModelStore: ObservableObject {
    static let shared = TerminalModelStore()

    @Published private(set) var sessionID: String?
    @Published private(set) var canSwitch = false
    /// The state loaded and a terminal is attached; false for a Code session with no terminal.
    @Published private(set) var isTerminal = false
    @Published private(set) var current: TerminalModelRef?
    @Published private(set) var switching = false
    @Published private(set) var error: String?

    private var switchID: String?
    private var loading = false
    private var lastLoad: Date?
    private var timeout: Task<Void, Never>?
    private let client = TerminalModelClient()

    /// Call when the sheet opens (and when the Code session changes).
    func load(sessionID id: String?) async {
        guard let id, !id.hasPrefix("temp-") else { reset(); return }
        if sessionID != id { reset(); sessionID = id }
        // Screen appear, foreground and sheet open can land together: one GET.
        if loading || (lastLoad.map { Date().timeIntervalSince($0) < 1 } ?? false) { return }
        loading = true
        defer { loading = false; lastLoad = Date() }
        if let state = try? await client.state(sessionID: id), sessionID == id { apply(state) }
        else if sessionID == id { isTerminal = false }
    }

    func pick(providerID: String, modelID: String) async {
        guard let id = sessionID, canSwitch else { return }
        error = nil
        switching = true
        do {
            let state = try await client.switchModel(sessionID: id, providerID: providerID, modelID: modelID)
            apply(state)
            if !switching { return }
            if switchID == nil { switchID = state.pending?.switchID }
            armTimeout()
        } catch {
            switching = false
            self.error = "Could not switch the model."
        }
    }

    /// A `model_switch` frame from the sync stream.
    func handle(_ event: TerminalModelSwitch) {
        guard event.sessionID == nil || event.sessionID == sessionID else { return }
        if event.origin == .terminal, event.status == .confirmed || event.status == .pending {
            if let to = event.to { current = to }
            if event.status == .confirmed { finish() }
            return
        }
        if let id = switchID, let eid = event.switchID, id != eid { return }
        switch event.status {
        case .pending:
            switching = true
        case .confirmed:
            if let to = event.to { current = to }
            finish()
        case .unsupported, .failed:
            error = event.error ?? "The terminal could not switch the model."
            finish()
        }
    }

    private func apply(_ state: TerminalModelState) {
        canSwitch = state.canSwitch
        isTerminal = state.attached != false
        if let c = state.current { current = c }
        if let p = state.pending, p.status == .pending {
            switching = true
            switchID = p.switchID
            armTimeout()
        } else if switching {
            finish()
        }
    }

    private func finish() {
        switching = false
        switchID = nil
        timeout?.cancel()
    }

    private func reset() {
        finish()
        sessionID = nil
        canSwitch = false
        isTerminal = false
        current = nil
        error = nil
    }

    /// No frame in 20 s: ask again and show what the state says.
    private func armTimeout() {
        timeout?.cancel()
        timeout = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            guard !Task.isCancelled, let self, self.switching, let id = self.sessionID else { return }
            if let state = try? await self.client.state(sessionID: id) {
                self.finish()
                self.apply(state)
            } else {
                self.finish()
                self.error = "No answer from the terminal."
            }
        }
    }
}
