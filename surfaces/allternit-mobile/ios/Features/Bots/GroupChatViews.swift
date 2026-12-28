import SwiftUI

// -----------------------------------------------------------------------------
// Group chats (allternit-ai src/views/bots/GroupsListView.tsx,
// GroupChatView.tsx, components/bots/stage/group/GroupStage.tsx). Rooms
// persist through `/api/v1/bot-groups`; member turns run on this device the
// way the web's group-chat-turn-runner does: each responding bot answers in
// an ephemeral agent session, sees the room history, may "(pass)", and may
// @mention another member into the next round. Bots that run on another
// vendor (Grok, OpenMausBot, Poke…) answer through their own connection on
// one standing thread per room (VendorGroupTurn).
// -----------------------------------------------------------------------------

struct GroupRowLabel: View {
    let group: BotGroupChat
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        HStack(spacing: 10) {
            GroupAvatarStack(members: group.members, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                Text(group.name).lineLimit(1)
                // GroupsListView `said`: a bot's line carries its name, yours is bare.
                Text(group.log.last.map { $0.from == "bot" ? "\($0.displayName ?? "Bot"): \($0.text)" : $0.text }
                     ?? "No messages yet.")
                    .font(.caption)
                    .foregroundColor(Color.lookSecondary)
                    .lineLimit(1)
            }
        }
    }
}

/// Overlapping member avatars (GroupChatAvatar).
struct GroupAvatarStack: View {
    let members: [GroupChatMember]
    var size: CGFloat = 30
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        HStack(spacing: -size * 0.35) {
            ForEach(members.prefix(3)) { member in
                Group {
                    if let bot = store.bot(member.botId) {
                        BotStatusAvatar(bot: bot, size: size, tiled: true)
                    } else {
                        AgentIdenticonView(seed: member.botId, size: size)
                    }
                }
                .background(Circle().fill(Color("BgPrimary")).padding(-1))
            }
        }
        .frame(minWidth: size)
    }
}

struct GroupsListView: View {
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var rooms = RoomsStore.shared
    @ObservedObject private var rounds = GroupChatRounds.shared
    @EnvironmentObject private var navigator: BotNavigator
    @State private var isCreating = false
    @AppStorage("allternit-overview-layout:phone:groups") private var layoutRaw = OverviewLayout.list.rawValue

    private var layout: OverviewLayout { OverviewLayout(stored: layoutRaw) ?? .list }
    @State private var searching = false
    @State private var query = ""
    @State private var filterOpen = false
    @State private var sortByName = false
    @State private var activeOnly = false
    @State private var barHidden = false

    private var shownGroups: [BotGroupChat] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        var list = needle.isEmpty ? store.groups : store.groups.filter { $0.name.lowercased().contains(needle) }
        if activeOnly { list = list.filter { !$0.log.isEmpty } }
        if sortByName { list.sort { $0.name.localizedCompare($1.name) == .orderedAscending } }
        return list
    }

    private var shownRooms: [RoomSummary] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return needle.isEmpty ? rooms.rooms : rooms.rooms.filter { $0.name.lowercased().contains(needle) }
    }

    /// A room you're invited to is joined on the way in.
    private func open(_ room: RoomSummary) {
        guard room.status == "invited" else { navigator.open(.room(room.roomId)); return }
        Task {
            do {
                try await RoomsClient.accept(room.roomId)
                await rooms.refresh()
                navigator.open(.room(room.roomId))
            } catch { NativeDeleteCenter.shared.message = "Couldn't join. \(error.localizedDescription)" }
        }
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            listPage
            PhoneNewPill(title: "New group chat", hidden: barHidden) { isCreating = true }
            if !(searching || !query.isEmpty) {
                PhoneFilterMenu(open: $filterOpen, dot: sortByName || activeOnly,
                                accessibilityLabelText: "Filter group chats", inHeader: true) {
                    PhoneFilterGroupTitle(title: "Sort")
                    PhoneFilterRow(title: "Recent", icon: "clock", selected: !sortByName) { sortByName = false; filterOpen = false }
                    PhoneFilterRow(title: "Name", icon: "textformat", selected: sortByName) { sortByName = true; filterOpen = false }
                    PhoneFilterGroupTitle(title: "Show")
                    PhoneFilterRow(title: "With messages", icon: "text.bubble", selected: activeOnly) { activeOnly.toggle(); filterOpen = false }
                }
            }
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .tracksScrollForHide($barHidden)
        .sheet(isPresented: $isCreating) {
            NewGroupChatSheet(onCreated: { navigator.open(.group($0.id)) },
                              onCreatedRoom: { navigator.open(.room($0)) })
        }
    }

    private var listPage: some View {
        DockingTitleList(title: "Group chats") {
            let live = searching ? [] : store.groups.filter { rounds.isRunning($0.id) }
            if !live.isEmpty {
                SectionLabel("IN SESSION")
                    .plainGroupRow(top: 4, bottom: 4)
                ForEach(live) { group in
                    Button { navigator.open(.group(group.id)) } label: { GroupInSessionRow(group: group) }
                        .buttonStyle(GroupRowPressStyle())
                        .plainGroupRow(top: 0, bottom: 8)
                }
            }
            if let error = groupsFailed {
                FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load group chats",
                                  message: error, actionTitle: "Retry", action: { Task { await store.refreshGroups() } })
                    .plainGroupRow(top: 0, bottom: 0, side: 0)
            }
            if !store.groups.isEmpty || !rooms.rooms.isEmpty {
                SectionLabel("\(store.groups.count + rooms.rooms.count) OPEN")
                    .plainGroupRow(top: 4, bottom: 4)
            }
            if layout != .list && (!store.groups.isEmpty || !rooms.rooms.isEmpty) {
                OverviewCards(items: cards, layout: layout) { item in
                    if let group = store.groups.first(where: { $0.id == item.id }) {
                        GroupAvatarStack(members: group.members, size: layout.faceSize)
                    } else if rooms.rooms.contains(where: { $0.roomId == item.id }) {
                        RoomTile(size: layout.faceSize)
                    }
                } onOpen: { item in
                    if let room = rooms.rooms.first(where: { $0.roomId == item.id }) {
                        open(room)
                    } else {
                        navigator.open(.group(item.id))
                    }
                }
                .padding(.vertical, 8)
                .plainGroupRow(top: 0, bottom: 0, side: 0)
            } else {
                groupRows
            }
        }
        .refreshable { await store.refreshGroups(); await rooms.refresh() }
        .background(Color("BgPrimary"))
        .phoneTopSearch(active: $searching, query: $query, placeholder: "Search group chats")
        .phoneToolbarDock(icons: 3)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                // The standard capsule: Search, Filter, then View (the New pill sits on the orb line).
                HStack(spacing: 8) {
                    Button {
                        Haptics.light()
                        filterOpen = false
                        searching = true
                    } label: {
                        Image(systemName: "magnifyingglass")
                            .font(.system(size: 17))
                            .foregroundColor(Color("TextPrimary"))
                            .frame(width: 44, height: 44)
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Search group chats")
                    PhoneFilterSlotButton(open: $filterOpen, dot: sortByName || activeOnly,
                                          accessibilityLabelText: "Filter group chats")
                    PhoneViewButton(raw: $layoutRaw, fallback: .list)
                        .frame(width: 44, height: 44)
                }
            }
        }
        .task { await store.refreshGroups() }
        .task { await rooms.refresh() }
    }

    private var cards: [OverviewCardItem] {
        shownGroups.map { group in
            OverviewCardItem(
                id: group.id,
                title: group.name,
                group: "\(group.members.count) bots",
                preview: group.log.last.map { $0.from == "bot" ? "\($0.displayName ?? "Bot"): \($0.text)" : $0.text } ?? "No messages yet.",
                footer: "\(group.log.count) messages"
            )
        } + shownRooms.map { room in
            OverviewCardItem(id: room.roomId, title: room.name, group: "Agents",
                             preview: RoomRowLabel.line(room, detail: rooms.details[room.roomId]),
                             footer: "\(room.memberCount) members")
        }
    }

    /// Group chats failed to load and there are none to show. Rooms below don't hide that.
    private var groupsFailed: String? { store.groups.isEmpty ? store.groupsError : nil }

    @ViewBuilder
    private var groupRows: some View {
        if store.groups.isEmpty && rooms.rooms.isEmpty {
            if groupsFailed == nil {
                VStack(spacing: 12) {
                    EmptyBox(icon: "person.3", title: "Group chats", line: "No group chats yet.", art: .envelope)
                }
                .plainGroupRow(top: 8, bottom: 8)
            }
        } else {
            let entries = GroupListEntry.merged(groups: shownGroups, rooms: shownRooms, byName: sortByName)
            ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in
                Button {
                    switch entry {
                    case .group(let group): navigator.open(.group(group.id))
                    case .room(let room): open(room)
                    }
                } label: {
                    HStack(spacing: 8) {
                        switch entry {
                        case .group(let group): GroupRowLabel(group: group)
                        case .room(let room): RoomRowLabel(room: room)
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(Color.lookTertiary)
                            .accessibilityHidden(true)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .contentShape(Rectangle())
                    .background(
                        UnevenRoundedRectangle(topLeadingRadius: index == 0 ? 20 : 0,
                                               bottomLeadingRadius: index == entries.count - 1 ? 20 : 0,
                                               bottomTrailingRadius: index == entries.count - 1 ? 20 : 0,
                                               topTrailingRadius: index == 0 ? 20 : 0,
                                               style: .continuous)
                            .fill(PolishTokens.neutralFill)
                    )
                    .overlay(alignment: .bottom) {
                        if index < entries.count - 1 {
                            Rectangle().fill(PolishTokens.glassBorder).frame(height: 0.5).padding(.leading, 58)
                        }
                    }
                }
                .buttonStyle(GroupRowPressStyle())
                .plainGroupRow(top: 0, bottom: 0)
                .swipeActions {
                    switch entry {
                    case .group(let group):
                        Button(holdTitle: "Delete", role: .destructive) {
                            Task {
                                do { try await store.deleteGroup(group.id) }
                                catch { NativeDeleteCenter.shared.message = "Couldn't delete group. \(FriendlyErrorMessage.from(error)) Try again." }
                            }
                        }
                    case .room(let room):
                        let mine = room.ownerId == rooms.me
                        Button(holdTitle: mine ? "Delete" : "Leave", role: .destructive) {
                            Task {
                                do {
                                    if mine { try await rooms.delete(room.roomId) } else { try await rooms.leave(room.roomId) }
                                } catch { NativeDeleteCenter.shared.message = "Couldn't \(mine ? "delete" : "leave") the chat. \(error.localizedDescription)" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A room whose bots are at work on what was said last.
private struct GroupInSessionRow: View {
    let group: BotGroupChat

    var body: some View {
        HStack(spacing: 8) {
            GroupRowLabel(group: group)
            Spacer(minLength: 0)
            Circle().fill(Theme.statusSuccess).frame(width: 7, height: 7).accessibilityHidden(true)
            Text("In session")
                .font(.caption.weight(.medium))
                .foregroundColor(Color("TextSecondary"))
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .contentShape(Rectangle())
        .background(RoundedRectangle(cornerRadius: 20, style: .continuous).fill(PolishTokens.neutralFill))
        .accessibilityElement(children: .combine)
    }
}

/// .98 press on the base spring for the group rows.
private struct GroupRowPressStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? PolishTokens.pressRow : 1)
            .animation(reduceMotion ? nil : PolishTokens.base, value: configuration.isPressed)
    }
}

private extension View {
    /// A List row with no chrome, so the card inside it shows.
    func plainGroupRow(top: CGFloat, bottom: CGFloat, side: CGFloat = 14) -> some View {
        self.listRowInsets(EdgeInsets(top: top, leading: side, bottom: bottom, trailing: side))
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
    }
}

/// NEW GROUP (GroupChatChannelDialog.tsx, line by line): dot-word title, name,
/// members with search + radio rows, default responder, topic chips, working
/// folder, Cancel / Create group.
struct NewGroupChatSheet: View {
    var onCreated: (BotGroupChat) -> Void
    /// Set where the sheet may also create a chat with coding agents.
    var onCreatedRoom: ((String) -> Void)? = nil

    /// GroupChatChannelDialog BULLETIN_SUGGESTIONS.
    static let topicSuggestions = ["Daily standup", "Research and findings", "Content and social",
                                   "Client delivery", "Engineering", "Ops and finance", "Planning"]

    @ObservedObject private var store = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var query = ""
    // The system drag carries a random ticket, never an account or bot ID.
    @State private var pairTicket: (token: String, source: String)?
    @State private var pairTarget: String?
    @State private var pairLimit = false
    @State private var selected: Set<String> = []
    @State private var responderId = ""
    @State private var topic = ""
    @State private var folder = ""
    @State private var isSaving = false
    @State private var error: String? = nil
    @State private var vendors: [String: String] = [:]
    @ObservedObject private var rooms = RoomsStore.shared
    @State private var agents: Set<RoomAgentPick> = []

    private var visibleBots: [AgentRecord] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty ? store.bots : store.bots.filter {
            "\($0.botDisplayName) @\(BotModeStore.slugify($0.botDisplayName))".lowercased().contains(q)
        }
    }
    private var selectedBots: [AgentRecord] { store.bots.filter { selected.contains($0.id) } }
    private var responderLabel: String {
        selectedBots.first { $0.id == responderId }?.botDisplayName ?? "First available"
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    VStack(alignment: .leading, spacing: 8) {
                        BlockText("NEW GROUP", height: 24, isHeader: true)
                        Text("A channel where bots collaborate in bounded rounds.")
                            .font(.system(size: 14)).foregroundColor(Color.lookSecondary)
                    }
                    field("Channel name") {
                        TextField("e.g. Engineering standup", text: $name)
                            .textFieldStyle(GroupFieldStyle())
                    }
                    membersSection
                    if onCreatedRoom != nil && rooms.available {
                        RoomAgentsSection(picked: $agents)
                    }
                    // Today's group settings; a chat with coding agents has none of them.
                    if agents.isEmpty {
                    HStack {
                        Text("Default responder").font(.system(size: 12, weight: .medium))
                            .foregroundColor(Color.lookSecondary)
                        Spacer()
                        Menu {
                            Picker("Default responder", selection: $responderId) {
                                Text("First available").tag("")
                                ForEach(selectedBots) { bot in Text(bot.botDisplayName).tag(bot.id) }
                            }
                        } label: {
                            HStack(spacing: 8) {
                                Text(responderLabel).lineLimit(1)
                                Image(systemName: "chevron.down").font(.system(size: 11))
                                    .foregroundColor(Color.lookTertiary)
                            }
                            .font(.system(size: 14)).foregroundColor(Color("TextPrimary"))
                            .padding(.horizontal, 12).frame(height: 36)
                            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .stroke(Color("BorderSubtle"), lineWidth: 1))
                        }
                    }
                    field("Topic") {
                        TextField("What is this group for?", text: $topic).textFieldStyle(GroupFieldStyle())
                        TopicChips(items: Self.topicSuggestions, selected: topic) { t in topic = topic == t ? "" : t }
                    }
                    field("Working folder") {
                        TextField("Paste a path (optional)", text: $folder)
                            .textFieldStyle(GroupFieldStyle())
                            .textInputAutocapitalization(.never).autocorrectionDisabled()
                    }
                    } else {
                        Text(RoomDefaults.wakeRule)
                            .font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
                    }
                    if let error {
                        Text(error).font(.system(size: 12)).foregroundColor(Theme.statusError)
                            .padding(.horizontal, 12).padding(.vertical, 8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: 10).fill(Color("FillNeutral")))
                    }
                }
                .padding(.horizontal, 20).padding(.top, 24).padding(.bottom, 16)
            }
            .scrollDismissesKeyboard(.interactively)
            Divider()
            HStack(spacing: 8) {
                Spacer()
                Button("Cancel") { dismiss() }
                    .font(.system(size: 15)).foregroundColor(Color.lookSecondary)
                    .padding(.horizontal, 16).frame(height: 40)
                Button { create() } label: {
                    Text(isSaving ? "Creating\u{2026}" : "Create group")
                        .font(.system(size: 15, weight: .medium)).foregroundColor(Color("BgPrimary"))
                        .padding(.horizontal, 20).frame(height: 40)
                        .background(Capsule().fill(Color("TextPrimary")))
                        .opacity(isSaving ? 0.5 : 1)
                }
                .buttonStyle(.plain).disabled(isSaving)
            }
            .padding(.horizontal, 20).padding(.vertical, 12)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
        .presentationDetents([.large])
        .task { vendors = await GroupVendorLabels.load(store.bots.map(\.id)) }
        .task { if onCreatedRoom != nil { await rooms.refresh() } }
    }

    private var membersSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text("Members").font(.system(size: 12, weight: .medium)).foregroundColor(Color.lookSecondary)
                Spacer()
                Text(!selected.isEmpty ? "\(selected.count) selected" : agents.isEmpty ? "Pick at least two" : "Optional")
                    .font(.system(size: 12)).foregroundColor(Color.lookTertiary)
            }
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").font(.system(size: 14)).foregroundColor(Color.lookTertiary)
                TextField("Search bots", text: $query).font(.system(size: 15))
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
            }
            .padding(.horizontal, 12).frame(height: 40)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            Text(pairLimit ? "Choose up to six bots. Remove a member to add this pair." :
                    "Tap members or hold one avatar and drag it onto another.")
                .font(.system(size: 12)).foregroundColor(Color("TextSecondary"))
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(visibleBots) { bot in memberRow(bot) }
                    if visibleBots.isEmpty {
                        Text(query.isEmpty ? "No bots available. Create a bot first." : "No bots match your search.")
                            .font(.system(size: 13)).foregroundColor(Color.lookSecondary)
                            .frame(maxWidth: .infinity).padding(.vertical, 24)
                    }
                }
                .padding(4)
            }
            .frame(maxHeight: 248)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
    }

    private func memberRow(_ bot: AgentRecord) -> some View {
        let on = selected.contains(bot.id)
        return Button {
            pairLimit = false
            Haptics.light()
            if on {
                selected.remove(bot.id)
                if responderId == bot.id { responderId = "" }
            } else if selected.count < 6 { selected.insert(bot.id) }
        } label: {
            HStack(spacing: 12) {
                BotAvatarView(bot: bot, size: 32)
                    .onDrag {
                        let token = UUID().uuidString
                        pairTicket = (token, bot.id)
                        return NSItemProvider(object: token as NSString)
                    }
                VStack(alignment: .leading, spacing: 0) {
                    BotNameText(bot.botDisplayName, size: 14).font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary")).lineLimit(1)
                    Text("@\(BotModeStore.slugify(bot.botDisplayName))").font(.system(size: 12))
                        .foregroundColor(Color.lookTertiary).lineLimit(1)
                }
                Spacer(minLength: 0)
                if let vendor = vendors[bot.id] {
                    Text("via \(vendor)").font(.system(size: 10)).foregroundColor(Color.lookSecondary)
                        .padding(.horizontal, 6).padding(.vertical, 1)
                        .background(Capsule().fill(Color("FillNeutral")))
                }
                ZStack {
                    Circle().stroke(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: 1)
                    if on {
                        Circle().fill(Color("TextPrimary"))
                        Image(systemName: "checkmark").font(.system(size: 10, weight: .bold))
                            .foregroundColor(Color("BgPrimary"))
                    }
                }
                .frame(width: 20, height: 20)
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isSaving)
        .accessibilityAddTraits(on ? .isSelected : [])
        .background(RoundedRectangle(cornerRadius: 12)
            .fill(pairTarget == bot.id ? Color("FillNeutral") : Color.clear))
        .dropDestination(for: String.self) { items, _ in
            defer { pairTicket = nil; pairTarget = nil }
            guard !isSaving, let ticket = pairTicket, items == [ticket.token],
                  ticket.source != bot.id,
                  visibleBots.contains(where: { $0.id == ticket.source }),
                  visibleBots.contains(where: { $0.id == bot.id }) else { return false }
            let next = selected.union([ticket.source, bot.id])
            pairLimit = next.count > 6
            guard !pairLimit else { return false }
            selected = next
            Haptics.selection()
            return true
        } isTargeted: { targeted in
            if targeted, let ticket = pairTicket, ticket.source != bot.id {
                pairTarget = bot.id
            } else if pairTarget == bot.id {
                pairTarget = nil
            }
        }
    }

    private func field<C: View>(_ label: String, @ViewBuilder content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundColor(Color.lookSecondary)
            content()
        }
    }

    /// Coding agents picked: the chat is a room. Bots join it by their session.
    private func createRoom(_ name: String) {
        var picks = Array(agents)
        for bot in store.bots where selected.contains(bot.id) {
            guard let pick = rooms.pick(botId: bot.id) else {
                error = "\(bot.botDisplayName) isn't running on your computer, so it can't join a chat with coding agents."
                return
            }
            picks.append(pick)
        }
        error = nil
        isSaving = true
        Task {
            defer { isSaving = false }
            do {
                let made = try await rooms.create(name: name, picks: picks)
                if let problem = made.problem { NativeDeleteCenter.shared.message = problem }
                dismiss()
                onCreatedRoom?(made.id)
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    private func create() {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { error = "Channel name is required."; return }
        if !agents.isEmpty { createRoom(trimmed); return }
        if selected.count < 2 { error = "Pick at least two members."; return }
        error = nil
        isSaving = true
        let members = store.bots.filter { selected.contains($0.id) }
        Task {
            defer { isSaving = false }
            do {
                let group = try await store.createGroup(name: trimmed, members: members, vendorIds: Set(vendors.keys))
                dismiss()
                onCreated(group)
            } catch {
                self.error = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }
}

private struct GroupFieldStyle: TextFieldStyle {
    func _body(configuration: TextField<Self._Label>) -> some View {
        configuration
            .font(.system(size: 15))
            .padding(.horizontal, 12).frame(height: 40)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
    }
}

/// Wrapping topic chips (BULLETIN_SUGGESTIONS).
private struct TopicChips: View {
    let items: [String]
    let selected: String
    let onTap: (String) -> Void

    var body: some View {
        FlowLayout(spacing: 6) {
            ForEach(items, id: \.self) { t in
                let on = selected == t
                Button { Haptics.light(); onTap(t) } label: {
                    Text(t).font(.system(size: 12))
                        .foregroundColor(on ? Color("BgPrimary") : Color.lookSecondary)
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(Capsule().fill(on ? Color("TextPrimary") : Color.clear))
                        .overlay(Capsule().stroke(on ? Color("TextPrimary") : Color("BorderSubtle"), lineWidth: 1))
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
    }
}

private struct FlowLayout: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width ?? 300, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let r = arrange(width: bounds.width, subviews: subviews)
        for (i, p) in r.points.enumerated() {
            subviews[i].place(at: CGPoint(x: bounds.minX + p.x, y: bounds.minY + p.y), proposal: .unspecified)
        }
    }

    private func arrange(width: CGFloat, subviews: Subviews) -> (size: CGSize, points: [CGPoint]) {
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, maxW: CGFloat = 0
        var pts: [CGPoint] = []
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > 0, x + s.width > width { x = 0; y += rowH + spacing; rowH = 0 }
            pts.append(CGPoint(x: x, y: y))
            x += s.width + spacing; rowH = max(rowH, s.height); maxW = max(maxW, x - spacing)
        }
        return (CGSize(width: maxW, height: y + rowH), pts)
    }
}

/// One room (GroupChatView.tsx, phone): it opens on the group stage — the
/// members on a strip over the room's brief and the conversation — and a
/// swipe up or a send flies them into the header's members pill; a tap on
/// the pill brings them back. The composer is the single-bot chat's
/// (ThreadComposer, compact deck). `@name` targets members; `@everyone`
/// asks all.
struct GroupChatView: View {
    let groupId: String

    @ObservedObject private var store = BotModeStore.shared
    @StateObject private var attachments = AttachmentStore()
    @State private var draft = ""
    @ObservedObject private var rounds = GroupChatRounds.shared
    private var speakingBotId: String? { rounds.speaker(groupId) }
    private var isRunning: Bool { rounds.isRunning(groupId) }
    @State private var tail = TailFollow()
    @ReducedMotion private var reducedMotion
    @State private var isAddingMembers = false
    /// The members have flown off the stage into the header pill.
    @State private var docked = false
    @State private var isCustomizePresented = false
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @ObservedObject private var botColors = BotColorStore.shared
    @ReducedMotion private var reduceMotion
    @Environment(\.activeLook) private var activeLook

    private func lookPage(_ group: BotGroupChat) -> LookScreen {
        LookScreen(surface: .group, scope: .group(groupId), colors: memberColors(group).compactMap { $0 })
    }

    /// The room's background: its own look, else Settings (Plain when off).
    private var backdropVariant: String { backdrops.variant(for: .group, scope: .group(groupId)) }

    /// The members' colours (a group's backdrop uses them all).
    private func memberColors(_ group: BotGroupChat) -> [String?] {
        group.members.map { botColors.hex(for: store.bot($0.botId)) }
    }

    var body: some View {
        if let group = store.group(groupId) {
            VStack(spacing: 0) {
                if !docked {
                    GroupStageView(group: group, speakingBotId: speakingBotId,
                                   onSuggestion: { send(group, text: $0) },
                                   onDock: dock)
                        .transition(.asymmetric(
                            insertion: .scale(scale: 0.2, anchor: .top).combined(with: .opacity),
                            removal: .scale(scale: 0.15, anchor: .top).combined(with: .opacity)
                        ))
                }
                log(group)
                composer(group)
            }
            .background {
                if activeLook != nil {
                    LookPageBackground(today: .clear)
                } else {
                    StageBackdropView(variant: backdropVariant, colors: memberColors(group)).ignoresSafeArea()
                }
            }
            .backdropTouches(backdropVariant != "plain")
            .environment(\.backdropUnderneath, activeLook != nil || backdropVariant != "plain")
            .lookOnGlass()
            .lookScreen(lookPage(group))
            .publishesRailBackdrop(activeLook != nil || backdropVariant == "plain" ? nil : RailBackdropStore.Look(
                colors: memberColors(group).compactMap { $0 }, variant: backdropVariant, mode: .bots))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) { header(group) }
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 4) {
                        Button { isCustomizePresented = true } label: { Image(systemName: "paintbrush") }
                            .accessibilityLabel("Customize")
                        Button { isAddingMembers = true } label: { Image(systemName: "person.badge.plus") }
                            .disabled(isRunning)
                            .accessibilityLabel("Add members")
                    }
                }
            }
            .sheet(isPresented: $isAddingMembers) {
                AddGroupMembersSheet(group: group)
            }
            .sheet(isPresented: $isCustomizePresented) {
                CustomizePanel(target: .group(lookPage(group), title: group.name), tab: .this)
            }
            .onChange(of: groupId) { _, _ in docked = false }
            .onAppear { GroupReadMarks.markRead(groupId) }
            .onChange(of: group.log.count) { _, _ in GroupReadMarks.markRead(groupId) }
        } else {
            FriendlyStateView(style: .empty, icon: "person.3", title: "Group not found",
                              message: "This room was deleted on another device.")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .task { await store.refreshGroups() }
        }
    }

    /// The flight between the stage and the members pill (FLIGHT: 0.44s).
    private var flight: Animation? {
        reduceMotion ? nil : .timingCurve(0.65, 0, 0.35, 1, duration: 0.44)
    }

    private func dock() {
        guard !docked else { return }
        withAnimation(flight) { docked = true }
    }

    /// `# room` and the members pill (N bots · you); docked, the pill shows
    /// their faces and a tap brings them back onto the stage.
    private func header(_ group: BotGroupChat) -> some View {
        let count = group.members.count
        return VStack(spacing: 1) {
            Text("# \(group.name)")
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            Button { withAnimation(flight) { docked = false } } label: {
                HStack(spacing: 5) {
                    if docked {
                        HStack(spacing: -4) {
                            ForEach(group.members.prefix(4)) { member in
                                if let bot = store.bot(member.botId) {
                                    BotAvatarView(bot: bot, size: 16)
                                } else {
                                    AgentIdenticonView(seed: member.botId, size: 16)
                                }
                            }
                        }
                        .transition(.scale.combined(with: .opacity))
                    }
                    Text("\(count) \(count == 1 ? "bot" : "bots") · you")
                        .font(.system(size: 11.5))
                        .foregroundColor(Color.lookSecondary)
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 2)
                .overlay(Capsule().stroke(Color("BorderSubtle")))
            }
            .buttonStyle(.plain)
            .disabled(!docked)
            .accessibilityLabel(docked ? "Show the \(count) bots" : "\(count) bots and you")
        }
    }

    private func log(_ group: BotGroupChat) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    if group.log.isEmpty && docked {
                        Text("Say hi. Everyone answers, or @mention one of them.")
                            .font(.footnote)
                            .foregroundColor(Color.lookSecondary)
                            .frame(maxWidth: .infinity)
                            .padding(.top, 24)
                    }
                    ForEach(group.log) { message in
                        GroupMessageRow(message: message).id(message.id)
                    }
                    if let speakingBotId, let bot = store.bot(speakingBotId) {
                        HStack(spacing: 8) {
                            BotAvatarView(bot: bot, size: 22, live: true)
                            BotNameText("\(bot.botDisplayName) is typing…", size: 13)
                                .font(.caption)
                                .foregroundColor(Color.lookSecondary)
                        }
                    }
                    if let runError = rounds.problem(groupId) {
                        Text(runError).font(.caption).foregroundColor(Theme.statusError)
                    }
                    // The end of the log is in view: follow again.
                    Color.clear.frame(height: 1)
                        .onAppear { tail.reachedBottom() }
                }
                .padding(14)
            }
            .scrollDismissesKeyboard(.interactively)
            .modifier(TailFollowTracker(tail: $tail))
            .onChange(of: group.log.count) { _, _ in
                // Follow only while the reader is at the bottom.
                guard tail.follows else { tail.grew(); return }
                if let last = group.log.last?.id {
                    withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(last, anchor: .bottom) }
                }
            }
            .overlay(alignment: .bottom) {
                if tail.hasNew {
                    TailJumpButton(hasNew: true) {
                        Haptics.light()
                        if let last = group.log.last?.id {
                            if reducedMotion {
                                proxy.scrollTo(last, anchor: .bottom)
                            } else {
                                withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(last, anchor: .bottom) }
                            }
                        }
                        tail.jumped()
                    }
                    .padding(.bottom, 8)
                    .transition(.opacity)
                }
            }
            .animation(.easeOut(duration: 0.15), value: tail.hasNew)
        }
    }

    /// GroupChatComposer: the thread composer with the compact deck.
    private func composer(_ group: BotGroupChat) -> some View {
        ComposerView(
            inputText: $draft,
            attachmentStore: attachments,
            isStreaming: isRunning,
            isSendDisabled: false,
            hasActiveSession: true,
            playGamesAnytime: true,
            deck: .compact,
            onSend: { staged in send(group, text: draft, staged: staged) },
            onStop: { rounds.stop(groupId) },
            onVoiceMode: {},
            placeholderOverride: "Message #\(group.name) · @ a bot to start a thread",
            showsPermission: false,
            showsVoice: false,
            showsAttach: true
        )
        .onAppear { BotAttachmentUpload.bind(attachments) }
        .padding(.horizontal, 14)
        .padding(.top, 6)
        .padding(.bottom, 8)
    }

    /// Files upload first; if that fails they come back into the strip with
    /// the text. The composer empties its strip as this returns.
    private func send(_ group: BotGroupChat, text raw: String, staged: [StagedAttachment] = []) {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !isRunning else { Task { attachments.restore(staged) }; return }
        draft = ""
        tail.sent()
        // Sending flies the members up into the pill.
        dock()
        Task {
            do {
                try await rounds.say(text, in: group.id) { try await BotAttachmentUpload.refs(for: staged, store: attachments) }
                attachments.release(staged.map(\.id))
            } catch {
                attachments.restore(staged)
                if draft.isEmpty { draft = text }
            }
        }
    }
}

/// Why words did not go into a room. Nothing was posted. The names are the
/// ones the 3D office knows (`said`, COMPANY-FEED.md).
struct GroupNotSaid: LocalizedError {
    enum Reason: String { case room, rights, long, empty, busy, offline }
    let reason: Reason
    let errorDescription: String?
}

/// Words for a room, sent as the person who is signed in, and the bots'
/// answers to them. The room's own message box and the 3D office both send
/// through here, so a room has one round at a time and it goes on when its
/// page closes.
@MainActor
final class GroupChatRounds: ObservableObject {
    static let shared = GroupChatRounds()

    private struct Round {
        let runner = GroupTurnRunner()
        var room: BotGroupChat
        var speaker: String?
    }
    /// How long the words may take to reach the account, and the look whether they did.
    private static let sending: Duration = .seconds(15), looking: Duration = .seconds(5)

    /// By person and room: two people can each have a room with the same id.
    @Published private var rounds: [String: Round] = [:]
    @Published private var problems: [String: String] = [:]
    private let client = BotModeClient.shared

    private func key(_ room: String) -> String { "\(AuthManager.shared.currentUserId ?? ""):\(room)" }

    func isRunning(_ room: String) -> Bool { rounds[key(room)] != nil }
    func speaker(_ room: String) -> String? { rounds[key(room)]?.speaker }
    func problem(_ room: String) -> String? { problems[key(room)] }
    /// The room with what was said in the round that is on, which the account may not have yet.
    func room(_ id: String) -> BotGroupChat? { rounds[key(id)]?.room }
    func stop(_ room: String) { rounds[key(room)]?.runner.cancel() }

    /// Comes back when the words are in the room; the answers come after.
    /// Throws when they are not there and won't be. `files` uploads what goes with them.
    func say(_ raw: String, in id: String, files: (() async throws -> [AttachmentRef])? = nil) async throws {
        let store = BotModeStore.shared, text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { throw GroupNotSaid(reason: .empty, errorDescription: "Write something first.") }
        guard let room = store.group(id) else { throw GroupNotSaid(reason: .room, errorDescription: "That room is not here any more.") }
        let key = self.key(id)
        guard rounds[key] == nil else { throw GroupNotSaid(reason: .busy, errorDescription: "The bots are still answering. Send it when they are done.") }
        problems[key] = nil
        rounds[key] = Round(room: room)
        do {
            guard room.members.contains(where: { store.bot($0.botId) != nil }) else {
                throw GroupNotSaid(reason: .rights, errorDescription: "The bots in this room are not here any more.")
            }
            let refs = try await files?() ?? []
            // It may have changed while the files went up.
            guard let before = store.group(id) else { throw GroupNotSaid(reason: .room, errorDescription: "That room is not here any more.") }
            let now = ISO8601DateFormatter().string(from: Date())
            let line = GroupChatMessage(id: UUID().uuidString, from: "user", botId: nil, displayName: "You", text: text, timestamp: now, threadId: nil)
            var next = before
            next.log.append(line)
            next.updatedAt = now
            rounds[key]?.room = next
            store.show(next)
            do { try await post(next, line.id) } catch {
                store.show(before)
                throw error
            }
            let start = next
            Task { await answer(key, start, text, refs) }
        } catch {
            rounds[key] = nil
            problems[key] = (error as? LocalizedError)?.errorDescription ?? "Couldn't upload the files."
            throw error
        }
    }

    /// Saves the room in the account.
    private func post(_ room: BotGroupChat, _ line: String) async throws {
        let client = client
        do { try await Self.within(Self.sending) { try await client.saveGroup(room) } } catch {
            // The answer can get lost on the way back, so the account says whether the words are there.
            let saved = try? await Self.within(Self.looking) { try await client.listGroups() }
            guard saved?.first(where: { $0.id == room.id })?.log.contains(where: { $0.id == line }) == true else {
                throw GroupNotSaid(reason: .offline, errorDescription: "That did not send. Check your connection and try again.")
            }
        }
    }

    private static func within<T: Sendable>(_ limit: Duration, _ work: @escaping @Sendable () async throws -> T) async throws -> T {
        try await withThrowingTaskGroup(of: T.self) { group in
            group.addTask { try await work() }
            group.addTask {
                try await Task.sleep(for: limit)
                throw CancellationError()
            }
            defer { group.cancelAll() }
            guard let first = try await group.next() else { throw CancellationError() }
            return first
        }
    }

    private func answer(_ key: String, _ start: BotGroupChat, _ text: String, _ refs: [AttachmentRef]) async {
        guard let runner = rounds[key]?.runner else { return }
        let store = BotModeStore.shared, account = AuthManager.shared.currentUserId
        let finished = await runner.run(
            room: start,
            userText: text,
            attachments: refs,
            bots: store.bots,
            onSpeaker: { rounds[key]?.speaker = $0 },
            onReply: { updated in
                // Someone else signed in meanwhile: this room is not theirs.
                guard AuthManager.shared.currentUserId == account else { return runner.cancel() }
                rounds[key]?.room = updated
                Task { await store.saveGroup(updated) }
            }
        )
        rounds[key] = nil
        if !finished.problems.isEmpty {
            problems[key] = finished.problems.joined(separator: "\n")
        } else if finished.replies == 0 && !finished.cancelled {
            problems[key] = "Nobody answered. Check that the members' brains are set up."
        }
    }
}

struct GroupMessageRow: View {
    let message: GroupChatMessage
    @ObservedObject private var store = BotModeStore.shared

    var body: some View {
        if message.from == "user" {
            HStack {
                Spacer(minLength: 40)
                Text(message.text)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(Color("AccentPrimary").opacity(0.14))
                    .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            }
        } else {
            HStack(alignment: .top, spacing: 8) {
                if let botId = message.botId, let bot = store.bot(botId) {
                    BotAvatarView(bot: bot, size: 28)
                } else {
                    AgentIdenticonView(seed: message.botId ?? "bot", size: 28)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(message.displayName ?? "Bot")
                        .font(.caption.weight(.semibold))
                        .foregroundColor(Color.lookSecondary)
                    Text(LocalizedStringKey(message.text))
                        .foregroundColor(Color("TextPrimary"))
                        .textSelection(.enabled)
                }
                Spacer(minLength: 20)
            }
        }
    }
}

/// The group stage, phone layout (GroupStage.tsx): the cast on one strip
/// (the one talking lifted), then the room's brief — who spoke last and
/// two suggestions to send. A swipe up docks it into the header pill.
struct GroupStageView: View {
    let group: BotGroupChat
    let speakingBotId: String?
    let onSuggestion: (String) -> Void
    let onDock: () -> Void
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @ReducedMotion private var reduceMotion
    @State private var floating = false

    /// The members' colours, each bot's own (the web palette for the rest).
    private static let palette = ["#a78bfa", "#f472b6", "#fb923c", "#4ade80", "#60a5fa", "#facc15", "#2dd4bf", "#f87171"]

    private func color(_ index: Int, _ botId: String) -> Color {
        Color(hex: colors.hex(for: store.bot(botId)) ?? Self.palette[index % Self.palette.count])
    }

    private var lastLine: (name: String, text: String)? {
        guard let last = group.log.last(where: { $0.from != "user" && !$0.text.trimmingCharacters(in: .whitespaces).isEmpty }) else { return nil }
        let text = last.text.split(whereSeparator: \.isNewline).joined(separator: " ")
        return (last.displayName ?? "A bot", String(text.prefix(140)))
    }

    var body: some View {
        VStack(spacing: 12) {
            cast
            brief
        }
        .padding(.horizontal, 14)
        .padding(.top, 8)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity)
        .background {
            RadialGradient(colors: [color(0, group.members.first?.botId ?? "").opacity(0.16), .clear],
                           center: UnitPoint(x: 0.5, y: 0.24), startRadius: 0, endRadius: 300)
                .allowsHitTesting(false)
        }
        .contentShape(Rectangle())
        .gesture(DragGesture(minimumDistance: 16).onEnded { value in
            if value.translation.height < -40 { onDock() }
        })
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 1.4).repeatForever(autoreverses: true)) { floating = true }
        }
    }

    private var cast: some View {
        HStack(alignment: .bottom, spacing: 0) {
            ForEach(Array(group.members.enumerated()), id: \.element.id) { index, member in
                let speaking = member.botId == speakingBotId
                let size = min(48, (UIScreen.main.bounds.width - 28) / CGFloat(max(1, group.members.count)) - 8)
                VStack(spacing: 4) {
                    Group {
                        if let bot = store.bot(member.botId) {
                            BotAvatarView(bot: bot, size: size, live: speaking)
                        } else {
                            AgentIdenticonView(seed: member.botId, size: size)
                        }
                    }
                    .offset(y: reduceMotion ? 0 : speaking ? (floating ? -12 : -4) : (floating ? -3 : 0))
                    Capsule().fill(color(index, member.botId).opacity(0.35)).frame(width: size * 0.5, height: 3)
                    Text(member.displayName)
                        .font(.system(size: 11, weight: speaking ? .semibold : .regular))
                        .foregroundColor(speaking ? Color("TextPrimary") : Color.lookSecondary)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity)
                .accessibilityElement(children: .combine)
                .accessibilityLabel(speaking ? "\(member.displayName), speaking" : member.displayName)
            }
        }
        .padding(.top, 6)
    }

    private var brief: some View {
        StageCard(label: "# \(group.name)") {
            if let speakingBotId, let name = group.members.first(where: { $0.botId == speakingBotId })?.displayName {
                Text("\(name) is speaking…")
                    .font(.system(size: 13.5))
                    .foregroundColor(Color("TextPrimary"))
            } else if let last = lastLine {
                (Text(last.name).fontWeight(.semibold) + Text(": “\(last.text)”"))
                    .font(.system(size: 13.5))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(3)
            } else {
                Text("Everyone answers, or @mention one of them.")
                    .font(.system(size: 13.5))
                    .foregroundColor(Color.lookSecondary)
            }
            HStack(spacing: 6) {
                ForEach(group.log.isEmpty ? ["Introduce yourselves", "What can this room do?"] : ["Catch me up", "What's next?"], id: \.self) { text in
                    StageChip(title: text) { onSuggestion(text) }
                }
            }
            .disabled(speakingBotId != nil)
        }
    }
}

/// Runs member turns (lib/bots/group-chat-turn-runner.ts, native subset).
@MainActor
final class GroupTurnRunner {
    struct Outcome {
        let replies: Int
        let cancelled: Bool
        /// Why a vendor member didn't answer (needs approval, signed out…).
        var problems: [String] = []
    }

    private static let maxRounds = 3
    private static let maxMessagesPerSend = 10
    private static let maxHistory = 30

    private let chatClient = AgentChatClient()
    private var cancelled = false

    func cancel() { cancelled = true }

    func run(room start: BotGroupChat, userText: String, attachments: [AttachmentRef] = [], bots: [AgentRecord],
             onSpeaker: (String?) -> Void, onReply: (BotGroupChat) -> Void) async -> Outcome {
        var room = start
        var replies = 0
        var responders = Self.responders(for: userText, members: room.members, sinceUser: [])
        var allReplies: [GroupChatMessage] = []
        var problems: [String] = []
        let owner = AuthManager.shared.currentUserId
        // Someone else signed in meanwhile: these words are not for their bots.
        defer { if AuthManager.shared.currentUserId == owner { Self.rememberRound(room: room, userText: userText, replies: allReplies) } }
        // A vendor-bound bot never answers with a native brain.
        let vendorBound = await VendorGroupTurn.vendorBoundMembers(room.members)
        for _ in 0..<Self.maxRounds {
            guard !responders.isEmpty, !cancelled else { break }
            var roundReplies: [GroupChatMessage] = []
            for member in responders {
                guard !cancelled, replies < Self.maxMessagesPerSend else { continue }
                let answer: String?
                if vendorBound.contains(member.botId) {
                    onSpeaker(member.botId)
                    let outcome = await VendorGroupTurn.run(
                        room: room, member: member,
                        prompt: Self.prompt(for: member, in: room, userText: userText)
                            + Self.attachedLine(attachments),
                        isCancelled: { [weak self] in self?.cancelled ?? true }
                    )
                    if let problem = outcome.problem { problems.append(problem) }
                    answer = outcome.text
                } else {
                    guard let bot = bots.first(where: { $0.id == member.botId }) else { continue }
                    onSpeaker(member.botId)
                    answer = await reply(as: member, bot: bot, in: room, userText: userText, attachments: attachments)
                }
                guard let text = answer else { continue }
                let message = GroupChatMessage(id: UUID().uuidString, from: "bot", botId: member.botId,
                                               displayName: member.displayName, text: text,
                                               timestamp: ISO8601DateFormatter().string(from: Date()), threadId: nil)
                room.log.append(message)
                room.updatedAt = message.timestamp
                roundReplies.append(message)
                allReplies.append(message)
                replies += 1
                onReply(room)
            }
            // Only members @mentioned by this round's replies go again.
            let mentioned = Set(roundReplies.flatMap { Self.mentions($0.text) })
            responders = mentioned.isEmpty ? [] : room.members.filter {
                mentioned.contains($0.handle.lowercased()) || mentioned.contains($0.displayName.lowercased())
            }
        }
        onSpeaker(nil)
        return Outcome(replies: replies, cancelled: cancelled, problems: problems)
    }

    /// The member's turn prompt: who's in the room, the recent log, what the
    /// user said (buildMemberHistory). Vendor members get the same transcript.
    static func prompt(for member: GroupChatMember, in room: BotGroupChat, userText: String) -> String {
        let names = room.members.map(\.displayName).joined(separator: ", ")
        let history = room.log.suffix(Self.maxHistory).map { "\($0.displayName ?? "User"): \($0.text)" }.joined(separator: "\n")
        let prompt = [
            "You are \(member.displayName), a member of the group chat \"\(room.name)\".",
            "Other members in this room: \(names).",
            "",
            "Recent conversation:",
            history,
            "",
            "The user said: \(userText)",
            "",
            "Reply briefly as \(member.displayName), or say \"(pass)\" to stay silent.",
            "You may @mention another member to pull them into the next round.",
            "Escalate to @user if a real human judgment is needed.",
        ].joined(separator: "\n")
        return prompt
    }

    /// Vendor-bound members take text only: name the files instead of dropping them silently.
    static func attachedLine(_ attachments: [AttachmentRef]) -> String {
        guard !attachments.isEmpty else { return "" }
        return "\n\nThe user attached: " + attachments.compactMap(\.name).joined(separator: ", ")
    }

    private func reply(as member: GroupChatMember, bot: AgentRecord, in room: BotGroupChat, userText: String,
                       attachments: [AttachmentRef]) async -> String? {
        let prompt = Self.prompt(for: member, in: room, userText: userText)
        let system = ["You are \(member.displayName). You must ALWAYS identify yourself as \(member.displayName).",
                      bot.systemPrompt ?? ""].filter { !$0.isEmpty }.joined(separator: "\n\n")
        var sessionId: String? = nil
        defer {
            if let sessionId {
                Task { try? await APIClient.shared.delete(path: "agent-sessions/\(sessionId)") }
            }
        }
        do {
            let session = try await chatClient.createSession(
                name: member.displayName, originSurface: "chat", sessionMode: "agent",
                agentId: bot.id, agentName: member.displayName, ephemeral: true
            )
            sessionId = session.id
            var text = ""
            for try await event in chatClient.sendMessageStream(sessionId: session.id, text: prompt,
                                                                agentId: bot.id, systemPrompt: system,
                                                                attachments: attachments.isEmpty ? nil : attachments) {
                if cancelled { break }
                if case .textDelta(let delta) = event { text += delta.text }
            }
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            let lowered = trimmed.lowercased()
            if trimmed.isEmpty || ["(pass)", "pass", "pass."].contains(lowered) { return nil }
            return trimmed
        } catch {
            return nil
        }
    }

    // MARK: - Group memory (lib/bots/group-chat-memory.ts)

    /// Each member that took part gets one saved memory of the round (the
    /// room, what you asked, what it said, what others asked it), so its main
    /// chat knows what happened here. Fire and forget.
    static func rememberRound(room: BotGroupChat, userText: String, replies: [GroupChatMessage]) {
        guard !replies.isEmpty else { return }
        for member in room.members {
            guard let line = roundMemory(room: room, member: member, userText: userText, replies: replies) else { continue }
            Task { try? await BotModeClient.shared.addMemory(botId: member.botId, content: line, type: "group-chat", source: "group-chat") }
        }
    }

    static func roundMemory(room: BotGroupChat, member: GroupChatMember, userText: String,
                            replies: [GroupChatMessage], now: Date = Date()) -> String? {
        func clip(_ text: String, _ max: Int) -> String {
            let t = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            return t.count > max ? String(t.prefix(max - 1)) + "…" : t
        }
        func addresses(_ text: String) -> Bool {
            let lower = text.lowercased()
            return lower.contains("@\(member.handle.lowercased())") || lower.contains("@\(member.displayName.lowercased())")
        }
        let own = replies.filter { $0.botId == member.botId }.map(\.text)
        let asks = replies
            .filter { $0.botId != member.botId && addresses($0.text) }
            .map { "\($0.displayName ?? "A member") asked you: \"\(clip($0.text, 220))\"" }
        guard !own.isEmpty || !asks.isEmpty else { return nil }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US")
        formatter.dateFormat = "MMM d, h:mm a"
        return ([
            "Group chat \"#\(room.name)\" (\(formatter.string(from: now))).",
            "Your user said: \"\(clip(userText, 220))\"",
            own.isEmpty ? "" : "You said: \"\(clip(own.joined(separator: " "), 260))\"",
        ] + asks).filter { !$0.isEmpty }.joined(separator: " ")
    }

    static func mentions(_ text: String) -> [String] {
        text.split(whereSeparator: { $0.isWhitespace }).compactMap { word in
            guard word.hasPrefix("@") else { return nil }
            let name = word.dropFirst().prefix { $0.isLetter || $0.isNumber || $0 == "_" || $0 == "-" }
            return name.isEmpty ? nil : name.lowercased()
        }
    }

    static func responders(for userText: String, members: [GroupChatMember], sinceUser: [String]) -> [GroupChatMember] {
        let named = Set(mentions(userText))
        if named.isEmpty || named.contains("everyone") || named.contains("all") { return members }
        let picked = members.filter {
            named.contains($0.handle.lowercased()) || named.contains($0.displayName.lowercased())
                || named.contains($0.botId.lowercased())
        }
        return picked.isEmpty ? members : picked
    }
}

/// Which bots run on another vendor, with the vendor's name for the label.
enum GroupVendorLabels {
    @MainActor
    static func load(_ botIds: [String]) async -> [String: String] {
        var out: [String: String] = [:]
        for id in botIds {
            guard let binding = await VendorGroupTurn.binding(for: id), binding.isVendor else { continue }
            out[id] = binding.externalAgentName ?? binding.vendor.map(pretty) ?? "another service"
        }
        return out
    }

    private static func pretty(_ vendor: String) -> String {
        vendor.split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
    }
}

/// Add bots to a room (web useVendorPhoneThreads addToGroup): any bot not
/// in it yet, Connected bots included; a Connected bot joins as `source: "vendor"`
/// and answers through its own connection. Rooms hold up to 6 members.
struct AddGroupMembersSheet: View {
    let group: BotGroupChat

    @ObservedObject private var store = BotModeStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var selected: Set<String> = []
    @State private var vendors: [String: String] = [:]
    @State private var isSaving = false

    private var candidates: [AgentRecord] {
        let inRoom = Set(group.members.map(\.botId))
        return store.bots.filter { !inRoom.contains($0.id) }
    }

    private var room: Int { max(0, 6 - group.members.count) }

    var body: some View {
        NavigationStack {
            List {
                if candidates.isEmpty {
                    Text("Every bot is already in this room.")
                        .font(.footnote)
                        .foregroundColor(Color.lookSecondary)
                } else if room == 0 {
                    Text("This room is full (6 members).")
                        .font(.footnote)
                        .foregroundColor(Color.lookSecondary)
                } else {
                    Section {
                        ForEach(candidates) { bot in
                            Button {
                                if selected.contains(bot.id) { selected.remove(bot.id) }
                                else if selected.count < room { selected.insert(bot.id) }
                            } label: {
                                HStack(spacing: 10) {
                                    BotAvatarView(bot: bot, size: 30)
                                    VStack(alignment: .leading, spacing: 1) {
                                        BotNameText(bot.botDisplayName, size: 17)
                                        if let vendor = vendors[bot.id] {
                                            Text("Runs on \(vendor)")
                                                .font(.caption)
                                                .foregroundColor(Color.lookSecondary)
                                        }
                                    }
                                    Spacer()
                                    if selected.contains(bot.id) {
                                        Image(systemName: "checkmark.circle.fill").foregroundColor(Color("AccentPrimary"))
                                    }
                                }
                            }
                        }
                    } footer: {
                        Text("Up to \(room) more.")
                    }
                }
            }
            .navigationTitle("Add members")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(isSaving ? "Adding…" : "Add") { add() }
                        .disabled(selected.isEmpty || isSaving)
                }
            }
            .task { vendors = await GroupVendorLabels.load(candidates.map(\.id)) }
        }
    }

    private func add() {
        isSaving = true
        var updated = group
        for bot in candidates where selected.contains(bot.id) {
            updated.members.append(GroupChatMember(
                botId: bot.id, displayName: bot.botDisplayName,
                handle: BotModeStore.slugify(bot.botDisplayName),
                source: vendors[bot.id] != nil ? "vendor" : "native", providerId: nil
            ))
        }
        updated.updatedAt = ISO8601DateFormatter().string(from: Date())
        let next = updated
        Task {
            defer { isSaving = false }
            await store.saveGroup(next)
            dismiss()
        }
    }
}
