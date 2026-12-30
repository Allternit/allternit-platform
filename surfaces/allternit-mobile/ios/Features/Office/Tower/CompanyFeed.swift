import Foundation

/// The company as the 3D office may see it: names, states and short labels,
/// never what a document, a fact or a renewal says (web feed.ts; contract:
/// COMPANY-FEED.md version 2).
struct CompanyFeedSource {
    struct Bot {
        var id: String, name: String, art: String
        /// working · waiting · idle
        var state: String
        var task: String
        /// Minutes since its first one today, and a plain label.
        var steps: [(minute: Int, label: String)] = []
    }
    /// `col`: its place in `CompanyFeed.cols`.
    struct Card { var id: String, bot: String, col: Int, title: String, status: String, percent: Int, need: String? }
    struct Need {
        var id: String, bot: String?, title: String
        var isMail = false
        /// Asked in an incognito thread, so its words stay in the app.
        var isQuiet = false
    }
    struct Room {
        var id: String, name: String, who: [String], messages: [(from: String, text: String, at: String)]
        /// Its bots are at work on what was said last.
        var isInSession = false
    }

    var status: CompanyFeed.Status
    var company: CompanyJSON
    var catalog: CompanyCatalog
    var bots: [Bot] = []
    var cards: [Card] = []
    /// Only the questions that wait for the owner now.
    var needs: [Need] = []
    var rooms: [Room] = []
}

enum CompanyFeed {
    enum Status: String { case none, loading, ready }

    static let cols = ["To do", "Working", "Needs you", "Done"]
    /// The team of bots that were made for no team.
    static let others = "yours"

    /// What this app does when 3D asks, each with the cap of a 3D that reads its answer.
    static let answers = [("say", "chats"), ("watch-screen", "screen"), ("setup", "setup")]

    /// The feed as a 3D page with these caps may get it.
    static func fitted(_ feed: CompanyJSON, to caps: Set<String>) -> CompanyJSON {
        var out = feed
        if !caps.contains("archive") { (out["brains"], out["docs"]) = (nil, nil) }
        if !caps.contains("chats") { out["channels"] = nil }
        let can = answers.filter { caps.contains($0.1) }.map(\.0)
        out["appCaps"] = can.isEmpty ? nil : .strings(can)
        return out
    }

    /// The place as 3D may hear it. A thing it was not sent, because this person may not read it, is not named: they arrive at the archive.
    static func place(_ place: OfficePlace, in sent: CompanyJSON?) -> OfficePlace {
        guard place.kind == "thing" else { return place }
        let isSent = sent?["brains"]?.items.contains { $0["things"]?.items.contains { $0["id"]?.text == place.id } == true } == true
        return isSent ? place : OfficePlace(kind: "archive")
    }

    /// The message without `type` and `version`.
    static func make(_ src: CompanyFeedSource, scrub: CompanyScrubber) -> CompanyJSON {
        let c = src.company
        // Without a company there are no floors; the bots still go, for the lobby.
        let mine = CompanyOwnTeam.read(c["own"]), all = src.catalog.teams(with: mine)
        let joined = src.status == .ready ? Set(CompanyCatalog.joined(c, own: mine)) : []
        let known = all.filter { joined.contains($0.id) }
        func crew(_ team: String) -> [String: String] {
            Dictionary((c["crew"]?[team]?.fields.pairs ?? []).compactMap { pair in pair.value.text.map { (pair.key, $0) } }, uniquingKeysWith: { a, _ in a })
        }
        func nameOf(_ key: String, _ was: String) -> String { c["names"]?[key]?.text ?? was }

        var teamOf: [String: String] = [:]
        for bot in src.bots { teamOf[bot.id] = known.first { crew($0.id).values.contains(bot.id) }?.id ?? others }
        let byId = Dictionary(src.bots.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let loose = src.bots.filter { teamOf[$0.id] == others }

        var teams: [CompanyJSON] = known.map { t in
            let lead = t.leadKey.flatMap { crew(t.id)[$0] }.flatMap { byId[$0] }
            let own = c["rules"]?[t.id]?.texts, rules = own ?? t.rules, isOwn = t.own != nil
            // Every word of a team of your own is yours, so all of it is checked. The catalog's words are its own.
            var out: [(String, CompanyJSON)] = [
                ("id", .string(t.id)), ("name", .string(scrub(t.name(nameOf), 40, or: isOwn ? "A team of yours" : t.name))),
                ("line", .string(isOwn ? scrub(t.line, 90) : t.line)), ("goal", .string(isOwn ? scrub(t.goal, 90) : t.goal)),
                ("lead", .string(t.leadKey == nil ? "" : scrub(lead?.name ?? t.leadName(nameOf), 40, or: isOwn ? "The lead" : t.ln))),
                ("cols", .strings(cols)), ("rules", .strings(rules.prefix(8).map { scrub($0, 90) })),
            ]
            if let lead { out.append(("leadId", .string(lead.id))) }
            if t.leadKey != nil { out.append(("leadArt", .string(lead?.art ?? t.art))) }
            // The first jobs of a team of your own stay in the app.
            out.append(("jobs", .strings(isOwn ? [] : t.jobs.prefix(12).map { String($0.name.prefix(60)) })))
            // The one the person added last. The rules a team starts with were not learned.
            if let learned = own?.last(where: { !t.rules.contains($0) }) { out.append(("newRule", .string(scrub.strictly(learned, 90)))) }
            return .make(out)
        }
        if src.status == .ready, let first = loose.first {
            teams.append(.make([
                ("id", .string(others)), ("name", .string("Your other bots")), ("line", .string("")), ("goal", .string("")),
                ("lead", .string(scrub(first.name, 40))), ("cols", .strings(cols)), ("rules", .array([])), ("jobs", .array([])),
            ]))
        }
        let floors = Set(teams.compactMap { $0["id"]?.text })

        func title(_ need: CompanyFeedSource.Need) -> String {
            need.isMail ? "An email waits for you" : need.isQuiet ? "A question waits for you" : scrub(need.title, 120, or: "A question waits for you")
        }
        let bots: [CompanyJSON] = src.bots.map { bot in
            let need = src.needs.first { $0.bot == bot.id }
            // As in Right now: a bot with an open question needs you, whatever else it is doing.
            let state = need == nil ? bot.state : "waiting"
            let ask = state == "waiting" ? need.map(title) ?? "Waiting for you" : nil
            let team = teamOf[bot.id] ?? others
            var out: [(String, CompanyJSON)] = [
                ("id", .string(bot.id)), ("team", .string(team)), ("name", .string(scrub(bot.name, 40, or: "Bot"))), ("art", .string(bot.art)),
                ("state", .string(state)), ("app", .string("")), ("task", .string(ask ?? scrub(bot.task, 90))),
                ("steps", .array(bot.steps.suffix(8).map { .array([.int($0.minute), .string(scrub($0.label, 60, or: "Working"))]) })),
                // This app does not know which files a job left behind.
                ("files", .array([])),
            ]
            if let ask { out.append(("ask", .string(ask))) }
            if team == others { out.append(("yours", .bool(true))) }
            return .make(out)
        }

        let asked = Set(src.needs.map(\.id))
        var carried = Set<String>()
        var cards: [CompanyJSON] = src.cards.compactMap { card in
            guard let team = teamOf[card.bot], floors.contains(team) else { return nil }
            // Work that waits for an answer is under Needs you, as on the team page.
            let isAsked = card.need.map(asked.contains) == true
            var out: [(String, CompanyJSON)] = [
                ("id", .string(card.id)), ("team", .string(team)), ("col", .int(isAsked ? 2 : card.col)), ("title", .string(scrub(card.title, 80, or: "A job"))),
                ("bot", .string(card.bot)), ("note", .string(scrub(card.status, 80))), ("p", .int(min(100, max(0, card.percent)))),
            ]
            if let need = card.need, asked.contains(need) {
                carried.insert(need)
                out.append(("need", .string(need)))
            }
            return .make(out)
        }
        // A question no job carries still belongs on its team's board.
        for need in src.needs where !carried.contains(need.id) {
            guard let bot = need.bot, let team = teamOf[bot], floors.contains(team) else { continue }
            cards.append(.make([
                ("id", .string("need:\(need.id)")), ("team", .string(team)), ("col", .int(2)), ("title", .string(title(need))),
                ("bot", .string(bot)), ("note", .string("Waiting for you")), ("p", .int(0)), ("need", .string(need.id)),
            ]))
        }

        let rooms: [CompanyJSON] = src.rooms.map { room in
            // A meeting is one run of a group chat: it is on while the bots talk.
            .make([
                ("id", .string(room.id)), ("name", .string(scrub(room.name, 60, or: "Room"))), ("kind", .string(room.isInSession ? "meeting" : "chat")), ("who", .strings(room.who)),
                ("limit", .string(companyCount(room.who.count, "bot"))),
                ("msgs", .array(room.messages.suffix(12).map { .strings([$0.from, scrub($0.text, 160), $0.at]) })),
                ("end", .strings(room.isInSession ? ["", "", ""] : ["quiet", room.messages.last.map { scrub($0.text, 120) } ?? "Nothing said yet", ""])),
            ])
        }
        // 3D only opens a question, so its button says that. The answer stays in the app.
        let needs: [CompanyJSON] = src.needs.map { need in
            var out: [(String, CompanyJSON)] = [("id", .string(need.id))]
            if let bot = need.bot {
                if let team = teamOf[bot], floors.contains(team) { out.append(("team", .string(team))) }
                out.append(("bot", .string(bot)))
            }
            return .make(out + [("title", .string(title(need))), ("yes", .string("Open it")), ("done", .string("Answered"))])
        }
        let seats: [CompanyJSON] = floors.isEmpty ? [] : teams.compactMap { $0["id"]?.text }.map { id in
            let here = src.bots.filter { teamOf[$0.id] == id }.count
            return .make([("team", .string(id)), ("count", .int(max(all.first { $0.id == id }.map { $0.bots.count + ($0.leadKey == nil ? 0 : 1) } ?? 0, here)))])
        }

        var out: [(String, CompanyJSON)] = [
            ("status", .string(src.status.rawValue)), ("teams", .array(teams)), ("bots", .array(bots)), ("cards", .array(cards)),
            ("rooms", .array(rooms)), ("needs", .array(needs)), ("seats", .array(seats)),
            ("renewals", .array(renewals(c, asked: asked, scrub: scrub))), ("people", .array(people(c, scrub: scrub))),
            ("brains", .array(src.status == .loading ? [] : brains(c, scrub: scrub))), ("docs", .array(src.status == .loading ? [] : docs(c, scrub: scrub))),
            // Empty until the rooms agents share have a source here.
            ("channels", .array([])),
        ]
        // Only a name from the catalog: a business in the person's own words stays here.
        if let kind = c["kind"]?.text, src.catalog.biz.contains(where: { $0.n == kind }) { out.append(("business", .make([("kind", .string(kind))]))) }
        return .make(out)
    }

    /// Names and days. What they cost stays in the app.
    private static func renewals(_ c: CompanyJSON, asked: Set<String>, scrub: CompanyScrubber) -> [CompanyJSON] {
        (c["renewals"]?.items ?? []).compactMap { raw in
            guard let r = CompanyRenewal(raw) else { return nil }
            var out: [(String, CompanyJSON)] = [("id", .string(r.id)), ("name", .string(scrub.strictly(r.name, 60, or: "A renewal"))), ("day", .int(min(31, max(1, r.day))))]
            if r.yearly, let month = r.month, (1...12).contains(month) { out.append(("month", .int(month))) }
            out.append(("yearly", .bool(r.yearly)))
            if let need = raw["need"]?.text, asked.contains(need) { out.append(("need", .string(need))) }
            return .make(out)
        }
    }

    /// Seats, titles and who holds them. A seat's rule and its limits stay in the app.
    private static func people(_ c: CompanyJSON, scrub: CompanyScrubber) -> [CompanyJSON] {
        let seats = (c["seats"]?.items ?? []).compactMap(CompanySeat.init), ids = Set(seats.map(\.id))
        return seats.map { seat in
            var out: [(String, CompanyJSON)] = [("id", .string(seat.id)), ("title", .string(scrub.strictly(seat.title, 60, or: "A seat")))]
            if let boss = seat.boss, boss != seat.id, ids.contains(boss) { out.append(("boss", .string(boss))) }
            out.append(("holder", .string(seat.holder.map { $0.isBot ? "bot" : "person" } ?? "empty")))
            out.append(("name", .string(seat.holder.map { $0.isYou ? "You" : scrub.strictly($0.name, 40, or: $0.isBot ? "Bot" : "Someone") } ?? "")))
            return .make(out)
        }
    }

    private static let mostThings = 250
    private struct Pair: Hashable { let from: String, to: String }

    /// Names and connections only. What the viewer may not read is a number, and nothing else tells it is there.
    private static func brains(_ c: CompanyJSON, scrub: CompanyScrubber) -> [CompanyJSON] {
        let mine = (c["seats"]?.items ?? []).filter { $0["holder"]?["kind"]?.text == "person" && $0["holder"]?["you"]?.flag == true }
        let reads = Set(mine.flatMap { $0["reads"]?.texts ?? [] })
        // Readers that are missing or can't be read let nobody in.
        func canSee(_ thing: CompanyJSON) -> Bool {
            guard let readers = thing[2]?.text else { return false }
            return readers == "all" || readers.split(separator: " ").contains { reads.contains(String($0)) }
        }
        func kindName(_ kind: String?) -> String { scrub.strictly(kind, 40, or: "Thing") }
        func unique<T: Hashable>(_ list: [T]) -> [T] {
            var seen = Set<T>()
            return list.filter { seen.insert($0).inserted }
        }
        return (c["brains"]?.fields.pairs ?? []).map { key, b in
            let every = b["n"]?.fields.pairs ?? [], open = every.filter { canSee($0.value) }, ids = Set(open.map(\.key))
            let pairs = unique((b["l"]?.items ?? []).compactMap { l -> Pair? in
                guard let from = l[0]?.text, let to = l[1]?.text, from != to, ids.contains(from), ids.contains(to) else { return nil }
                return Pair(from: from, to: to)
            })
            var links: [String: Int] = [:]
            for pair in pairs { for id in [pair.from, pair.to] { links[id, default: 0] += 1 } }
            // Most links first; the ones with as many keep their order.
            let sent = open.enumerated().sorted { a, z in
                let (x, y) = (links[a.element.key] ?? 0, links[z.element.key] ?? 0)
                return x == y ? a.offset < z.offset : x > y
            }.prefix(mostThings).map(\.element)
            let here = Set(sent.map(\.key))
            func name(_ id: String) -> CompanyJSON { .string(CompanyBrains.outside(c["brains"], key, id)) }
            let kindOf = sent.map { kindName($0.value[1]?.text) }, kinds = b["kinds"]?.fields.pairs.map(\.key) ?? []
            let kindLinks = unique((b["s"]?.items ?? []).compactMap { s -> Pair? in
                guard let from = s[0]?.text, let to = s[2]?.text, kinds.contains(from), kinds.contains(to) else { return nil }
                return Pair(from: kindName(from), to: kindName(to))
            })
            return .make([
                ("id", .string(key)), ("name", .string(scrub.strictly(b["name"]?.text, 60, or: "Company brain"))),
                ("kinds", .array(unique(kinds.map(kindName) + kindOf).map { kind in .make([("name", .string(kind)), ("count", .int(kindOf.filter { $0 == kind }.count))]) })),
                ("kindLinks", .array(kindLinks.map { .strings([$0.from, $0.to]) })),
                ("things", .array(zip(sent, kindOf).map { thing, kind in
                    .make([("id", name(thing.key)), ("name", .string(scrub.strictly(thing.value[0]?.text, 60, or: "Private"))), ("kind", .string(kind))])
                })),
                ("links", .array(pairs.filter { here.contains($0.from) && here.contains($0.to) }.map { .make([("from", name($0.from)), ("to", name($0.to))]) })),
                ("hidden", .int(every.count - open.count)), ("more", .int(open.count - sent.count)),
            ])
        }
    }

    private static let docKinds: [(String, Set<String>)] = [
        ("Sheet", ["xls", "xlsx", "csv", "tsv", "numbers", "ods"]), ("PDF", ["pdf"]), ("Slides", ["ppt", "pptx", "key", "odp"]),
        ("Picture", ["png", "jpg", "jpeg", "gif", "webp", "heic", "svg", "tif", "tiff"]), ("Document", ["doc", "docx", "pages", "odt", "rtf", "txt", "md"]),
    ]
    /// A document's name, its kind and how many parts were read. What it says stays in the app.
    private static func docs(_ c: CompanyJSON, scrub: CompanyScrubber) -> [CompanyJSON] {
        (c["docs"]?.items ?? []).compactMap { doc in
            guard let id = doc["id"]?.text else { return nil }
            let name = doc["n"]?.text ?? "", parts = name.split(separator: ".", omittingEmptySubsequences: false)
            let kind = parts.count > 1 ? docKinds.first { $0.1.contains(parts.last!.lowercased()) }?.0 : nil
            return .make([
                ("id", .string(id)), ("name", .string(scrub.strictly(name, 80, or: "A document"))), ("kind", .string(kind ?? "File")),
                ("parts", .int(doc["b"]?.items.count ?? 0)),
            ])
        }
    }

    // MARK: Set up

    /// The step in 3D for a step of the Set up page. 3D starts with "Open" (0: nothing chosen
    /// yet) and ends with "Create" (9); the page's eight steps are between them. Only mapped here.
    static func step(of page: Int) -> Int { min(max(page, 0), CompanyDraft.lastStep) + 1 }
    static let createStep = 9
    /// What 3D asks to have typed in the app while Set up is open there, and the page's step that has it.
    static func stepBeside(_ page: CompanyPage) -> Int? {
        switch page {
        case .businesses: return 0
        case .brain, .documents: return 1
        case .ontology: return 2
        case .people: return 7
        default: return nil
        }
    }

    /// The draft as 3D may have it, without `type` and `n`. No setup is open once the company is made and its last screen is left.
    static func setup(_ d: CompanyDraft, isMade: Bool = false, isAsking: Bool = false, building: [CompanyStore.Building] = [],
                      nameOf: (String, String) -> String = { $1 }, scrub: CompanyScrubber) -> CompanyJSON {
        if isMade, building.isEmpty { return .make([("step", .null)]) }
        let step = !building.isEmpty || isAsking ? createStep : d.isBegun ? step(of: d.step) : 0
        let types = d.types
        func options(_ list: [CompanyDraft.Choice]) -> CompanyJSON {
            .array(list.map { .make([("id", .string($0.id)), ("name", .string($0.name)), ("note", .string($0.note))]) })
        }
        return .make([
            ("step", .int(step)), ("far", .int(max(step, d.isBegun ? self.step(of: d.far) : 0))),
            ("draft", .make([
                ("business", .string(d.business?.id ?? "")), ("name", .string(d.name.isEmpty ? "" : scrub.strictly(d.name, 60, or: "Your company"))),
                ("types", .strings(types.filter(\.isOn).map(\.id))), ("read", .string(d.depth)), ("teams", .strings(d.teamsOn.map(\.id))),
                ("size", .string(d.size)), ("where", .string(d.place)), ("decide", .string(d.decide?.rawValue ?? "")),
            ])),
            ("options", .make([
                ("business", .array(d.businesses.map { .make([("id", .string($0.id)), ("name", .string($0.n))]) })),
                ("types", .array(types.map { .make([("id", .string($0.id)), ("name", .string(scrub.strictly($0.kind.name, 40, or: "A type of yours")))]) })),
                ("read", options(CompanyDraft.depths)),
                ("teams", .array(d.teams.map(\.team).map { team in
                    .make([("id", .string(team.id)), ("name", .string(scrub.strictly(team.name(nameOf), 40, or: team.own == nil ? team.name : "A team of yours"))),
                           ("note", .string(team.own == nil ? team.goal : scrub(team.goal, 90))), ("art", .string(team.art))])
                })),
                ("size", options(CompanyDraft.sizes)),
                // A server is set up on a computer, so it is there only when it was chosen there.
                ("where", options(CompanyDraft.places.filter { $0.id != "server" || d.place == "server" })),
                ("decide", options(CompanySeat.Rule.allCases.map { .init(id: $0.rawValue, name: $0.name, note: $0.text) })),
            ])),
            ("build", building.isEmpty ? .null : .array(building.map { part in
                // A file goes by the catalog's name for it, never its own.
                var out: [(String, CompanyJSON)] = [("id", .string(part.id)), ("name", .string(part.kind == .file ? part.name : scrub.strictly(part.name, 60, or: "A part")))]
                switch part.state {
                case .waiting: out.append(("state", .string("wait")))
                case .making: out.append(("state", .string("doing")))
                case .ready: out.append(("state", .string("done")))
                case .failed(let why): out += [("state", .string("failed")), ("why", .string(scrub.strictly(why, 140, or: "It could not be made.")))]
                }
                return .make(out)
            })),
        ])
    }

    private static let pack = try! NSRegularExpression(pattern: #"avatar-packs/([A-Za-z0-9][A-Za-z0-9_-]*/[A-Za-z0-9][A-Za-z0-9_-]*)"#)
    /// A picture's path in the avatar packs. One with its own picture has none, so it wears the plain one.
    static func art(_ picture: String?) -> String {
        guard let picture, let m = pack.firstMatch(in: picture, range: NSRange(picture.startIndex..., in: picture)),
              let range = Range(m.range(at: 1), in: picture) else { return "originals/pip" }
        let path = String(picture[range])
        return path.hasSuffix("-sheet") ? String(path.dropLast(6)) : path
    }
}

/// A page of the company and its place in the 3D office (`company-go`).
struct OfficePlace: Equatable {
    let kind: String
    var id: String?

    static let lobby = OfficePlace(kind: "lobby")

    init(kind: String, id: String? = nil) {
        self.kind = kind
        self.id = id
    }

    init(_ page: CompanyPage) {
        switch page {
        case .home: self = .lobby
        case .today: self.init(kind: "today")
        // 3D's name for "Right now".
        case .now: self.init(kind: "map")
        case .bot(let id): self.init(kind: "bot", id: id)
        case .people, .whoSaysYes, .titles, .teams, .handovers: self.init(kind: "people")
        case .seat(let id): self.init(kind: "people", id: id)
        case .team(let id): self.init(kind: "team", id: id)
        case .renewals: self.init(kind: "renewals")
        case .brain, .ontology: self.init(kind: "archive")
        case .thing(let id): self.init(kind: "thing", id: id)
        case .documents, .reading: self.init(kind: "docs")
        case .document(let id): self.init(kind: "doc", id: id)
        case .businesses, .business: self.init(kind: "business")
        case .setup: self.init(kind: "setup")
        }
    }

    var json: CompanyJSON { .make([("kind", .string(kind))] + (id.map { [("id", .string($0))] } ?? [])) }
}

/// Why words did not go into a room, or that they did (`said`).
struct OfficeSaid: Equatable {
    let n: Int
    var ok = false
    var reason: GroupNotSaid.Reason?

    var json: CompanyJSON {
        .make([("type", .string("said")), ("n", .int(n)), ("ok", .bool(ok))] + (reason.map { [("reason", .string($0.rawValue))] } ?? []))
    }
}

/// Keeps one 3D page's words from going out twice. Only what was sent is
/// remembered: a refused one never went out, so its number may try again.
/// A new page, or a page that says it is ready again, counts from 1 and gets a new one.
struct OfficeSayBook {
    enum Turn: Equatable {
        case send
        /// On its way; its answer is still to come.
        case wait
        case answer(OfficeSaid)
    }
    private var answers: [Int: OfficeSaid] = [:]
    private var open: Int?

    mutating func take(_ n: Int) -> Turn {
        if open == n { return .wait }
        if let said = answers[n] { return .answer(said) }
        if open != nil { return .answer(OfficeSaid(n: n, reason: .busy)) }
        open = n
        return .send
    }

    mutating func done(_ said: OfficeSaid) {
        if said.ok { answers[said.n] = said }
        if open == said.n { open = nil }
    }
}

/// What 3D says. Everything it may ask opens something here, except for words
/// in a room, looking at a bot's screen and choices for Set up.
enum OfficeWord: Equatable {
    case open(BotRoute)
    /// Its answer to the `company-go` with that number.
    case arrived(n: Int, ok: Bool)
    /// The bot whose screen it shows, or nil for none.
    case watch(String?)
    /// Words for a room. `wrong`: they can't go, and why.
    case say(n: Int, room: String, text: String, wrong: GroupNotSaid.Reason?)
    /// Choices for Set up's draft, from the lists it was sent.
    case choose(CompanyDraft.Key, [String])
    /// Shows the app's own Create question. It never creates.
    case askToCreate
    /// Makes one part again that could not be made.
    case makeAgain(String)

    /// UTF-16 units, as the web counts.
    static let longest = 4000

    /// Reads a message from 3D. An id that was not in the last send, a page
    /// this app doesn't know, a request whose cap this 3D doesn't have, or any
    /// other request (such as `answer`) is nil. Only `say` always gets an answer.
    /// `setup` is the last `company-setup` this page was sent.
    init?(_ data: CompanyJSON, sent: CompanyJSON?, caps: Set<String>, setup: CompanyJSON? = nil) {
        let setup = caps.contains("setup") && setup?["step"]?.int != nil ? setup : nil
        switch data["type"]?.text {
        case "setup-set":
            guard let setup, let key = data["key"]?.text.flatMap(CompanyDraft.Key.init), let value = data["value"] else { return nil }
            let known = Set((setup["options"]?[key.rawValue]?.items ?? []).compactMap { $0["id"]?.text })
            var picked: [String] = []
            if key.isList {
                guard case .array(let list) = value else { return nil }
                for item in list {
                    guard let id = item.text, known.contains(id) else { return nil }
                    if !picked.contains(id) { picked.append(id) }
                }
            } else {
                guard let id = value.text, known.contains(id) else { return nil }
                picked = [id]
            }
            self = .choose(key, picked)
        case "setup-ask-create":
            guard setup != nil else { return nil }
            self = .askToCreate
        case "setup-retry":
            guard let id = data["id"]?.text, setup?["build"]?.items.contains(where: { $0["id"]?.text == id && $0["state"]?.text == "failed" }) == true else { return nil }
            self = .makeAgain(id)
        case "company-at":
            guard let n = data["n"]?.int, let ok = data["ok"]?.flag else { return nil }
            self = .arrived(n: n, ok: ok)
        case "company-action":
            guard let sent, let route = Self.route(data, sent) else { return nil }
            self = .open(route)
        case "watch-screen":
            guard caps.contains("screen") else { return nil }
            if data["botId"] == .null { self = .watch(nil); return }
            guard let bot = data["botId"]?.text, sent?["bots"]?.items.contains(where: { $0["id"]?.text == bot }) == true else { return nil }
            self = .watch(bot)
        case "say":
            guard caps.contains("chats"), let n = data["n"]?.double, n >= 0, n == n.rounded(), n <= 9_007_199_254_740_991 else { return nil }
            let room = data["roomId"]?.text, text = data["text"]?.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let known = room != nil && ((sent?["rooms"]?.items ?? []) + (sent?["channels"]?.items ?? [])).contains { $0["id"]?.text == room }
            self = .say(n: Int(n), room: room ?? "", text: text, wrong: !known ? .room : text.isEmpty ? .empty : text.utf16.count > Self.longest ? .long : nil)
        default: return nil
        }
    }

    private static func route(_ d: CompanyJSON, _ sent: CompanyJSON) -> BotRoute? {
        func known(_ key: String, in list: [CompanyJSON]) -> String? {
            guard let id = d[key]?.text, list.contains(where: { $0["id"]?.text == id }) else { return nil }
            return id
        }
        func items(_ key: String) -> [CompanyJSON] { sent[key]?.items ?? [] }
        switch d["action"]?.text {
        case "open-bot": return known("botId", in: items("bots")).map(BotRoute.botComputer)
        case "open-need": return known("needId", in: items("needs")).map { _ in .company(.today) }
        case "open-room": return known("roomId", in: items("rooms") + items("channels")).map(BotRoute.group)
        // Bots without a team have no team page.
        case "open-team": return known("teamId", in: items("teams")).map { $0 == CompanyFeed.others ? .computers : .company(.team($0)) }
        case "open-thing": return known("thingId", in: items("brains").flatMap { $0["things"]?.items ?? [] }).map { .company(.thing($0)) }
        case "open-doc": return known("docId", in: items("docs")).map { .company(.document($0)) }
        case "open-renewal": return known("renewalId", in: items("renewals")).map { _ in .company(.renewals) }
        case "open-seat": return known("seatId", in: items("people")).map { .company(.seat($0)) }
        case "open-page": return d["page"]?.text.flatMap { pages[$0] }
        default: return nil
        }
    }

    private static let pages: [String: BotRoute] = [
        "today": .company(.today), "map": .company(.now), "computers": .computers, "people": .company(.people), "renewals": .company(.renewals),
        "rooms": .groups, "brain": .company(.brain), "ontology": .company(.ontology), "documents": .company(.documents),
        "business": .company(.businesses), "setup": .company(.setup), "teams": .company(.teams),
    ]
}
