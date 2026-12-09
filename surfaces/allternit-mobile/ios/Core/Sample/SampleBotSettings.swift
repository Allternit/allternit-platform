import Foundation

/// Bot settings hub answers for `-sample-workspace` (DEBUG screenshots and UI
/// checks), in the wire shape of platform #3757 (triggers), #3760 (abilities +
/// permission level) and #3762 (Behavior), plus the account-wide quiet hours and
/// a short Catalog page. Writes run on an in-memory copy. Triggers answer an
/// empty list so the page shows its three empty states.
final class SampleBotSettings: @unchecked Sendable {
    static let shared = SampleBotSettings()

    private let lock = NSLock()
    private var abilities: [String: [String: Any]] = [:]
    private var style: [String: [String: String]] = [:]
    private var quietHours: [String: Any] = [
        "enabled": true, "start": "22:00", "end": "07:00", "timeZone": "America/Chicago",
        "allowCalls": true, "letThrough": "urgent",
    ]

    private func abilitiesRow(_ botId: String) -> [String: Any] {
        abilities[botId] ?? [
            "bot_id": botId,
            "connectors": [["id": "gmail", "name": "Gmail", "status": "enabled"], ["id": "square", "name": "Square", "status": "enabled"]],
            "mcp_servers": [["id": "orders", "name": "Orders desk", "bound": true]],
            "connector_bindings": [Any](),
            "skills": ["Catering quotes"],
            "plugins": [String](),
            "tools": ["allowed": [String](), "permissions": [String: String]()],
            "permission_level": "low_risk",
            "permission_level_source": "default",
        ]
    }

    private func behaviorBody(_ botId: String) -> [String: Any] {
        let s = style[botId] ?? ["warmth": "more"]
        var effective: [String: Any] = ["warmth": "default", "enthusiasm": "default", "headers": "default", "emoji": "default", "instructions": ""]
        for (k, v) in s { effective[k] = v }
        return ["style": s, "effective": effective]
    }

    func answer(method: String, parts: [String], body: Data?) -> SampleWorkspaceAPI.Answer? {
        lock.lock(); defer { lock.unlock() }
        let object = body.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        switch parts {
        case let p where p.count == 3 && p[0] == "bots" && p[2] == "triggers" && method == "GET":
            return SampleWorkspaceAPI.json(["triggers": [Any]()])
        case let p where p.count == 3 && p[0] == "bots" && p[2] == "abilities":
            var row = abilitiesRow(p[1])
            if method == "PUT" {
                for key in ["connectors", "skills", "plugins"] {
                    guard let ids = object[key] as? [String] else { continue }
                    row[key] = key == "connectors" ? ids.map { ["id": $0, "name": $0.capitalized, "status": "enabled"] } as Any : ids as Any
                }
                if let level = object["permission_level"] as? String {
                    row["permission_level"] = level
                    row["permission_level_source"] = "stored"
                }
                abilities[p[1]] = row
            }
            return SampleWorkspaceAPI.json(["abilities": row])
        case let p where p.count == 3 && p[0] == "agents" && p[2] == "behavior":
            if method == "PUT", let next = object["style"] as? [String: String] {
                style[p[1], default: [:]].merge(next) { _, new in new }
            }
            return SampleWorkspaceAPI.json(behaviorBody(p[1]))
        case ["notifications", "quiet-hours"]:
            if method == "PUT" { quietHours.merge(object) { _, new in new } }
            return SampleWorkspaceAPI.json(quietHours)
        case ["connections", "catalog"] where method == "GET":
            let entries: [[String: Any]] = [
                ["id": "gmail", "group": "apps", "name": "Gmail", "blurb": "Read and draft email.", "categories": ["Email"], "interactive": false, "available": true, "connector_id": "gmail"],
                ["id": "square", "group": "apps", "name": "Square", "blurb": "Orders, payments and the menu.", "categories": ["Commerce"], "interactive": false, "available": true, "connector_id": "square"],
                ["id": "google-calendar", "group": "apps", "name": "Google Calendar", "blurb": "Events and free time.", "categories": ["Calendar"], "interactive": false, "available": true, "connector_id": "google-calendar"],
            ]
            return SampleWorkspaceAPI.json(["entries": entries])
        default:
            return nil
        }
    }
}
