import Foundation

// Teams and bots of the owner's own, next to the built-in ones, and what any
// bot Office makes is told and saved with (web own.ts; contract: OWN-TEAMS.md).
// The shared cases, own-teams.cases.json, test this and the web's.

/// The name a person gave something, by its key in the record, or what it was called.
typealias CompanyNameOf = (_ key: String, _ was: String) -> String

struct CompanyOwnBot: Identifiable, Equatable, Sendable {
    /// `b-` and 6 letters or digits. Never used again, so a second try finds the same bot.
    let id: String
    var name = ""
    /// `pack/character` from the avatar packs.
    var art = CompanyOwnTeam.plainArt
    var job = ""
    /// Offered in its chat. It never starts by itself.
    var first = ""
    var ask: [String] = []
    /// The kinds of work other bots hand to it.
    var owns: [String] = []
    /// It splits work, hands it out and checks what comes back. A lead always does.
    var splits = false
    /// A bot already in the account that takes this place. Nothing is made and nothing about it is changed.
    var use: String?
    /// As it was saved, with every field this app doesn't know.
    fileprivate var saved = CompanyJSON.empty

    init(id: String, name: String = "", art: String = CompanyOwnTeam.plainArt, job: String = "") {
        (self.id, self.name, self.art, self.job) = (id, name, art, job)
    }

    init(_ json: CompanyJSON) {
        id = json["id"]?.text ?? ""
        name = json["n"]?.text ?? ""
        art = json["art"]?.text ?? ""
        job = json["job"]?.text ?? ""
        first = json["first"]?.text ?? ""
        ask = json["ask"]?.texts ?? []
        owns = json["owns"]?.texts ?? []
        splits = json["splits"]?.flag == true
        use = json["use"]?.text.flatMap { $0.isEmpty ? nil : $0 }
        saved = json
    }

    var json: CompanyJSON {
        var out = saved
        (out["id"], out["n"], out["art"], out["job"]) = (.string(id), .string(name), .string(art), .string(job))
        out["first"] = first.isEmpty ? nil : .string(first)
        out["ask"] = ask.isEmpty ? nil : .strings(ask)
        out["owns"] = owns.isEmpty ? nil : .strings(owns)
        out["splits"] = splits ? .bool(true) : nil
        out["use"] = use.map(CompanyJSON.string)
        return out
    }
}

struct CompanyOwnTeam: Identifiable, Equatable, Sendable {
    /// `own-` and 6 letters or digits.
    let id: String
    var name = ""
    var line = ""
    var goal = ""
    /// One of its bots. Without it nobody leads.
    var lead: String?
    var bots: [CompanyOwnBot] = []
    fileprivate var saved = CompanyJSON.empty

    enum Most {
        static let teams = 12, bots = 12, allBots = 48, name = 40, line = 90, goal = 90, job = 240, first = 160
        static let ask = 5, askText = 80, owns = 6, ownsText = 60
    }
    static let plainArt = "originals/pip"
    /// The looks new bots start with, one after another.
    static let cast = ["originals/pip", "originals/bloom", "originals/dia", "originals/drip", "originals/cubo", "originals/twinkle"]

    init(id: String, name: String = "", bots: [CompanyOwnBot] = []) {
        (self.id, self.name, self.bots) = (id, name, bots)
    }

    init(_ json: CompanyJSON) {
        id = json["id"]?.text ?? ""
        name = json["name"]?.text ?? ""
        line = json["line"]?.text ?? ""
        goal = json["goal"]?.text ?? ""
        lead = json["lead"]?.text.flatMap { $0.isEmpty ? nil : $0 }
        bots = (json["bots"]?.items ?? []).map(CompanyOwnBot.init)
        saved = json
    }

    var json: CompanyJSON {
        var out = saved
        (out["id"], out["name"]) = (.string(id), .string(name))
        out["line"] = line.isEmpty ? nil : .string(line)
        out["goal"] = goal.isEmpty ? nil : .string(goal)
        out["lead"] = lead.map(CompanyJSON.string)
        out["bots"] = .array(bots.map(\.json))
        return out
    }

    /// `own-k3f9a2` for a team, `b-m1l4aa` for a bot.
    static func newId(_ kind: String) -> String {
        "\(kind)-\(String((0..<6).map { _ in "abcdefghijklmnopqrstuvwxyz0123456789".randomElement()! }))"
    }

    /// The team as it is saved: trimmed, within the limits and without empty fields. Fields a newer app added stay.
    var tidied: CompanyOwnTeam {
        var out = self
        out.name = CompanyWords.line(name, Most.name)
        out.line = CompanyWords.line(line, Most.line)
        out.goal = CompanyWords.line(goal, Most.goal)
        out.bots = bots.prefix(Most.bots).map { bot in
            var b = bot
            b.name = CompanyWords.line(b.name, Most.name)
            b.art = CompanyWords.isArt(b.art) ? b.art : Self.plainArt
            b.job = CompanyWords.line(b.job, Most.job)
            b.first = CompanyWords.line(b.first, Most.first)
            b.ask = CompanyWords.list(b.ask, Most.ask, Most.askText)
            b.owns = CompanyWords.list(b.owns, Most.owns, Most.ownsText)
            return b
        }
        if let lead, !out.bots.contains(where: { $0.id == lead }) { out.lead = nil }
        return out
    }

    /// The saved list, without what can't be a team. A record from before there were own teams has none.
    static func read(_ json: CompanyJSON?) -> [CompanyOwnTeam] {
        var seen = Set<String>()
        func isFresh(_ id: String?, _ kind: String) -> Bool {
            guard let id, id.range(of: "^\(kind)-[a-z0-9]{6}\\z", options: .regularExpression) != nil else { return false }
            return seen.insert(id).inserted
        }
        return (json?.items ?? []).filter { isFresh($0["id"]?.text, "own") && !CompanyWords.line($0["name"]?.text ?? "", 1).isEmpty }
            .prefix(Most.teams).map { raw in
                var team = CompanyOwnTeam(raw)
                team.bots = (raw["bots"]?.items ?? []).filter { isFresh($0["id"]?.text, "b") && !CompanyWords.line($0["n"]?.text ?? "", 1).isEmpty }.map(CompanyOwnBot.init)
                return team.tidied
            }
    }

    struct Wrong: Equatable, Sendable {
        enum Field: String, Sendable { case name, job, use, bots }
        /// A bot's id, or `team`.
        let at: String
        let field: Field
        let why: String
    }

    /// What has to change before this team can be saved, next to the owner's other teams.
    func wrong(among all: [CompanyOwnTeam]) -> [Wrong] {
        var out: [Wrong] = []
        let others = all.filter { $0.id != id }, elsewhere = others.flatMap { team in team.bots.map { (bot: $0, team: team.name) } }
        func add(_ at: String, _ field: Wrong.Field, _ why: String) { out.append(Wrong(at: at, field: field, why: why)) }
        if CompanyWords.trim(name).isEmpty {
            add("team", .name, "Give the team a name.")
        } else if others.contains(where: { CompanyWords.same($0.name, name) }) {
            add("team", .name, "You already have a team with this name.")
        }
        if others.count >= Most.teams { add("team", .bots, "You can have \(Most.teams) teams of your own.") }
        if bots.isEmpty { add("team", .bots, "Add at least one bot.") }
        if bots.count > Most.bots { add("team", .bots, "A team can have \(Most.bots) bots.") }
        if bots.count + elsewhere.count > Most.allBots { add("team", .bots, "Your own teams can have \(Most.allBots) bots together.") }
        for (index, bot) in bots.enumerated() {
            let before = bots.prefix(index)
            if CompanyWords.trim(bot.name).isEmpty {
                add(bot.id, .name, "Give this bot a name.")
            } else if bot.use == nil, CompanyWords.cantReach(bot.name) {
                add(bot.id, .name, CompanyWords.unreachable)
            } else if before.contains(where: { CompanyWords.same($0.name, bot.name) }) {
                add(bot.id, .name, "Another bot in this team has this name.")
            } else if let twin = elsewhere.first(where: { CompanyWords.same($0.bot.name, bot.name) }) {
                add(bot.id, .name, "\(twin.team) already has a bot with this name.")
            }
            if CompanyWords.trim(bot.job).isEmpty { add(bot.id, .job, "Say what this bot does.") }
            if let use = bot.use, before.contains(where: { $0.use == use }) || elsewhere.contains(where: { $0.bot.use == use }) {
                add(bot.id, .use, "That bot already has a place. Pick another one.")
            }
        }
        return out
    }
}

/// Small text rules shared with the web. Lengths count as JavaScript counts them.
enum CompanyWords {
    private static let space = #"[\t\n\x0B\f\r \x{00A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]"#

    static func trim(_ text: String) -> String {
        text.replacingOccurrences(of: "\\A\(space)+|\(space)+\\z", with: "", options: .regularExpression)
    }
    static func same(_ a: String, _ b: String) -> Bool { trim(a).lowercased() == trim(b).lowercased() }

    static let unreachable = "Other bots can’t send work to this name. Pick another one."
    /// Names a bot message reads as an address, or as a question about who is there.
    static func cantReach(_ name: String) -> Bool {
        name.contains("/") || ["list", "?", "*", "roster", "teammates"].contains(trim(name).lowercased())
    }

    /// The first `max` units, never half of an emoji.
    static func first(_ text: String, _ max: Int) -> String {
        guard text.utf16.count > max else { return text }
        var out = String.UnicodeScalarView(), n = 0
        for scalar in text.unicodeScalars {
            n += scalar.value > 0xFFFF ? 2 : 1
            if n > max { break }
            out.append(scalar)
        }
        return String(out)
    }

    /// One line of plain text. A line of its own could end the instructions block early.
    static func line(_ text: String, _ max: Int) -> String {
        trim(first(trim(text.replacingOccurrences(of: "\(space)+", with: " ", options: .regularExpression)), max))
    }

    static func list(_ texts: [String], _ most: Int, _ max: Int) -> [String] {
        var seen = Set<String>()
        return Array(texts.map { line($0, max) }.filter { !$0.isEmpty && seen.insert($0).inserted }.prefix(most))
    }

    static func isArt(_ art: String) -> Bool {
        art.range(of: #"^[A-Za-z0-9][A-Za-z0-9_-]{0,60}/[A-Za-z0-9][A-Za-z0-9_-]{0,60}(#[A-Za-z0-9_]{1,20})?\z"#, options: .regularExpression) != nil
    }

    /// At most `max`, ending on a whole word.
    static func cut(_ text: String, _ max: Int) -> String {
        guard text.utf16.count > max else { return text }
        return first(text, max - 1).replacingOccurrences(of: "\(space)+[^\\s]*\\z", with: "", options: .regularExpression) + "…"
    }

    static func stop(_ text: String) -> String { text.last.map { ".!?…".contains($0) } == true ? text : "\(text)." }
}

// MARK: - One list of teams for every page

extension CompanyCatalog.Team {
    init(_ own: CompanyOwnTeam) {
        let lead = own.bots.first { $0.id == own.lead }
        var asks = Set<String>()
        self.init(id: own.id, name: own.name, line: own.line, goal: own.goal, ln: lead?.name ?? "", grp: "own",
                  art: (lead ?? own.bots.first)?.art ?? CompanyOwnTeam.plainArt, rules: [],
                  jobs: own.bots.filter { !$0.first.isEmpty }.map { .init(name: $0.first) }, alone: [],
                  you: own.bots.flatMap(\.ask).filter { asks.insert($0).inserted },
                  bots: own.bots.filter { $0.id != own.lead }.map { .init(name: $0.name, art: $0.art, key: $0.id) }, own: own)
    }

    /// The lead's key, or nothing when nobody leads.
    var leadKey: String? { own == nil ? "lead" : own?.lead }

    /// Names with the owner's changes. An own team has its names in itself, so a changed name of a built-in bot never lands on it.
    func name(_ nameOf: CompanyNameOf) -> String { own == nil ? nameOf("team:\(id)", name) : name }
    func leadName(_ nameOf: CompanyNameOf) -> String { own == nil ? nameOf("bot:\(ln)", ln) : ln }

    /// Its bots, the lead first when it has one.
    func places(_ nameOf: CompanyNameOf) -> [CompanyPlace] {
        (leadKey.map { [CompanyPlace(key: $0, name: leadName(nameOf), art: art, isLead: true)] } ?? [])
            + bots.map { CompanyPlace(key: $0.key, name: own == nil ? nameOf("bot:\(id)/\($0.name)", $0.name) : $0.name, art: $0.art) }
    }
}

extension CompanyCatalog {
    /// The owner's own teams first, then the built-in ones.
    func teams(with own: [CompanyOwnTeam]) -> [Team] { own.map(Team.init) + teams }

    /// The teams in a company. Built-in ones are kept in `joined`; one of the owner's own is in it unless Set up turned it off.
    static func joined(_ company: CompanyJSON, own: [CompanyOwnTeam]) -> [String] {
        let off = Set(company["setup"]?["off"]?.texts ?? [])
        return own.map(\.id).filter { !off.contains($0) } + (company["joined"]?.texts ?? []).filter { !$0.hasPrefix("own-") }
    }
}

/// One bot of a team as Office makes it. `key` is how the company remembers it: `lead`, the catalog's name, or an own bot's id.
struct CompanyPlace: Identifiable, Equatable, Sendable {
    let key: String
    var name: String
    var art: String
    var isLead = false
    /// A bot already in the account that takes the place.
    var use: String?
    var id: String { key }

    /// The key of one place in the whole company, as Set up keeps it.
    static func key(_ team: String, _ key: String) -> String { "\(team)/\(key)" }
}

/// A team ready to be made, without the bots that are left out.
struct CompanyPlan: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let places: [CompanyPlace]
}

// MARK: - What a bot is told and saved with

/// The work of each built-in bot, by `Role` or `team/Role`. The web's own list.
struct CompanyRole: Decodable, Sendable {
    let does: String, owns: [String]
    var splits: Bool?

    static let all: [String: CompanyRole] = {
        guard let url = Bundle.main.url(forResource: "office-company-roles", withExtension: "json"),
              let data = try? Data(contentsOf: url), let roles = try? JSONDecoder().decode([String: CompanyRole].self, from: data) else {
            assertionFailure("office-company-roles.json is missing or has another shape")
            return [:]
        }
        return roles
    }()
}

/// Everything other bots are shown about a bot (name, title, tagline, description, `owns`) and its own instructions.
struct CompanyBotRecord: Equatable, Sendable {
    let systemPrompt: String, title: String, tagline: String, description: String
    let owns: [String]
    let welcomeMessage: String
    let starterPrompts: [String]
    /// Its job in full, for its page.
    let job: String

    /// What this bot is told. `places` are the bots that get made, under the names they get. The text is the web's, word for word.
    init?(_ t: CompanyCatalog.Team, key: String, nameOf: CompanyNameOf, places: [CompanyPlace]? = nil) {
        let places = places ?? t.places(nameOf)
        guard let me = places.first(where: { $0.key == key }) else { return nil }
        let mine = t.own?.bots.first { $0.id == key }, team = t.name(nameOf), mates = places.filter { $0.key != key }.map(\.name)
        let role = t.own != nil || me.isLead ? nil : CompanyRole.all[CompanyPlace.key(t.id, key)] ?? CompanyRole.all[key]
        let splits = me.isLead || mine?.splits == true || role?.splits == true, isPlain = t.own != nil || CompanyWords.same(me.name, key)
        let stop = CompanyWords.stop, isStockLead = me.isLead && mine == nil

        let job = mine?.job ?? (me.isLead ? "Take a job for the \(team) team, split it into parts and see it through" : role?.does ?? key)
        let owns: [String]
        if let mine {
            owns = mine.owns.isEmpty ? [CompanyWords.cut(mine.job, CompanyOwnTeam.Most.ownsText)] : mine.owns
        } else if me.isLead {
            owns = Array((["\(t.name) jobs with several parts"] + t.jobs.map(\.name)).prefix(CompanyOwnTeam.Most.owns))
        } else {
            owns = role?.owns ?? [key.lowercased()]
        }
        func items(_ title: String, _ list: [String]) -> String { list.isEmpty ? "" : "\(title)\n\(list.map { "- \($0)" }.joined(separator: "\n"))" }
        let who = me.isLead
            ? "You are \(me.name). You lead the \(team) team\(mates.isEmpty ? "" : ": \(mates.joined(separator: ", "))")."
            : "You are \(me.name), \(isPlain ? "a bot" : "the \(key)") on the \(team) team.\(mates.isEmpty ? "" : " The other bots on it: \(mates.joined(separator: ", ")).")"
        let about = [t.line.isEmpty ? "" : stop("The team: \(t.line)"), t.goal.isEmpty ? "" : stop("Its goal: \(t.goal)")].filter { !$0.isEmpty }.joined(separator: " ")

        systemPrompt = [
            "OFFICE JOB:\n\(who)",
            about,
            "Your job: \(stop(job))",
            items("You own this work:", owns),
            items("You may do these without asking:", t.alone),
            items("ALWAYS ASK FIRST (never do these without the user's explicit yes):", mine?.ask ?? t.you),
            items("Working with other bots:", [
                "Do the work you own yourself. When a job, or a part of it, belongs to another of the user's bots, hand it to that bot. When you have message_agent, it shows each bot and what it owns, and sends it the work. Give it the links, the context and what done means, because it cannot see this chat.",
                splits
                    ? "Split a big job into parts and give each part to the bot that owns it. Check what comes back against what was asked. Send weak work back and say what to fix. The job is done when every part is checked."
                    : "When a bot gives you work, do your part and hand it back with proof.",
                "You have only the tools and accounts this user gave you. If you cannot reach a bot or an app, say so and name what is missing. Never say something was sent, posted or done when it was not.",
            ]),
        ].filter { !$0.isEmpty }.joined(separator: "\n\n") + "\nEND OF OFFICE JOB"

        tagline = CompanyWords.cut(isStockLead ? "Leads \(team)" : job, 90)
        title = me.isLead ? "Leads \(team)" : isPlain ? team : "\(key), \(team)"
        // The tagline is shown right before it, so this says only what the tagline leaves out.
        description = [
            "\(me.isLead ? "Leads" : "Works on") the \(team) team.", tagline != job && !isStockLead ? stop(job) : "",
            t.line.isEmpty ? "" : stop(t.line), splits ? "Splits work, hands it out and checks it." : "",
        ].filter { !$0.isEmpty }.joined(separator: " ")
        welcomeMessage = "Hi, I’m \(me.name). \(mine != nil ? stop(tagline) : me.isLead ? "Give \(team) a job and I’ll get it done with the team." : "I work for \(team).")"
        starterPrompts = mine.map { $0.first.isEmpty ? [] : [$0.first] } ?? (me.isLead ? t.jobs.prefix(3).map(\.name) : [])
        (self.owns, self.job) = (owns, job)
    }

    /// The part of a bot's instructions that belongs to Office.
    static func block(in prompt: String) -> Range<String.Index>? {
        prompt.range(of: #"OFFICE JOB:\n[\s\S]*?\nEND OF OFFICE JOB"#, options: .regularExpression)
    }

    /// Puts the Office part in a bot's instructions, in the place of an older one. The rest of them stays as it is.
    static func withJob(_ was: String, _ block: String) -> String {
        if let old = self.block(in: was) { return was.replacingCharacters(in: old, with: block) }
        let kept = was.replacingOccurrences(of: #"\s+\z"#, with: "", options: .regularExpression)
        return kept.isEmpty ? block : "\(kept)\n\n\(block)"
    }
}

// MARK: - Who fills each place

struct CompanyAccountBot: Identifiable, Equatable, Sendable {
    let id: String, name: String
    /// The place it was made for.
    var team: String?
    var role: String?
}

/// One place of a plan, and where its bot comes from.
struct CompanyFilled: Identifiable, Equatable, Sendable {
    enum Fill: String, Sendable {
        /// Made before.
        case kept
        /// A bot of yours.
        case use
        /// Made now.
        case new
        /// You have a bot with this name and have not said which.
        case clash
        /// The bot you picked is not in the account.
        case gone
    }
    let team: String
    let place: CompanyPlace
    var fill: Fill
    var bot: CompanyAccountBot?
    /// A bot with the same name, and whether it has another place already.
    var twin: CompanyAccountBot?
    var isTwinBusy = false
    var id: String { CompanyPlace.key(team, place.key) }

    /// Every bot of these teams and where it comes from. `answers` holds what was said about a name you already have: `new`, or the bot to use.
    static func all(_ teams: [CompanyPlan], crew: [String: [String: String]], account: [CompanyAccountBot], answers: [String: String] = [:]) -> [CompanyFilled] {
        let by = Dictionary(account.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let first = teams.flatMap { team in
            team.places.map { p -> CompanyFilled in
                if let use = p.use { return CompanyFilled(team: team.id, place: p, fill: by[use] == nil ? .gone : .use, bot: by[use]) }
                let made = crew[team.id]?[p.key].flatMap { by[$0] } ?? account.first { $0.team == team.id && $0.role == p.key }
                return CompanyFilled(team: team.id, place: p, fill: made == nil ? .new : .kept, bot: made)
            }
        }
        let busy = Set(first.compactMap { $0.bot?.id } + crew.values.flatMap(\.values))
        return first.map { row in
            let twins = row.fill == .new && answers[row.id] != "new" ? account.filter { CompanyWords.same($0.name, row.place.name) } : []
            guard let twin = twins.first(where: { !busy.contains($0.id) }) ?? twins.first else { return row }
            var row = row
            (row.fill, row.twin, row.isTwinBusy) = (.clash, twin, busy.contains(twin.id))
            return row
        }
    }

    struct Count: Equatable, Sendable { let all: Int, fresh: Int, reused: Int, open: Int }
    static func count(_ rows: [CompanyFilled]) -> Count {
        func n(_ fills: Set<Fill>) -> Int { rows.filter { fills.contains($0.fill) }.count }
        return Count(all: rows.count, fresh: n([.new]), reused: n([.kept, .use]), open: n([.clash, .gone]))
    }
}
