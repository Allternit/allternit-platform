import Foundation

/// The sample workspace's company (Harbor Bakery), so Office's company pages
/// show without a sign-in. Saves are kept for the launch, as the account would.
final class SampleCompany: @unchecked Sendable {
    static let shared = SampleCompany()
    private let lock = NSLock()
    private var title = "Harbor Bakery (Office)"
    private var metadata: [String: Any]?

    func answer(method: String, parts: [String], query: [String: String], body: Data?) -> SampleWorkspaceAPI.Answer? {
        if parts.starts(with: ["office", "seat-caps"]) { return seatCaps(method: method, bot: parts.dropFirst(2).first, body: body) }
        if parts == ["floor", "autopilot"] { return autopilotRules(method: method, body: body) }
        guard parts.first == "account-projects" else { return nil }
        lock.lock(); defer { lock.unlock() }
        // `-sample-company-new YES`: an account that never set up a company.
        if UserDefaults.standard.bool(forKey: "sample-company-new"), method == "GET" { return SampleWorkspaceAPI.json(["projects": [Any]()]) }
        let kept = metadata ?? Self.seed()
        metadata = kept
        switch (method, parts.count) {
        case ("GET", 1):
            return SampleWorkspaceAPI.json(["projects": query["kind"] == "bot" ? [row(kept)] : []])
        case ("PATCH", 2) where parts[1] == "sample-company":
            // `-sample-company-fails YES`: a save that does not go through.
            if UserDefaults.standard.bool(forKey: "sample-company-fails") { return SampleWorkspaceAPI.json(["error": "failed"], status: 500) }
            let sent = body.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
            title = sent["title"] as? String ?? title
            metadata = sent["metadata"] as? [String: Any] ?? kept
            return SampleWorkspaceAPI.json(["project": row(metadata ?? kept)])
        default:
            return nil
        }
    }

    private var autopilot: [String: Any] = ["enabled": false, "rules": [Any]()]
    private func autopilotRules(method: String, body: Data?) -> SampleWorkspaceAPI.Answer {
        lock.lock(); defer { lock.unlock() }
        if method == "PUT", let sent = body.flatMap({ try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }) { autopilot = sent }
        return SampleWorkspaceAPI.json(autopilot)
    }

    private var caps: [String: [String: Any]]?

    /// The sample computer's bot rules. `-sample-seat-caps tighter|zero|changed|person|old|offline` shows the other answers.
    private func seatCaps(method: String, bot: String?, body: Data?) -> SampleWorkspaceAPI.Answer {
        lock.lock(); defer { lock.unlock() }
        let how = UserDefaults.standard.string(forKey: "sample-seat-caps") ?? ""
        if how == "old" { return SampleWorkspaceAPI.json(["error": "not_found"], status: 404) }
        if how == "offline" { return SampleWorkspaceAPI.json(["error": "runtime_offline"], status: 503) }
        var now = caps ?? (how == "zero" ? [:] : [Self.goldie: [
            "botId": Self.goldie, "mode": how.isEmpty ? "limit" : "ask", "perItemCents": 15_000, "perDayCents": 60_000, "spentTodayCents": 4_250,
            "seatId": "s3", "org": "personal", "version": 1, "updatedAt": "2026-12-26T12:00:00Z",
        ]])
        if method == "PUT", let bot {
            if how == "changed" { return SampleWorkspaceAPI.json(["error": "stale_version"], status: 409) }
            if how == "person" { return SampleWorkspaceAPI.json(["error": "person_required"], status: 403) }
            var cap = body.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
            (cap["botId"], cap["spentTodayCents"], cap["version"]) = (bot, now[bot]?["spentTodayCents"] ?? 0, (now[bot]?["version"] as? Int ?? 0) + 1)
            now[bot] = cap["mode"] as? String == "none" ? nil : cap
            caps = now
            return SampleWorkspaceAPI.json(cap)
        }
        return SampleWorkspaceAPI.json(["caps": Array(now.values), "moneyTools": [["app": "stripe", "tool": "create_refund"]]])
    }
    private static let goldie = "preview-bot-researcher"

    private func row(_ metadata: [String: Any]) -> [String: Any] {
        ["id": "sample-company", "kind": "bot", "title": title, "metadata": metadata]
    }

    private static func seed() -> [String: Any] {
        // `-sample-company-step 4`: Set up opens on that step (0 to 7).
        let step = UserDefaults.standard.integer(forKey: "sample-company-step")
        var out: [String: Any] = ["officeCompany": "personal", "officeRev": "sample-\(step)", "archived": true]
        let noAmount = UserDefaults.standard.string(forKey: "sample-seat-caps") == "zero"
        guard var tree = try? CompanyJSON(parsing: noAmount ? company.replacingOccurrences(of: #","limit":150,"limitDay":600"#, with: "") : company) else { return out }
        tree["setup"]?["step"] = .int(step)
        out["officeData"] = try? CompanyPack.pack(tree)
        return out
    }

    private static let company = #"""
    {"name":"Harbor Bakery","kind":"Restaurant","made":true,
     "seats":[
      {"id":"you","title":"Owner","boss":null,"holder":{"kind":"person","name":"Maya Chen","you":true}},
      {"id":"s2","title":"Operations manager","boss":"you","holder":{"kind":"person","name":"Luis Ortega"}},
      {"id":"s3","title":"Support manager","boss":"s2","holder":{"kind":"bot","name":"Goldie","look":"host","job":"Researcher","botId":"preview-bot-researcher"},"yes":"limit","limit":150,"limitDay":600},
      {"id":"s4","title":"Marketing manager","boss":"you","holder":null}],
     "names":{},"joined":["support","marketing"],"over":{},"rules":{},
     "renewals":[
      {"id":"r1","n":"Card reader","d":3,"a":29},{"id":"r2","n":"Oven service plan","d":28,"a":120},
      {"id":"r3","n":"Website hosting","d":31,"a":14.5},{"id":"r4","n":"Food permit","d":30,"a":340,"year":1,"m":12}],
     "brains":{"main":{"name":"Harbor Bakery","home":"company",
      "kinds":{"Company":{"p":["Name"],"must":null},"Dish":{"p":["Name","Price"],"must":null},"Supplier":{"p":["Name","Delivers"],"must":null}},
      "s":[["Supplier","delivers","Dish"]],
      "n":{"company":["Harbor Bakery","Company","all",[["Open Tuesday to Sunday, 7 am to 3 pm.","You wrote it"]]],
       "t1":["Rye loaf","Dish","all",[["Costs $8.50.","Price list.txt","d1",0],["Baked on Tuesdays and Fridays.","You wrote it"]]],
       "t2":["Northfield Mill","Supplier","all",[["Brings flour every Monday before 6 am.","You wrote it"]]]},
      "l":[["company","t1","sells"],["t2","t1","supplies"]]}},
     "docs":[{"id":"d1","n":"Price list.txt","s":"Added Dec 12","from":"Your files",
      "b":[["text","What it says","Rye loaf $8.50\nSourdough $9.00\nMorning bun $4.25\nCatering tray for ten $64.00",[["t1","Costs $8.50."]]]]}],
     "crew":{"support":{"lead":"preview-bot-researcher","Refunds":"preview-bot-designer"},"marketing":{"lead":"preview-bot-writer"}},
     "leaveOut":{"bank":true,"id":true,"pay":true,"health":true},
     "setup":{"step":0,"far":7,"name":"Harbor Bakery","biz":"restaurant"}}
    """#
}
