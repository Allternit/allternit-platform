import Foundation

/// Connect-kit answers for `-sample-workspace` (DEBUG screenshots and UI
/// checks), in the wire shape of CONTRACT-connections-2026-11 §3–4. The
/// cloud host answers the account rows; the relayed computer answers its
/// own rows (CLI tools, local brain). Writes run on an in-memory copy: a key
/// starting with "sk-" or "AIza" checks out, anything else is rejected, and a
/// device-code sign-in finishes on the fourth `/login` poll (about 8 s).
final class SampleConnections: @unchecked Sendable {
    static let shared = SampleConnections()

    private let lock = NSLock()
    private var cloud: [String: [String: Any]] = [:]
    private var runtime: [String: [String: Any]] = [:]
    private var polls: [String: Int] = [:]

    private init() {
        func row(_ id: String, _ group: String, _ state: String, found: String? = nil, reason: String? = nil, code: String? = nil,
                 runsOn: String = "server", available: Bool = true, unavailable: String? = nil, fallbacks: [String] = [], source: String) -> [String: Any] {
            [
                "id": id, "group": group, "state": state, "found": found ?? NSNull(), "reason": reason ?? NSNull(),
                "reason_code": code ?? NSNull(), "runs_on": runsOn, "available": available,
                "unavailable_reason": unavailable ?? NSNull(), "fallbacks": fallbacks, "terms": "cleared", "saved": "account",
                "models": [String](), "source": source,
            ]
        }
        let c = "cloud", r = "runtime:\(SampleWorkspace.runtimeId)"
        for item in [
            row("allternit", "brains", "on", found: "Free · $5.00 credits", source: c),
            row("openai-key", "brains", "on", found: "Key works · GPT models · ends in 4f2a", source: c),
            row("anthropic-key", "brains", "needs", reason: "The key was rejected", code: "key_rejected", source: c),
            row("claude", "brains", "off", code: "not_available_yet", runsOn: "runner", available: false,
                unavailable: "Not available yet. Use a key for now.", fallbacks: ["anthropic-key"], source: c),
            row("grok", "brains", "off", code: "not_available_yet", runsOn: "runner", available: false,
                unavailable: "Not available yet. Use a key for now.", fallbacks: ["xai-key"], source: c),
            row("kimi", "brains", "off", code: "not_available_yet", runsOn: "runner", available: false,
                unavailable: "Not available yet. Use a key for now.", fallbacks: ["kimi-key"], source: c),
            row("copilot", "brains", "off", available: false, unavailable: "Coming soon.", fallbacks: ["github"], source: c),
            row("chatgpt", "brains", "off", runsOn: "computer", source: c),
            row("cloud-computer", "computers", "off", source: c),
            row("this-mac", "computers", "on", found: "Harbor MacBook Pro · online", runsOn: "computer", source: c),
            row("gmail", "apps", "on", found: "orders@harborbakery.example", source: c),
            row("telegram", "channels", "on", found: "@harbor_bakery_bot", source: c),
        ] { cloud[item["id"] as! String] = item }
        for item in [
            row("codex", "tools", "on", found: "Uses your ChatGPT Plus", runsOn: "computer", source: r),
            row("claude-code", "tools", "needs", reason: "Sign-in expired", code: "login_expired", runsOn: "computer", source: r),
            row("chatgpt", "brains", "off", runsOn: "computer", source: r),
            row("local", "brains", "off", runsOn: "computer", source: r),
        ] { runtime[item["id"] as! String] = item }
    }

    /// nil = not a connections route.
    func answer(method: String, url: URL, parts: [String], body: Data?) -> SampleWorkspaceAPI.Answer? {
        guard parts.first == "connections" else { return nil }
        let isRuntime = url.scheme == "allternit-relay"
        lock.lock()
        defer { lock.unlock() }
        var table = isRuntime ? runtime : cloud
        defer { if isRuntime { runtime = table } else { cloud = table } }
        let payload = body.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        if method == "GET", parts.count >= 2, parts[1] == "catalog" { return Self.catalog(url: url, parts: parts) }
        switch (method, parts.count) {
        case ("GET", 1):
            return SampleWorkspaceAPI.json(["version": 1, "connections": Array(table.values).sorted { ($0["id"] as! String) < ($1["id"] as! String) }])
        case ("POST", 3) where parts[2] == "submit":
            let id = parts[1]
            let value = payload["value"] as? String ?? ""
            var row = table[id] ?? ["id": id, "group": "brains", "runs_on": "server", "available": true, "fallbacks": [String](), "source": isRuntime ? "runtime:\(SampleWorkspace.runtimeId)" : "cloud"]
            if value.hasPrefix("sk-") || value.hasPrefix("AIza") || isRuntime {
                row["state"] = "on"
                row["found"] = isRuntime ? "Signed in" : "Key works · ends in \(value.suffix(4))"
                row["reason"] = NSNull()
                row["reason_code"] = NSNull()
            } else {
                row["state"] = "needs"
                row["reason"] = "The key was rejected"
                row["reason_code"] = "key_rejected"
            }
            table[id] = row
            return SampleWorkspaceAPI.json(row)
        case ("POST", 3) where parts[2] == "connect":
            let id = parts[1]
            polls[id] = 0
            let expires = ISO8601DateFormatter().string(from: Date().addingTimeInterval(900))
            if id == "claude-code" {
                return SampleWorkspaceAPI.json(["login": ["kind": "link_paste", "url": "https://claude.ai/oauth/authorize", "expires_at": expires, "poll": true]])
            }
            if id == "grok-cli" {
                return SampleWorkspaceAPI.json(["login": ["kind": "device_code", "code": "KQ7M-24TX", "url": "https://accounts.x.ai/oauth2/device",
                                                         "url_with_code": "https://accounts.x.ai/oauth2/device?user_code=KQ7M-24TX", "expires_at": expires, "poll": true]])
            }
            return SampleWorkspaceAPI.json(["login": ["kind": "device_code", "code": "KQ7M-24TX", "url": "https://auth.openai.com/codex/device", "expires_at": expires, "poll": true]])
        case ("GET", 3) where parts[2] == "login":
            let id = parts[1]
            let n = (polls[id] ?? 0) + 1
            polls[id] = n
            guard n >= 4 else { return SampleWorkspaceAPI.json(["status": "pending"]) }
            var row = table[id] ?? ["id": id, "available": true, "fallbacks": [String](), "source": "runtime:\(SampleWorkspace.runtimeId)"]
            row["state"] = "on"
            row["found"] = id == "chatgpt" ? "ChatGPT Plus" : "Signed in"
            row["reason"] = NSNull()
            row["reason_code"] = NSNull()
            table[id] = row
            return SampleWorkspaceAPI.json(["status": "done", "row": row])
        case ("DELETE", 2):
            if var row = table[parts[1]] {
                row["state"] = "off"
                row["found"] = NSNull()
                table[parts[1]] = row
            }
            return SampleWorkspaceAPI.Answer(status: 204, body: Data())
        default:
            return SampleWorkspaceAPI.json(["error": "not_found"], status: 404)
        }
    }

    // MARK: Catalog (GET /api/v1/connections/catalog, version 2)

    // Built once and never mutated; [String: Any] is not Sendable, so Swift 6 needs the opt-out.
    nonisolated(unsafe) private static let catalogEntries: [[String: Any]] = {
        func e(_ id: String, _ name: String, _ group: String, _ cat: String, _ blurb: String, pop: Int, trending: Bool = false,
               new: Bool = false, interactive: Bool = false, author: String? = nil) -> [String: Any] {
            var row: [String: Any] = ["id": id, "name": name, "group": group, "category": cat, "categories": [cat], "blurb": blurb,
                                      "popularity": pop, "trending": trending, "is_new": new, "interactive": interactive,
                                      "available": true, "tier": "partner"]
            if let author { row["author"] = author }
            return row
        }
        return [
            e("gmail", "Gmail", "apps", "Email & messages", "Read, search and draft email.", pop: 98, author: "Google"),
            e("googledrive", "Google Drive", "apps", "Files & documents", "Find and read your files.", pop: 95, author: "Google"),
            e("slack", "Slack", "apps", "Email & messages", "Read channels and post updates.", pop: 93, trending: true, author: "Slack"),
            e("notion", "Notion", "apps", "Notes & memory", "Search and edit your workspace.", pop: 91, author: "Notion"),
            e("github", "GitHub", "apps", "Code", "Issues, pull requests and code search.", pop: 90, author: "GitHub"),
            e("linear", "Linear", "apps", "Tickets & tasks", "Create and update issues.", pop: 88, trending: true, interactive: true, author: "Linear"),
            e("figma", "Figma", "apps", "Design", "Read frames and design context.", pop: 86, interactive: true, author: "Figma"),
            e("stripe", "Stripe", "apps", "Finances", "Look up customers and invoices.", pop: 84, author: "Stripe"),
            e("hubspot", "HubSpot", "apps", "Contacts & leads", "Contacts, deals and notes.", pop: 80, author: "HubSpot"),
            e("asana", "Asana", "apps", "Tickets & tasks", "Tasks and projects.", pop: 78, new: true, author: "Asana"),
            e("sentry", "Sentry", "apps", "Logs & errors", "Errors and releases.", pop: 70, new: true, author: "Sentry"),
            e("postgres", "Postgres", "apps", "Databases", "Read-only SQL on your database.", pop: 66, trending: true, author: "Allternit"),
            e("pdf-forms", "PDF forms", "skills", "Files & documents", "Fill and sign PDF forms.", pop: 60, author: "Allternit"),
            e("brand-voice", "Brand voice", "skills", "Marketing", "Write in your company voice.", pop: 55, new: true, author: "Allternit"),
        ]
    }()

    private static func catalog(url: URL, parts: [String]) -> SampleWorkspaceAPI.Answer {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        func q(_ name: String) -> String? { items.first { $0.name == name }?.value }
        if parts.count == 3 {
            guard let entry = catalogEntries.first(where: { $0["id"] as? String == parts[2] }) else {
                return SampleWorkspaceAPI.json(["error": "not_found"], status: 404)
            }
            return SampleWorkspaceAPI.json(["version": 2, "entry": entry])
        }
        var rows = catalogEntries
        if let group = q("group") { rows = rows.filter { $0["group"] as? String == group } }
        if let text = q("q")?.lowercased(), !text.isEmpty {
            rows = rows.filter { "\($0["name"] ?? "") \($0["blurb"] ?? "")".lowercased().contains(text) }
        }
        if let category = q("category")?.lowercased(), !category.isEmpty {
            rows = rows.filter { ($0["category"] as? String)?.lowercased() == category }
        }
        if q("interactive") == "true" { rows = rows.filter { $0["interactive"] as? Bool == true } }
        rows.sort { ($0["popularity"] as? Int ?? 0) > ($1["popularity"] as? Int ?? 0) }
        if let sort = q("sort"), sort == "trending" || sort == "new" {
            let key = sort == "new" ? "is_new" : "trending"
            rows = rows.filter { $0[key] as? Bool == true } + rows.filter { $0[key] as? Bool != true }
        }
        let limit = Int(q("limit") ?? "") ?? 24
        return SampleWorkspaceAPI.json(["version": 2, "total": rows.count, "entries": Array(rows.prefix(max(0, limit)))])
    }
}
