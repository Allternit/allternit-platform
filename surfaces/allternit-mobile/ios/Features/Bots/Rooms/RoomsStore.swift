import Foundation

/// The rooms shown in Group chats. `available` turns on only after the server
/// answers the room list; a 404 keeps the app exactly as it was before rooms.
@MainActor
final class RoomsStore: ObservableObject {
    static let shared = RoomsStore()

    @Published private(set) var available = false
    @Published private(set) var rooms: [RoomSummary] = []
    @Published private(set) var details: [String: RoomDetail] = [:]
    @Published private(set) var roster: TeamRoster?
    /// Copies with a cancel on the way, as "postId|memberId".
    @Published private(set) var cancelling: Set<String> = []
    /// Receipts learned from a cancel, ahead of the next poll (a poll reads only recent and unfinished posts).
    @Published private var learned: [String: RoomReceipt] = [:]

    /// Messages this person sent to one agent, oldest first. The server lists them.
    @Published private(set) var messages: [TeamSentMessage] = []
    /// What was typed for them, by message id: the server never returns it.
    @Published private(set) var texts: [String: String] = [:]

    private var account: String?

    var me: String? { AuthManager.shared.currentUserId }

    private func checkAccount() {
        guard account != me else { return }
        account = me
        available = false
        rooms = []
        details = [:]
        roster = nil
        cancelling = []
        learned = [:]
        messages = []
        texts = [:]
    }

    func refresh() async {
        checkAccount()
        let started = account
        do {
            let list = try await RoomsClient.list()
            guard started == me else { return }
            available = true
            rooms = list.sorted { $0.updatedAt > $1.updatedAt }
            // The list has no computers: "2 of 3 on" comes from each room.
            for room in list where room.status == "joined" {
                if let detail = try? await RoomsClient.room(room.roomId), started == me {
                    details[room.roomId] = detail
                }
            }
            await refreshRoster()
        } catch let failure as RoomsClient.Failure where failure.status == 404 {
            available = false
            rooms = []
        } catch {
            // Offline or a server error: keep what is on screen.
        }
    }

    func refreshRoom(_ id: String) async throws {
        checkAccount()
        details[id] = try await RoomsClient.room(id)
    }

    func set(_ detail: RoomDetail) { details[detail.roomId] = detail }

    func refreshRoster() async {
        if let fresh = try? await RoomsClient.roster() { roster = fresh }
    }

    /// The live session behind a member, for "Working".
    func session(for member: RoomMember) -> TeamRosterSession? {
        roster?.people.flatMap(\.machines).first { $0.runtimeId == member.runtimeId }
            .flatMap { ($0.sessions + $0.bots).first { $0.address == member.address } }
    }

    func computerName(_ runtimeId: String) -> String? {
        roster?.people.flatMap(\.machines).first { $0.runtimeId == runtimeId }?.name
    }

    /// The pick for an app bot: the session that reports its botId.
    func pick(botId: String) -> RoomAgentPick? {
        for person in roster?.people ?? [] where person.me {
            for machine in person.machines {
                if let s = (machine.bots + machine.sessions).first(where: { $0.botId == botId }) {
                    return RoomAgentPick(address: s.address, runtimeId: machine.runtimeId)
                }
            }
        }
        return nil
    }

    /// Creates the room and adds everyone picked. A member that can't be added
    /// is reported; the room stays.
    func create(name: String, picks: [RoomAgentPick]) async throws -> (id: String, problem: String?) {
        let room = try await RoomsClient.create(name: String(name.prefix(80)))
        var problem: String?
        for pick in picks {
            do { try await RoomsClient.addMember(room.roomId, pick) }
            catch { problem = "Couldn't add \(pick.address). \(error.localizedDescription)" }
        }
        await refresh()
        return (room.roomId, problem)
    }

    func delete(_ id: String) async throws {
        try await RoomsClient.delete(id)
        rooms.removeAll { $0.roomId == id }
        details[id] = nil
    }

    func leave(_ id: String) async throws {
        guard let me else { return }
        try await RoomsClient.removePerson(id, userId: me)
        rooms.removeAll { $0.roomId == id }
        details[id] = nil
    }

    static func copyKey(_ postId: String, _ memberId: String) -> String { "\(postId)|\(memberId)" }

    /// The polled receipt, unless a cancel already told us something at least as new about a kept copy.
    func current(_ receipt: RoomReceipt, postId: String) -> RoomReceipt {
        guard receipt.keptInCloud, let newer = learned[Self.copyKey(postId, receipt.memberId)],
              let then = Self.date(receipt.at), let now = Self.date(newer.at), now >= then else { return receipt }
        return newer
    }

    /// Cancels one member's kept copy. Returns what to say when it didn't happen.
    func cancelCopy(_ roomId: String, post: RoomPost, memberId: String) async -> String? {
        let key = Self.copyKey(post.postId, memberId)
        guard !cancelling.contains(key) else { return nil }
        cancelling.insert(key)
        defer { cancelling.remove(key) }
        do {
            learned[key] = try await RoomsClient.cancelCopy(roomId, postId: post.postId, memberId: memberId)
            return nil
        } catch let failure as RoomsClient.Failure where failure.status == 409 {
            let page = try? await RoomsClient.posts(roomId, after: post.seq - 1)
            learned[key] = page?.posts.first { $0.postId == post.postId }?
                .receipts?.first { $0.memberId == memberId }
            return "It was already being delivered, so it can't be cancelled."
        } catch {
            return error.localizedDescription
        }
    }

    /// This person's messages to one member. The server names only the address, so the same address
    /// on two computers shows both.
    func messages(to member: RoomMember) -> [TeamSentMessage] {
        messages.filter { $0.to.lowercased() == member.address.lowercased() }
    }

    /// Returns what to say when the list couldn't be read.
    func refreshMessages() async -> String? {
        checkAccount()
        let started = account
        do {
            let listed = try await RoomsClient.sentMessages()
            guard started == me else { return nil }
            // Sent from here but not listed: newer than this answer, or past the server's limit.
            let known = Set(listed.map(\.messageId))
            let own = messages.filter { texts[$0.messageId] != nil && !known.contains($0.messageId) }
            messages = (listed + own).sorted { $0.createdAt < $1.createdAt }
            return nil
        } catch is CancellationError {
            return nil
        } catch {
            return Task.isCancelled ? nil : "Couldn't load the messages you sent. \(error.localizedDescription)"
        }
    }

    /// Sends to that member only, on that member's computer. Returns why it didn't go.
    func sendMessage(_ text: String, to member: RoomMember) async -> String? {
        let started = account
        do {
            let out = try await RoomsClient.teamSend(
                TeamSendBody(to: member.address, toRuntimeId: member.runtimeId, message: text, idempotencyKey: UUID().uuidString))
            guard started == me else { return nil }
            if out.state == "failed" || out.state == "refused" { return out.note }
            let id = out.messageId ?? UUID().uuidString
            texts[id] = text
            messages.removeAll { $0.messageId == id }
            messages.append(TeamSentMessage(messageId: id, to: member.address, state: out.state, stage: out.stage, note: out.note,
                                            createdAt: ISO8601DateFormatter().string(from: Date()), expiresAt: out.expiresAt))
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    /// Cancels a message only the cloud has. Returns what to say when it didn't happen.
    func cancelMessage(_ id: String) async -> String? {
        do {
            let done = try await RoomsClient.cancelMessage(id)
            if let i = messages.firstIndex(where: { $0.messageId == id }) { messages[i] = done }
            return nil
        } catch let failure as RoomsClient.Failure where failure.status == 409 {
            _ = await refreshMessages()
            return failure.localizedDescription
        } catch {
            return error.localizedDescription
        }
    }

    nonisolated static func date(_ iso: String) -> Date? {
        let f = ISO8601DateFormatter()
        if let d = f.date(from: iso) { return d }
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: iso)
    }
}
