import Foundation

// MARK: - Catalog

/// `office-company-catalog.json`, the same file the web's company pages read
/// (allternit-ai src/views/office/company/catalog.json): businesses, teams,
/// titles and the words each kind of business starts with.
struct CompanyCatalog: Decodable, Sendable {
    struct Title: Decodable, Sendable, Hashable { let n: String; let l: String; let lv: String; let d: String }
    struct Industry: Decodable, Sendable { let g: String; let n: String }
    /// `o`: a type's own name and examples for this business (`["Dish", "Loaf", ["Rye"]]`).
    struct Business: Decodable, Sendable, Identifiable {
        let id: String, n: String, k: String, gi: Int, g: String, w: String
        let o: [Rename]
    }
    struct Rename: Decodable, Sendable {
        let from: String, to: String, examples: [String]
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            from = try c.decode(String.self)
            to = try c.decode(String.self)
            examples = c.isAtEnd ? [] : try c.decode([String].self)
        }
    }
    struct Words: Decodable, Sendable {
        struct Kind: Decodable, Sendable { let n: String; let p: [String]; let e: [String] }
        let ks: [Kind]
        let ls: [[String]]
    }
    struct Kind: Decodable, Sendable { let id: String; let teams: [String] }
    struct Bot: Decodable, Sendable, Hashable {
        let name: String, art: String
        /// How the company remembers it: the name of a built-in one, or the id of one of the owner's own.
        let key: String
        init(name: String, art: String, key: String) { (self.name, self.art, self.key) = (name, art, key) }
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            name = try c.decode(String.self)
            art = try c.decode(String.self)
            key = name
        }
    }
    struct Job: Decodable, Sendable, Hashable {
        let name: String
        init(name: String) { self.name = name }
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            name = try c.decode(String.self)
        }
    }
    struct Team: Decodable, Sendable, Identifiable {
        /// `ln`: the lead's name, empty in a team of the owner's own that nobody leads.
        let id: String, name: String, line: String, goal: String, ln: String, grp: String, art: String
        let rules: [String], jobs: [Job], alone: [String], you: [String], bots: [Bot]
        /// Set when it is one of the owner's own (`CompanyOwnTeams`), never in the catalog's file.
        var own: CompanyOwnTeam?
        private enum CodingKeys: String, CodingKey { case id, name, line, goal, ln, grp, art, rules, jobs, alone, you, bots }
    }
    struct Flow: Decodable, Sendable, Identifiable {
        struct Step: Decodable, Sendable {
            let team: String, does: String, asks: Bool
            init(from decoder: Decoder) throws {
                var c = try decoder.unkeyedContainer()
                team = try c.decode(String.self)
                does = try c.decode(String.self)
                asks = c.isAtEnd ? false : (try c.decode(Int.self)) != 0
            }
        }
        let id: String, name: String, line: String, steps: [Step]
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            id = try c.decode(String.self)
            name = try c.decode(String.self)
            line = try c.decode(String.self)
            steps = try c.decode([Step].self)
        }
    }
    struct Know: Decodable, Sendable, Identifiable {
        let n: String, m: String
        var id: String { n }
    }

    let titles: [Title], ind: [Industry], biz: [Business], words: [String: Words], kinds: [Kind]
    /// The built-in teams. Pages read `CompanyStore.teams`, which has the owner's own too.
    let teams: [Team], flows: [Flow], know: [String: [Know]]

    static let shared: CompanyCatalog = {
        guard let url = Bundle.main.url(forResource: "office-company-catalog", withExtension: "json"),
              let data = try? Data(contentsOf: url), let catalog = try? JSONDecoder().decode(CompanyCatalog.self, from: data) else {
            assertionFailure("office-company-catalog.json is missing or has another shape")
            return CompanyCatalog(titles: [], ind: [], biz: [], words: [:], kinds: [], teams: [], flows: [], know: [:])
        }
        return catalog
    }()

    private init(titles: [Title], ind: [Industry], biz: [Business], words: [String: Words], kinds: [Kind],
                 teams: [Team], flows: [Flow], know: [String: [Know]]) {
        (self.titles, self.ind, self.biz, self.words) = (titles, ind, biz, words)
        (self.kinds, self.teams, self.flows, self.know) = (kinds, teams, flows, know)
    }

    func team(_ id: String) -> Team? { teams.first { $0.id == id } }
    func business(_ id: String) -> Business? { biz.first { $0.id == id } }
    func teams(for business: Business) -> [Team] {
        (kinds.first { $0.id == business.k }?.teams ?? []).compactMap(team)
    }

    /// The types and relationships a business starts with, in its own words.
    func ontology(of business: Business) -> CompanyOntology {
        guard let words = words[business.k] else { return CompanyOntology(types: [], links: []) }
        func name(_ type: String) -> String { business.o.first { $0.from == type }?.to ?? type }
        return CompanyOntology(
            types: words.ks.map { kind in
                CompanyOntology.Kind(name: name(kind.n), examples: business.o.first { $0.from == kind.n }?.examples ?? kind.e, fields: kind.p)
            },
            links: words.ls.filter { $0.count == 3 }.map { .init(from: name($0[0]), label: $0[1], to: name($0[2])) }
        )
    }

    /// Businesses whose words match what was typed ("I run a bakery").
    func search(_ text: String) -> [Business] {
        let skip: Set<String> = ["run", "own", "have", "the", "and", "for", "our", "shop"]
        let words = text.lowercased().split { !($0.isLetter) }.map(String.init).filter { $0.count > 2 && !skip.contains($0) }
        return biz.filter { b in words.contains { "\(b.n) \(b.w)".lowercased().contains($0) } }
    }

    /// Avatar pack art without a moving sheet; the rest of the catalog's art has one.
    private static let stillArt: Set<String> = [
        "creatures/bramble", "creatures/cleo", "creatures/dusty", "creatures/reeds",
        "gizzi-family/gizzi-bright", "gizzi-family/gizzi-dreamy", "gizzi-family/gizzi-grit", "gizzi-family/gizzi-jolt", "gizzi-family/gizzi-sage",
        "office-professionals/analyst", "office-professionals/assistant", "office-professionals/bookkeeper",
        "office-professionals/designer", "office-professionals/engineer", "office-professionals/liaison",
        "originals/beano", "originals/bloom", "originals/clove", "originals/dia", "originals/lovo", "originals/penta",
        "originals/trapp", "originals/twinkle",
        "soft-vinyl/dev", "soft-vinyl/kai", "soft-vinyl/lumi", "soft-vinyl/rosa",
    ]

    /// `soft-vinyl/kai` → its still picture, and the sheet when it moves.
    static func artPaths(_ art: String) -> (portrait: String, sheet: String?) {
        let name = art.split(separator: "#").first.map(String.init) ?? art
        return (CompanyCharacterPack.portrait(name) ?? "/avatar-packs/\(name).webp", stillArt.contains(name) ? nil : "/avatar-packs/\(name)-sheet.webp")
    }

    private static let stockArt = Set(shared.teams.flatMap { [$0.art] + $0.bots.map(\.art) }.map { $0.split(separator: "#").first.map(String.init) ?? $0 })
    /// A look there is a picture for. A bot is saved with the plain one instead of a look that is in no pack.
    static func drawable(_ art: String) -> String {
        let name = art.split(separator: "#").first.map(String.init) ?? art
        return CompanyCharacterPack.portrait(name) != nil || stockArt.contains(name) ? name : CompanyOwnTeam.plainArt
    }
}

/// The things a business deals with and how they connect. Saved in `setup.onto`.
struct CompanyOntology: Equatable, Sendable {
    struct Kind: Equatable, Sendable, Identifiable {
        var name: String, examples: [String], fields: [String]
        var id: String { name }
    }
    struct Link: Equatable, Sendable { var from: String, label: String, to: String }
    var types: [Kind]
    var links: [Link]

    init(types: [Kind], links: [Link]) {
        self.types = types
        self.links = links
    }

    init(_ json: CompanyJSON) {
        types = (json["types"]?.items ?? []).compactMap { t in
            t["name"]?.text.map { Kind(name: $0, examples: t["examples"]?.texts ?? [], fields: t["fields"]?.texts ?? []) }
        }
        links = (json["links"]?.items ?? []).compactMap { l in
            let parts = l.texts
            return parts.count == 3 ? Link(from: parts[0], label: parts[1], to: parts[2]) : nil
        }
    }

    var json: CompanyJSON {
        .make([
            ("types", .array(types.map { .make([("name", .string($0.name)), ("examples", .strings($0.examples)), ("fields", .strings($0.fields))]) })),
            ("links", .array(links.map { .strings([$0.from, $0.label, $0.to]) })),
        ])
    }
}

// MARK: - Seats

/// One seat on the chart, read from the record (web seats.ts).
struct CompanySeat: Identifiable, Hashable, Sendable {
    struct Holder: Hashable, Sendable {
        let isBot: Bool
        let name: String
        let isYou: Bool
        let art: String?
        /// The real bot in the seat. Nil in a record from before seats kept it.
        var botId: String?
        var line: String { isYou ? "You" : name }
    }
    /// How a bot in the seat answers. The person's computer holds the bot to it (`CompanyCap`).
    enum Rule: String, CaseIterable, Identifiable, Sendable {
        case same, limit, person
        var id: String { rawValue }
        var name: String {
            switch self {
            case .same: return "On its own"
            case .limit: return "Up to a limit"
            case .person: return "Ask first"
            }
        }
        var text: String {
            switch self {
            case .same: return "This seat adds no limit. The bot follows its own settings."
            case .limit: return "It can spend up to the amount you set. Everything else asks you first."
            case .person: return "It prepares the answer and asks you first."
            }
        }
    }

    let id: String
    let title: String
    let boss: String?
    let holder: Holder?
    /// Nil until the person picks one: the bot then follows its own settings.
    let rule: Rule?
    /// Dollars each time, and dollars a day (nil: no daily amount).
    let limit: Double?
    let limitDay: Double?

    init?(_ json: CompanyJSON) {
        guard let id = json["id"]?.text else { return nil }
        self.id = id
        title = json["title"]?.text ?? ""
        boss = json["boss"]?.text
        if let h = json["holder"], let name = h["name"]?.text {
            holder = Holder(isBot: h["kind"]?.text == "bot", name: name, isYou: h["you"]?.flag == true, art: h["art"]?.text,
                            botId: h["botId"]?.text.flatMap { $0.isEmpty ? nil : $0 })
        } else {
            holder = nil
        }
        // One this app does not know asks first.
        rule = json["yes"].flatMap { $0 == .null ? nil : $0.text.flatMap(Rule.init) ?? .person }
        limit = json["limit"]?.double
        // One that can't be read counts as nothing allowed, never as no daily amount.
        limitDay = json["limitDay"].flatMap { $0 == .null ? nil : $0.double ?? 0 }
    }

    var isYou: Bool { holder.map { !$0.isBot && $0.isYou } ?? false }
    var who: String { holder?.line ?? "Nobody yet" }
}

/// What a computer holds one bot to (allternit-api `/office/seat-caps`). Amounts are whole US cents.
struct CompanyCap: Equatable, Sendable {
    /// Loosest first.
    enum Mode: String, Sendable, CaseIterable, Comparable {
        case none, limit, ask
        static func < (a: Mode, b: Mode) -> Bool { allCases.firstIndex(of: a)! < allCases.firstIndex(of: b)! }
    }
    /// What the person changed themselves. Only that may get looser on the computer.
    struct Edits: OptionSet, Sendable {
        let rawValue: Int
        static let mode = Edits(rawValue: 1), item = Edits(rawValue: 2), day = Edits(rawValue: 4)
        static let all: Edits = [.mode, .item, .day]
    }

    let mode: Mode
    /// Amounts only for a limit. `day` nil: no daily amount.
    let item: Int
    let day: Int?

    static let open = CompanyCap(.none)

    init(_ mode: Mode, item: Int = 0, day: Int? = nil) {
        self.mode = mode
        self.item = mode == .limit ? item : 0
        self.day = mode == .limit ? day : nil
    }

    /// The seat's rule as a cap: no rule yet sets none, and a limit without an amount allows none.
    init(_ seat: CompanySeat) {
        switch seat.rule {
        case nil, .same: self.init(.none)
        case .person: self.init(.ask)
        case .limit: self.init(.limit, item: Self.cents(seat.limit ?? 0), day: seat.limitDay.map(Self.cents))
        }
    }

    private static func cents(_ dollars: Double) -> Int {
        dollars.isFinite ? Int((min(max(dollars, 0), 1e10) * 100).rounded()) : 0
    }

    /// The tighter of two, amount by amount.
    static func tighter(_ a: CompanyCap, _ b: CompanyCap) -> CompanyCap {
        guard a.mode == b.mode else { return a.mode > b.mode ? a : b }
        return CompanyCap(a.mode, item: min(a.item, b.item), day: [a.day, b.day].compactMap { $0 }.min())
    }

    func isLooser(than other: CompanyCap) -> Bool { Self.tighter(self, other) != self }

    /// What to write for a seat's rule over what the computer has. A part the
    /// person did not change is never written looser than it is there.
    static func next(seat: CompanyCap, known: CompanyCap, edits: Edits) -> CompanyCap {
        let mode = edits.contains(.mode) ? seat.mode : max(seat.mode, known.mode)
        guard mode == .limit, seat.mode == .limit else { return mode == known.mode ? known : CompanyCap(mode) }
        guard known.mode == .limit else { return seat }
        return CompanyCap(.limit, item: edits.contains(.item) ? seat.item : min(seat.item, known.item),
                          day: edits.contains(.day) ? seat.day : [seat.day, known.day].compactMap { $0 }.min())
    }

    var words: String {
        switch mode {
        case .none: return "no limit from a seat"
        case .ask: return "asks you first"
        case .limit:
            let each = "up to \(CompanyRenewal.money(Double(item) / 100)) each time"
            return day.map { "\(each) and \(CompanyRenewal.money(Double($0) / 100)) a day" } ?? "\(each), with no daily amount"
        }
    }
}

/// The chart's rules, the same as web seats.ts so both surfaces place people alike.
enum CompanyChart {
    static let levels: [(id: String, name: String)] = [
        ("board", "Board"), ("owner", "Owners"), ("exec", "Executives"), ("mgr", "Managers"), ("staff", "Employees"), ("out", "Outside help"),
    ]

    static func levelName(_ title: String) -> String {
        let level = level(title)
        return levels.first { $0.id == level }?.name ?? "Employees"
    }

    static func yourSeat(_ seats: [CompanySeat]) -> CompanySeat? { seats.first(where: \.isYou) ?? seats.first }

    private static func plain(_ text: String) -> String {
        text.lowercased().filter { ("a"..."z").contains($0) || $0 == " " }.split(separator: " ").joined(separator: " ")
    }

    /// The catalog title someone typed, by its short or long name.
    static func findTitle(_ text: String, in catalog: CompanyCatalog = .shared) -> CompanyCatalog.Title? {
        let q = plain(text)
        return q.isEmpty ? nil : catalog.titles.first { plain($0.n) == q || (!$0.l.isEmpty && plain($0.l) == q) }
    }

    private static func has(_ text: String, _ pattern: String) -> Bool {
        text.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil
    }

    static func level(_ title: String) -> String {
        if let known = findTitle(title) { return known.lv }
        if has(title, #"\b(board|trustee)\b"#) { return "board" }
        if has(title, #"^(founder|owner)\b"#) { return "owner" }
        if has(title, #"^(chief|vp|vice president|head of)\b"#) { return "exec" }
        return has(title, #"\b(manager|director|lead|supervisor)\b"#) ? "mgr" : "staff"
    }

    /// One line adds someone: "Priya Shah, CTO".
    static func readLine(_ line: String) -> (name: String, title: String)? {
        let marked = line.replacingOccurrences(of: #",| - | – | as (?:our |the |a |an )?"#, with: "\u{1}", options: [.regularExpression, .caseInsensitive])
        let parts = marked.split(separator: "\u{1}").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard let name = parts.first else { return nil }
        let said = parts.dropFirst().joined(separator: ", ")
        return (name, findTitle(said)?.n ?? said.prefix(1).uppercased() + said.dropFirst())
    }

    /// Who a new title reports to: the closest filled level above it, you before anyone else.
    static func boss(for title: String, in seats: [CompanySeat]) -> String? {
        let order = levels.map(\.id)
        let at = order.firstIndex(of: level(title)) ?? 4
        guard let you = yourSeat(seats), at > 0 else { return nil }
        if at == 1 { return seats.first { level($0.title) == "board" }?.id }
        return you.id
    }

    /// Everyone under a seat, so nobody can report to their own team.
    static func under(_ id: String, in seats: [CompanySeat]) -> Set<String> {
        var out = Set<String>()
        func walk(_ boss: String) {
            for seat in seats where seat.boss == boss && out.insert(seat.id).inserted { walk(seat.id) }
        }
        walk(id)
        return out
    }

    /// The chart as rows: each seat under its boss, with how deep it sits. A seat whose boss is gone starts a branch.
    static func rows(_ seats: [CompanySeat]) -> [(seat: CompanySeat, depth: Int)] {
        let ids = Set(seats.map(\.id))
        var out: [(seat: CompanySeat, depth: Int)] = []
        var seen = Set<String>()
        func walk(_ seat: CompanySeat, _ depth: Int) {
            guard seen.insert(seat.id).inserted else { return }
            out.append((seat, depth))
            for next in seats where next.boss == seat.id { walk(next, depth + 1) }
        }
        for seat in seats where seat.boss.map({ !ids.contains($0) }) ?? true { walk(seat, 0) }
        for seat in seats { walk(seat, 0) }
        return out
    }

    private static let runs: [String: [String]] = [
        "engineering": ["Engineering manager", "VP of Engineering", "CTO"], "support": ["Support manager", "CCO"],
        "marketing": ["Marketing manager", "VP of Marketing", "CMO"], "sales": ["Sales manager", "VP of Sales", "CRO"],
        "finance": ["Finance manager", "Controller", "VP of Finance", "CFO"], "operations": ["Operations manager", "VP of Operations", "COO"],
        "product": ["Product manager", "CPO", "CTO"], "design": ["Creative director", "CPO", "CMO"], "data": ["CDO", "CIO", "CTO"],
        "it": ["IT manager", "CIO", "CTO"], "security": ["CISO", "CIO", "CTO"], "success": ["Account director", "CCO", "COO"],
        "projects": ["Project manager", "COO"], "stock": ["Warehouse manager", "COO"], "delivery": ["Account director", "COO"],
        "field": ["Operations manager", "COO"], "legal": ["Legal manager", "CLO", "General counsel"], "buying": ["CFO", "COO"],
        "compliance": ["Chief compliance officer", "CLO"], "people": ["HR manager", "VP of People", "CHRO"],
        "hiring": ["HR manager", "VP of People", "CHRO"], "training": ["HR manager", "CHRO"], "leadership": ["Chief of staff"],
        "newsroom": ["Editor in chief"],
    ]

    /// The seat that oversees a team until you choose one: its own lead, else the closest title that is filled, else you.
    static func overseer(_ seats: [CompanySeat], team: String, lead: String) -> String? {
        if let own = seats.first(where: { $0.holder?.isBot == true && $0.holder?.name == lead }) { return own.id }
        for title in runs[team] ?? [] {
            if let seat = seats.first(where: { $0.holder != nil && $0.title == title }) { return seat.id }
        }
        return yourSeat(seats)?.id
    }

    // MARK: Who says yes

    struct Question: Identifiable, Sendable {
        let label: String
        let steps: [(seat: String, limit: Double?)]
        var id: String { label }
    }
    /// Who a question reaches first; a limit marks the money questions.
    static let questions: [Question] = [
        .init(label: "Release software", steps: [("cto", nil)]),
        .init(label: "Publish posts and pages", steps: [("cmo", nil)]),
        .init(label: "Answer customers by email", steps: [("sup", nil)]),
        .init(label: "Special deals and discounts", steps: [("sal", nil)]),
        .init(label: "Refunds", steps: [("sup", 200), ("cfo", 5000), ("ceo", nil)]),
        .init(label: "Spend money", steps: [("fin", 500), ("cfo", 10000), ("ceo", nil)]),
        .init(label: "Sign contracts", steps: [("clo", nil)]),
        .init(label: "Change your prices", steps: [("ceo", nil)]),
        .init(label: "Add people and bots", steps: [("ceo", nil)]),
        .init(label: "Change facts in the company brain", steps: [("ceo", nil)]),
    ]
    private static let seatTitle = ["ceo": "CEO", "cto": "CTO", "cmo": "CMO", "cfo": "CFO", "sup": "Support manager",
                                    "sal": "Sales manager", "fin": "Finance manager", "clo": "General counsel"]

    /// Climb from a seat to whoever can really answer, and the amount they can answer up to.
    static func decider(_ seats: [CompanySeat], from: String, limit: Double?) -> (seat: CompanySeat, limit: Double?)? {
        var seat = seats.first { $0.id == from } ?? seats.first { $0.holder != nil && $0.title == seatTitle[from] }
        for _ in 0..<9 {
            guard let s = seat else { break }
            if s.holder?.isBot == false || s.boss == nil { return (s, limit) }
            if s.holder != nil, s.rule == .same { return (s, limit) }
            if s.holder != nil, s.rule == .limit, let limit, let own = s.limit, own > 0 { return (s, min(limit, own)) }
            seat = seats.first { $0.id == s.boss }
        }
        return (seat ?? yourSeat(seats)).map { ($0, limit) }
    }

    /// The people and bots a question goes through, in order.
    static func answers(_ seats: [CompanySeat], _ question: Question) -> [(seat: CompanySeat, limit: Double?)] {
        let steps = question.steps.compactMap { decider(seats, from: $0.seat, limit: $0.limit) }
        return steps.enumerated().filter { index, step in index + 1 >= steps.count || steps[index + 1].seat.id != step.seat.id }.map(\.element)
    }
}
