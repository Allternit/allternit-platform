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

    private var account: String?

    var me: String? { AuthManager.shared.currentUserId }

    private func checkAccount() {
        guard account != me else { return }
        account = me
        available = false
        rooms = []
        details = [:]
        roster = nil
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

    nonisolated static func date(_ iso: String) -> Date? {
        let f = ISO8601DateFormatter()
        if let d = f.date(from: iso) { return d }
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.date(from: iso)
    }
}
