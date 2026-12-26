import Foundation

// Automation Tasks, format 1 (docs/contracts/CONTRACT-automation-tasks.md).
//
// Kinds, states and reasons stay strings: a value this build doesn't know
// shows as a plain row with the server's `message` (section 1), never an error.

/// Reads every row it can and skips the ones it can't.
struct LossyList<Element: Decodable & Sendable>: Decodable, Sendable {
    let values: [Element]

    private struct Skip: Decodable {}

    init(from decoder: Decoder) throws {
        var list = try decoder.unkeyedContainer()
        var out: [Element] = []
        while !list.isAtEnd {
            if let value = try? list.decode(Element.self) {
                out.append(value)
            } else if (try? list.decode(Skip.self)) == nil {
                break
            }
        }
        values = out
    }
}

extension JSONValue {
    var text: String? { if case .string(let value) = self { return value }; return nil }
    var flag: Bool? { if case .bool(let value) = self { return value }; return nil }
    var whole: Int? { if case .number(let value) = self { return Int(value) }; return nil }
    var list: [JSONValue]? { if case .array(let value) = self { return value }; return nil }
    var fields: [String: JSONValue]? { if case .object(let value) = self { return value }; return nil }
}

/// How a task starts (section 2.2).
struct FlowStart: Decodable, Equatable, Sendable {
    struct Schedule: Decodable, Equatable, Sendable {
        let type: String
        let expression: String
        let timezone: String?
    }

    var kind: String
    var source: String? = nil
    var event: String? = nil
    var repo: String? = nil
    var label: String? = nil
    var connectorId: String? = nil
    /// The webhook whose address starts it. The computer sets it when it makes the address.
    var triggerId: String? = nil
    var detail: String? = nil
    var phrase: String? = nil
    var schedule: Schedule? = nil
}

/// One row of `GET /automation/items` (section 9).
struct FlowListItem: Decodable, Equatable, Sendable {
    struct LastRun: Decodable, Equatable, Sendable {
        let id: String?
        let state: String?
        let at: String?
    }

    let id: String
    let source: String
    let kind: String
    let subtype: String?
    let name: String
    let summary: String?
    let start: FlowStart?
    let repeats: Bool?
    let nextRunAt: String?
    let dueDate: String?
    let progress: Double?
    let enabled: Bool?
    let status: String?
    let lastRun: LastRun?
    let runsOn: String?
    let brain: String?
    let stepCount: Int?
}

/// One step of a definition (section 2.1 and 2.3).
struct FlowStep: Equatable, Identifiable, Sendable {
    let fields: [String: JSONValue]

    var id: String { fields["id"]?.text ?? "" }
    var kind: String { fields["kind"]?.text ?? "" }
    var title: String {
        let title = fields["title"]?.text ?? ""
        return title.isEmpty ? "Step" : title
    }
    var botId: String? { fields["botId"]?.text ?? fields["fromBot"]?.text }
    var connectorId: String? { fields["connectorId"]?.text }
}

/// A task or workflow. The whole JSON is kept, so saving it back never drops
/// a field this build doesn't know.
struct FlowDefinition: Codable, Equatable, Identifiable, Sendable {
    var fields: [String: JSONValue]

    init(from decoder: Decoder) throws {
        fields = try decoder.singleValueContainer().decode([String: JSONValue].self)
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(fields)
    }

    var id: String { fields["id"]?.text ?? "" }
    var name: String { fields["name"]?.text ?? "" }
    var version: Int { fields["version"]?.whole ?? 1 }
    var isEnabled: Bool { fields["enabled"]?.flag ?? true }
    var runsOn: String? { fields["runsOn"]?.text }
    var brain: String? { fields["brain"]?.text }
    var steps: [FlowStep] { (fields["steps"]?.list ?? []).compactMap(\.fields).map(FlowStep.init) }

    var start: FlowStart? {
        guard let value = fields["start"], let data = try? JSONEncoder().encode(value) else { return nil }
        return try? JSONDecoder().decode(FlowStart.self, from: data)
    }

    /// Starts on a webhook that has no address yet.
    var needsAddress: Bool {
        guard let start, start.kind == "event", start.source == "webhook" else { return false }
        return (start.triggerId ?? "").isEmpty
    }

    /// The same task, whatever each side's version number is.
    func isSame(as other: FlowDefinition) -> Bool {
        fields.filter { $0.key != "version" } == other.fields.filter { $0.key != "version" }
    }

    func with(enabled: Bool) -> FlowDefinition {
        var copy = self
        copy.fields["enabled"] = .bool(enabled)
        return copy
    }

    /// The same task at another time, in the phone's own zone.
    func with(cron: String, timezone: String) -> FlowDefinition {
        var copy = self
        var start = fields["start"]?.fields ?? [:]
        start["schedule"] = .object(["type": .string("cron"), "expression": .string(cron), "timezone": .string(timezone)])
        copy.fields["start"] = .object(start)
        return copy
    }
}

/// `RunSummary`, plus the detail `GET /runs/:id` adds (section 10.1).
struct FlowRun: Decodable, Equatable, Identifiable, Sendable {
    struct Hold: Decodable, Equatable, Sendable {
        let reason: String?
        let stepId: String?
        let message: String?
        /// `waiting` only.
        let until: String?
        /// `needsYou` only.
        let approvalId: String?
    }

    struct Problem: Decodable, Equatable, Sendable {
        let code: String?
        let message: String?
    }

    struct StepState: Decodable, Equatable, Identifiable, Sendable {
        let stepId: String
        let state: String
        let tries: Int?
        let startedAt: String?
        let endedAt: String?
        let result: JSONValue?
        let error: Problem?
        var id: String { stepId }

        /// A bot's step has the web or the person's apps, never both: which one was off.
        var offLine: String? {
            switch result?.fields?["reads"]?.text {
            case "web": return "Your apps were off for this step."
            case "apps": return "Web was off for this step."
            default: return nil
            }
        }
    }

    let id: String
    let automationId: String
    let automationName: String?
    var state: String
    let test: Bool?
    let start: FlowStart?
    let runsOn: String?
    let createdAt: String?
    var startedAt: String?
    var endedAt: String?
    var needsYou: Hold?
    var waiting: Hold?
    var error: Problem?
    var definition: FlowDefinition?
    var steps: [StepState]?

    static let finalStates: Set<String> = ["done", "failed", "out_of_tries", "stopped"]
    var isFinal: Bool { Self.finalStates.contains(state) }

    /// A newer summary over this run's detail.
    func updated(with summary: FlowRun) -> FlowRun {
        var next = summary
        next.definition = summary.definition ?? definition
        next.steps = summary.steps ?? steps
        return next
    }
}
