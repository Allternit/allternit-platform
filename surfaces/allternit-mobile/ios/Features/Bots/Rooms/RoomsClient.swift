import Foundation

/// The cloud room and team routes, with today's Clerk bearer (contracts/agent-rooms).
enum RoomsClient {
    struct Failure: LocalizedError {
        let status: Int
        let message: String?
        var errorDescription: String? {
            message ?? (status == 0 ? "Couldn't reach Allternit. Try again."
                                    : "That didn't work (\(status)). Try again.")
        }
    }

    private struct Body: Codable { let message: String? }
    private struct Nothing: Codable {}

    private static func data(_ method: String, _ path: String, query: [URLQueryItem] = [],
                             body: Data? = nil) async throws -> Data {
        var url = AppConfig.cloudAPIBaseURL.appendingPathComponent("api/v1/\(path)")
        if !query.isEmpty, var parts = URLComponents(url: url, resolvingAgainstBaseURL: false) {
            parts.queryItems = query
            url = parts.url ?? url
        }
        var request = try await APIClient.shared.authorizedRequest(url: url, method: method)
        request.timeoutInterval = 20
        request.httpBody = body
        let (data, response) = try await APIClient.shared.session.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw Failure(status: status, message: (try? JSONDecoder().decode(Body.self, from: data))?.message)
        }
        return data
    }

    private static func get<T: Decodable>(_ path: String, query: [URLQueryItem] = []) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await data("GET", path, query: query))
    }

    private static func post<T: Decodable, B: Encodable>(_ path: String, _ body: B) async throws -> T {
        try JSONDecoder().decode(T.self, from: try await data("POST", path, body: try JSONEncoder().encode(body)))
    }

    // Rooms
    static func list() async throws -> [RoomSummary] {
        let out: RoomList = try await get("agent-rooms")
        return out.rooms
    }
    static func room(_ id: String) async throws -> RoomDetail { try await get("agent-rooms/\(id)") }
    static func create(name: String) async throws -> RoomDetail { try await post("agent-rooms", ["name": name]) }
    static func delete(_ id: String) async throws { _ = try await data("DELETE", "agent-rooms/\(id)") }
    static func accept(_ id: String) async throws {
        _ = try await data("POST", "agent-rooms/\(id)/accept", body: try JSONEncoder().encode(Nothing()))
    }
    static func resume(_ id: String) async throws -> RoomDetail { try await post("agent-rooms/\(id)/resume", Nothing()) }
    static func addMember(_ id: String, _ pick: RoomAgentPick) async throws {
        _ = try await data("POST", "agent-rooms/\(id)/members",
                           body: try JSONEncoder().encode(["address": pick.address, "runtimeId": pick.runtimeId]))
    }
    static func removeMember(_ id: String, _ memberId: String) async throws {
        _ = try await data("DELETE", "agent-rooms/\(id)/members/\(memberId)")
    }
    static func invite(_ id: String, userId: String) async throws {
        _ = try await data("POST", "agent-rooms/\(id)/people", body: try JSONEncoder().encode(["userId": userId]))
    }
    static func removePerson(_ id: String, userId: String) async throws {
        _ = try await data("DELETE", "agent-rooms/\(id)/people/\(userId)")
    }
    static func posts(_ id: String, after: Int) async throws -> RoomPostsPage {
        try await get("agent-rooms/\(id)/posts", query: [URLQueryItem(name: "after", value: String(after))])
    }
    static func send(_ id: String, _ body: RoomCreatePost) async throws -> RoomCreatePostResponse {
        try await post("agent-rooms/\(id)/posts", body)
    }

    /// Ends one member's kept copy (403 not yours to cancel, 404 gone, 409 being delivered or final).
    static func cancelCopy(_ id: String, postId: String, memberId: String) async throws -> RoomReceipt {
        let out = try await data("DELETE", "agent-rooms/\(id)/posts/\(postId)/receipts/\(memberId)")
        return try JSONDecoder().decode(RoomReceipt.self, from: out)
    }

    // Team
    static func roster() async throws -> TeamRoster { try await get("team/roster") }
    static func teamSend(_ body: TeamSendBody) async throws -> TeamSendResult { try await post("team/send", body) }
    static func sentMessages() async throws -> [TeamSentMessage] {
        let out: TeamSentMessages = try await get("team/messages")
        return out.messages
    }
    static func cancelMessage(_ messageId: String) async throws -> TeamSentMessage {
        try JSONDecoder().decode(TeamSentMessage.self, from: try await data("DELETE", "team/messages/\(messageId)"))
    }
}
