import Foundation

/// MCP tool part metadata (PLAN contract §3). It arrives on the tool part as
/// `state.metadata.mcp` / `state.metadata.mcpScript`; a frame that carries the
/// metadata object at the top level is read too.
struct McpToolMeta: Equatable {
    let server: String
    let tool: String
    /// The connector id the feedback route expects (nil on older runtimes: use `server`).
    let connectorId: String?
    let connectorName: String?
    let structured: Any?
    let canReport: Bool

    static func == (a: McpToolMeta, b: McpToolMeta) -> Bool {
        a.server == b.server && a.tool == b.tool && a.canReport == b.canReport
            && McpMetaReader.pretty(a.structured) == McpMetaReader.pretty(b.structured)
    }
}

struct McpScriptMeta: Equatable {
    enum Status: String {
        case completed, partial, failed, cancelled
        case effectUnknown = "effect_unknown"
        case unknown

        var label: String {
            switch self {
            case .completed: return "Completed"
            case .partial: return "Partially completed"
            case .failed: return "Failed"
            case .cancelled: return "Cancelled"
            case .effectUnknown: return "Effect unknown"
            case .unknown: return "Status unavailable"
            }
        }

        /// Collapsed row title; same words as the web row (mcp-script-tool.tsx RUN_LABELS).
        var title: String {
            switch self {
            case .completed: return "Ran a script"
            case .partial: return "Script partially completed"
            case .failed: return "Script failed"
            case .cancelled: return "Script cancelled"
            case .effectUnknown: return "Script effect unknown"
            case .unknown: return "Script status unknown"
            }
        }
    }
    struct Diagnostic: Equatable, Identifiable {
        let id: Int
        let code: String
        let message: String
    }
    struct Call: Equatable, Identifiable {
        let id: Int
        let invocationId: String?
        let server: String
        let tool: String
        let ms: Int
        let ok: Bool
        let error: String?
        /// Nil is legacy metadata. Any other unrecognized value fails closed.
        let status: String?
        let startedAt: Double?
        let endedAt: Double?

        var succeeded: Bool { status.map { $0 == "succeeded" } ?? ok }
        var statusLabel: String {
            guard let status else { return ok ? "Succeeded" : "Failed" }
            switch status {
            case "queued": return "Queued"
            case "running": return "Running"
            case "succeeded": return "Succeeded"
            case "failed": return "Failed"
            case "denied": return "Denied"
            case "cancelled": return "Cancelled"
            case "effect_unknown": return "Effect unknown"
            default: return "Status unavailable"
            }
        }
        var symbol: String {
            if succeeded { return "checkmark" }
            switch status ?? "" {
            case "queued", "running": return "clock"
            case "cancelled": return "stop.circle"
            case "failed", "denied": return "xmark"
            default: return "exclamationmark.triangle"
            }
        }
    }
    let version: Int?
    let executionId: String?
    let status: Status?
    let diagnostics: [Diagnostic]
    let script: String
    let servers: [String]
    let calls: [Call]
    let durationMs: Int
    let resultText: String

    var collapsedTitle: String {
        "\(displayStatus?.title ?? "Ran a script") · \(servers.count) server\(servers.count == 1 ? "" : "s") · \(calls.count) call\(calls.count == 1 ? "" : "s")"
    }

    /// Never show a complete success when explicit child outcomes disagree.
    var displayStatus: Status? {
        guard status == .completed else { return status }
        if calls.contains(where: { $0.status == "effect_unknown" }) { return .effectUnknown }
        if calls.contains(where: { $0.status != nil && !$0.succeeded }) { return .partial }
        return .completed
    }

    var needsAttention: Bool {
        displayStatus.map { $0 != .completed } ?? false
    }

    var attentionMessage: String? {
        switch displayStatus {
        case .effectUnknown: return "A call may have taken effect. Check its outcome before retrying."
        case .partial: return "Some calls did not complete. Review their outcomes before retrying."
        case .unknown: return "This runtime returned an unrecognized status. Review the call outcomes."
        default: return nil
        }
    }
}

enum McpMetaReader {
    /// The object holding `mcp` / `mcpScript`: the metadata root, `state.metadata`, or `metadata`.
    private static func holder(_ metadata: String?) -> [String: Any]? {
        guard let metadata, let data = metadata.data(using: .utf8),
              let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        let candidates: [[String: Any]?] = [
            (root["state"] as? [String: Any])?["metadata"] as? [String: Any],
            root,
            root["metadata"] as? [String: Any],
        ]
        for case let c? in candidates where c["mcp"] != nil || c["mcpScript"] != nil { return c }
        return nil
    }

    static func tool(_ metadata: String?) -> McpToolMeta? {
        guard let obj = holder(metadata)?["mcp"] as? [String: Any],
              let server = obj["server"] as? String, let tool = obj["tool"] as? String else { return nil }
        let structured = obj["structuredContent"]
        return McpToolMeta(
            server: server, tool: tool,
            connectorId: (obj["connectorId"] as? String).flatMap { $0.isEmpty ? nil : $0 },
            connectorName: (obj["connectorName"] as? String).flatMap { $0.isEmpty ? nil : $0 },
            structured: structured is NSNull ? nil : structured,
            canReport: (obj["canReport"] as? Bool) ?? false
        )
    }

    static func script(_ metadata: String?) -> McpScriptMeta? {
        guard let obj = holder(metadata)?["mcpScript"] as? [String: Any],
              let script = obj["script"] as? String else { return nil }
        let calls: [McpScriptMeta.Call] = ((obj["calls"] as? [[String: Any]]) ?? []).enumerated().map { i, c in
            .init(id: i, invocationId: bounded(c["id"], limit: 200),
                  server: c["server"] as? String ?? "", tool: c["tool"] as? String ?? "",
                  ms: max(0, (c["ms"] as? NSNumber)?.intValue ?? 0),
                  ok: (c["ok"] as? Bool) ?? true, error: bounded(c["error"], limit: 500),
                  status: c.keys.contains("status") ? bounded(c["status"], limit: 100) ?? "unknown" : nil,
                  startedAt: finiteNumber(c["startedAt"]), endedAt: finiteNumber(c["endedAt"]))
        }
        var servers = (obj["servers"] as? [String]) ?? []
        if servers.isEmpty { for c in calls where !servers.contains(c.server) { servers.append(c.server) } }
        return McpScriptMeta(
            version: (obj["version"] as? NSNumber)?.intValue,
            executionId: bounded(obj["executionId"], limit: 200),
            status: obj.keys.contains("status") ? McpScriptMeta.Status(rawValue: obj["status"] as? String ?? "") ?? .unknown : nil,
            diagnostics: Array(((obj["diagnostics"] as? [[String: Any]]) ?? []).prefix(20)).enumerated().compactMap { i, d in
                guard let message = bounded(d["message"], limit: 500) else { return nil }
                return .init(id: i, code: bounded(d["code"], limit: 100) ?? "DIAGNOSTIC", message: message)
            },
            script: script, servers: servers, calls: calls,
            durationMs: max(0, (obj["durationMs"] as? NSNumber)?.intValue ?? 0),
            resultText: pretty(obj["result"])
        )
    }

    private static func bounded(_ value: Any?, limit: Int) -> String? {
        guard let text = value as? String else { return nil }
        return String(text.prefix(limit))
    }

    private static func finiteNumber(_ value: Any?) -> Double? {
        guard let number = (value as? NSNumber)?.doubleValue, number.isFinite else { return nil }
        return number
    }

    /// Pretty JSON (or the string itself) for display.
    static func pretty(_ value: Any?) -> String {
        guard let value, !(value is NSNull) else { return "" }
        if let s = value as? String { return s }
        if JSONSerialization.isValidJSONObject(value),
           let data = try? JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .sortedKeys]) {
            return String(data: data, encoding: .utf8) ?? ""
        }
        return "\(value)"
    }

    /// One-line text for a cell.
    static func cell(_ value: Any?) -> String {
        guard let value, !(value is NSNull) else { return "" }
        if let s = value as? String { return s }
        if let n = value as? NSNumber { return n.stringValue }
        if JSONSerialization.isValidJSONObject(value),
           let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            return String(data: data, encoding: .utf8) ?? ""
        }
        return "\(value)"
    }
}
