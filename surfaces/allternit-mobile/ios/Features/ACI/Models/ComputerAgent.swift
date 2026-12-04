import Foundation

/// The Agents wall's wire types (PLAN section 5; the OpenAPI schemas
/// `ComputerAgent`, `ComputerAgentList`, `ComputerAgentEvent`,
/// `ComputerHistoryStep` in cmd/allternit-api/openapi/app-v1.yaml, branch
/// feat/computer-agents-registry). The wire is snake_case; `ComputerAgentsClient`
/// decodes with `.convertFromSnakeCase`, so properties here are plain camelCase.
/// Enums keep an `.unknown` case so a value added later never fails a whole list.

enum ComputerAgentStatus: String, Codable, Sendable, Equatable {
    case working, needsYou = "needs_you", paused, stopped, done, failed
    case unknown

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = ComputerAgentStatus(rawValue: raw) ?? .unknown
    }

    /// Working, waiting on the person, or paused: the run can still act.
    var isActive: Bool { self == .working || self == .needsYou || self == .paused }
}

enum ComputerAgentTarget: String, Codable, Sendable, Equatable {
    case thisDevice = "this_device", cloud, sandbox, browser, phone
    case unknown

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = ComputerAgentTarget(rawValue: raw) ?? .unknown
    }
}

/// One computer-use run: a row of the Agents wall.
struct ComputerAgent: Codable, Sendable, Identifiable, Equatable {
    let runId: String
    var computerId: String?
    var computerName: String?
    var target: ComputerAgentTarget
    var botId: String?
    var agentName: String?
    var sessionId: String?
    var threadId: String?
    var projectId: String?
    var parentRunId: String?
    /// The app or site of the latest step (display only).
    var app: String?
    var status: ComputerAgentStatus
    /// `idle` for a run ended by the 120 s sweep.
    var stopReason: String?
    var stepCount: Int
    /// The latest step's few words, or the run's goal before its first step.
    var step: String?
    /// The newest history step with a snapshot; a change means a new frame.
    var frameStepId: String?
    var startedAt: String
    var updatedAt: String
    var endedAt: String?
    /// Set by the owner of a merged list (cloud `GET /api/v1/computer-agents`); nil from one runtime.
    var runtimeId: String?

    var id: String { runId }

    var startedDate: Date? { ComputerAgentDate.parse(startedAt) }
    var updatedDate: Date? { ComputerAgentDate.parse(updatedAt) }
    var endedDate: Date? { endedAt.flatMap(ComputerAgentDate.parse) }

    /// Name to show: the agent's, else the bot id, else a plain fallback.
    var displayName: String {
        if let n = agentName, !n.isEmpty { return n }
        if let b = botId, !b.isEmpty { return b }
        return "Agent"
    }
}

enum ComputerAgentDate {
    private nonisolated(unsafe) static let withFraction: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    private nonisolated(unsafe) static let plain = ISO8601DateFormatter()

    /// RFC 3339 UTC with or without milliseconds.
    static func parse(_ s: String) -> Date? { withFraction.date(from: s) ?? plain.date(from: s) }
}

/// `{state: closed|paused|tripped, scopes[], reason, since, settings}`.
/// Settings are not modelled here (the Safety settings screen is a later step).
struct ComputerBreaker: Codable, Sendable, Equatable {
    enum State: String, Codable, Sendable, Equatable {
        case closed, paused, tripped, unknown

        init(from decoder: Decoder) throws {
            let raw = try decoder.singleValueContainer().decode(String.self)
            self = State(rawValue: raw) ?? .unknown
        }
    }

    var state: State
    var scopes: [String]
    var reason: String?
    var since: String?

    static let closed = ComputerBreaker(state: .closed, scopes: [], reason: nil, since: nil)

    /// Agents may not act while it is paused or tripped.
    var isOpen: Bool { state == .paused || state == .tripped }

    init(state: State, scopes: [String], reason: String?, since: String?) {
        self.state = state; self.scopes = scopes; self.reason = reason; self.since = since
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        state = (try? c.decode(State.self, forKey: .state)) ?? .closed
        scopes = (try? c.decode([String].self, forKey: .scopes)) ?? []
        reason = try? c.decodeIfPresent(String.self, forKey: .reason)
        since = try? c.decodeIfPresent(String.self, forKey: .since)
    }

    private enum Keys: String, CodingKey { case state, scopes, reason, since }
}

struct ComputerAgentCounts: Codable, Sendable, Equatable {
    var active: Int
    var working: Int
    var needsYou: Int
    var paused: Int
    var endedRecent: Int

    static let zero = ComputerAgentCounts(active: 0, working: 0, needsYou: 0, paused: 0, endedRecent: 0)
}

/// `GET /computer-agents`.
struct ComputerAgentList: Decodable, Sendable {
    let agents: [ComputerAgent]
    let breaker: ComputerBreaker
    let counts: ComputerAgentCounts
    /// Cloud merged list only: runtimes that did not answer.
    let unreachable: [String]?

    private enum Keys: String, CodingKey { case agents, breaker, counts, unreachable }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        agents = (try c.decode([ACILossy<ComputerAgent>].self, forKey: .agents)).compactMap(\.value)
        breaker = (try? c.decode(ComputerBreaker.self, forKey: .breaker)) ?? .closed
        counts = (try? c.decode(ComputerAgentCounts.self, forKey: .counts)) ?? .zero
        unreachable = try? c.decodeIfPresent([String].self, forKey: .unreachable)
    }
}

/// Query of `GET /computer-agents`.
struct ComputerAgentFilter: Sendable, Equatable {
    enum Scope: String, Sendable { case active, recent, all }
    var scope: Scope = .recent
    var sessionId: String?
    var botId: String?
    var computerId: String?
}

/// `agent.step` data (computer_agents.rs `on_step`). Apply to the row with the same `runId`.
struct ComputerAgentStepEvent: Decodable, Sendable, Equatable {
    let runId: String
    let stepCount: Int
    let step: String?
    let member: String?
    let ok: Bool?
    let x: Int?
    let y: Int?
    let screenW: Int?
    let screenH: Int?
    let frameStepId: String?
    /// The row's new `updated_at`.
    let at: String?
}

/// `agent.ended` data. `agent` is the final row when the server sends it.
struct ComputerAgentEndedEvent: Decodable, Sendable, Equatable {
    let runId: String
    let status: ComputerAgentStatus
    let stopReason: String?
    let agent: ComputerAgent?
}

/// One frame of the owner-wide stream: `{type, ts, data}`. Types this build does not know are `.unknown`.
enum ComputerAgentEvent: Sendable, Equatable {
    case upserted(ComputerAgent)
    case step(ComputerAgentStepEvent)
    case ended(ComputerAgentEndedEvent)
    case breakerChanged(ComputerBreaker)
    /// `computer.subtask` (B4): a run_subtask / run_parallel child started, stepped or finished.
    case subtask(ACISubtaskEvent)
    case unknown(String)

    /// nil for a frame that is not JSON of the `{type, data}` shape (keep-alives, pings).
    init?(json: Data) {
        guard let root = (try? JSONSerialization.jsonObject(with: json)) as? [String: Any],
              let type = root["type"] as? String else { return nil }
        let data = root["data"].flatMap { try? JSONSerialization.data(withJSONObject: $0) } ?? Data("{}".utf8)
        let decoder = ComputerAgentsClient.decoder
        switch type {
        case "agent.upserted":
            struct Body: Decodable { let agent: ComputerAgent }
            guard let b = try? decoder.decode(Body.self, from: data) else { return nil }
            self = .upserted(b.agent)
        case "agent.step":
            guard let b = try? decoder.decode(ComputerAgentStepEvent.self, from: data) else { return nil }
            self = .step(b)
        case "agent.ended":
            guard let b = try? decoder.decode(ComputerAgentEndedEvent.self, from: data) else { return nil }
            self = .ended(b)
        case "breaker.changed":
            struct Body: Decodable { let breaker: ComputerBreaker }
            guard let b = try? decoder.decode(Body.self, from: data) else { return nil }
            self = .breakerChanged(b.breaker)
        case "computer.subtask":
            struct Body: Decodable {
                let phase: String?; let runId: String; let parentRunId: String?; let goal: String?; let message: String?
            }
            guard let b = try? decoder.decode(Body.self, from: data) else { return nil }
            self = .subtask(ACISubtaskEvent(phase: ACISubtaskEvent.Phase(rawValue: b.phase ?? "") ?? .unknown,
                                            runId: b.runId, parentRunId: b.parentRunId, goal: b.goal, message: b.message))
        default:
            self = .unknown(type)
        }
    }
}

/// One history step of a run (`GET /computer-agents/:run_id/steps`), oldest first.
struct ComputerHistoryStep: Decodable, Sendable, Identifiable, Equatable {
    let id: String
    let runId: String
    let at: String
    let label: String
    let ok: Bool
    /// 192 px PNG data URL.
    let thumbnail: String?
    /// A full frame exists.
    let snapshot: Bool

    var atDate: Date? { ComputerAgentDate.parse(at) }

    /// The thumbnail bytes, when it has one.
    var thumbnailData: Data? {
        guard let t = thumbnail, let comma = t.firstIndex(of: ",") else { return nil }
        return Data(base64Encoded: String(t[t.index(after: comma)...]))
    }
}

struct ComputerAgentSteps: Decodable, Sendable {
    let runId: String
    let computerId: String?
    let steps: [ComputerHistoryStep]
}

/// `POST /computer-agents/:run_id/stop`.
struct ComputerAgentStopResult: Decodable, Sendable {
    let runId: String
    let status: String
}

/// `POST /computer-agents/stop-all`.
struct ComputerStopAllResult: Decodable, Sendable {
    let stopped: Int
    let runIds: [String]
    let epoch: Int?
}

/// A pointer position as a fraction of the screen (0...1 each way).
struct ComputerAgentCursor: Sendable, Equatable {
    let x: Double
    let y: Double
}
