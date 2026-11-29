import Foundation

/// What starting a team needs from the backend. `BotProjectClient` + the
/// onboarding bot helpers back it in the app; tests stub it.
protocol TeamStartAPI: Sendable {
    func roster() async throws -> [MeetRosterBot]
    func createBot(templateId: String, makeMain: Bool) async throws -> String
    func installRoutine(botId: String, botName: String, title: String, prompt: String, cron: String?, event: String?, enabled: Bool) async throws
    func createProject(title: String, description: String, metadata: String) async throws -> String
    func setProjectBots(projectId: String, botIds: [String]) async throws
    func createThread(_ thread: TeamThreadDraft) async throws -> String
    func startThreads(projectId: String, threads: [(threadId: String, text: String)]) async throws
}

struct LiveTeamStartAPI: TeamStartAPI {
    func roster() async throws -> [MeetRosterBot] { try await MeetAgentsAPI.roster() }

    func createBot(templateId: String, makeMain: Bool) async throws -> String {
        guard let template = MeetBotCatalog.shared.template(templateId) else {
            throw TeamStartError("This team needs a \"\(templateId)\" bot template that isn't in the catalog.")
        }
        return try await MeetTemplateCreate.create(template, makeMain: makeMain)
    }

    func installRoutine(botId: String, botName: String, title: String, prompt: String, cron: String?, event: String?, enabled: Bool) async throws {
        try await MeetFinish.installRoutine(botId: botId, botName: botName, title: title, prompt: prompt, cron: cron, event: event, enabled: enabled)
    }

    func createProject(title: String, description: String, metadata: String) async throws -> String {
        try await BotProjectClient.shared.createProject(title: title, description: description, metadata: metadata)
    }

    func setProjectBots(projectId: String, botIds: [String]) async throws {
        try await BotProjectClient.shared.setProjectBots(projectId: projectId, botIds: botIds)
    }

    func createThread(_ thread: TeamThreadDraft) async throws -> String {
        try await BotProjectClient.shared.createThread(thread)
    }

    func startThreads(projectId: String, threads: [(threadId: String, text: String)]) async throws {
        try await BotProjectClient.shared.startThreads(projectId: projectId, threads: threads)
    }
}

struct TeamStartError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

/// Starts a team template the way web `useTeamTemplate` does: reuse or create
/// each bot, create the project, set its bots, one thread per plan step (with
/// dependencies and checklist), then the team's routines on the first step's
/// bot, paused. Bots made before a later failure are kept (they are the
/// person's bots and a retry reuses them); the error names what was made.
// @unchecked: `api` is Sendable and `onStarted` only ever runs on the main actor.
struct TeamTemplateStarterImpl: TeamTemplateStarter, @unchecked Sendable {
    var api: TeamStartAPI = LiveTeamStartAPI()
    /// Called on the main actor with the new project's id and title.
    /// `notes` lists parts that did not finish (paused routines, the first threads) so the person can see them.
    var onStarted: (@MainActor (_ projectId: String, _ title: String, _ notes: [String]) -> Void)? = nil

    func start(_ template: MeetTeamTemplate, brief rawBrief: String) async throws {
        var notes: [String] = []
        let brief = rawBrief.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !brief.isEmpty else { throw TeamStartError("\(template.brief.label) is needed to start this team.") }
        var made: [String] = []
        func fail(_ error: Error, _ part: String) -> TeamStartError {
            let why = FriendlyErrorMessage.from(error.localizedDescription)
            let done = made.isEmpty ? "Nothing was made." : "Already made: \(made.joined(separator: ", "))."
            return TeamStartError("Couldn’t \(part): \(why) \(done)")
        }

        // Bots: reuse the one with this template id, create the rest.
        var roster: [MeetRosterBot]
        do { roster = try await api.roster() } catch { throw fail(error, "reach your bots") }
        var botIds: [String: String] = [:]
        var createdAny = false
        for id in template.bots {
            if let existing = roster.first(where: { $0.templateId == id }) {
                botIds[id] = existing.id
                continue
            }
            do {
                let makeMain = !roster.contains(where: \.isMain) && !createdAny
                let botId = try await api.createBot(templateId: id, makeMain: makeMain)
                botIds[id] = botId
                createdAny = true
                made.append("bot \(MeetBotCatalog.shared.template(id)?.name ?? id)")
                if let t = MeetBotCatalog.shared.template(id) {
                    let name = t.name
                    for r in t.routines where r.cron != nil || r.event != nil {
                        do { try await api.installRoutine(botId: botId, botName: name, title: r.label, prompt: r.prompt, cron: r.cron, event: r.event, enabled: false) }
                        catch { notes.append("The “\(r.label)” routine for \(name) wasn’t added. Add it from the bot’s page.") }
                    }
                }
            } catch { throw fail(error, "add the \(id) bot") }
        }
        if createdAny { roster = (try? await api.roster()) ?? roster }

        // The project, with the brief as its objective.
        let title = String("\(template.title): \(brief)".prefix(120))
        let metadata = Self.metadata(template: template, brief: brief)
        let projectId: String
        do {
            projectId = try await api.createProject(title: title, description: brief, metadata: metadata)
            made.append("project")
        } catch { throw fail(error, "create the project") }

        var unique: [String] = []
        for id in template.bots { if let b = botIds[id], !unique.contains(b) { unique.append(b) } }
        do { try await api.setProjectBots(projectId: projectId, botIds: unique) } catch { throw fail(error, "add the bots to the project") }

        // The plan as threads with dependencies.
        let standing = !template.routines.isEmpty
        var threadIds: [String: String] = [:]
        for step in template.plan {
            guard let botId = botIds[step.bot] else { continue }
            let deps = step.dependsOn.compactMap { threadIds[$0] }
            do {
                threadIds[step.id] = try await api.createThread(TeamThreadDraft(
                    botId: botId, title: step.title, projectId: projectId,
                    kind: standing ? "standing" : "task", objective: step.objective,
                    successCriteria: step.output.map { "Hands on: \($0)" },
                    todo: step.checklist.isEmpty ? nil : step.checklist.map { .init(text: $0, state: "pending") },
                    status: deps.isEmpty ? "idle" : "queued", dependsOn: deps, createdBy: "template"))
                made.append("thread \(step.title)")
            } catch { throw fail(error, "create the “\(step.title)” thread") }
        }

        // Team routines: on the first step's bot, paused. A failure here is recoverable from bot home.
        if let first = template.plan.first, let owner = botIds[first.bot] {
            let ownerName = roster.first(where: { $0.id == owner })?.displayName ?? template.title
            for r in template.routines where r.cron != nil || r.event != nil {
                do {
                    try await api.installRoutine(botId: owner, botName: ownerName, title: "\(template.title): \(r.label)",
                                                 prompt: r.prompt, cron: r.cron, event: r.event, enabled: false)
                } catch { notes.append("The “\(r.label)” routine wasn’t added. Add it from \(ownerName)’s page.") }
            }
        }
        // Start the roots (apply.ts:216-240): work begins now. The coordinator runs them in the
        // background and starts dependents. A refusal leaves the threads startable from Project home.
        let roots = template.plan.filter { $0.dependsOn.isEmpty }.compactMap { step in
            threadIds[step.id].map { (threadId: $0, text: Self.kickoffMessage(template, step, brief)) }
        }
        if !roots.isEmpty {
            do { try await api.startThreads(projectId: projectId, threads: roots) }
            catch { notes.append("The first threads didn’t start. Open the project and start them there.") }
        }
        await AgentHubStore.shared.fetchAgentsIfNeeded(force: true)
        if let onStarted { await onStarted(projectId, title, notes) }
    }

    /// `kickoffMessage` (apply.ts:122): objective, the brief, what it hands on, gate, checklist.
    static func kickoffMessage(_ team: MeetTeamTemplate, _ step: MeetTeamPlanStep, _ brief: String) -> String {
        var lines = ["\(step.title): \(step.objective)", "", "\(team.brief.label) \(brief.trimmingCharacters(in: .whitespacesAndNewlines))"]
        if let output = step.output { lines += ["", "Hand on: \(output)."] }
        if step.approvalGate { lines += ["", "Stop and ask me to approve before this result moves on."] }
        if !step.checklist.isEmpty {
            lines += ["", "End your report with this checklist, marking [x] only for steps you actually finished:", "Checklist:"]
            for (i, text) in step.checklist.enumerated() { lines.append("[ ] \(i + 1). \(text)") }
        }
        return lines.joined(separator: "\n")
    }

    /// `JSON.stringify({ kind, template, templateVersion, objective })` (apply.ts:158).
    /// The catalog carries no template version, so none is sent.
    static func metadata(template: MeetTeamTemplate, brief: String) -> String {
        let object: [String: String] = ["kind": "bots", "template": template.id, "objective": brief]
        let data = (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data("{}".utf8)
        return String(decoding: data, as: UTF8.self)
    }
}
