import Foundation

/// One tool call in an assistant reply, as the tool calls rail draws it
/// (port of the web ProcessBlock's tool step, ai #850). Built from the
/// session-worker's tool parts while streaming and from `metadata.parts`
/// on a reloaded chat.
struct ToolCallRecord: Identifiable, Equatable, Sendable {
    enum State: String, Equatable, Sendable {
        case running
        case done
        case failed
    }

    let id: String
    var toolName: String
    var state: State
    var jobRef: String? = nil
    /// String-valued input fields (description, subagent_type, path, …).
    var input: [String: String] = [:]
    var title: String? = nil
    var error: String? = nil
    var startedAt: Date? = nil
    var finishedAt: Date? = nil
    /// The tool's result text (message_agent: where the delivery receipt comes from).
    var output: String? = nil
    /// run_code: files the run produced + its summary (nil on old runtimes).
    var runCode: RunCodeResult? = nil
    /// send_user_message: the message and files the agent sent its user.
    var userMessage: AgentUserMessage? = nil
    /// automation: the scheduled task the call made or changed.
    var automation: AgentAutomationResult? = nil
    /// lookup: the fact card (weather, time zones, conversion, …) drawn under the reply.
    var lookupCard: AnswerCardEnvelope? = nil
    /// The nine gap tools' result metadata (worktree, second opinion, PR
    /// comments, status, feedback, location, voice, end chat).
    var gap: GapToolMetadata? = nil
    /// The tool part's `metadata` object as raw JSON text (nil when none).
    /// connector_suggest and settings read their cards from it.
    var metadata: String? = nil
    /// media_generate: the engine picture or GIF (data URL) folded onto this call from an
    /// assistant file part with source `tool-call://<id>`. The finished card reads it first.
    var attachedImageURL: String? = nil

    /// How long the call ran; live calls count up to `now`.
    func elapsed(now: Date = Date()) -> TimeInterval? {
        guard let startedAt else { return nil }
        let end = finishedAt ?? (state == .running ? now : nil)
        return end.map { max(0, $0.timeIntervalSince(startedAt)) }
    }

    var summary: ToolDescription { ToolDescriber.describe(self) }

    /// A subagent spawn (Task / Agent / delegate tools) — web `isAgentStep`.
    var isAgentStep: Bool { ToolDescriber.isAgentTool(toolName) }

    /// The computer toolset's `run_subtask` / `run_parallel` (the member is the tool's own
    /// name or rides in `input.action`). Drawn as a computer subagent line (Agents wall P9).
    var isComputerSubagent: Bool {
        let n = ToolDescriber.normalized(toolName)
        let members: Set<String> = ["runsubtask", "runskill", "runparallel"]
        if members.contains(where: { n.hasSuffix($0) }) { return true }
        let action = ToolDescriber.normalized(input["action"] ?? input["member"] ?? "")
        return n.contains("computer") && members.contains(action)
    }

    /// The result JSON; also reads a `content[0].text` wrapper.
    private var outputJSON: [String: Any]? {
        func parse(_ t: String) -> [String: Any]? {
            t.data(using: .utf8).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        }
        guard let o = output, var j = parse(o) else { return nil }
        if j["run_id"] == nil, let c = j["content"] as? [[String: Any]], let t = c.first?["text"] as? String, let inner = parse(t) { j = inner }
        return j
    }

    /// The child's own run id (`sess_9:t1a2b3c4`), from the tool RESULT. Never the
    /// input's `run_id`: that is the parent (the gizzi session). Nil until the result arrives.
    var computerRunId: String? {
        for v in [outputJSON?["run_id"] as? String, outputJSON?["child_run_id"] as? String] {
            if let v, !v.isEmpty { return v }
        }
        return nil
    }

    var computerOutputStatus: String? { outputJSON?["status"] as? String }

    /// The child's report back, when the result has one.
    var computerOutputMessage: String? {
        if let j = outputJSON { return (j["message"] as? String) ?? (j["summary"] as? String) }
        return nil
    }

    /// Delivery receipt for a message_agent call: "Queued", "Queued · Pushed", "Delivered",
    /// "Read", "Answered", "Held", "Failed". Mirrors the web ReceiptChip (allternit-ai
    /// ReceiptChip.tsx) so every surface says the same words. Nil for other tools.
    var receiptLabel: String? {
        guard ToolDescriber.normalized(toolName) == "messageagent", let text = output, !text.isEmpty else { return nil }
        if text.hasPrefix("Held:") { return "Held: loop guard" }
        if text.contains("couldn't finish it") { return "Failed" }
        if text.contains(" replied (thread") { return "Answered" }
        if text.contains(" started on it (thread") { return "Delivered · Read" }
        if text.range(of: #": pushed\b"#, options: .regularExpression) != nil { return "Queued · Pushed" }
        if text.range(of: #": delivered\b"#, options: .regularExpression) != nil { return "Delivered" }
        if text.range(of: #": queued\b|^stored in |delivered to .* inbox"#, options: .regularExpression) != nil { return "Queued" }
        if text.range(of: #": (failed|refused)\b"#, options: .regularExpression) != nil { return "Failed" }
        return nil
    }

    /// Todo/plan tool calls stay off the rail (Progress lives elsewhere).
    var isTodo: Bool {
        let name = ToolDescriber.normalized(toolName)
        return name.contains("todo") || name == "planwrite"
    }
}

// MARK: - Building records

extension ToolCallRecord {
    /// History: `metadata.parts` tool parts → records.
    static func fromHistory(_ parts: [AgentSessionMessage.Part]) -> [ToolCallRecord] {
        parts.enumerated().compactMap { index, part in
            guard part.type == "tool", let name = part.tool, !name.isEmpty else { return nil }
            let state: State
            switch part.state?.status {
            case "error": state = .failed
            case "pending", "running": state = .running
            default: state = .done
            }
            return ToolCallRecord(
                id: part.callID ?? part.id ?? "\(name)-\(index)",
                toolName: name,
                state: state,
                jobRef: part.jobRef,
                input: part.state?.input ?? [:],
                title: part.state?.title,
                error: part.state?.error,
                startedAt: part.state?.startedAt,
                finishedAt: part.state?.finishedAt,
                output: part.state?.output?.value as? String,
                runCode: name == "run_code" ? RunCodeResult(files: part.files, run: part.run) : nil,
                userMessage: name == AgentUserMessage.toolName ? part.state?.userMessage : nil,
                automation: name == AgentAutomationResult.toolName ? part.state?.automation : nil,
                lookupCard: name == LookupToolMetadata.toolName ? part.state?.lookup?.card : nil,
                gap: GapToolMetadata.decode(toolName: name, json: part.state?.metadata),
                metadata: part.state?.metadata
            )
        }
    }
}

extension MessageRecord {
    /// Inserts or updates one tool call from a stream frame. Keeps the
    /// first-seen start time when the runtime sends none.
    mutating func upsertToolCall(id: String, name: String, state: ToolCallRecord.State, detail: AgentChatEvent.ToolDetail?, runCode: RunCodeResult? = nil) {
        let now = Date()
        if let index = toolCalls.firstIndex(where: { $0.id == id }) {
            var call = toolCalls[index]
            call.toolName = name.isEmpty ? call.toolName : name
            call.state = state
            if let detail {
                call.jobRef = detail.jobRef ?? call.jobRef
                if let out = detail.output { call.output = out }
                if !detail.input.isEmpty { call.input = detail.input }
                call.title = detail.title ?? call.title
                call.error = detail.error ?? call.error
                call.startedAt = detail.startedAt ?? call.startedAt
                call.finishedAt = detail.finishedAt ?? call.finishedAt
                if let message = detail.userMessage { call.userMessage = message }
                if let automation = detail.automation { call.automation = automation }
                if let card = detail.lookupCard { call.lookupCard = card }
                if let gap = detail.gap { call.gap = gap }
                if let metadata = detail.metadata { call.metadata = metadata }
            }
            if state != .running, call.finishedAt == nil { call.finishedAt = now }
            if let runCode { call.runCode = runCode }
            toolCalls[index] = call
        } else {
            toolCalls.append(ToolCallRecord(
                id: id,
                toolName: name,
                state: state,
                jobRef: detail?.jobRef,
                input: detail?.input ?? [:],
                title: detail?.title,
                error: detail?.error,
                startedAt: detail?.startedAt ?? now,
                finishedAt: detail?.finishedAt ?? (state == .running ? nil : now),
                output: detail?.output,
                runCode: runCode,
                userMessage: detail?.userMessage,
                automation: detail?.automation,
                lookupCard: detail?.lookupCard,
                gap: detail?.gap,
                metadata: detail?.metadata
            ))
        }
    }
}

// MARK: - Describing a step

/// What a step's row says: the verb, what it acted on, and an SF Symbol.
struct ToolDescription: Equatable, Sendable {
    var verb: String
    var detail: String
    var symbol: String
    /// Subagent type slug for agent steps ("explore", "general-purpose").
    var subagent: String? = nil
}

/// Port of the web `describeTool` (describe-tool.ts), trimmed to what a
/// phone row shows.
enum ToolDescriber {
    static func normalized(_ name: String) -> String {
        var n = name.lowercased()
        if n.hasPrefix("tool-") { n.removeFirst(5) }
        if let range = n.range(of: "__", options: .backwards) { n = String(n[range.upperBound...]) }
        return n.replacingOccurrences(of: "_", with: "").replacingOccurrences(of: "-", with: "").replacingOccurrences(of: ".", with: "")
    }

    static func isAgentTool(_ name: String) -> Bool {
        let raw = name.lowercased().replacingOccurrences(of: "tool-", with: "")
        if raw == "task" || raw == "agent" || raw.contains("subagent") { return true }
        return ["delegate_task", "spawn_agent", "collab_spawn", "collab_agent_spawn"].contains(raw)
    }

    /// The call's `label` input (a computer tool's `step`) names what it does for the person watching, so it wins over the generic verb. Agent steps keep their subagent title.
    static func describe(_ call: ToolCallRecord) -> ToolDescription {
        var base = describeBase(call)
        guard !isAgentTool(call.toolName) else { return base }
        let isComputer = ["computer", "computerv2", "browser"].contains(normalized(call.toolName))
        let keys = isComputer ? ["step", "label"] : ["label"]
        for key in keys {
            if let t = call.input[key]?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty {
                base.verb = firstLine(t)
                break
            }
        }
        return base
    }

    private static func describeBase(_ call: ToolCallRecord) -> ToolDescription {
        let running = call.state == .running
        let name = normalized(call.toolName)
        let inp = call.input
        func s(_ keys: String...) -> String {
            for key in keys { if let v = inp[key]?.trimmingCharacters(in: .whitespacesAndNewlines), !v.isEmpty { return firstLine(v) } }
            return ""
        }
        let path = s("file_path", "filePath", "path", "filename")
        let url = s("url", "href")
        let command = s("command", "cmd", "script")
        let query = s("query", "q", "search", "pattern")

        if SkillResult.isLoadSkill(call.toolName) {
            let parsed = SkillResult.parse(call.output ?? "")
            let id = parsed?.id ?? s("id")
            if call.state == .running { return ToolDescription(verb: "Loading skill \u{00B7} \(id)", detail: "", symbol: "sparkles") }
            if call.state == .failed {
                let from = parsed?.from ?? ""
                let code = SkillResult.code(in: call.error) ?? SkillResult.code(in: call.output) ?? ""
                return ToolDescription(verb: "Couldn't load skill", detail: SkillResult.reason(code: code, from: from.isEmpty ? "the server" : from), symbol: "sparkles")
            }
            let from = parsed?.from ?? ""
            return ToolDescription(verb: "Loaded skill \u{00B7} \(SkillNames.name(for: id))", detail: from.isEmpty ? "" : "from \(from)", symbol: "sparkles")
        }

        if isAgentTool(call.toolName) {
            let subagent = s("subagent_type", "agent", "subagent", "agent_role", "role", "agent_type")
            let detail = s("description").isEmpty ? String(s("prompt", "message", "task").prefix(80)) : s("description")
            return ToolDescription(verb: SubagentNames.title(for: subagent.isEmpty ? nil : subagent), detail: detail, symbol: "person.2.fill", subagent: subagent.isEmpty ? "agent" : subagent)
        }
        if name == "memorylist" {
            return ToolDescription(verb: "Listed memories", detail: s("path", "query"), symbol: "brain")
        }
        if name == "memorywrite" || name == "memoryedit" {
            if call.state == .failed || (call.error ?? "").lowercased().contains("stale") || (call.error ?? "").lowercased().contains("changed") {
                return ToolDescription(verb: "Memory edit refused \u{2014} it changed", detail: s("path"), symbol: "brain")
            }
            return ToolDescription(verb: running ? "Editing a memory" : "Edited a memory", detail: s("path", "text"), symbol: "brain")
        }
        if name == "threadread" { return ToolDescription(verb: "Read a past chat", detail: s("thread_id", "id"), symbol: "bubble.left.and.text.bubble.right") }
        if name == "threadrecent" { return ToolDescription(verb: "Checked recent chats", detail: "", symbol: "bubble.left.and.text.bubble.right") }
        if name == "threadwait" { return ToolDescription(verb: "Waited on chats", detail: "", symbol: "bubble.left.and.text.bubble.right") }
        if name == "resource" { return ToolDescription(verb: "Read saved output", detail: s("id", "uri", "path"), symbol: "doc.text") }
        if name.contains("websearch") || name.contains("googlesearch") || name == "search" {
            return ToolDescription(verb: running ? "Searching the web" : "Searched the web", detail: query, symbol: "globe")
        }
        if name.contains("fetch") || name.contains("browseurl") || name.contains("readurl") || name.contains("webpage") || name.contains("scrape") || (!url.isEmpty && path.isEmpty && command.isEmpty) {
            return ToolDescription(verb: running ? "Reading" : "Read", detail: shortURL(url), symbol: "doc.richtext")
        }
        if name.contains("bash") || name.contains("shell") || name.contains("terminal") || name.contains("exec") || name.contains("runcode") {
            let description = s("description")
            if !description.isEmpty { return ToolDescription(verb: description, detail: "", symbol: "terminal") }
            return ToolDescription(verb: running ? "Running" : "Ran", detail: command, symbol: "terminal")
        }
        if name.contains("multiedit") || name.contains("strreplace") || name.contains("editfile") || name == "edit" || name == "patch" {
            return ToolDescription(verb: running ? "Editing" : "Edited", detail: basename(path), symbol: "pencil")
        }
        if name.contains("writefile") || name.contains("createfile") || name == "write" {
            return ToolDescription(verb: running ? "Creating" : "Created", detail: basename(path), symbol: "doc.badge.plus")
        }
        if name.contains("readfile") || name == "read" || name == "view" {
            return ToolDescription(verb: running ? "Reading" : "Read", detail: basename(path), symbol: "doc.text")
        }
        if name.contains("grep") || name.contains("searchcode") {
            return ToolDescription(verb: running ? "Searching code" : "Searched code", detail: query, symbol: "magnifyingglass")
        }
        if name.contains("glob") || name.contains("findfiles") || name.contains("listfiles") || name == "ls" || name == "list" {
            return ToolDescription(verb: running ? "Finding files" : "Found files", detail: query.isEmpty ? path : query, symbol: "folder")
        }
        if name == "agentbatch" {
            return ToolDescription(verb: running ? "Running a batch over a spreadsheet" : "Ran a batch over a spreadsheet", detail: "", symbol: "tablecells")
        }
        if name == "sleep" {
            return ToolDescription(verb: running ? "Waiting" : "Waited", detail: s("reason"), symbol: "hourglass")
        }
        if name.contains("memory") {
            return ToolDescription(verb: running ? "Using Memory Drive" : "Used Memory Drive", detail: s("query", "text"), symbol: "brain")
        }
        if name == "messageagent" {
            let target = s("target").replacingOccurrences(of: "@", with: "")
            return ToolDescription(verb: running ? "Handing to" : "Handed to", detail: target, symbol: "arrowshape.turn.up.right")
        }
        if name == "question" || name.contains("askuser") {
            return ToolDescription(verb: running ? "Asking you" : "Asked you", detail: s("question"), symbol: "questionmark.bubble")
        }
        let label = call.title.flatMap { $0.isEmpty ? nil : $0 } ?? humanize(call.toolName)
        let firstString = inp.values.sorted().first.map(firstLine) ?? ""
        return ToolDescription(verb: "\(running ? "Using" : "Used") \(label)", detail: String(firstString.prefix(120)), symbol: "wrench.and.screwdriver")
    }

    private static func firstLine(_ text: String) -> String {
        String(text.split(separator: "\n", omittingEmptySubsequences: true).first ?? "").trimmingCharacters(in: .whitespaces)
    }

    private static func basename(_ path: String) -> String {
        path.split(separator: "/").last.map(String.init) ?? path
    }

    private static func shortURL(_ url: String) -> String {
        guard let components = URLComponents(string: url), let host = components.host else { return url }
        let host2 = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        return components.path.count > 1 ? "\(host2)\(components.path)" : host2
    }

    /// "mcp__github__list_issues" → "List issues"; "webfetch" → "Webfetch".
    static func humanize(_ raw: String) -> String {
        var name = raw
        if let range = name.range(of: "__", options: .backwards) { name = String(name[range.upperBound...]) }
        let words = name.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
        guard let first = words.first else { return "a tool" }
        return first.uppercased() + words.dropFirst()
    }
}

/// Subagent type titles (web lib/subagents/catalog BUILTIN_SUBAGENTS names
/// for the common types; anything else is title-cased from its slug).
enum SubagentNames {
    private static let builtins: [String: String] = [
        "agent": "Agent",
        "general": "General",
        "general-purpose": "General",
        "explore": "Explorer",
        "explorer": "Explorer",
        "plan": "Planner",
        "planner": "Planner",
        "researcher": "Researcher",
        "research": "Researcher",
        "reviewer": "Reviewer",
        "code-reviewer": "Reviewer",
        "build": "Builder",
        "builder": "Builder",
        "tester": "Tester",
        "writer": "Writer",
        "designer": "Designer"
    ]

    static func slug(_ raw: String?) -> String {
        let s = (raw ?? "").trimmingCharacters(in: .whitespaces).lowercased()
            .replacingOccurrences(of: "@", with: "")
            .replacingOccurrences(of: " ", with: "-")
            .replacingOccurrences(of: "_", with: "-")
        return s.isEmpty ? "agent" : s
    }

    static func title(for raw: String?) -> String {
        let key = slug(raw)
        if let name = builtins[key] { return name }
        let words = key.split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }
        return words.isEmpty ? "Agent" : words.joined(separator: " ")
    }
}

// MARK: - send_user_message

/// What an agent sent its own user with `send_user_message` (gizzi
/// runtime/primitives/user-message.ts): the tool part's `metadata`,
/// `{text, files, push}`. The chat draws it as a message card.
struct AgentUserMessage: Decodable, Equatable, Sendable {
    static let toolName = "send_user_message"

    struct File: Decodable, Equatable, Sendable {
        /// The Files drive item id; absent when the copy wasn't saved.
        let id: String?
        let name: String
        let size: UInt64
        /// "render" (show inline) or "attach".
        let display: String?
        /// Where the file is on the computer.
        let path: String?
        let caption: String?
        /// Why there is no drive copy: "drive_off", "unavailable", "failed".
        let notSaved: String?

        private enum CodingKeys: String, CodingKey {
            case id, name, size, display, path, caption
            case notSaved = "not_saved"
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            name = try c.decode(String.self, forKey: .name)
            id = ((try? c.decodeIfPresent(String.self, forKey: .id)) ?? nil).flatMap { $0.isEmpty ? nil : $0 }
            size = ((try? c.decodeIfPresent(UInt64.self, forKey: .size)) ?? nil)
                ?? ((try? c.decodeIfPresent(Double.self, forKey: .size)) ?? nil).map { UInt64(max(0, $0)) } ?? 0
            display = (try? c.decodeIfPresent(String.self, forKey: .display)) ?? nil
            path = (try? c.decodeIfPresent(String.self, forKey: .path)) ?? nil
            caption = ((try? c.decodeIfPresent(String.self, forKey: .caption)) ?? nil).flatMap { $0.isEmpty ? nil : $0 }
            notSaved = (try? c.decodeIfPresent(String.self, forKey: .notSaved)) ?? nil
        }
    }

    let text: String
    let files: [File]
    /// "sent", "not_requested", "rate_limited", "unpaired", "unavailable".
    let push: String?

    private enum CodingKeys: String, CodingKey { case text, files, push }

    /// Needs `text` and `files`, so another tool's metadata never reads as one.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        text = try c.decode(String.self, forKey: .text)
        files = try c.decode(LossyArray<File>.self, forKey: .files).elements
        push = (try? c.decodeIfPresent(String.self, forKey: .push)) ?? nil
    }
}

// MARK: - automation

/// What the `automation` tool returned (gizzi runtime/tools/builtins/
/// automation.ts `AutomationMetadata`): the tool part's `metadata`,
/// `{action, status, automation?, automations?, id?, approval?, via?}`.
/// The chat draws a create or update as a scheduled-task card.
struct AgentAutomationResult: Decodable, Equatable, Sendable {
    static let toolName = "automation"

    /// One scheduled task (`AutomationInfo`, gizzi runtime/bots/app-bot-routing.ts).
    struct Info: Decodable, Equatable, Sendable {
        struct Schedule: Decodable, Equatable, Sendable {
            /// "once" (`at`, an instant) or "cron" (`expression`, read in the task's zone).
            let type: String
            let at: String?
            let expression: String?
        }

        let id: String
        let title: String
        /// "message" or "heartbeat".
        let kind: String
        /// "this_thread" or "new_session".
        let target: String?
        /// "active", "paused" or "completed".
        let status: String
        let schedule: Schedule?
        /// The user's IANA zone the schedule is read in.
        let timezone: String?
        /// Nil when nothing more is due.
        let nextRunAt: String?
        let lastRunAt: String?
        let lastRunStatus: String?
        let maxRuns: Int?
        let runCount: Int?
        let until: String?
        let sessionId: String?
        /// "agent" or "user".
        let origin: String?
        let initiation: String?
        let createdAt: String?

        var kindLabel: String { kind == "heartbeat" ? "Check" : "Reminder" }
        var targetLabel: String? {
            switch target {
            case "this_thread": return "Posts in this chat"
            case "new_session": return "New chat each run"
            default: return nil
            }
        }
    }

    /// "create", "update", "list", "delete" or "run_now".
    let action: String
    /// "ok", "no_platform" or "no_scheduler".
    let status: String
    let automation: Info?
    let automations: [Info]?
    let id: String?
    /// The sentence about approvals for unattended runs.
    let approval: String?
    /// "platform" (allternit-api routine) or "cron" (this computer's scheduler).
    let via: String?

    private enum CodingKeys: String, CodingKey { case action, status, automation, automations, id, approval, via }

    /// Needs `action` and `status`, so another tool's metadata never reads as one.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        action = try c.decode(String.self, forKey: .action)
        status = try c.decode(String.self, forKey: .status)
        automation = (try? c.decodeIfPresent(Info.self, forKey: .automation)) ?? nil
        automations = (try? c.decodeIfPresent(LossyArray<Info>.self, forKey: .automations))??.elements
        id = (try? c.decodeIfPresent(String.self, forKey: .id)) ?? nil
        approval = (try? c.decodeIfPresent(String.self, forKey: .approval)) ?? nil
        via = (try? c.decodeIfPresent(String.self, forKey: .via)) ?? nil
    }

    /// The task a card shows: a create or update that went through.
    var card: Info? {
        guard status == "ok", action == "create" || action == "update" else { return nil }
        return automation
    }
}
