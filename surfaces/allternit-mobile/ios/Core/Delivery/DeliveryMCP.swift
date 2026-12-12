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
