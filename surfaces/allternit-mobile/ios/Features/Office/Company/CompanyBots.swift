import Foundation

/// The account's side of making and changing bots. `MeetAgentsAPI` in the app; tests stub it.
struct CompanyBotAPI: Sendable {
    var roster: @Sendable () async throws -> [MeetRosterBot] = { try await MeetAgentsAPI.roster() }
    var create: @Sendable ([String: JSONValue]) async throws -> String = { try await MeetAgentsAPI.create(body: $0) }
    var update: @Sendable (String, [String: JSONValue]) async throws -> Void = { try await MeetAgentsAPI.update(id: $0, body: $1) }
}

/// Makes a team's bots, or finds the ones already made, and keeps them as the team says (web live.tsx).
struct CompanyCrewMaker: Sendable {
    /// One place to fill, with what its bot is told and saved with.
    struct Role: Sendable, Equatable {
        let place: CompanyPlace
        let record: CompanyBotRecord
    }

    var api = CompanyBotAPI()

    /// The bots of the account as they are now, asked every time: a list that did not load would make every bot twice.
    /// One that is only on a device can't get work from the others, so it can't take a place.
    func bots() async throws -> [MeetRosterBot] {
        do { return try await api.roster().filter { !$0.id.hasPrefix("local-agent-") } } catch {
            throw CompanyProblem("Your bots could not be listed. Try again.")
        }
    }

    func accountBots() async throws -> [CompanyAccountBot] {
        try await bots().filter { !$0.archived }.map { .init(id: $0.id, name: $0.displayName, team: $0.config["officeTeam"]?.jString, role: $0.config["officeRole"]?.jString) }
    }

    /// Reports each bot as it is really ready. One that fails does not stop the others, and a retry makes only what is missing.
    func make(team: String, roles: [Role], rules: [String], known: [String: String], model: (model: String, provider: String)?,
              onBot: @MainActor @Sendable (String, String) -> Void) async throws {
        var here = try await bots()
        try await each(roles, name: \.place.name, how: { "Still missing: \($0)." }) { role in
            let key = role.place.key
            if let use = role.place.use {
                guard here.contains(where: { $0.id == use }) else { throw CompanyProblem("The bot you picked is not in your account any more. Pick another one.") }
                await onBot(key, use)
                return
            }
            if let own = here.first(where: { $0.id == known[key] }) ?? here.first(where: { Self.isMade($0, for: team, key) }) {
                await onBot(key, own.id)
                return
            }
            let body = Self.body(team: team, role: role, rules: rules, model: model, taken: Self.names(here))
            let id = try await api.create(body)
            here.append(MeetRosterBot(id: id, name: body["name"]?.jString ?? "", profile: body["bot_profile"]?.jObject ?? [:], config: body["config"]?.jObject ?? [:], enabledModes: []))
            await onBot(key, id)
        }
    }

    /// Writes a change to the team to the bots that were made for it. A name, picture or line you changed on the bot yourself stays.
    func update(team: String, roles: [Role], crew: [String: String]) async throws {
        guard !roles.isEmpty else { return }
        let here: [MeetRosterBot]
        do { here = try await bots() } catch { throw CompanyProblem("The team is saved, but its bots don’t have the change yet. Save again to retry.") }
        // One that was deleted shows on the team's page as still to be made.
        try await each(roles, name: \.place.name, how: { "The team is saved, but these bots don’t have the change yet: \($0). Save again to retry." }) { role in
            guard let bot = here.first(where: { $0.id == crew[role.place.key] }), Self.isMade(bot, for: team, role.place.key),
                  let body = Self.change(bot, role) else { return }
            try await api.update(bot.id, body)
        }
    }

    /// Puts the team's rules in the bots that were made for it. A bot of yours that only took a place is never changed.
    func teach(team: String, crew: [String: String], rules: [String]) async throws {
        let here = try await bots()
        let made = crew.compactMap { key, id in here.first { $0.id == id && Self.isMade($0, for: team, key) } }.sorted { $0.displayName < $1.displayName }
        try await each(made, name: \.displayName, how: { "\($0) did not get the new rules." }) { bot in
            try await api.update(bot.id, ["system_prompt": .string(Self.teach(bot.systemPrompt, rules: rules))])
        }
    }

    /// Your own press on the page of a bot that took a place: only the Office part of its instructions, and the work it takes.
    func addJob(_ record: CompanyBotRecord, to id: String) async throws {
        guard let bot = try await bots().first(where: { $0.id == id }) else { throw CompanyProblem("That bot is not here any more.") }
        try await api.update(id, ["system_prompt": .string(CompanyBotRecord.withJob(bot.systemPrompt, record.systemPrompt)),
                                  "owns": .array((bot.owns + record.owns.filter { !bot.owns.contains($0) }).map(JSONValue.string))])
    }

    /// Goes through all of them, then says which did not work.
    private func each<T>(_ list: [T], name: (T) -> String, how: (String) -> String, _ run: (T) async throws -> Void) async throws {
        var bad: [String] = [], first: Error?
        for one in list {
            do { try await run(one) } catch is CancellationError { throw CancellationError() } catch {
                first = first ?? error
                bad.append(name(one))
            }
        }
        if let first { throw CompanyProblem("\(how(bad.joined(separator: ", "))) \(CompanyProblem.text(first))") }
    }

    /// Made by Office for this very place, so Office may change it.
    static func isMade(_ bot: MeetRosterBot, for team: String, _ key: String) -> Bool {
        bot.config["officeTeam"]?.jString == team && bot.config["officeRole"]?.jString == key
    }

    private static func names(_ bots: [MeetRosterBot]) -> Set<String> {
        Set(bots.flatMap { [$0.name, $0.displayName, $0.profile["handle"]?.jString ?? ""] }.map { $0.lowercased() })
    }

    /// Other bots find it by its handle, so no two have the same one. A second Otto is `otto-2`.
    static func handle(_ name: String, taken: Set<String>) -> String {
        let slug = String(name.lowercased().split { !($0.isASCII && ($0.isLetter || $0.isNumber)) }.joined(separator: "-").prefix(64))
        let base = slug.isEmpty ? "my-bot" : slug
        var handle = base, n = 2
        while taken.contains(handle) || (handle.count < 3 && taken.contains("\(handle)-bot")) { (handle, n) = ("\(base)-\(n)", n + 1) }
        return handle.count < 3 ? "\(handle)-bot" : handle
    }

    static func rulesText(_ rules: [String]) -> String {
        rules.isEmpty ? "" : "\n\nTEAM RULES:\n" + rules.map { "- " + $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") }.joined(separator: "\n") + "\n"
    }

    /// The instructions with the team's rules put in, replacing the ones that were there.
    static func teach(_ prompt: String, rules: [String]) -> String {
        guard let old = prompt.range(of: #"\n\nTEAM RULES:\n(?:- .*(?:\n|\z))*"#, options: .regularExpression) else { return prompt + rulesText(rules) }
        return prompt.replacingCharacters(in: old, with: "") + rulesText(rules)
    }

    private static let accent = "#6B7280"
    private static func avatar(_ art: String) -> JSONValue {
        let art = CompanyCatalog.artPaths(CompanyCatalog.drawable(art))
        let colors: JSONValue = .object(["primary": .string(accent), "secondary": .string("#ffffff"), "glow": .string(accent)])
        return art.sheet.map {
            .object(["type": .string("mascot"), "mascotTemplate": .string("pet"), "colors": colors,
                     "pet": .object(["spriteUrl": .string($0), "frameWidth": .number(192), "frameHeight": .number(208), "columns": .number(8), "rows": .number(9)])])
        } ?? .object(["type": .string("image"), "uri": .string(art.portrait), "colors": colors])
    }
    /// The bot's own column holds the look as text.
    private static func column(_ avatar: JSONValue) -> JSONValue? {
        (try? JSONEncoder().encode(avatar)).map { .string(String(decoding: $0, as: UTF8.self)) }
    }

    /// The bot, as Create bot would save it.
    static func body(team: String, role: Role, rules: [String], model: (model: String, provider: String)?, taken: Set<String> = []) -> [String: JSONValue] {
        let r = role.record, name = role.place.name, handle = handle(name, taken: taken)
        let profile: JSONValue = .object([
            "displayName": .string(name), "title": .string(r.title), "handle": .string(handle), "tagline": .string(r.tagline), "accentColor": .string(accent),
            "welcomeMessage": .string(r.welcomeMessage), "starterPrompts": .array(r.starterPrompts.map(JSONValue.string)),
            "groupChatEnabled": .bool(true), "botCategory": .string("custom"),
        ])
        let avatar = avatar(role.place.art)
        var config: [String: JSONValue] = [
            "officeTeam": .string(team), "officeRole": .string(role.place.key),
            // What Office gave it, so a later change to the team leaves a name or picture you chose in the bot's own settings alone.
            "officeName": .string(name), "officeArt": .string(role.place.art),
            "isBot": .bool(true), "botProfile": profile, "avatar": avatar,
        ]
        if let model {
            config["botBrain"] = .object(["modelRef": .object(["providerID": .string(model.provider), "modelID": .string(model.model)])])
        }
        var body: [String: JSONValue] = [
            "name": .string(handle), "description": .string(r.description), "owns": .array(r.owns.map(JSONValue.string)),
            "type": .string("specialist"),
            "model": .string(model?.model ?? ""), "provider": .string(model?.provider ?? ""),
            "system_prompt": .string(r.systemPrompt + rulesText(rules)),
            "capabilities": .array([]), "tools": .array([]),
            "max_iterations": .number(10), "temperature": .number(0.7),
            "config": .object(config),
            "trust_tier": .string("standard"), "enabled_modes": .array([.string("chat")]),
            "category": .string("general"), "tags": .array([.string("office"), .string(team)]),
            "is_bot": .bool(true), "bot_profile": profile,
        ]
        body["avatar"] = column(avatar)
        return body
    }

    /// What a change to the team writes to a bot made for it. Nil when it has all of it already.
    static func change(_ bot: MeetRosterBot, _ role: Role) -> [String: JSONValue]? {
        let r = role.record, starts = r.starterPrompts.map(JSONValue.string)
        let isNamed = bot.config["officeName"]?.jString != role.place.name, isDrawn = bot.config["officeArt"]?.jString != role.place.art
        let told = CompanyBotRecord.block(in: bot.systemPrompt).map { String(bot.systemPrompt[$0]) }
        let startsNow: [JSONValue] = if case .array(let now)? = bot.profile["starterPrompts"] { now } else { [] }
        guard isNamed || isDrawn || told != r.systemPrompt || bot.owns != r.owns || bot.description != r.description || startsNow != starts else { return nil }

        var profile = bot.profile, config = bot.config
        (profile["title"], profile["tagline"], profile["starterPrompts"]) = (.string(r.title), .string(r.tagline), .array(starts))
        if isNamed { (profile["displayName"], profile["welcomeMessage"]) = (.string(role.place.name), .string(r.welcomeMessage)) }
        (config["officeName"], config["officeArt"], config["botProfile"]) = (.string(role.place.name), .string(role.place.art), .object(profile))
        var body: [String: JSONValue] = [
            "description": .string(r.description), "owns": .array(r.owns.map(JSONValue.string)), "bot_profile": .object(profile),
            "system_prompt": .string(CompanyBotRecord.withJob(bot.systemPrompt, r.systemPrompt)),
        ]
        if isDrawn {
            let avatar = avatar(role.place.art)
            config["avatar"] = avatar
            body["avatar"] = column(avatar)
        }
        body["config"] = .object(config)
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
