import SwiftUI

/// Coding agents that are running now, by computer, for the New group chat
/// sheet and a room's Members sheet.
struct RoomAgentsSection: View {
    @Binding var picked: Set<RoomAgentPick>
    /// Already in the room.
    var taken: Set<RoomAgentPick> = []
    @ObservedObject private var rooms = RoomsStore.shared

    private var machines: [(person: TeamRosterPerson, machine: TeamRosterMachine)] {
        (rooms.roster?.people ?? []).flatMap { p in p.machines.map { (p, $0) } }
            .filter { pair in pair.machine.sessions.contains { $0.botId == nil } }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Agents running now")
                .font(.system(size: 12, weight: .medium)).foregroundColor(Color("TextSecondary"))
            if machines.isEmpty {
                Text("No coding agents are running on your computers right now.")
                    .font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
            }
            ForEach(machines, id: \.machine.runtimeId) { person, machine in
                Text("\(machine.name) · \(machine.online ? "online" : "offline")")
                    .font(.system(size: 11.5)).foregroundColor(Color("TextTertiary"))
                ForEach(machine.sessions.filter { $0.botId == nil }, id: \.address) { session in
                    row(person, machine, session)
                }
            }
        }
    }

    private func row(_ person: TeamRosterPerson, _ machine: TeamRosterMachine, _ session: TeamRosterSession) -> some View {
        let pick = RoomAgentPick(address: session.address, runtimeId: machine.runtimeId)
        let inRoom = taken.contains(pick)
        let on = picked.contains(pick) || inRoom
        let detail = !person.me ? "Only \(person.display) can add this agent"
            : machine.online ? [session.harness, session.repo, session.branch].compactMap { $0 }.joined(separator: " · ")
            : "Joins now, gets posts when it's back"
        return Button {
            Haptics.light()
            if picked.contains(pick) { picked.remove(pick) } else { picked.insert(pick) }
        } label: {
            HStack(spacing: 12) {
                AgentIdenticonView(seed: pick.id, size: 32)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                VStack(alignment: .leading, spacing: 0) {
                    Text(session.shortName).font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text(detail).font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary")).lineLimit(2)
                }
                Spacer(minLength: 0)
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 20))
                    .foregroundColor(on ? Color("TextPrimary") : Color("BorderSubtle"))
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!person.me || inRoom)
        .opacity(person.me ? 1 : 0.5)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// Members of a room: add my agents and teammates, remove, or delete the room.
struct RoomMembersSheet: View {
    let room: RoomDetail

    @ObservedObject private var rooms = RoomsStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var picked: Set<RoomAgentPick> = []
    @State private var busy = false
    @State private var error: String?

    private var owner: Bool { room.ownerId == rooms.me }
    private var live: RoomDetail { rooms.details[room.roomId] ?? room }

    private var invitable: [TeamRosterPerson] {
        let inRoom = Set(live.people.map(\.userId))
        return (rooms.roster?.people ?? []).filter { !inRoom.contains($0.userId) }
    }

    var body: some View {
        NavigationStack {
            List {
                Section("Agents") {
                    ForEach(live.members) { m in
                        HStack(spacing: 10) {
                            RoomFace(member: m, seed: m.memberId, size: 30)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(m.display)
                                Text(m.needsUpdate ? (m.note ?? "Update Allternit on this computer")
                                     : m.online ? "On" : "Off")
                                    .font(.caption).foregroundColor(Color("TextSecondary"))
                            }
                        }
                        .accessibilityElement(children: .combine)
                        .swipeActions {
                            if owner || m.ownerId == rooms.me {
                                Button("Remove", role: .destructive) {
                                    run { try await RoomsClient.removeMember(room.roomId, m.memberId) }
                                }
                            }
                        }
                    }
                }
                Section {
                    RoomAgentsSection(picked: $picked,
                                      taken: Set(live.members.map { RoomAgentPick(address: $0.address, runtimeId: $0.runtimeId) }))
                    if !picked.isEmpty {
                        Button(busy ? "Adding…" : "Add \(picked.count)") {
                            let adding = picked
                            run {
                                for pick in adding { try await RoomsClient.addMember(room.roomId, pick) }
                                picked = []
                            }
                        }
                        .disabled(busy)
                    }
                }
                Section("People") {
                    ForEach(live.people) { p in
                        HStack {
                            Text(p.display)
                            Spacer()
                            Text(p.status == "invited" ? "Invited" : p.role == "owner" ? "Owner" : "Member")
                                .font(.caption).foregroundColor(Color("TextSecondary"))
                        }
                        .swipeActions {
                            if owner && p.role != "owner" {
                                Button("Remove", role: .destructive) {
                                    run { try await RoomsClient.removePerson(room.roomId, userId: p.userId) }
                                }
                            }
                        }
                    }
                    if owner {
                        ForEach(invitable, id: \.userId) { p in
                            Button("Invite \(p.display)") {
                                run { try await RoomsClient.invite(room.roomId, userId: p.userId) }
                            }
                        }
                    }
                }
                Section {
                    Text("\(RoomDefaults.wakeRule) Posts are kept for \(RoomDefaults.historyDays) days.")
                        .font(.footnote).foregroundColor(Color("TextSecondary"))
                    if let error { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
                }
            }
            .navigationTitle("Members")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .task { await rooms.refreshRoster() }
        }
    }

    private func run(_ work: @escaping () async throws -> Void) {
        error = nil
        busy = true
        Task {
            defer { busy = false }
            do { try await work() }
            catch { self.error = error.localizedDescription }
            try? await rooms.refreshRoom(room.roomId)
        }
    }
}
