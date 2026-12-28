import Foundation
import os

/// `-sample-workspace -sample-accounts <state>` (DEBUG screenshots of the bot
/// account sheet): the thread accounts routes in the shape of CONTRACT.md.
/// States: ok, limit, near, busy, signin, unavailable, stale, single, cloud,
/// none, child, forbidden, error, update, conflict (a switch answers 409).
enum SampleAccounts {
    static let state: String? = {
        #if DEBUG
        SampleWorkspace.isEnabled ? UserDefaults.standard.string(forKey: "sample-accounts") : nil
        #else
        nil
        #endif
    }()
    static var isEnabled: Bool { state != nil }

    private static let current = OSAllocatedUnfairLock<String>(initialState: "default")

    static func answer(method: String, parts: [String], body: Data?, now: Date = Date()) -> SampleWorkspaceAPI.Answer? {
        guard let state else { return nil }
        if parts.first == "providers", parts.count > 2, parts[2] == "accounts" {
            // A sign-in that waits on its page (Claude's link and paste-back code).
            let login: [String: Any] = ["url": "https://example.com/sign-in", "code": NSNull(), "needsCode": true, "exited": false]
            if method == "POST" {
                return SampleWorkspaceAPI.json(["status": "started", "login": login,
                                                "account": ["id": parts.count > 3 ? parts[3] : "ca_000000000002"]] as [String: Any])
            }
            if parts.last == "status" { return SampleWorkspaceAPI.json(["status": "pending", "login": login] as [String: Any]) }
        }
        guard parts.count == 3, parts[2] == "accounts", parts[0] == "agent-sessions" else { return nil }
        switch state {
        case "forbidden": return SampleWorkspaceAPI.json(["error": "forbidden"], status: 403)
        case "error": return SampleWorkspaceAPI.json(["error": "unavailable"], status: 503)
        case "update": return SampleWorkspaceAPI.json(["error": "gizzi_update_needed"], status: 409)
        default: break
        }
        if method == "POST" {
            if state == "conflict" {
                return SampleWorkspaceAPI.json(["error": "conflict", "reason": "stale_revision"], status: 409)
            }
            let sent = body.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            if let account = sent?["account"] as? String { current.withLock { $0 = account } }
            return SampleWorkspaceAPI.json(["switched": true])
        }
        let picked = current.withLock { $0 }
        let limited = state == "limit" && picked == "default"
        let iso = ISO8601DateFormatter()
        let reset = now.addingTimeInterval(2 * 3_600 + 10 * 60)
        func usage(_ session: Double, _ week: Double) -> [String: Any] {
            if state == "unavailable" { return ["state": "unavailable", "windows": [Any](), "source": "live"] }
            return [
                "state": "ok",
                "windows": [
                    ["id": "5h", "label": "5-hour", "usedRatio": session, "resetAt": iso.string(from: reset)],
                    ["id": "7d", "label": "Weekly", "usedRatio": week, "resetAt": iso.string(from: now.addingTimeInterval(3 * 86_400))],
                ] as [[String: Any]],
                "observedAt": iso.string(from: state == "stale" ? now.addingTimeInterval(-3 * 3_600) : now),
                "source": state == "stale" ? "last_run" : "live",
            ]
        }
        if state == "cloud" || state == "none" {
            return SampleWorkspaceAPI.json([
                "kind": "none", "provider": state == "cloud" ? "allternit" : "openai", "tool": "", "tier": "single",
                "can_add": false, "can_switch": false, "revision": "r1", "paused": false, "approaching": false, "accounts": [Any](),
            ] as [String: Any])
        }
        let single = state == "single"
        let blocked = ["busy": "busy", "child": "child_thread"][state]
        var accounts: [[String: Any]] = [[
            "id": "default", "label": "Personal", "identity": "you.personal@example.com", "authenticated": true,
            "is_default": true, "plan": "Max", "usage": usage(state == "limit" ? 1 : 0.82, 0.41),
        ]]
        if !single {
            accounts.append([
                "id": "ca_000000000001", "label": "Work", "identity": "you.work@example.com",
                "authenticated": state != "signin", "is_default": false, "plan": "Pro", "usage": usage(0.24, 0.12),
            ])
        }
        return SampleWorkspaceAPI.json([
            "kind": "cli", "provider": "claude-cli", "tool": "Claude Code", "tier": single ? "single" : "multi",
            "can_add": !single, "can_switch": !single && blocked == nil, "blocked": blocked.map { $0 as Any } ?? NSNull(),
            "current": picked, "revision": "r-\(picked)", "paused": limited, "approaching": state == "near",
            "resetAt": limited || state == "near" ? reset.timeIntervalSince1970 * 1_000 as Any : NSNull(), "accounts": accounts,
        ] as [String: Any])
    }
}
