import Foundation

// -----------------------------------------------------------------------------
// The project page's REST surface: the endpoints ProjectHomeView, its panels and
// ProjectCoordinatorWorkspace call that BotModeClient / ProjectsClient don't
// cover. Paths mirror the web (lib/bots/coordinator.ts, delegate.ts,
// bot-projects.ts, lib/projects/project-status.ts, lib/factory/client.ts,
// lib/agents/memory-client.ts, lib/bots/templates/user-templates.ts,
// views/project/workspace/project-coordinator-api.ts).
// -----------------------------------------------------------------------------

// MARK: - Coordinator messages

struct ProjectReceiptThread: Decodable, Hashable, Sendable {
    let id: String
    let title: String
    /// One of several thread receipts: the message went to a thread that already existed / was finished and reopened.
    let existing: Bool
    let reopened: Bool

    private enum CodingKeys: String, CodingKey { case id, title, existing, reopened }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        existing = (try? c.decodeIfPresent(Bool.self, forKey: .existing)) ?? false
        reopened = (try? c.decodeIfPresent(Bool.self, forKey: .reopened)) ?? false
    }

    /// The chip's muted label; nil for a new thread.
    var label: String? { reopened ? "Reopened" : (existing ? "Follow-up" : nil) }
}

/// `payload` of a coordinator reply (CoordinatorPayload). `threads` is a list
/// on a fanout and a number on a synthesis, so it decodes by hand.
struct ProjectMessagePayload: Decodable, Hashable, Sendable {
    let kind: String?
    let threads: [ProjectReceiptThread]
    let threadCount: Int?
    let threadId: String?
    let threadTitle: String?
    /// kind "routed": the thread was finished and this message reopened it.
    let reopened: Bool
    /// Projects gaps (all optional; older servers omit them): fanout/synthesis additions.
    let tasks: [ProjectPlanTask]?
    let kept: [String]?
    let threadRefs: [ProjectThreadRef]?
    let readyForReview: [String]?
    /// `"pending"` on a user message sent with `batch: true`.
    let batch: String?

    private enum CodingKeys: String, CodingKey {
        case kind, threads, threadId, threadTitle, reopened, tasks, kept, threadRefs, readyForReview, batch
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try? c.decodeIfPresent(String.self, forKey: .kind)
        threads = (try? c.decodeIfPresent([ProjectReceiptThread].self, forKey: .threads)) ?? []
        threadCount = try? c.decodeIfPresent(Int.self, forKey: .threads)
        threadId = try? c.decodeIfPresent(String.self, forKey: .threadId)
        threadTitle = try? c.decodeIfPresent(String.self, forKey: .threadTitle)
        reopened = (try? c.decodeIfPresent(Bool.self, forKey: .reopened)) ?? false
        tasks = try? c.decodeIfPresent([ProjectPlanTask].self, forKey: .tasks)
        kept = try? c.decodeIfPresent([String].self, forKey: .kept)
        threadRefs = try? c.decodeIfPresent([ProjectThreadRef].self, forKey: .threadRefs)
        readyForReview = try? c.decodeIfPresent([String].self, forKey: .readyForReview)
        batch = try? c.decodeIfPresent(String.self, forKey: .batch)
    }
}

struct ProjectMessage: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    /// "user" | "coordinator" ("al" from newer servers)
    let role: String
    let text: String
    var payload: ProjectMessagePayload? = nil
    let createdAt: String
    /// "text" | "fanout" | "synthesis" | "working" | "greeting" | "action" | "watch",
    /// or any later kind (an unknown kind decodes as plain text); nil on older servers.
    var kind: String? = nil
    var working: ProjectWorkingPayload? = nil
    var greeting: ProjectGreetingPayload? = nil
    var action: ProjectActionPayload? = nil
    var watch: ProjectWatchPayload? = nil

    init(id: String, role: String, text: String, payload: ProjectMessagePayload? = nil, createdAt: String,
         kind: String? = nil, working: ProjectWorkingPayload? = nil, greeting: ProjectGreetingPayload? = nil,
         action: ProjectActionPayload? = nil, watch: ProjectWatchPayload? = nil) {
        self.id = id
        self.role = role
        self.text = text
        self.payload = payload
        self.createdAt = createdAt
        self.kind = kind
        self.working = working
        self.greeting = greeting
        self.action = action
        self.watch = watch
    }

    private enum CodingKeys: String, CodingKey { case id, role, text, payload, createdAt, kind }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        role = (try? c.decodeIfPresent(String.self, forKey: .role)) ?? "coordinator"
        // `working` / `action` messages may carry no text.
        text = (try? c.decodeIfPresent(String.self, forKey: .text)) ?? ""
        createdAt = (try? c.decodeIfPresent(String.self, forKey: .createdAt)) ?? ""
        payload = try? c.decodeIfPresent(ProjectMessagePayload.self, forKey: .payload)
        // The API writes the kind inside the payload; accept a top-level one too.
        kind = payload?.kind ?? (try? c.decodeIfPresent(String.self, forKey: .kind)) ?? nil
        // Typed payloads decode only for their own kind; a failure leaves nil.
        switch kind {
        case "working": working = try? c.decodeIfPresent(ProjectWorkingPayload.self, forKey: .payload)
        case "greeting": greeting = try? c.decodeIfPresent(ProjectGreetingPayload.self, forKey: .payload)
        case "action": action = try? c.decodeIfPresent(ProjectActionPayload.self, forKey: .payload)
        case "watch": watch = try? c.decodeIfPresent(ProjectWatchPayload.self, forKey: .payload)
        default: break
        }
    }
}

// MARK: - Projects gaps payloads (CONTRACT section 1)

/// One planned task of a batch (`working.tasks`, `fanout.tasks`). `fromMessages`
/// are 1-based positions of the user messages in the batch.
struct ProjectPlanTask: Decodable, Hashable, Sendable {
    let title: String
    let fromMessages: [Int]
    let worker: String?
    let kept: Bool
    let existing: Bool
    let reopened: Bool

    private enum CodingKeys: String, CodingKey { case title, fromMessages, worker, kept, existing, reopened }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = (try? c.decodeIfPresent(String.self, forKey: .title)) ?? ""
        fromMessages = (try? c.decodeIfPresent([Int].self, forKey: .fromMessages)) ?? []
        worker = try? c.decodeIfPresent(String.self, forKey: .worker)
        kept = (try? c.decodeIfPresent(Bool.self, forKey: .kept)) ?? false
        existing = (try? c.decodeIfPresent(Bool.self, forKey: .existing)) ?? false
        reopened = (try? c.decodeIfPresent(Bool.self, forKey: .reopened)) ?? false
    }
}

/// kind "working": updated in place, then replaced by the reply.
struct ProjectWorkingPayload: Decodable, Hashable, Sendable {
    let batchId: String?
    /// "reading" | "planned" | "starting"
    let phase: String?
    let messageCount: Int?
    let tasks: [ProjectPlanTask]?
}

/// kind "greeting" (id `greet-<projectId>`).
struct ProjectGreetingPayload: Decodable, Hashable, Sendable {
    struct Starter: Decodable, Hashable, Identifiable, Sendable {
        /// "add_repo" | "start_thread" | "weekly_update"
        let id: String
        let title: String
        let hint: String?
    }
    let starters: [Starter]
}

/// A PR row of a synthesis (`threadRefs[].prs`) or a thread (`BotThread.prs`).
struct ProjectThreadRef: Decodable, Hashable, Sendable {
    let id: String
    let title: String?
    let botId: String?
    let status: String?
    let prs: [ThreadPrRef]?
}

struct ProjectMergePr: Decodable, Hashable, Sendable {
    struct Checks: Decodable, Hashable, Sendable {
        let passed: Int?
        let failed: Int?
        let running: Int?
        let total: Int?
    }
    let repo: String
    let number: Int
    let title: String?
    let threadId: String?
    let headSha: String?
    /// "open" | "closed" | "merged" | "draft"
    let state: String?
    let mergeable: Bool?
    let checks: Checks?
}

/// kind "action": a merge or watch card (also the answer of the action routes).
struct ProjectActionPayload: Decodable, Hashable, Sendable {
    struct Merge: Decodable, Hashable, Sendable { let prs: [ProjectMergePr] }
    struct Watch: Decodable, Hashable, Sendable {
        let name: String?
        let prompt: String?
        /// "30m" | "1h" | "1d" ...
        let every: String?
    }
    struct PrNumber: Decodable, Hashable, Sendable { let repo: String; let number: Int }
    struct Skipped: Decodable, Hashable, Sendable {
        let repo: String
        let number: Int
        /// "stale" | "checks" | "closed"
        let reason: String?
    }
    struct Result: Decodable, Hashable, Sendable {
        let merged: [PrNumber]?
        let skipped: [Skipped]?
        let routineId: String?
        let error: String?
    }

    let actionId: String
    /// "merge" | "watch"
    let type: String?
    /// "pending" | "approved" | "denied" | "done" | "failed" | "expired"
    let state: String?
    let merge: Merge?
    let watch: Watch?
    let result: Result?
}

/// kind "watch".
struct ProjectWatchPayload: Decodable, Hashable, Sendable {
    let routineId: String
    let runId: String?
}

/// 202 answer of a batched send.
struct ProjectBatchAck: Decodable, Sendable {
    let userMessage: ProjectMessage
    let batchId: String
}

/// `GET projects/:id/activity` (oldest first, zero-count days included).
struct ProjectActivity: Decodable, Hashable, Sendable {
    struct Day: Decodable, Hashable, Sendable {
        /// YYYY-MM-DD
        let date: String
        let count: Int
    }
    let days: [Day]
}

/// `PUT projects/:id/visibility`.
struct ProjectVisibilityResult: Decodable, Hashable, Sendable {
    let visibility: String
    /// False when the push to the cloud list failed (offline or no org).
    let listed: Bool?
}

/// "private" | "org".
enum ProjectVisibility: String, Codable, Sendable {
    case `private`
    case org
}

// MARK: - Typed errors for the projects gaps routes

/// The coded refusals the new routes can send; screens show `errorDescription`.
enum ProjectsGapError: Error, LocalizedError, Equatable, Sendable {
    case personRequired, stale, githubNotConnected, noBranch, turnRunning, noOrg
    case noPrs, expired, notOwner, notInOrg

    init?(code: String) {
        switch code.lowercased() {
        case "person_required": self = .personRequired
        case "stale": self = .stale
        case "github_not_connected": self = .githubNotConnected
        case "no_branch": self = .noBranch
        case "turn_running": self = .turnRunning
        case "no_org": self = .noOrg
        case "no_prs": self = .noPrs
        case "expired": self = .expired
        case "not_owner": self = .notOwner
        case "not_in_org": self = .notInOrg
        default: return nil
        }
    }

    /// Reads the code from a refusal body (`{error: "stale"}`, `{error:{code}}` or `{code}`).
    static func from(data: Data?) -> ProjectsGapError? {
        guard let data, let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        var codes: [String] = []
        if let error = object["error"] as? String { codes.append(error) }
        if let nested = object["error"] as? [String: Any], let code = nested["code"] as? String { codes.append(code) }
        if let code = object["code"] as? String { codes.append(code) }
        return codes.lazy.compactMap { ProjectsGapError(code: $0) }.first
    }

    var errorDescription: String? {
        switch self {
        case .personRequired: return "Approve this in the Allternit app, signed in as yourself."
        case .stale: return "This changed since you looked. Refresh and try again."
        case .githubNotConnected: return "Connect GitHub to do this."
        case .noBranch: return "This thread has no branch yet."
        case .turnRunning: return "The worker is busy. Try again when it finishes."
        case .noOrg: return "Your account is not in an organization."
        case .noPrs: return "No pull requests are linked to this project."
        case .expired: return "This request expired. Ask again."
        case .notOwner: return "Only the owner can change this."
        case .notInOrg: return "This project belongs to another organization."
        }
    }
}

extension APIClient {
    /// Request with a JSON body that maps the gap codes to `ProjectsGapError`;
    /// any other failure goes through the normal `validate` (APIError).
    func gapRequest<T: Decodable, B: Encodable>(_ method: String, path: String, body: B?) async throws -> T {
        var request = try await authorizedRequest(path: path, method: method)
        if let body { request.httpBody = try JSONEncoder().encode(body) }
        let (data, response) = try await send(request)
        if let http = response as? HTTPURLResponse, !(200...299).contains(http.statusCode),
           let gap = ProjectsGapError.from(data: data) {
            throw gap
        }
        try validate(response, data: data, method: method)
        do { return try JSONDecoder().decode(T.self, from: data) } catch { throw APIError.decoding(error) }
    }
}

// MARK: - Delegate board (delegate_routes.rs)

struct DelegateTask: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let title: String
    let notes: String?
    let estimateMin: Int?
}

struct DelegateLaneItem: Decodable, Hashable, Sendable {
    let threadId: String
    let taskId: String?
    let title: String
    let status: String
    let estimateMin: Int?
}

struct DelegateBot: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let running: Bool
    let costPerTaskCents: Double?
    let costSample: Int
    let busyMinutes: Int
    let unestimated: Int
    let queue: [DelegateLaneItem]
}

/// One entry of `workers[]`: every `bots[]` field plus the kind, team and
/// cost-basis fields. All the new fields are optional so older servers decode.
struct DelegateWorker: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let running: Bool
    let costPerTaskCents: Double?
    let costSample: Int
    let busyMinutes: Int
    let unestimated: Int
    let queue: [DelegateLaneItem]
    /// "bot" | "subagent" | "terminal" | "vendor"
    let kind: String?
    /// Shown as is ("Subagent of Al", "Terminal agent · Codex").
    let kindLabel: String?
    let onTeam: Bool?
    let assignable: Bool?
    let unavailableReason: String?
    /// "measured" | "plan" | "none"
    let costBasis: String?
    let planName: String?

    var isAssignable: Bool { assignable ?? true }
    var isOnTeam: Bool { onTeam ?? true }
    var kindKey: String { kind ?? "bot" }

    /// The lane numbers `DelegateWords` works on.
    var lane: DelegateBot {
        DelegateBot(id: id, name: name, running: running, costPerTaskCents: costPerTaskCents, costSample: costSample,
                    busyMinutes: busyMinutes, unestimated: unestimated, queue: queue)
    }

    init(_ bot: DelegateBot) {
        id = bot.id; name = bot.name; running = bot.running; costPerTaskCents = bot.costPerTaskCents
        costSample = bot.costSample; busyMinutes = bot.busyMinutes; unestimated = bot.unestimated; queue = bot.queue
        kind = nil; kindLabel = nil; onTeam = nil; assignable = nil; unavailableReason = nil
        costBasis = nil; planName = nil
    }
}

/// What to hand a task to: a worker, or a new subagent Al starts.
enum DelegateAssignTarget: Sendable {
    case worker(String)
    case startSubagent(name: String)
}

struct DelegateBoard: Decodable, Sendable {
    let projectId: String
    let auto: Bool
    let tasks: [DelegateTask]
    let bots: [DelegateBot]
    /// Absent on older servers; use `allWorkers`.
    let workers: [DelegateWorker]?
    let canStartSubagent: Bool?
    let queuedCostCents: Double?
    let now: String
    let autoError: String?

    /// Workers when the server sends them, else the bots as plain workers.
    var allWorkers: [DelegateWorker] { workers ?? bots.map(DelegateWorker.init) }
}

/// The numbers and words of lib/bots/delegate.ts.
enum DelegateWords {
    static func cents(_ cents: Double) -> String {
        if cents > 0 && cents < 1 { return "<$0.01" }
        return String(format: "$%.2f", cents / 100)
    }

    static func minutes(_ min: Int) -> String {
        if min < 60 { return "~\(min) min" }
        return min % 60 == 0 ? "~\(min / 60) h" : "~\(min / 60) h \(min % 60) min"
    }

    static func isActive(_ status: String) -> Bool {
        status == "working" || status == "planning" || status == "queued"
    }

    private static func clock(_ from: Date, plus minutes: Int) -> String {
        from.addingTimeInterval(Double(minutes) * 60).formatted(date: .omitted, time: .shortened)
    }

    /// "Free", "Busy until 1:31 PM" or "Busy, 2 in line".
    static func load(_ bot: DelegateBot, now: Date) -> String {
        guard bot.queue.contains(where: { isActive($0.status) }) else { return "Free" }
        if bot.unestimated == 0 && bot.busyMinutes > 0 { return "Busy until \(clock(now, plus: bot.busyMinutes))" }
        let waiting = bot.queue.filter { $0.status == "queued" }.count
        return waiting > 0 ? "Busy, \(waiting) in line" : "Busy"
    }

    /// What handing a task to the bot adds (delegate.ts dropPreview).
    static func dropPreview(_ bot: DelegateBot, estimate: Int?, now: Date) -> String {
        var parts: [String] = []
        if let cost = bot.costPerTaskCents { parts.append("+\(cents(cost))") }
        if let estimate {
            let time = "+\(estimate) min"
            parts.append(bot.unestimated == 0 ? "\(time), done ~\(clock(now, plus: bot.busyMinutes + estimate))" : time)
        }
        if parts.isEmpty { return bot.queue.contains { isActive($0.status) } ? "Goes next in line" : "Starts now" }
        return parts.joined(separator: " · ")
    }

    static func costLine(_ bot: DelegateBot) -> String {
        bot.costPerTaskCents.map { "≈ \(cents($0)) per task" } ?? "No cost history yet"
    }
}

// MARK: - Status page (metadata.status)

struct ProjectStatusSection: Decodable, Hashable, Sendable {
    let text: String
    let updatedBy: String
    let updatedAt: String

    private enum CodingKeys: String, CodingKey {
        case text
        case updatedBy = "updated_by"
        case updatedAt = "updated_at"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        updatedBy = try c.decodeIfPresent(String.self, forKey: .updatedBy) ?? ""
        updatedAt = try c.decodeIfPresent(String.self, forKey: .updatedAt) ?? ""
    }
}

struct ProjectStatusLogEntry: Decodable, Hashable, Sendable {
    let at: String
    let by: String
    let note: String
    let proofUrl: String?

    private enum CodingKeys: String, CodingKey {
        case at, by, note
        case proofUrl = "proof_url"
    }

    /// The proof as something a tap can open: bots write this field, so only
    /// web links count.
    var proofLink: URL? {
        guard let proofUrl, let url = URL(string: proofUrl.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { return nil }
        return url
    }
}

struct ProjectStatusRecord: Decodable, Sendable {
    let lifecycle: String
    let state: String
    let nextAction: String
    let sections: [String: ProjectStatusSection]
    let log: [ProjectStatusLogEntry]
    let archive: [ProjectStatusLogEntry]

    private enum CodingKeys: String, CodingKey {
        case lifecycle, state, sections, log, archive
        case nextAction = "next_action"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        lifecycle = try c.decodeIfPresent(String.self, forKey: .lifecycle) ?? "active"
        state = try c.decodeIfPresent(String.self, forKey: .state) ?? "on_track"
        nextAction = try c.decodeIfPresent(String.self, forKey: .nextAction) ?? ""
        sections = try c.decodeIfPresent([String: ProjectStatusSection].self, forKey: .sections) ?? [:]
        log = try c.decodeIfPresent([ProjectStatusLogEntry].self, forKey: .log) ?? []
        archive = try c.decodeIfPresent([ProjectStatusLogEntry].self, forKey: .archive) ?? []
    }

    /// STATUS_SECTION_KEYS with their labels, in the web's order.
    static let sectionOrder: [(key: String, label: String)] = [
        ("goal", "Goal"), ("status", "Status"), ("next_actions", "Next actions"), ("owners", "Owners"),
        ("deadlines", "Deadlines"), ("decisions", "Decisions"), ("blockers", "Blockers"),
        ("outcome", "Outcome"), ("lessons", "Lessons"),
    ]

    static let stateLabels: [(key: String, label: String)] = [
        ("on_track", "On track"), ("at_risk", "At risk"), ("blocked", "Blocked"),
        ("needs_decision", "Needs decision"), ("done", "Done"),
    ]

    static func label(forState state: String) -> String {
        stateLabels.first { $0.key == state }?.label ?? state
    }
}

// MARK: - Routines

/// A routine as the project sections need it. `workspace_id` and `metadata`
/// say which project it belongs to (useProjectRoutines).
struct ProjectRoutineRow: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    let status: String
    let scheduleType: String
    let scheduleExpression: String
    let nextRunAt: String?
    /// The bot that runs it (`agent_id`).
    let agentId: String?
    /// `config.trigger` of an event routine (manual schedule); nil otherwise.
    let eventTrigger: String?
    private let workspaceId: String?
    private let metadataProjectId: String?

    private enum CodingKeys: String, CodingKey {
        case id, name, status, metadata, config
        case agentId = "agent_id"
        case scheduleType = "schedule_type"
        case scheduleExpression = "schedule_expression"
        case nextRunAt = "next_run_at"
        case workspaceId = "workspace_id"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? "Routine"
        status = try c.decodeIfPresent(String.self, forKey: .status) ?? "active"
        scheduleType = try c.decodeIfPresent(String.self, forKey: .scheduleType) ?? "cron"
        scheduleExpression = try c.decodeIfPresent(String.self, forKey: .scheduleExpression) ?? ""
        nextRunAt = try? c.decodeIfPresent(String.self, forKey: .nextRunAt)
        workspaceId = try? c.decodeIfPresent(String.self, forKey: .workspaceId)
        agentId = try? c.decodeIfPresent(String.self, forKey: .agentId)
        var trigger: String? = nil
        if scheduleType == "manual", case .object(let cfg)? = try? c.decodeIfPresent(JSONValue.self, forKey: .config),
           case .string(let t)? = cfg["trigger"], !t.isEmpty, t != "startup" { trigger = t }
        eventTrigger = trigger
        var projectId: String? = nil
        switch try? c.decodeIfPresent(JSONValue.self, forKey: .metadata) {
        case .object(let bag)?:
            if case .string(let value)? = bag["projectId"] { projectId = value }
        case .string(let raw)?:
            if let bag = try? JSONDecoder().decode([String: JSONValue].self, from: Data(raw.utf8)),
               case .string(let value)? = bag["projectId"] { projectId = value }
        default:
            break
        }
        metadataProjectId = projectId
    }

    func belongs(to projectId: String) -> Bool {
        workspaceId == projectId || metadataProjectId == projectId
    }

    /// "Every day at 9:00 AM · Active"
    var scheduleLine: String {
        let schedule = eventTrigger.map(EventRoutine.label)
            ?? CronWords.describe(type: scheduleType, expression: scheduleExpression)
        let word = status == "active" ? "Active" : (status == "paused" ? "Paused" : status.capitalized)
        return "\(schedule) · \(word)"
    }
}

// MARK: - Factory (lib/factory/types.ts, the fields these screens show)

struct FactoryCampaign: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let projectId: String?
    let title: String
    let proven: Int
    let total: Int
    let needsYou: Int

    /// hooks.ts campaignForProject: a linked campaign first, then one sharing
    /// the project's id; lowest id wins.
    static func forProject(_ campaigns: [FactoryCampaign], projectId: String) -> FactoryCampaign? {
        let sorted = campaigns.sorted { $0.id < $1.id }
        return sorted.first { $0.projectId == projectId } ?? sorted.first { $0.id == projectId }
    }
}

struct FactoryProof: Decodable, Hashable, Sendable {
    let proven: Int
    let total: Int
}

struct FactoryNodeRef: Decodable, Hashable, Sendable {
    let dagId: String
    let nodeId: String
    let title: String
}

struct FactoryGate: Decodable, Hashable, Sendable {
    let kind: String
}

struct FactoryNodeCard: Decodable, Identifiable, Hashable, Sendable {
    let dagId: String
    let nodeId: String
    let title: String
    let status: String
    let assignee: String?
    let bindingType: String?
    let proof: FactoryProof?
    let blockedBy: [String]?
    let needsYou: Bool?
    let depth: Int?
    let gate: FactoryGate?
    var orderedBy: OrderedBy? = nil

    var id: String { "\(dagId):\(nodeId)" }

    var statusLabel: String {
        switch status {
        case "new": return "New"
        case "ready": return "Ready"
        case "working": return "Working"
        case "checking": return "Checking"
        case "needs_you": return "Needs you"
        case "done": return "Done"
        case "failed": return "Failed"
        case "blocked": return "Blocked"
        default: return status.capitalized
        }
    }
}

struct FactoryBoard: Decodable, Sendable {
    struct Campaign: Decodable, Sendable {
        let intent: String?
    }

    /// The judge's count, the only source of PROVEN and the progress bar.
    struct Proven: Decodable, Sendable {
        let k: Int
        let n: Int
    }

    struct Summary: Decodable, Sendable {
        let now: [FactoryNodeCard]
        let next: [FactoryNodeCard]
        let proven: Proven?
        let needsYou: [FactoryNodeCard]
    }

    struct Wave: Decodable, Identifiable, Sendable {
        let depth: Int
        let nodes: [FactoryNodeCard]
        var id: Int { depth }
    }

    let campaign: Campaign?
    let summary: Summary
    let waves: [Wave]

    /// layout.ts boardWaves: depth order, each sorted by node id, no empty waves.
    var sortedWaves: [(depth: Int, nodes: [FactoryNodeCard])] {
        let merged = Dictionary(grouping: waves, by: \.depth).mapValues { $0.flatMap(\.nodes) }
        return merged.keys.sorted().compactMap { depth in
            guard let nodes = merged[depth], !nodes.isEmpty else { return nil }
            return (depth: depth, nodes: nodes.sorted { ($0.nodeId, $0.dagId) < ($1.nodeId, $1.dagId) })
        }
    }

    /// Every node on the board (connected.tsx boardNodes).
    var allNodes: [FactoryNodeCard] { waves.flatMap(\.nodes) }

    /// The campaign's DAGs, sorted; the Flow picker shows when there are several.
    var dagIds: [String] { Array(Set(allNodes.map(\.dagId))).sorted() }
}

struct FactoryFlow: Decodable, Sendable {
    struct Edge: Decodable, Hashable, Sendable {
        let from: String
        let to: String
        /// "blocked_by" or "on_fail".
        let type: String?
    }

    let dagId: String
    let title: String
    let nodes: [FactoryNodeCard]
    let edges: [Edge]
}

/// `GET /api/factory/job-facts?dagId=`: the pull requests of each step, oldest
/// first. A step without any is left out.
struct FactoryJobFacts: Decodable, Sendable {
    struct Node: Decodable, Hashable, Sendable {
        let prs: [ThreadPrRef]?
    }

    let nodes: [String: Node]

    func prs(_ nodeId: String) -> [ThreadPrRef] { nodes[nodeId]?.prs ?? [] }
}

struct FactoryAgentBinding: Decodable, Hashable, Sendable {
    let type: String?
    let harness: String?
    let vendor: String?
    let lane: String?

    /// parts.tsx bindingLabel: "Hosted · Gizzi", "Terminal · Claude Code", "Vendor · ChatGPT · official".
    var label: String {
        switch type {
        case "hosted":
            return "Hosted · Gizzi"
        case "terminal":
            let harnessName = harness.map { Self.harnessNames[$0] ?? $0 } ?? "terminal"
            return "Terminal · \(harnessName)"
        default:
            let vendorName = vendor.map { Self.vendorNames[$0.lowercased()] ?? $0 } ?? "vendor"
            let laneName = lane.map { Self.laneNames[$0] ?? $0 }
            return ["Vendor", vendorName, laneName].compactMap { $0 }.joined(separator: " · ")
        }
    }

    private static let harnessNames = ["gizzi": "Gizzi", "claude": "Claude Code", "codex": "Codex",
                                       "kimi": "Kimi", "grok": "Grok", "agy": "Antigravity"]
    private static let vendorNames = ["chatgpt": "ChatGPT", "claude": "Claude", "gemini": "Gemini",
                                      "grok": "Grok", "perplexity": "Perplexity"]
    private static let laneNames = ["official": "official", "channel": "channel", "ui_bridge": "UI bridge", "local": "local"]
}

struct FactoryAgent: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    /// "slug@team", or the slug; nodes name their assignee by this.
    let address: String
    let role: String?
    let state: String?
    let binding: FactoryAgentBinding?
    let proof: FactoryProof?
    let currentNode: FactoryNodeRef?
    /// Terminal bots only.
    let pane: Pane?
    let reach: [String]

    struct Pane: Decodable, Hashable, Sendable {
        let id: String
        let attachable: Bool
    }

    private enum CodingKeys: String, CodingKey { case id, name, address, role, state, binding, proof, currentNode, pane, reach }

    /// A Terminal bot whose pane is running can be taken over (TeamLanes NodeDetail).
    var attachablePane: Pane? {
        binding?.type == "terminal" && pane?.attachable == true ? pane : nil
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? "Bot"
        address = (try? c.decodeIfPresent(String.self, forKey: .address)) ?? id
        role = try? c.decodeIfPresent(String.self, forKey: .role)
        state = try? c.decodeIfPresent(String.self, forKey: .state)
        binding = try? c.decodeIfPresent(FactoryAgentBinding.self, forKey: .binding)
        proof = try? c.decodeIfPresent(FactoryProof.self, forKey: .proof)
        currentNode = try? c.decodeIfPresent(FactoryNodeRef.self, forKey: .currentNode)
        pane = try? c.decodeIfPresent(Pane.self, forKey: .pane)
        reach = (try? c.decodeIfPresent([String].self, forKey: .reach)) ?? []
    }
}

struct FactoryTeam: Decodable, Sendable {
    struct Edge: Decodable, Hashable, Sendable {
        let kind: String
        let from: String
        let to: String
    }

    let name: String
    let edges: [Edge]
}

/// One message between two bots (`GET /api/factory/deliveries`). `from` and
/// `preview` come with platform #3052; older records have neither.
struct FactoryDelivery: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let from: String?
    let to: String?
    let preview: String?
    let at: Date?

    private enum CodingKeys: String, CodingKey { case id, from, to, preview, at, createdAt, sender, receiver }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = (try? c.decode(String.self, forKey: .id)) ?? UUID().uuidString
        from = (try? c.decodeIfPresent(String.self, forKey: .from)) ?? (try? c.decodeIfPresent(String.self, forKey: .sender))
        to = (try? c.decodeIfPresent(String.self, forKey: .to)) ?? (try? c.decodeIfPresent(String.self, forKey: .receiver))
        preview = try? c.decodeIfPresent(String.self, forKey: .preview)
        if let text = (try? c.decodeIfPresent(String.self, forKey: .at)) ?? (try? c.decodeIfPresent(String.self, forKey: .createdAt)) {
            at = ISO8601DateFormatter().date(from: text)
        } else {
            at = nil
        }
    }
}

struct FactoryNodePage: Decodable, Sendable {
    struct ProofLine: Decodable, Hashable, Sendable {
        let line: String
        let checkedBy: String?
    }

    struct Spec: Decodable, Sendable {
        let intent: String?
        let miniRequirements: [String]?
        let proofContract: [ProofLine]?
    }

    struct File: Decodable, Hashable, Sendable {
        let path: String
    }

    struct Delivery: Decodable, Hashable, Sendable {
        let id: String?
        /// Sender and short text (platform #3052); nil from an older engine.
        let from: String?
        let preview: String?
    }

    let card: FactoryNodeCard
    let spec: Spec?
    let progressMd: String?
    let files: [File]?
    let deliveries: [Delivery]?
}

// MARK: - Client

final class BotProjectClient: @unchecked Sendable {
    static let shared = BotProjectClient()

    private let client: APIClient
    private let factoryBase: URL

    init(client: APIClient = .shared, factoryBase: URL = AppConfig.factoryBaseURL) {
        self.client = client
        self.factoryBase = factoryBase
    }

    private static func escape(_ id: String) -> String {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "/?#")
        return id.addingPercentEncoding(withAllowedCharacters: allowed) ?? id
    }

    private struct EmptyBody: Encodable {}

    // MARK: Coordinator

    func messages(projectId: String) async throws -> [ProjectMessage] {
        struct Envelope: Decodable { let messages: [ProjectMessage] }
        let envelope: Envelope = try await client.get(path: "projects/\(Self.escape(projectId))/messages")
        return envelope.messages
    }

    // MARK: Projects gaps (actions, merge, activity, visibility)

    private func projectPath(_ projectId: String) -> String { "projects/\(Self.escape(projectId))" }

    /// `GET projects/:id/actions/:actionId`: the card with fresh PR snapshots.
    func action(projectId: String, actionId: String) async throws -> ProjectActionPayload {
        try await client.gapRequest("GET", path: "\(projectPath(projectId))/actions/\(Self.escape(actionId))",
                                    body: Optional<EmptyBody>.none)
    }

    /// One PR the person approved to merge, with the head SHA they saw.
    struct ActionApproval: Encodable, Sendable {
        let repo: String
        let number: Int
        let headSha: String
    }

    /// `POST .../approve` (person only). A merge sends the PRs; a watch sends none (`{}`).
    func approveAction(projectId: String, actionId: String, prs: [ActionApproval]? = nil) async throws -> ProjectActionPayload {
        struct Body: Encodable {
            let prs: [ActionApproval]?
        }
        return try await client.gapRequest("POST", path: "\(projectPath(projectId))/actions/\(Self.escape(actionId))/approve",
                                           body: Body(prs: prs))
    }

    /// `POST .../deny` (person only).
    func denyAction(projectId: String, actionId: String) async throws -> ProjectActionPayload {
        try await client.gapRequest("POST", path: "\(projectPath(projectId))/actions/\(Self.escape(actionId))/deny",
                                    body: EmptyBody())
    }

    /// `POST projects/:id/merge-requests` (person only): makes a pending merge card.
    func requestMerge(projectId: String, threadIds: [String]? = nil) async throws -> ProjectMessage {
        struct Body: Encodable { let threadIds: [String]? }
        struct Envelope: Decodable { let message: ProjectMessage }
        let envelope: Envelope = try await client.gapRequest("POST", path: "\(projectPath(projectId))/merge-requests",
                                                             body: Body(threadIds: threadIds))
        return envelope.message
    }

    /// `GET projects/:id/activity?days=` (default 14, max 90).
    func activity(projectId: String, days: Int = 14) async throws -> ProjectActivity {
        try await client.gapRequest("GET", path: "\(projectPath(projectId))/activity?days=\(min(max(days, 1), 90))",
                                    body: Optional<EmptyBody>.none)
    }

    /// `PUT projects/:id/visibility` for a project on the user's computer.
    func setVisibility(projectId: String, visibility: ProjectVisibility) async throws -> ProjectVisibilityResult {
        struct Body: Encodable { let visibility: ProjectVisibility }
        return try await client.gapRequest("PUT", path: "\(projectPath(projectId))/visibility", body: Body(visibility: visibility))
    }

    // MARK: Threads

    func thread(id: String) async throws -> BotThread {
        struct Envelope: Decodable { let thread: BotThread }
        let envelope: Envelope = try await client.get(path: "threads/\(Self.escape(id))")
        return envelope.thread
    }

    /// A session made for a project's bot becomes a server thread in the
    /// project (bot-threads.ts `createBotThread`: `threadApi.create`).
    func adoptThread(botId: String, title: String, sessionId: String, projectId: String) async throws {
        struct Body: Encodable {
            let botId: String
            let title: String
            let sessionId: String
            let createdBy = "user"
            let projectId: String
        }
        try await client.post(path: "threads", body: Body(botId: botId, title: title, sessionId: sessionId, projectId: projectId))
    }

    /// ThreadResolvedBanner.tsx `reopenThread`.
    func reopenThread(_ thread: BotThread) async throws {
        struct Patch: Encodable { let status = "idle" }
        if thread.archived == true || thread.archivedAt != nil {
            try await client.post(path: "threads/\(Self.escape(thread.id))/unarchive", body: EmptyBody())
        }
        try await client.patch(path: "threads/\(Self.escape(thread.id))", body: Patch())
    }

    // MARK: Project record

    private struct ProjectRecord: Decodable {
        let instructions: String?
        let metadata: String?
    }

    private struct ProjectEnvelope: Decodable { let project: ProjectRecord }

    func instructions(projectId: String) async throws -> String {
        let envelope: ProjectEnvelope = try await client.get(path: "cowork/projects/\(Self.escape(projectId))")
        return envelope.project.instructions ?? ""
    }

    func saveInstructions(projectId: String, instructions: String) async throws {
        struct Body: Encodable {
            let instructions: String?
            func encode(to encoder: Encoder) throws {
                var c = encoder.container(keyedBy: CodingKeys.self)
                try c.encode(instructions, forKey: .instructions)
            }
            enum CodingKeys: String, CodingKey { case instructions }
        }
        let trimmed = instructions.trimmingCharacters(in: .whitespacesAndNewlines)
        try await client.patch(path: "cowork/projects/\(Self.escape(projectId))",
                               body: Body(instructions: trimmed.isEmpty ? nil : instructions))
    }

    func saveDetails(projectId: String, title: String, description: String) async throws {
        struct Body: Encodable {
            let title: String
            let description: String?
            func encode(to encoder: Encoder) throws {
                var c = encoder.container(keyedBy: CodingKeys.self)
                try c.encode(title, forKey: .title)
                try c.encode(description, forKey: .description)
            }
            enum CodingKeys: String, CodingKey { case title, description }
        }
        let trimmed = description.trimmingCharacters(in: .whitespacesAndNewlines)
        try await client.patch(path: "cowork/projects/\(Self.escape(projectId))",
                               body: Body(title: title, description: trimmed.isEmpty ? nil : description))
    }

    /// bot-projects.ts `setBotProjectFlags`: read the metadata, merge the two
    /// keys, write it back whole so migrated files and the guide survive.
    func setFlags(projectId: String, favorite: Bool? = nil, archived: Bool? = nil) async throws {
        struct Body: Encodable { let metadata: String }
        let path = "cowork/projects/\(Self.escape(projectId))"
        let envelope: ProjectEnvelope = try await client.get(path: path)
        var metadata: [String: JSONValue] = [:]
        if let raw = envelope.project.metadata?.data(using: .utf8),
           let parsed = try? JSONDecoder().decode([String: JSONValue].self, from: raw) {
            metadata = parsed
        }
        if let favorite { metadata["favorite"] = .bool(favorite) }
        if let archived { metadata["archived"] = .bool(archived) }
        let encoded = String(decoding: try JSONEncoder().encode(metadata), as: UTF8.self)
        try await client.patch(path: path, body: Body(metadata: encoded))
    }

    // MARK: Delegate

    private func delegatePath(_ projectId: String) -> String { "projects/\(Self.escape(projectId))/delegate" }

    func delegateBoard(projectId: String) async throws -> DelegateBoard {
        try await client.get(path: delegatePath(projectId))
    }

    func addDelegateTask(projectId: String, title: String, estimateMin: Int?) async throws -> DelegateBoard {
        struct Body: Encodable {
            let title: String
            let estimateMin: Int?
        }
        return try await client.post(path: "\(delegatePath(projectId))/tasks", body: Body(title: title, estimateMin: estimateMin))
    }

    func removeDelegateTask(projectId: String, taskId: String) async throws {
        try await client.delete(path: "\(delegatePath(projectId))/tasks/\(Self.escape(taskId))")
    }

    func assignDelegateTask(projectId: String, taskId: String, to target: DelegateAssignTarget) async throws {
        struct Subagent: Encodable { let name: String }
        struct Body: Encodable {
            var workerId: String?
            var startSubagent: Subagent?
        }
        var body = Body()
        switch target {
        case .worker(let id): body.workerId = id
        case .startSubagent(let name): body.startSubagent = Subagent(name: name)
        }
        try await client.post(path: "\(delegatePath(projectId))/tasks/\(Self.escape(taskId))/assign", body: body)
    }

    func setDelegateAuto(projectId: String, auto: Bool) async throws {
        struct Body: Encodable { let auto: Bool }
        try await client.put(path: "\(delegatePath(projectId))/auto", body: Body(auto: auto))
    }

    // MARK: Status

    private func statusPath(_ projectId: String) -> String { "cowork/projects/\(Self.escape(projectId))/status" }

    func status(projectId: String) async throws -> ProjectStatusRecord {
        struct Envelope: Decodable { let status: ProjectStatusRecord }
        let envelope: Envelope = try await client.get(path: statusPath(projectId))
        return envelope.status
    }

    /// People edit the page as "you" (project-status.ts). Answers with the
    /// page as it now stands.
    func patchStatus(projectId: String, section: String? = nil, text: String? = nil, state: String? = nil,
                     done: Bool? = nil, proofUrl: String? = nil) async throws -> ProjectStatusRecord {
        struct Body: Encodable {
            let by = "you"
            let section: String?
            let text: String?
            let state: String?
            let done: Bool?
            let proof_url: String?
        }
        struct Envelope: Decodable { let status: ProjectStatusRecord }
        var request = try await client.authorizedRequest(path: statusPath(projectId), method: "PATCH")
        request.httpBody = try JSONEncoder().encode(Body(section: section, text: text, state: state, done: done, proof_url: proofUrl))
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
        return try JSONDecoder().decode(Envelope.self, from: data).status
    }

    /// `POST cowork/projects/:id/close`: closes the project, or reopens it
    /// with `reopen`. Closing pauses the project's routines; reopening restarts them.
    func closeProject(projectId: String, outcome: String, lessons: String, reopen: Bool) async throws -> ProjectStatusRecord {
        struct Body: Encodable {
            let by = "you"
            let outcome: String
            let lessons: String
            let reopen: Bool
        }
        struct Envelope: Decodable { let status: ProjectStatusRecord }
        let envelope: Envelope = try await client.post(
            path: "cowork/projects/\(Self.escape(projectId))/close",
            body: Body(outcome: outcome, lessons: lessons, reopen: reopen)
        )
        return envelope.status
    }

    // MARK: Start a team (web bots/templates/apply.ts useTeamTemplate)

    /// `POST /api/v1/cowork/projects` { title, description, metadata } (apply.ts:155); returns the project id.
    func createProject(title: String, description: String, metadata: String) async throws -> String {
        struct Body: Encodable { let title: String; let description: String; let metadata: String }
        struct Created: Decodable {
            struct Project: Decodable { let id: String }
            let project: Project?
            let id: String?
        }
        let created: Created = try await client.post(path: "cowork/projects", body: Body(title: title, description: description, metadata: metadata))
        guard let id = created.project?.id ?? created.id else { throw URLError(.cannotParseResponse) }
        return id
    }

    /// `PUT /api/v1/projects/:id/bots` { botIds } (apply.ts:162).
    func setProjectBots(projectId: String, botIds: [String]) async throws {
        struct Body: Encodable { let botIds: [String] }
        try await client.put(path: "projects/\(Self.escape(projectId))/bots", body: Body(botIds: botIds))
    }

    /// `POST /api/v1/threads` (threadApi.create, apply.ts:172); returns the thread id.
    func createThread(_ thread: TeamThreadDraft) async throws -> String {
        struct Created: Decodable {
            struct Thread: Decodable { let id: String }
            let thread: Thread
        }
        let created: Created = try await client.post(path: "threads", body: thread)
        return created.thread.id
    }

    /// `POST /api/v1/projects/:id/start` { threads: [{ threadId, text }] } (coordinator.ts:61,
    /// startProjectThreads): the coordinator starts the threads in the background.
    /// Returns the thread ids it accepted plus those already working.
    @discardableResult
    func startThreads(projectId: String, threads: [(threadId: String, text: String)]) async throws -> [String] {
        struct Item: Encodable { let threadId: String; let text: String }
        struct Body: Encodable { let threads: [Item] }
        struct Result: Decodable { let accepted: [String]?; let skipped: [String]? }
        let r: Result = try await client.post(
            path: "projects/\(Self.escape(projectId))/start",
            body: Body(threads: threads.map { Item(threadId: $0.threadId, text: $0.text) }))
        return (r.accepted ?? []) + (r.skipped ?? [])
    }

    // MARK: Routines

    func routines(projectId: String) async throws -> [ProjectRoutineRow] {
        let all: [ProjectRoutineRow] = try await client.get(path: "automation/routines")
        return all.filter { $0.belongs(to: projectId) }
    }

    // MARK: Memory

    /// useProjectMemory: facts whose source observation came from one of the
    /// project's sessions.
    func memoryFacts(sessionIds: Set<String>) async throws -> [String] {
        guard !sessionIds.isEmpty else { return [] }
        struct Observation: Decodable {
            let id: String
            let session_id: String?
        }
        struct Fact: Decodable {
            let fact: String
            let source_observation_id: String?
        }
        struct Observations: Decodable { let observations: [Observation]? }
        struct Facts: Decodable { let facts: [Fact]? }
        let observations: Observations = try await client.get(path: "memory/v2/observations?limit=500")
        let facts: Facts = try await client.get(path: "memory/v2/facts?limit=500")
        let own = Set((observations.observations ?? []).filter { $0.session_id.map(sessionIds.contains) ?? false }.map(\.id))
        return (facts.facts ?? []).filter { $0.source_observation_id.map(own.contains) ?? false }.map(\.fact)
    }

    // MARK: Templates

    func saveTeamTemplate(visibility: String, template: [String: JSONValue]) async throws {
        struct Body: Encodable {
            let kind = "team"
            let visibility: String
            let template: [String: JSONValue]
        }
        try await client.post(path: "templates", body: Body(visibility: visibility, template: template))
    }

    // MARK: Project workspaces (a Chat project's coordinator)

    private struct Registration: Decodable { let projectId: String }

    /// The coordinator project behind a Chat project, once registered; nil
    /// until the first send registers it (`project workspace not found`).
    func workspaceProjectId(key: String) async throws -> String? {
        do {
            let registration: Registration = try await client.get(path: "project-workspaces/\(Self.escape(key))")
            return registration.projectId
        } catch let error where error.localizedDescription.localizedCaseInsensitiveContains("not found") {
            return nil
        }
    }

    func registerWorkspace(key: String, nativeId: String, mode: String, title: String, description: String?,
                           directory: String? = nil) async throws -> String {
        struct Settings: Encodable {
            let context: String
            let directory: String?
        }
        struct Body: Encodable {
            let nativeId: String
            let mode: String
            let title: String
            let description: String?
            let settings: Settings
        }
        var request = try await client.authorizedRequest(path: "project-workspaces/\(Self.escape(key))", method: "PUT")
        request.httpBody = try JSONEncoder().encode(Body(
            nativeId: nativeId, mode: mode, title: title, description: description,
            settings: Settings(context: description ?? "", directory: directory)
        ))
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
        return try JSONDecoder().decode(Registration.self, from: data).projectId
    }

    /// Moves a registered workspace to a working folder, or clears it. The PUT
    /// replaces the settings whole, so what's stored (models, permission modes)
    /// is read first and kept. Worker sessions take the folder from here.
    func setWorkspaceDirectory(key: String, nativeId: String, mode: String, title: String, description: String?,
                               directory: String?) async throws {
        struct Stored: Decodable { let settings: [String: JSONValue]? }
        struct Body: Encodable {
            let nativeId: String
            let mode: String
            let title: String
            let description: String?
            let settings: [String: JSONValue]
        }
        let path = "project-workspaces/\(Self.escape(key))"
        let stored: Stored = try await client.get(path: path)
        var settings = stored.settings ?? [:]
        if let directory {
            settings["directory"] = .string(directory)
        } else {
            settings.removeValue(forKey: "directory")
        }
        var request = try await client.authorizedRequest(path: path, method: "PUT")
        request.httpBody = try JSONEncoder().encode(Body(nativeId: nativeId, mode: mode, title: title, description: description, settings: settings))
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let (data, response) = try await client.send(request)
        try client.validate(response, data: data)
    }

    // MARK: Factory (lives on the user's allternit-api, like Agent Activity)

    private func factory<T: Decodable>(_ path: String, query: [URLQueryItem] = []) async throws -> T {
        let url = factoryBase.appendingPathComponent(path)
        let request = try await client.authorizedRequest(url: query.isEmpty ? url : url.appending(queryItems: query))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        return try JSONDecoder().decode(T.self, from: data)
    }

    /// Oldest first. Accepts a bare array or `{deliveries: [...]}`.
    func deliveries() async throws -> [FactoryDelivery] {
        struct Envelope: Decodable { let deliveries: [FactoryDelivery] }
        let list: [FactoryDelivery]
        if let envelope: Envelope = try? await factory("deliveries") { list = envelope.deliveries }
        else { list = try await factory("deliveries") }
        return list.sorted { ($0.at ?? .distantPast) < ($1.at ?? .distantPast) }
    }

    func campaign(projectId: String) async throws -> FactoryCampaign? {
        struct Envelope: Decodable { let campaigns: [FactoryCampaign] }
        let envelope: Envelope = try await factory("campaigns")
        return FactoryCampaign.forProject(envelope.campaigns, projectId: projectId)
    }

    func board(campaignId: String) async throws -> FactoryBoard {
        try await factory("campaigns/\(campaignId)/board")
    }

    func flow(dagId: String) async throws -> FactoryFlow {
        try await factory("dags/\(dagId)")
    }

    /// nil when the server has no job facts (an older one), or can't say right now.
    func jobFacts(dagId: String) async -> FactoryJobFacts? {
        try? await factory("job-facts", query: [URLQueryItem(name: "dagId", value: dagId)])
    }

    func node(dagId: String, nodeId: String) async throws -> FactoryNodePage {
        try await factory("nodes/\(dagId)/\(nodeId)")
    }

    // MARK: Save a run as a template (POST /api/factory/templates)

    /// A saved run. `finished` is false when some of its steps hadn't finished.
    struct SavedRunTemplate: Decodable, Sendable {
        struct FromRun: Decodable, Sendable { let finished: Bool }

        let id: String
        let steps: Int
        let fromRun: FromRun
    }

    /// The Factory's refusal, in its own words (API.md §2).
    struct FactoryRefusal: Error, Sendable {
        let status: Int
        let code: String?
        let fact: String
        let action: String
    }

    func saveRunAsTemplate(fromRun: String, id: String, force: Bool) async throws -> SavedRunTemplate {
        struct Body: Encodable {
            let fromRun: String
            let id: String
            let force: Bool
        }
        struct Answer: Decodable { let saved: SavedRunTemplate }
        struct Refusal: Decodable {
            struct Detail: Decodable {
                let code: String?
                let fact: String?
                let action: String?
            }
            let error: Detail
        }
        var request = try await client.authorizedRequest(url: factoryBase.appendingPathComponent("templates"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(Body(fromRun: fromRun, id: id, force: force))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        if let http = response as? HTTPURLResponse, !(200...299).contains(http.statusCode),
           let refusal = try? JSONDecoder().decode(Refusal.self, from: data) {
            throw FactoryRefusal(status: http.statusCode, code: refusal.error.code,
                                 fact: refusal.error.fact ?? "Couldn't save the template.",
                                 action: refusal.error.action ?? "Try again.")
        }
        try client.validate(response, data: data)
        return try JSONDecoder().decode(Answer.self, from: data).saved
    }

    // MARK: A Terminal bot's pane (lib/factory/panes.ts)

    /// `GET agents/:id/stream`: SSE of `screen` events, then one `gone`.
    func paneStream(agentId: String) async throws -> URLSession.AsyncBytes {
        var request = try await client.authorizedRequest(url: factoryBase.appendingPathComponent("agents/\(agentId)/stream"))
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        request.timeoutInterval = 3600
        let (bytes, response) = try await InstanceConnection.runtimeAPIBytes(for: request, session: client.session)
        try client.validate(response)
        return bytes
    }

    /// `POST agents/:id/input`: keystrokes, not a send.
    func paneInput(agentId: String, text: String?, keys: [String]?) async throws {
        struct Body: Encodable {
            let text: String?
            let keys: [String]?
        }
        var request = try await client.authorizedRequest(url: factoryBase.appendingPathComponent("agents/\(agentId)/input"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(Body(text: text, keys: keys))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
    }

    /// `useFactoryTeamFor`: the project's bots that are in the Factory, and
    /// the edges between them across every team.
    func team(botIds: [String]) async throws -> (agents: [FactoryAgent], edges: [FactoryTeam.Edge]) {
        struct Agents: Decodable { let agents: [FactoryAgent] }
        struct Teams: Decodable { let teams: [FactoryTeam] }
        let ids = Set(botIds)
        let agents: Agents = try await factory("agents")
        let members = agents.agents.filter { ids.contains($0.id) }
        let memberIds = Set(members.map(\.id))
        let teams: Teams? = try? await factory("teams")
        var seen = Set<FactoryTeam.Edge>()
        var edges: [FactoryTeam.Edge] = []
        for team in teams?.teams ?? [] {
            for edge in team.edges where memberIds.contains(edge.from) && memberIds.contains(edge.to) && !seen.contains(edge) {
                seen.insert(edge)
                edges.append(edge)
            }
        }
        return (members, edges)
    }
}

/// The body of `POST /api/v1/threads` for one plan step (web CreateThreadInput).
struct TeamThreadDraft: Encodable, Equatable, Sendable {
    struct Todo: Encodable, Equatable, Sendable { let text: String; let state: String }
    let botId: String
    let title: String
    let projectId: String
    let kind: String
    let objective: String
    let successCriteria: String?
    let todo: [Todo]?
    let status: String
    let dependsOn: [String]
    let createdBy: String
}
