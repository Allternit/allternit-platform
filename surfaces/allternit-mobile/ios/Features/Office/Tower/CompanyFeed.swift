import Foundation

/// The company as the 3D office may see it: names, states and short labels,
/// never what a document, a fact or a renewal says (web feed.ts; contract:
/// COMPANY-FEED.md version 2, the `company` and `places` groups).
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
    struct Room { var id: String, name: String, who: [String], messages: [(from: String, text: String, at: String)] }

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

    /// The message without `type` and `version`.
    static func make(_ src: CompanyFeedSource, scrub: CompanyScrubber) -> CompanyJSON {
        let c = src.company
        // Without a company there are no floors; the bots still go, for the lobby.
        let joined = src.status == .ready ? Set(c["joined"]?.texts ?? []) : []
        let known = src.catalog.teams.filter { joined.contains($0.id) }
        func crew(_ team: String) -> [String: String] {
            Dictionary((c["crew"]?[team]?.fields.pairs ?? []).compactMap { pair in pair.value.text.map { (pair.key, $0) } }, uniquingKeysWith: { a, _ in a })
        }
        func nameOf(_ key: String, _ was: String) -> String { c["names"]?[key]?.text ?? was }

        var teamOf: [String: String] = [:]
        for bot in src.bots { teamOf[bot.id] = known.first { crew($0.id).values.contains(bot.id) }?.id ?? others }
        let byId = Dictionary(src.bots.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let loose = src.bots.filter { teamOf[$0.id] == others }

        var teams: [CompanyJSON] = known.map { t in
            let lead = crew(t.id)["lead"].flatMap { byId[$0] }
            let own = c["rules"]?[t.id]?.texts, rules = own ?? t.rules
            var out: [(String, CompanyJSON)] = [
                ("id", .string(t.id)), ("name", .string(scrub(nameOf("team:\(t.id)", t.name), 40, or: t.name))),
                ("line", .string(t.line)), ("goal", .string(t.goal)),
                ("lead", .string(scrub(lead?.name ?? nameOf("bot:\(t.ln)", t.ln), 40, or: t.ln))),
                ("cols", .strings(cols)), ("rules", .strings(rules.prefix(8).map { scrub($0, 90) })),
            ]
            if let lead { out.append(("leadId", .string(lead.id))) }
            out.append(("leadArt", .string(lead?.art ?? t.art)))
            out.append(("jobs", .strings(t.jobs.prefix(12).map { String($0.name.prefix(60)) })))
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
            // As on the Map: a bot with an open question needs you, whatever else it is doing.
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
            var out: [(String, CompanyJSON)] = [
                ("id", .string(card.id)), ("team", .string(team)), ("col", .int(card.col)), ("title", .string(scrub(card.title, 80, or: "A job"))),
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
            .make([
                ("id", .string(room.id)), ("name", .string(scrub(room.name, 60, or: "Room"))), ("kind", .string("chat")), ("who", .strings(room.who)),
                ("limit", .string(companyCount(room.who.count, "bot"))),
                ("msgs", .array(room.messages.suffix(12).map { .strings([$0.from, scrub($0.text, 160), $0.at]) })),
                ("end", .strings(["quiet", room.messages.last.map { scrub($0.text, 120) } ?? "Nothing said yet", ""])),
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
            return .make([("team", .string(id)), ("count", .int(max(src.catalog.team(id).map { $0.bots.count + 1 } ?? 0, here)))])
        }

        var out: [(String, CompanyJSON)] = [
            ("status", .string(src.status.rawValue)), ("teams", .array(teams)), ("bots", .array(bots)), ("cards", .array(cards)),
            ("rooms", .array(rooms)), ("needs", .array(needs)), ("seats", .array(seats)),
            ("renewals", .array(renewals(c, asked: asked, scrub: scrub))), ("people", .array(people(c, scrub: scrub))),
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
        case .map: self.init(kind: "map")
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

/// What 3D says. Everything it may ask only opens something here.
enum OfficeWord: Equatable {
    case open(BotRoute)
    /// Its answer to the `company-go` with that number.
    case arrived(n: Int, ok: Bool)

    /// Reads a message from 3D. An id that was not in the last send, a page
    /// this app doesn't know, or any other request (such as `answer`) is nil.
    init?(_ data: CompanyJSON, sent: CompanyJSON?) {
        switch data["type"]?.text {
        case "company-at":
            guard let n = data["n"]?.int, let ok = data["ok"]?.flag else { return nil }
            self = .arrived(n: n, ok: ok)
        case "company-action":
            guard let sent, let route = Self.route(data, sent) else { return nil }
            self = .open(route)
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
        case "open-room": return known("roomId", in: items("rooms")).map(BotRoute.group)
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
        "today": .company(.today), "map": .company(.map), "computers": .computers, "people": .company(.people), "renewals": .company(.renewals),
        "rooms": .groups, "brain": .company(.brain), "ontology": .company(.ontology), "documents": .company(.documents),
        "business": .company(.businesses), "setup": .company(.setup), "teams": .company(.teams),
    ]
}
