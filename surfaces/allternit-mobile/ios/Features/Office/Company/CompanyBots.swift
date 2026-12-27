import Foundation

/// The account's side of making bots. `MeetAgentsAPI` in the app; tests stub it.
struct CompanyBotAPI: Sendable {
    var roster: @Sendable () async throws -> [MeetRosterBot] = { try await MeetAgentsAPI.roster() }
    var create: @Sendable ([String: JSONValue]) async throws -> String = { try await MeetAgentsAPI.create(body: $0) }
}

/// Makes a team's bots, or finds the ones already made (web live.tsx `makeBots` / `makeBot`).
struct CompanyCrewMaker: Sendable {
    struct Role: Sendable, Equatable {
        /// The catalog's name for it, or `lead`.
        let key: String
        let name: String
        let art: String
        var isLead: Bool { key == "lead" }
    }

    var api = CompanyBotAPI()

    /// Reports each bot as it is really ready. A retry makes only what is missing.
    func make(team: CompanyCatalog.Team, roles: [Role], rules: [String], known: [String: String], model: (model: String, provider: String)?,
              onBot: @MainActor @Sendable (String, String) -> Void) async throws {
        // Asks the account, never only this phone: a list that did not load would make every bot twice.
        let roster: [MeetRosterBot]
        do { roster = try await api.roster() } catch {
            throw CompanyProblem("Your bots could not be listed, so none were made. Try again.")
        }
        for role in roles {
            let own = roster.first { $0.id == known[role.key] }
                ?? roster.first { $0.config["officeTeam"]?.jString == team.id && $0.config["officeRole"]?.jString == role.key }
            let id: String
            if let own {
                id = own.id
            } else {
                id = try await api.create(Self.body(team: team, role: role, helpers: roles.filter { !$0.isLead }.map(\.name), rules: rules, model: model))
            }
            await onBot(role.key, id)
        }
    }

    static func rulesText(_ rules: [String]) -> String {
        rules.isEmpty ? "" : "\n\nTEAM RULES:\n" + rules.map { "- " + $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") }.joined(separator: "\n") + "\n"
    }

    /// The instructions with the team's rules put in, replacing the ones that were there.
    static func teach(_ prompt: String, rules: [String]) -> String {
        guard let old = prompt.range(of: #"\n\nTEAM RULES:\n(?:- .*(?:\n|\z))*"#, options: .regularExpression) else { return prompt + rulesText(rules) }
        return prompt.replacingCharacters(in: old, with: "") + rulesText(rules)
    }

    /// The bot, as Create bot would save it.
    static func body(team: CompanyCatalog.Team, role: Role, helpers: [String], rules: [String], model: (model: String, provider: String)?) -> [String: JSONValue] {
        let job = role.isLead ? "Leads \(team.name)" : "\(role.key) in \(team.name)"
        let list = { (lines: [String]) in lines.map { "- \($0)" }.joined(separator: "\n") }
        let prompt = [
            role.isLead
                ? "You are \(role.name). You lead the \(team.name) team: \(helpers.joined(separator: ", ")). You take a job, split it into parts, give each part to the right bot, check what comes back and send weak work back."
                : "You are \(role.name), the \(role.key) on the \(team.name) team. You take work from the team's lead, do your part well and hand it back with proof.",
            "The team: \(team.line). Its goal: \(team.goal).",
            "You may do these without asking:\n\(list(team.alone))",
            "ALWAYS ASK FIRST (never do these without the user's explicit yes):\n\(list(team.you))",
        ].joined(separator: "\n\n") + rulesText(rules)

        let accent = "#6B7280"
        let profile: JSONValue = .object([
            "displayName": .string(role.name), "tagline": .string(job), "accentColor": .string(accent),
            "welcomeMessage": .string("Hi, I’m \(role.name). \(role.isLead ? "Give \(team.name) a job and I’ll get it done with the team." : "I work for \(team.name).")"),
            "starterPrompts": .array(role.isLead ? team.jobs.prefix(3).map { .string($0.name) } : []),
            "groupChatEnabled": .bool(true), "botCategory": .string("custom"),
        ])
        let art = CompanyCatalog.artPaths(role.art)
        let colors: JSONValue = .object(["primary": .string(accent), "secondary": .string("#ffffff"), "glow": .string(accent)])
        let avatar: JSONValue = art.sheet.map {
            .object(["type": .string("mascot"), "mascotTemplate": .string("pet"), "colors": colors,
                     "pet": .object(["spriteUrl": .string($0), "frameWidth": .number(192), "frameHeight": .number(208), "columns": .number(8), "rows": .number(9)])])
        } ?? .object(["type": .string("image"), "uri": .string(art.portrait), "colors": colors])

        var config: [String: JSONValue] = [
            "officeTeam": .string(team.id), "officeRole": .string(role.key),
            "isBot": .bool(true), "botProfile": profile, "avatar": avatar,
        ]
        if let model {
            config["botBrain"] = .object(["modelRef": .object(["providerID": .string(model.provider), "modelID": .string(model.model)])])
        }
        let slug = role.name.lowercased().split { !($0.isASCII && ($0.isLetter || $0.isNumber)) }.joined(separator: "-")
        var body: [String: JSONValue] = [
            "name": .string(slug.count >= 3 ? slug : "\(slug.isEmpty ? "my" : slug)-bot"),
            "description": .string(job.count >= 10 ? job : "\(job). \(team.line)."),
            "type": .string("specialist"),
            "model": .string(model?.model ?? ""), "provider": .string(model?.provider ?? ""),
            "system_prompt": .string(prompt),
            "capabilities": .array([]), "tools": .array([]),
            "max_iterations": .number(10), "temperature": .number(0.7),
            "config": .object(config),
            "trust_tier": .string("standard"), "enabled_modes": .array([.string("chat")]),
            "category": .string("general"), "tags": .array([.string("office"), .string(team.id)]),
            "is_bot": .bool(true), "bot_profile": profile,
        ]
        if let data = try? JSONEncoder().encode(avatar) { body["avatar"] = .string(String(decoding: data, as: UTF8.self)) }
        return body
    }
}

/// Puts one job on a bot's board and starts it (web live.tsx `giveJob`).
@MainActor
final class CompanyJobs {
    private struct Tried { let bot: String, text: String, thread: BotThread }
    private var tried: Tried?
    private var starting = false
    /// Chats kept alive while their job runs, so a later failure is still heard.
    private var running: [String: ChatViewModel] = [:]

    /// Returns once the job has started. `late` hears why, if it fails after that.
    func give(_ text: String, to bot: AgentRecord, late: @escaping @MainActor (String) -> Void) async throws {
        guard !starting else { throw CompanyProblem("Another job is still starting. Try again in a moment.") }
        starting = true
        defer { starting = false }

        // Trying the same job again uses the one already on the board.
        let thread: BotThread
        if let tried, tried.bot == bot.id, tried.text == text {
            thread = tried.thread
        } else {
            thread = try await Self.create(text, botId: bot.id)
            tried = Tried(bot: bot.id, text: text, thread: thread)
            Task { await BotModeStore.shared.refreshThreads() }
        }
        guard let session = thread.currentSessionId else {
            throw CompanyProblem("The job was added but could not start. Open it to try again.")
        }

        let chat = ChatViewModel()
        // Named as the bot's, so the send never starts a plain chat on a picked computer.
        chat.sessionContext.sessionMode = "agent"
        chat.sessionContext.agentId = bot.id
        chat.sessionContext.agentName = bot.botDisplayName
        chat.currentSessionId = session
        let models = ModelStore.shared
        chat.sendMessage(text, runtimeModelId: models.didManuallySelectModel ? models.selectedModelId : nil, effort: models.effortForSend)

        // The reply can take minutes, so the job counts as started after a moment.
        for _ in 0..<25 {
            try? await Task.sleep(for: .milliseconds(100))
            if let why = Self.failure(chat) { throw CompanyProblem(why) }
            if !chat.isStreaming, !chat.isCreatingSession { break }
        }
        tried = nil
        running[session] = chat
        Task { [weak self] in
            while chat.isStreaming || chat.isCreatingSession { try? await Task.sleep(for: .seconds(1)) }
            self?.running[session] = nil
            if let why = Self.failure(chat) { late(why) }
            await BotModeStore.shared.refreshThreads()
        }
    }

    func stopWatching() {
        running = [:]
        tried = nil
    }

    private static func failure(_ chat: ChatViewModel) -> String? {
        if chat.needsBrainPick { return "This bot has no brain yet. Pick one in its chat, then try again." }
        if let error = chat.transientError { return FriendlyErrorMessage.from(error) }
        if let error = chat.messages.last(where: { $0.role == "assistant" })?.error { return error.detail.isEmpty ? error.title : error.detail }
        return chat.cloudCreditsRequest != nil ? "Your plan has no model use left for this." : nil
    }

    private static func create(_ text: String, botId: String) async throws -> BotThread {
        struct Body: Encodable { let botId: String, title: String, objective: String, kind: String, createdBy: String }
        struct Made: Decodable { let thread: BotThread }
        let made: Made = try await APIClient.shared.post(
            path: "threads", body: Body(botId: botId, title: String(text.prefix(60)), objective: text, kind: "task", createdBy: "user"))
        return made.thread
    }
}
