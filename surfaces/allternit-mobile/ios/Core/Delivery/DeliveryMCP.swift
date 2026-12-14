import Foundation

/// First-party cloud transport. The session/proof are host-only; never part of iframe params.
enum DeliveryMCP {
    static func call(method: String, params: JSONValue?, humanReview: Bool = false) async throws -> JSONValue {
        if OutboxStore.deliveryWorkspaceId == nil {
            let choices = try await DeliveryClient.shared.workspaces()
            if choices.count == 1 { OutboxStore.deliveryWorkspaceId = choices.first?.id }
        }
        if method == "tools/call", params?.at("name")?.jString == "delivery_approve_texts", !humanReview {
            throw DeliveryError(status: 403, code: "review_required", message: "Native review required.")
        }
        guard let token = await ArtifactsV2Client.bearerToken() else {
            throw DeliveryError(status: 401, code: "unauthorized", message: "Sign in to Delivery.")
        }
        var request = URLRequest(url: AppConfig.cloudAPIBaseURL.appendingPathComponent("mcp/delivery"))
        request.httpMethod = "POST"
        request.timeoutInterval = 45
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let ws = OutboxStore.deliveryWorkspaceId { request.setValue(ws, forHTTPHeaderField: "X-Delivery-Workspace") }
        if humanReview { request.setValue(token, forHTTPHeaderField: "X-Allternit-Human-Proof") }
        var rpc: [String: JSONValue] = ["jsonrpc": .string("2.0"), "id": .number(1), "method": .string(method)]
        rpc["params"] = params
        request.httpBody = try JSONEncoder().encode(JSONValue.object(rpc))
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            throw DeliveryError(status: (response as? HTTPURLResponse)?.statusCode ?? 0, code: "refused", message: "Delivery refused the request. Check sign-in and workspace, then retry.")
        }
        let root = try JSONDecoder().decode(JSONValue.self, from: data)
        guard root.at("error") == nil, let result = root.at("result") else {
            throw DeliveryError(status: 409, code: "refused", message: "Delivery refused the request. Reload and review again.")
        }
        if method == "tools/call", params?.at("name")?.jString == "delivery_bootstrap", result.at("isError") != .bool(true),
           let id = result.at("structuredContent")?.at("workspace")?.at("id")?.jString {
            OutboxStore.deliveryWorkspaceId = id
        }
        return result
    }
    /// Fetch current authoritative snapshots before showing a native approval prompt.
    static func exactReview(_ approvals: [JSONValue]) async throws -> String {
        guard !approvals.isEmpty, approvals.count <= 100, let ws = OutboxStore.deliveryWorkspaceId else {
            throw DeliveryError(status: 400, code: "workspace_required", message: "Choose a delivery workspace first.")
        }
        let all = try await DeliveryClient.shared.workspaces()
        guard let workspace = all.first(where: { $0.id == ws }) else { throw DeliveryError(status: 403, code: "forbidden", message: "Workspace access changed.") }
        let holds = try await DeliveryClient.shared.heldTexts(workspace: workspace)
        var text: [String] = []
        for approval in approvals {
            guard let id = approval.at("message_id")?.jString,
                  let hold = holds.first(where: { $0.id == id }),
                  hold.bodyHash == approval.at("body_hash")?.jString, hold.isApprovable else {
                throw DeliveryError(status: 409, code: "changed", message: "This text changed or expired. Reopen it.")
            }
            text.append("To: \(hold.recipientE164 ?? "")\n\(hold.body)\nHash: \(hold.bodyHash)")
        }
        return text.joined(separator: "\n\n")
    }
}

/// Only navigation IDs may cross into Safari. Dispatch retrieves private links there.
enum DeliveryService {
    static func appURL(workspace: String, order: String?) -> URL? {
        guard workspace.wholeMatch(of: /dlw_[A-Za-z0-9_-]{1,124}/) != nil,
              var url = URLComponents(string: "https://ai.allternit.com/app/vendor/delivery") else { return nil }
        var items = [URLQueryItem(name: "workspace", value: workspace)]
        if let order {
            guard order.wholeMatch(of: /dlo_[A-Za-z0-9_-]{1,124}/) != nil else { return nil }
            items.append(URLQueryItem(name: "order", value: order))
        }
        url.queryItems = items
        return url.url
    }

    static func summary(workspace: String, order: String) async throws -> String {
        let unavailable = DeliveryError(status: 403, code: "unavailable", message: "Service summary unavailable.")
        guard appURL(workspace: workspace, order: order) != nil,
              OutboxStore.deliveryWorkspaceId == workspace else { throw unavailable }
        let reply = try await DeliveryMCP.call(method: "tools/call", params: .object([
            "name": .string("delivery_service"),
            "arguments": .object(["op": .string("service_summary"), "workspace_id": .string(workspace), "order_id": .string(order)])
        ]))
        guard OutboxStore.deliveryWorkspaceId == workspace, reply.at("isError") != .bool(true),
              let data = reply.at("structuredContent"),
              let status = data.at("status")?.jString,
              status.wholeMatch(of: /[A-Za-z][A-Za-z0-9_-]{0,47}/) != nil else { throw unavailable }
        var lines = [status.replacingOccurrences(of: "_", with: " ").capitalized]
        func price(_ key: String) -> String? {
            guard case .number(let cents)? = data.at("estimate")?.at(key),
                  cents.isFinite, cents >= 0, cents.rounded() == cents else { return nil }
            return (cents / 100).formatted(.currency(code: "USD"))
        }
        if let approved = price("approved_cents") { lines.append("Approved quote · \(approved)") }
        else if let low = price("low_cents"), let high = price("high_cents") { lines.append("Estimate · \(low)–\(high)") }
        else { lines.append("Quote pending review") }
        if let files = data.at("media")?.jArray { lines.append("Files · \(files.count)") }
        return lines.joined(separator: "\n")
    }
}
