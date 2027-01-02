import Foundation

// What the pages read out of the record. Views only: every change goes
// through `CompanyStore`, on the raw tree, so unknown fields stay.

struct CompanyFact: Identifiable, Hashable, Sendable {
    /// Its place in the thing's list.
    let id: Int
    let text: String, source: String, doc: String?
}

struct CompanyThing: Identifiable, Hashable, Sendable {
    let id: String, name: String, type: String
    let facts: [CompanyFact]
}

struct CompanyBrain: Sendable {
    struct Kind: Identifiable, Sendable {
        let name: String, fields: [String]
        var id: String { name }
    }
    struct Link: Hashable, Sendable { let from: String, to: String, label: String }

    let name: String, home: String
    let kinds: [Kind], things: [CompanyThing], links: [Link]
    /// How types connect, as `[from, how, to]`.
    let relations: [[String]]

    init(_ json: CompanyJSON) {
        name = json["name"]?.text ?? "Company brain"
        home = json["home"]?.text ?? "company"
        kinds = (json["kinds"]?.fields.pairs ?? []).map { Kind(name: $0.key, fields: $0.value["p"]?.texts ?? []) }
        things = (json["n"]?.fields.pairs ?? []).map { id, n in
            CompanyThing(id: id, name: n[0]?.text ?? id, type: n[1]?.text ?? "",
                         facts: (n[3]?.items ?? []).enumerated().map { CompanyFact(id: $0, text: $1[0]?.text ?? "", source: $1[1]?.text ?? "", doc: $1[2]?.text) })
        }
        links = (json["l"]?.items ?? []).compactMap { l in
            let p = l.texts
            return p.count == 3 ? Link(from: p[0], to: p[1], label: p[2]) : nil
        }
        relations = (json["s"]?.items ?? []).map(\.texts).filter { $0.count == 3 }
    }

    func thing(_ id: String) -> CompanyThing? { things.first { $0.id == id } }
}

/// Every brain of the company. The pages list the first one; 3D shows them all, so a thing opened there can be in another.
enum CompanyBrains {
    private static func has(_ brain: CompanyJSON, _ id: String) -> Bool { brain["n"]?[id].map { $0 != .null } ?? false }

    /// A thing's name outside its own brain. Two brains can each have a thing with the same id, so a shared one gets its brain's in front.
    static func outside(_ brains: CompanyJSON?, _ key: String, _ id: String) -> String {
        (brains?.fields.pairs ?? []).contains { $0.key != key && has($0.value, id) } ? "\(key)/\(id)" : id
    }

    /// The brain and the thing such a name means.
    static func find(_ brains: CompanyJSON?, _ name: String) -> (key: String, id: String)? {
        let all = brains?.fields.pairs ?? []
        for (key, brain) in all where name.hasPrefix("\(key)/") {
            let id = String(name.dropFirst(key.count + 1))
            if has(brain, id) { return (key, id) }
        }
        return all.first { has($0.value, name) }.map { ($0.key, name) }
    }
}

struct CompanyDoc: Identifiable, Sendable {
    struct Part: Identifiable, Sendable {
        let id: Int
        let title: String, text: String
        let facts: [Learned]
    }
    struct Learned: Hashable, Sendable { let thing: String, text: String }

    let id: String, name: String, added: String, from: String
    let parts: [Part]
    var learned: Int { parts.reduce(0) { $0 + $1.facts.count } }

    init?(_ json: CompanyJSON) {
        guard let id = json["id"]?.text else { return nil }
        self.id = id
        name = json["n"]?.text ?? "Document"
        added = json["s"]?.text ?? ""
        from = json["from"]?.text ?? ""
        parts = (json["b"]?.items ?? []).enumerated().map { index, b in
            Part(id: index, title: b[1]?.text ?? "", text: b[2]?.text ?? "",
                 facts: (b[3]?.items ?? []).compactMap { f in f[0]?.text.map { Learned(thing: $0, text: f[1]?.text ?? "") } })
        }
    }
}

struct CompanyRenewal: Identifiable, Hashable, Sendable {
    let id: String, name: String
    let day: Int, price: Double
    let yearly: Bool
    /// A yearly one's month, 1 to 12.
    let month: Int?

    init?(_ json: CompanyJSON) {
        guard let id = json["id"]?.text else { return nil }
        self.id = id
        name = json["n"]?.text ?? ""
        day = json["d"]?.int ?? 1
        price = json["a"]?.double ?? 0
        yearly = (json["year"]?.double ?? 0) != 0 || json["year"]?.flag == true
        month = json["m"]?.int
    }

    /// Its day in a month, or nil when it does not fall in it. The 31st lands on a shorter month's last day.
    /// `ahead`: months from now, for a yearly one that was saved without its month.
    func day(inMonth month: Int, days: Int, ahead: Int) -> Int? {
        if yearly, !(self.month.map { $0 == month } ?? (ahead % 12 == 0)) { return nil }
        return min(max(day, 1), days)
    }

    static func money(_ amount: Double) -> String {
        amount.formatted(.currency(code: "USD").precision(.fractionLength(amount == amount.rounded() ? 0 : 2)).locale(Locale(identifier: "en_US")))
    }
}

// MARK: - Set up's draft

/// Set up's one saved draft (web setup-link.ts). The pages and the 3D office
/// both read and write it, so neither can show something the other doesn't.
/// 3D only picks from the lists it was sent. The name, files, amounts and
/// types of your own are typed in the app.
struct CompanyDraft {
    struct Choice: Identifiable, Sendable { let id: String, name: String, note: String }
    /// A team that can be in the company, and whether Create makes it.
    struct TeamChoice: Identifiable {
        enum From { case own, kind, more }
        let team: CompanyCatalog.Team, from: From, isOn: Bool
        var id: String { team.id }
    }
    /// A type that can be in the ontology, and whether it is.
    struct TypeChoice: Identifiable { let id: String, kind: CompanyOntology.Kind, isOn: Bool }

    /// What 3D may choose, by its name in the messages.
    enum Key: String, CaseIterable {
        case business, types, read, teams, size, place = "where", decide
        /// The step of the Set up page it belongs to.
        var step: Int {
            switch self {
            case .business: return 0
            case .types: return 2
            case .read: return 3
            case .teams: return 4
            case .size: return 5
            case .place: return 6
            case .decide: return 7
            }
        }
        /// Any number of them, not one.
        var isList: Bool { self == .types || self == .teams }
    }

    static let lastStep = 7
    static let popular = ["software-company", "restaurant", "online-store", "cleaning", "marketing-agency", "dentist", "builder", "law-office",
                          "accounting-firm", "hair-salon", "property-manager", "consulting"]
    static let sizes = [Choice(id: "me", name: "Just me", note: "Every question comes to you. Add people any time."),
                        Choice(id: "few", name: "A few of us", note: "You, managers and the people doing the work."),
                        Choice(id: "big", name: "A bigger company", note: "Adds executives, a board and outside help.")]
    static let depths = [Choice(id: "quick", name: "Quick", note: "Only the main facts of each file"),
                         Choice(id: "mid", name: "Normal", note: "The facts most teams need"),
                         Choice(id: "deep", name: "Careful", note: "Small details too. Takes longer")]
    /// "This computer" is the web's word; on a phone it is one of yours.
    static let places = [Choice(id: "cloud", name: "Allternit Cloud", note: "Always there. Sleeps when nobody needs it. Comes with a paid plan."),
                         Choice(id: "here", name: "Your computer", note: "Your files stay there. It has to be on."),
                         Choice(id: "server", name: "A server you own", note: "Reached with SSH. Runs day and night.")]

    /// The record's `setup`, with every field this app doesn't know.
    private(set) var saved: CompanyJSON
    let catalog: CompanyCatalog
    /// The owner's own teams. They are kept beside the draft, not in it.
    let own: [CompanyOwnTeam]

    init(saved: CompanyJSON, catalog: CompanyCatalog, own: [CompanyOwnTeam] = []) {
        self.saved = saved
        self.catalog = catalog
        self.own = own
    }

    // MARK: Reading

    private func kept(_ key: String) -> CompanyJSON? { saved[key].flatMap { $0 == .null ? nil : $0 } }
    var step: Int { min(max(kept("step")?.int ?? 0, 0), Self.lastStep) }
    var far: Int { min(max(kept("far")?.int ?? 0, 0), Self.lastStep) }
    /// Something was chosen or opened before.
    var isBegun: Bool { ["step", "far", "biz", "name"].contains { saved[$0] != nil } }
    var name: String { (kept("name")?.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
    var business: CompanyCatalog.Business? { kept("biz")?.text.flatMap(catalog.business) ?? catalog.business("software-company") ?? catalog.biz.first }
    private var template: CompanyOntology { business.map(catalog.ontology) ?? CompanyOntology(types: [], links: []) }
    var ontology: CompanyOntology { kept("onto").map(CompanyOntology.init) ?? template }
    /// Types that are turned off, kept so they can come back with their relationships.
    private var spare: CompanyOntology { kept("spare").map(CompanyOntology.init) ?? CompanyOntology(types: [], links: []) }
    var have: CompanyJSON { kept("have") ?? .empty }
    /// Teams (`support`) and bots (`support/Refund Helper`) that are left out.
    var off: [String] { kept("off")?.texts ?? [] }
    /// Built-in teams added to the ones this kind of business starts with.
    var more: [String] { kept("more")?.texts ?? [] }
    /// What was said about a name the account already has, by `team/bot`: `new`, or the bot to use.
    var same: [String: String] {
        Dictionary((kept("same")?.fields.pairs ?? []).compactMap { pair in pair.value.text.map { (pair.key, $0) } }, uniquingKeysWith: { a, _ in a })
    }
    var depth: String { kept("depth")?.text ?? "mid" }
    var size: String { kept("size")?.text ?? "few" }
    var place: String { kept("place")?.text ?? "cloud" }
    /// The rule for every bot in a seat with none of its own. Nil until the person picks one.
    var decide: CompanySeat.Rule? { kept("decide")?.text.flatMap(CompanySeat.Rule.init) }
    /// Every team Set up offers: your own, the ones this kind of business starts with, then all the others.
    var teams: [TeamChoice] {
        let off = Set(off), more = Set(more), kind = business.map(catalog.teams) ?? [], known = Set(kind.map(\.id))
        return own.map { TeamChoice(team: .init($0), from: .own, isOn: !off.contains($0.id)) }
            + kind.map { TeamChoice(team: $0, from: .kind, isOn: !off.contains($0.id)) }
            + catalog.teams.filter { !known.contains($0.id) }.map { TeamChoice(team: $0, from: .more, isOn: more.contains($0.id)) }
    }
    var teamsOn: [CompanyCatalog.Team] { teams.filter(\.isOn).map(\.team) }
    /// Each team's bots that are not left out.
    var botCount: Int { plan(teamsOn).reduce(0) { $0 + $1.places.count } }

    /// These teams, ready to be made, without the bots that are off. Other bots send work by name, so a built-in bot whose name
    /// is taken gets its team's name too. Bots of your own keep the name you gave them, and so do bots that are already made (`crew`).
    func plan(_ teams: [CompanyCatalog.Team], nameOf: CompanyNameOf = { $1 }, crew: [String: [String: String]] = [:]) -> [CompanyPlan] {
        let off = Set(off), same = same
        var taken = Set<String>(), built: [String: CompanyPlan] = [:]
        func take(_ name: String) -> Bool { taken.insert(CompanyWords.trim(name).lowercased()).inserted }
        func rank(_ team: CompanyCatalog.Team) -> Int { team.own != nil ? 0 : crew[team.id] != nil ? 1 : 2 }
        // In turn, and in their own order within each turn.
        for team in (0...2).flatMap({ turn in teams.filter { rank($0) == turn } }) {
            let name = team.name(nameOf)
            built[team.id] = CompanyPlan(id: team.id, name: name, places: team.places(nameOf).filter { $0.isLead || !off.contains(CompanyPlace.key(team.id, $0.key)) }.map { place in
                var place = place
                let was = place.name, said = same[CompanyPlace.key(team.id, place.key)]
                place.use = said.map { $0 == "new" ? nil : $0 } ?? team.own?.bots.first { $0.id == place.key }?.use
                if !take(was), team.own == nil {
                    place.name = "\(was) (\(name))"
                    var n = 2
                    while !take(place.name) { (place.name, n) = ("\(was) \(n)", n + 1) }
                }
                return place
            })
        }
        return teams.compactMap { built[$0.id] }
    }
    /// The documents worth having that a file was added for.
    var files: [(name: String, from: String?, isFromApp: Bool)] {
        (business.flatMap { catalog.know[$0.k] } ?? []).compactMap { line in
            guard let got = have[line.n], got != .null, got["found"]?.flag != true else { return nil }
            return (line.n, got["from"]?.text, got["app"]?.text != nil)
        }
    }
    var businesses: [CompanyCatalog.Business] {
        var seen = Set<String>()
        return ([business?.id].compactMap { $0 } + Self.popular).filter { seen.insert($0).inserted }.compactMap(catalog.business)
    }

    /// The template's plain word for it. One of your own gets a code, because its name may be private.
    private func typeId(_ name: String) -> String {
        if let business, let at = template.types.firstIndex(where: { $0.name == name }), let words = catalog.words[business.k], words.ks.indices.contains(at) {
            return words.ks[at].n.lowercased().replacingOccurrences(of: "[^A-Za-z0-9_]+", with: "-", options: .regularExpression)
        }
        let code = name.unicodeScalars.reduce(UInt32(5381)) { ($0 &* 33) ^ $1.value }
        return "own-\(String(code, radix: 36))"
    }

    /// Every type there is to pick, on or off: the template's first, then your own by name, so turning one off moves none.
    var types: [TypeChoice] {
        let onto = ontology, on = Set(onto.types.map(\.name))
        var order: [String] = [], all: [String: CompanyOntology.Kind] = [:]
        for kind in template.types + (spare.types + onto.types).sorted(by: { $0.name.localizedCompare($1.name) == .orderedAscending }) {
            if all.updateValue(kind, forKey: kind.name) == nil { order.append(kind.name) }
        }
        return order.compactMap { name in all[name].map { TypeChoice(id: typeId(name), kind: $0, isOn: on.contains(name)) } }
    }

    // MARK: Changing

    mutating func set(_ key: String, _ value: CompanyJSON?) { saved[key] = value }
    /// Opens a step, and remembers how far the person came.
    mutating func go(_ next: Int) {
        saved["far"] = .int(max(kept("far")?.int ?? 0, next))
        saved["step"] = .int(next)
    }

    /// Another kind of business starts from its own template. The same one again changes nothing.
    mutating func choose(_ next: CompanyCatalog.Business) {
        let same = business?.id == next.id
        saved["biz"] = .string(next.id)
        guard !same else { return }
        (saved["onto"], saved["spare"]) = (catalog.ontology(of: next).json, nil)
        // Teams of your own stay as they are.
        (saved["off"], saved["more"]) = (.strings(off.filter { $0.hasPrefix("own-") }), .array([]))
        (saved["have"], saved["apps"]) = (.empty, .array([]))
    }

    /// Turns types on and off by name. One that is off keeps its relationships for when it comes back.
    mutating func setTypes(_ names: Set<String>) {
        struct Pair: Hashable { let from: String, to: String }
        let all = types
        var order: [Pair] = [], links: [Pair: CompanyOntology.Link] = [:]
        // Newest words last, so a relationship you renamed keeps your words.
        for link in template.links + spare.links + ontology.links {
            let pair = Pair(from: link.from, to: link.to)
            if links.updateValue(link, forKey: pair) == nil { order.append(pair) }
        }
        func part(_ keep: Bool) -> CompanyJSON {
            CompanyOntology(types: all.filter { names.contains($0.kind.name) == keep }.map(\.kind),
                            links: order.compactMap { links[$0] }.filter { (names.contains($0.from) && names.contains($0.to)) == keep }).json
        }
        (saved["onto"], saved["spare"]) = (part(true), part(false))
    }

    /// One of your own. A name that is there already is only turned on.
    mutating func addType(_ name: String) {
        var onto = ontology
        let on = Set(onto.types.map(\.name))
        if let known = types.first(where: { $0.kind.name.lowercased() == name.lowercased() }) { return setTypes(on.union([known.kind.name])) }
        if let first = onto.types.first { onto.links.append(.init(from: name, label: "belongs to", to: first.name)) }
        onto.types.append(.init(name: name, examples: [], fields: []))
        saved["onto"] = onto.json
        setTypes(on.union([name]))
    }

    /// Leaves one bot (`support/Refund Helper`) out of its team, or takes it back.
    mutating func flipOff(_ id: String) {
        let now = off
        saved["off"] = .strings(now.contains(id) ? now.filter { $0 != id } : now + [id])
    }

    /// Turns one team on or off, whichever list it is in.
    mutating func turnTeam(_ id: String, on: Bool) {
        let isMore = catalog.team(id) != nil && !(business.map(catalog.teams) ?? []).contains { $0.id == id }
        let now = isMore ? more : off, rest = now.filter { $0 != id }
        saved[isMore ? "more" : "off"] = .strings(on == isMore ? (now.contains(id) ? now : now + [id]) : rest)
    }

    /// What to do about a name the account already has: `new`, a bot's id, or nothing to be asked again.
    mutating func answer(_ place: String, _ what: String?) {
        var next = kept("same") ?? .empty
        next[place] = what.map(CompanyJSON.string)
        saved["same"] = next
    }

    /// Puts one choice from 3D in the draft and opens its step. Checked against
    /// today's lists again, because the draft may have changed since they were sent.
    mutating func apply(_ key: Key, _ value: [String]) {
        func among(_ list: [Choice]) -> CompanyJSON? { value.count == 1 && list.contains { $0.id == value[0] } ? .string(value[0]) : nil }
        switch key {
        case .business:
            guard value.count == 1, let next = catalog.business(value[0]) else { return }
            choose(next)
        case .types:
            let all = types
            guard value.allSatisfy({ id in all.contains { $0.id == id } }) else { return }
            setTypes(Set(all.filter { value.contains($0.id) }.map(\.kind.name)))
        case .teams:
            let all = teams
            guard value.allSatisfy({ id in all.contains { $0.id == id } }) else { return }
            // A bot left out of its team stays out.
            for one in all where one.isOn != value.contains(one.id) { turnTeam(one.id, on: !one.isOn) }
        case .read:
            guard let one = among(Self.depths) else { return }
            saved["depth"] = one
        case .size:
            guard let one = among(Self.sizes) else { return }
            saved["size"] = one
        case .place:
            guard let one = among(Self.places) else { return }
            saved["place"] = one
        case .decide:
            guard value.count == 1, let rule = CompanySeat.Rule(rawValue: value[0]) else { return }
            saved["decide"] = .string(rule.rawValue)
        }
        go(key.step)
    }
}
