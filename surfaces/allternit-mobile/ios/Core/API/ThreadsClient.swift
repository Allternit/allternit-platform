import Foundation

/// Client for bot threads (`cmd/allternit-api/src/thread_routes.rs`,
/// `/api/v1/threads`) — the same thread objects Desktop's Threads panel shows
/// (spec P9.2). Goes through `APIClient.shared` like `ProjectsClient`.
final class ThreadsClient: @unchecked Sendable {
    static let shared = ThreadsClient()

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    /// A bot's threads, resolved ones included (`{ threads: [...] }`).
    func listThreads(botId: String) async throws -> [BotThread] {
        let escaped = botId.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? botId
        let response: BotThreadListResponse = try await client.get(path: "threads?botId=\(escaped)&includeResolved=true")
        return response.threads.filter { !$0.incognito }
    }

    /// `POST threads/:id/approve-result` — approves the thread's current result;
    /// the server then starts the steps waiting on it.
    func approveResult(threadId: String, resultRevision: Int) async throws {
        struct Body: Encodable { let resultRevision: Int }
        struct Reply: Decodable { let approved: Bool? }
        let escaped = threadId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? threadId
        let _: Reply = try await client.post(path: "threads/\(escaped)/approve-result", body: Body(resultRevision: resultRevision))
    }

    /// `POST threads/:id/pull-request`: asks the thread's worker to open a PR (202 `{turnId}`).
    /// Throws `ProjectsGapError` `.noBranch` / `.turnRunning`.
    func createPullRequest(threadId: String, draft: Bool = false) async throws -> String {
        struct Body: Encodable { let draft: Bool }
        struct Reply: Decodable { let turnId: String }
        let escaped = threadId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? threadId
        let reply: Reply = try await client.gapRequest("POST", path: "threads/\(escaped)/pull-request", body: Body(draft: draft))
        return reply.turnId
    }

    /// `GET threads/:id/environment`: where the thread runs and what it can use.
    func environment(threadId: String) async throws -> ThreadEnvironment {
        let escaped = threadId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? threadId
        return try await client.gapRequest("GET", path: "threads/\(escaped)/environment", body: Optional<String>.none)
    }
}

/// A pull request linked to a thread (`BotThread.prs`, synthesis `threadRefs`).
struct ThreadPrRef: Decodable, Hashable, Sendable {
    let repo: String
    let number: Int
    let url: String?
    /// "open" | "closed" | "merged" | "draft"
    let state: String?
    /// "passing" | "failing" | "running" | "none"
    let checks: String?
    let headSha: String?

    /// "open · checks passing"
    var statusText: String {
        [state, checks.flatMap { $0 == "none" || $0.isEmpty ? nil : "checks \($0)" }].compactMap { $0 }.joined(separator: " · ")
    }
}

/// Who gave an order, on threads and Factory jobs. Set by the server; older
/// servers send none, and `kind: "unknown"` means it was not recorded.
struct OrderedBy: Decodable, Hashable, Sendable {
    /// "person" | "bot" | "unknown"
    let kind: String?
    let name: String?
    /// "chat" | "routine" | "mention" | "coordinator" | "phone" | "outside_app" | "terminal"
    let via: String?

    private static let viaWords = [
        "chat": "chat", "routine": "a routine", "mention": "a mention", "coordinator": "the project lead",
        "phone": "phone", "outside_app": "an outside app", "terminal": "the terminal",
    ]

    /// "Ann · chat", or "Not recorded" (web `orderText`). Never a raw id, and never a guess.
    var text: String {
        let trimmed = name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let named = trimmed.isEmpty ? nil : trimmed
        let who: String
        switch kind {
        case "person": who = named ?? "A person"
        case "bot": who = named ?? "A bot"
        default: return "Not recorded"
        }
        return [who, via.flatMap { Self.viaWords[$0] }].compactMap { $0 }.joined(separator: " · ")
    }
}

/// `GET threads/:id/environment`. Rows the server cannot establish are omitted; hide them.
struct ThreadEnvironment: Decodable, Hashable, Sendable {
    struct RunsOn: Decodable, Hashable, Sendable {
        /// "local" | "cloud" | "terminal" | "vendor"
        let kind: String
        let label: String
        let computerId: String?
        let online: Bool?
    }
    struct Skill: Decodable, Hashable, Sendable { let id: String; let name: String }
    struct Memory: Decodable, Hashable, Sendable { let scope: String; let count: Int? }
    struct Connector: Decodable, Hashable, Sendable { let id: String; let name: String; let connected: Bool }
    struct Sandbox: Decodable, Hashable, Sendable { let mode: String }
    struct Tools: Decodable, Hashable, Sendable {
        let skills: [Skill]?
        let memory: Memory?
        let connectors: [Connector]?
        let sandbox: Sandbox?
    }
    let runsOn: RunsOn?
    let tools: Tools?
}

/// One step of a thread's checklist: done, active (the one it's on) or pending.
struct ThreadTodo: Decodable, Hashable {
    let text: String
    let state: String
}

struct BotThreadListResponse: Decodable {
    let threads: [BotThread]
}

struct BotThread: Decodable, Identifiable, Hashable {
    let id: String
    let botId: String
    let title: String
    /// The title without a routine run's `[bot:<name>] ` owner tag (web
    /// chatSessionTitle): lists and headers show this.
    var displayTitle: String { AutomationScheduleLogic.displayName(title) }
    let kind: String
    let incognito: Bool
    let status: String
    let group: String
    let statusLine: String?
    let progress: [Int]
    let currentSessionId: String?
    let generation: Int
    let lastActivityAt: String
    /// "user" | "bot" | "import" … — main chat threads are `standing` +
    /// `import` + "Main chat" (web lib/bots/threads.ts isMainChatThread).
    var createdBy: String? = nil
    var projectId: String? = nil
    /// The bot's checklist for this thread (lib/bots/threads.ts ThreadTodo).
    var todo: [ThreadTodo]? = nil
    var summary: String? = nil
    /// Thread ids this one waits on (the plan graph, ThreadGraph.tsx).
    var dependsOn: [String]? = nil
    /// Approval gate (older servers omit these; absent decodes as 0/nil/false).
    var resultRevision: Int? = nil
    var approvedRevision: Int? = nil
    var needsApproval: Bool? = nil
    /// Dependency id -> "result" | "approval".
    var dependencyConditions: [String: String]? = nil
    /// "bot" | "subagent" | "terminal" | "vendor" (work views; older servers omit).
    var workerKind: String? = nil
    /// "short" shows Approve on the card, "document" shows Review; nil = no result yet.
    var resultKind: String? = nil
    var archived: Bool? = nil
    var archivedAt: String? = nil
    /// Projects gaps (older servers omit these): worktree branch, linked PRs, artifact count.
    var branch: String? = nil
    var prs: [ThreadPrRef]? = nil
    var artifactCount: Int? = nil
    var createdAt: String? = nil
    var orderedBy: OrderedBy? = nil

    /// Waiting on the owner's approval of this thread's current result.
    var awaitsApproval: Bool { needsApproval == true }

    /// Counts toward "Needs you": waiting on you, or its result needs approval.
    var isWaitingOnYou: Bool { group == "waiting" || awaitsApproval }

    /// Ids of the threads this one waits on through an approval edge.
    var approvalDependencyIds: [String] {
        (dependsOn ?? []).filter { dependencyConditions?[$0] == "approval" }
    }

    var isMainChat: Bool {
        kind == "standing" && createdBy == "import" && title == "Main chat"
    }

    /// Waiting on you first, then working, queued, idle, resolved.
    var groupOrder: Int {
        ["waiting", "working", "queued", "idle", "resolved"].firstIndex(of: group) ?? 3
    }

    var progressLabel: String? {
        guard progress.count == 2, progress[1] > 0 else { return nil }
        return "\(progress[0])/\(progress[1])"
    }
}
