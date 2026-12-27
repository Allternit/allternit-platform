import SwiftUI

/// One entry of the Group chats list: today's group chat, or a room.
enum GroupListEntry: Identifiable {
    case group(BotGroupChat)
    case room(RoomSummary)

    var id: String {
        switch self {
        case .group(let g): return "group:\(g.id)"
        case .room(let r): return "room:\(r.roomId)"
        }
    }

    /// Groups keep the order they came in; rooms slot in by time, or by name.
    static func merged(groups: [BotGroupChat], rooms: [RoomSummary], byName: Bool) -> [GroupListEntry] {
        var out = groups.map(GroupListEntry.group)
        guard !rooms.isEmpty else { return out }
        for room in rooms {
            let at = out.firstIndex { entry in
                switch entry {
                case .group(let g):
                    if byName { return room.name.localizedCompare(g.name) == .orderedAscending }
                    return (RoomsStore.date(room.updatedAt) ?? .distantPast) > (RoomsStore.date(g.updatedAt) ?? .distantPast)
                case .room(let r):
                    if byName { return room.name.localizedCompare(r.name) == .orderedAscending }
                    return room.updatedAt > r.updatedAt
                }
            }
            out.insert(.room(room), at: at ?? out.endIndex)
        }
        return out
    }
}

/// The dark terminal tile that marks a chat with coding agents.
struct RoomTile: View {
    var size: CGFloat = 36

    var body: some View {
        Image(systemName: "terminal")
            .font(.system(size: size * 0.44, weight: .semibold))
            .foregroundColor(Color("BgPrimary"))
            .frame(width: size, height: size)
            .background(RoundedRectangle(cornerRadius: size * 0.28, style: .continuous).fill(Color("TextPrimary")))
            .accessibilityHidden(true)
    }
}

struct RoomRowLabel: View {
    let room: RoomSummary
    @ObservedObject private var store = RoomsStore.shared

    var body: some View {
        HStack(spacing: 10) {
            RoomTile()
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(room.name).lineLimit(1)
                    Text("Agents")
                        .font(.caption2.weight(.medium))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 6).padding(.vertical, 1)
                        .background(Capsule().fill(Color("FillNeutral")))
                }
                Text(Self.line(room, detail: store.details[room.roomId]))
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(2)
            }
            Spacer(minLength: 0)
            if room.unread > 0 {
                Text("\(min(room.unread, 99))")
                    .font(.caption2.weight(.semibold))
                    .foregroundColor(Color("BgPrimary"))
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(Capsule().fill(Color("TextPrimary")))
                    .accessibilityLabel("\(room.unread) unread")
            }
        }
        .accessibilityElement(children: .combine)
    }

    static func line(_ room: RoomSummary, detail: RoomDetail?) -> String {
        if room.status == "invited" { return "You're invited. Tap to join." }
        if room.paused != nil { return "Paused" }
        if let c = detail?.computers, c.total > 0 { return "\(c.on) of \(c.total) on" }
        return "\(room.memberCount) \(room.memberCount == 1 ? "agent" : "agents")"
    }
}
