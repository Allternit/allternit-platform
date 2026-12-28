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
