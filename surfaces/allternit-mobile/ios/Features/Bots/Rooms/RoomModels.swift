import Foundation

// Wire shapes of contracts/agent-rooms (v1). Only the fields iOS reads;
// states stay strings so a new one never fails a decode.

struct RoomSummary: Codable, Identifiable, Hashable, Sendable {
    let roomId: String
    let name: String
    let ownerId: String
    let status: String
    let paused: RoomPaused?
    let unread: Int
    let peopleCount: Int
    let memberCount: Int
    let updatedAt: String
    var id: String { roomId }
}

struct RoomList: Codable, Sendable { let rooms: [RoomSummary] }

struct RoomPaused: Codable, Hashable, Sendable {
    let since: String
    let reason: String
}

struct RoomDetail: Codable, Hashable, Sendable {
    let roomId: String
    let name: String
    let ownerId: String
    let paused: RoomPaused?
    let people: [RoomPerson]
    let members: [RoomMember]
    let unread: Int

    /// Distinct computers, and how many of them are on.
    var computers: (on: Int, total: Int) {
        let all = Set(members.map(\.runtimeId))
        let on = Set(members.filter(\.online).map(\.runtimeId))
        return (on.count, all.count)
    }
}

struct RoomPerson: Codable, Hashable, Identifiable, Sendable {
    let userId: String
    let display: String
    let role: String
    let status: String
    var id: String { userId }
}

struct RoomMember: Codable, Hashable, Identifiable, Sendable {
    let memberId: String
    let ownerId: String
    let address: String
    let runtimeId: String
    let harness: String
    let display: String
    let online: Bool
    let needsUpdate: Bool
    var botId: String? = nil
    var note: String? = nil
    var id: String { memberId }
}

struct RoomAuthor: Codable, Hashable, Sendable {
    let kind: String
    let userId: String
    let display: String
    var memberId: String? = nil
}

struct RoomTraceStep: Codable, Hashable, Sendable {
    let state: String
    let stage: String
    let at: String
    var note: String? = nil
}

struct RoomReceipt: Codable, Hashable, Identifiable, Sendable {
    let memberId: String
    let state: String
    let stage: String
    let note: String
    let at: String
    var trace: [RoomTraceStep]? = nil
    var id: String { memberId }
    /// Only the cloud has this copy, so it can still be cancelled.
    var keptInCloud: Bool { state == "queued" && stage == "cloud" }
}

struct RoomPost: Codable, Hashable, Identifiable, Sendable {
    let postId: String
    let seq: Int
    let author: RoomAuthor
    let text: String
    let mentions: [String]
    let replyTo: String?
    let createdAt: String
    var receipts: [RoomReceipt]? = nil
    var id: String { postId }
}

struct RoomPostsPage: Codable, Sendable {
    let posts: [RoomPost]
    let nextAfter: Int
    let olderCount: Int
}

struct RoomCreatePost: Codable, Sendable {
    let text: String
    let mentions: [String]
    let idempotencyKey: String
}

struct RoomCreatePostResponse: Codable, Sendable {
    let post: RoomPost
    let receipts: [RoomReceipt]
}

// MARK: - Team (the agents that can be picked, and "message only them")

struct TeamRoster: Codable, Sendable {
    let people: [TeamRosterPerson]
}

struct TeamRosterPerson: Codable, Hashable, Sendable {
    let userId: String
    let display: String
    let me: Bool
    let machines: [TeamRosterMachine]
}

struct TeamRosterMachine: Codable, Hashable, Sendable {
    let runtimeId: String
    let name: String
    let online: Bool
    let sessions: [TeamRosterSession]
    let bots: [TeamRosterSession]
}

struct TeamRosterSession: Codable, Hashable, Sendable {
    let address: String
    let harness: String
    var botId: String? = nil
    var status: String? = nil
    var doing: String? = nil
    var repo: String? = nil
    var branch: String? = nil

    var shortName: String { address.split(separator: "/").dropFirst().joined(separator: "/") }
}

/// One pickable agent: a session on a computer.
struct RoomAgentPick: Hashable, Identifiable, Sendable {
    let address: String
    let runtimeId: String
    var id: String { "\(runtimeId)|\(address)" }
}

struct TeamSendBody: Codable, Sendable {
    let to: String
    let message: String
    let idempotencyKey: String
}

struct TeamSendResult: Codable, Sendable {
    let state: String
    let note: String
    var kept: Bool? = nil
    var messageId: String? = nil
}

struct TeamSentMessage: Codable, Sendable {
    let messageId: String
    let state: String
    let note: String
}

struct TeamSentMessages: Codable, Sendable { let messages: [TeamSentMessage] }

/// Defaults Eoj has not decided yet (contract README, "DEFAULT WAITING FOR EOJ").
/// The cloud enforces them; these only word the screens.
enum RoomDefaults {
    static let keptDays = 7
    static let historyDays = 30
    static let wakeRule = "Your posts wake everyone. An agent's post wakes only the agents it names."
}
