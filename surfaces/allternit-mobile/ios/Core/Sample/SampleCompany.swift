import Foundation

/// The sample workspace's company (Harbor Bakery), so Office's company pages
/// show without a sign-in. Saves are kept for the launch, as the account would.
final class SampleCompany: @unchecked Sendable {
    static let shared = SampleCompany()
    private let lock = NSLock()
    private var title = "Harbor Bakery (Office)"
    private var metadata: [String: Any]?

    func answer(method: String, parts: [String], query: [String: String], body: Data?) -> SampleWorkspaceAPI.Answer? {
        guard parts.first == "account-projects" else { return nil }
        lock.lock(); defer { lock.unlock() }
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

    private func row(_ metadata: [String: Any]) -> [String: Any] {
        ["id": "sample-company", "kind": "bot", "title": title, "metadata": metadata]
    }

    private static func seed() -> [String: Any] {
        // `-sample-company-step 4`: Set up opens on that step (0 to 7).
        let step = UserDefaults.standard.integer(forKey: "sample-company-step")
        var out: [String: Any] = ["officeCompany": "personal", "officeRev": "sample-\(step)", "archived": true]
        guard var tree = try? CompanyJSON(parsing: company) else { return out }
        tree["setup"]?["step"] = .int(step)
        out["officeData"] = try? CompanyPack.pack(tree)
        return out
    }

    private static let company = #"""
    {"name":"Harbor Bakery","kind":"Restaurant","made":true,
     "seats":[
      {"id":"you","title":"Owner","boss":null,"holder":{"kind":"person","name":"Maya Chen","you":true}},
      {"id":"s2","title":"Operations manager","boss":"you","holder":{"kind":"person","name":"Luis Ortega"}},
      {"id":"s3","title":"Support manager","boss":"s2","holder":{"kind":"bot","name":"Goldie","look":"host","job":"Researcher"},"yes":"limit","limit":150},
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
