import SwiftUI

/// The Bots home on a phone (allternit-ai src/views/bots/BotLaunchpadView.tsx
/// as the phone shell lays it out), kept calm on purpose (Eoj, 2026-10-29):
/// a session overview (the main bot big on top, bots grouped, one row each;
/// I25 option E) and the launch composer resting at the bottom ("To: A:// · new
/// project", or one bot picked with its @). Threads open from the header;
/// projects and group chats live in the Bots rail; team templates are in
/// the New bot sheet and the rail's ⋯ → Marketplace.
struct BotLaunchpadView: View {
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var status = BotStatusStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @ObservedObject private var library = ProjectsLibraryStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    /// Filters the roster; set by the Bots header's search pill.
    var searchQuery: String = ""

    /// Which group headers are folded.
    @State private var collapsedGroups: Set<String> = []
    /// The bot in To: (nil = the main bot plans it as a new project).
    @State private var selectedBotId: String?
    @State private var draft = ""
    @State private var busy = false
    @State private var hint: String?
    @State private var isNewBotPresented = false
    @State private var isTemplatesPresented = false
    @State private var templateError: String?
    /// An account bot's page (no computer): what it is and that it runs once one connects.
    @State private var accountDetail: AccountProject?
    // Arrivals (I13): a picked bot rises into place.
    @Namespace private var arrivalSpace
    @State private var arrivingBotId: String?
    @State private var arrivalToken = UUID()

    private var bots: [AgentRecord] { store.bots }
    private var mainBot: AgentRecord? { bots.first(where: \.isMainBot) }
    private var mainBotName: String { mainBot?.botDisplayName ?? "Gizzi" }
    private var selectedBot: AgentRecord? { selectedBotId.flatMap { id in bots.first { $0.id == id } } }

    var body: some View {
        ScrollView {
            overview
            .padding(.horizontal, 14)
            .padding(.top, 8)
            .padding(.bottom, 24)
            .keyboardTapOffPage()
        }
        .scrollDismissesKeyboard(.interactively)
        // One bot in To: the top of the page wears its colour (BotColorWash),
        // and so do the header and the Bots rail.
        .background { BotWashedBackground(color: .some(colors.hex(for: selectedBot))).ignoresSafeArea() }
        .claimsBotTint(selectedBotId)
        .overlay {
            if let id = arrivingBotId, let bot = bots.first(where: { $0.id == id }) {
                BotArrivalOverlay(bot: bot, hex: colors.hex(for: bot), namespace: arrivalSpace)
                    .id(arrivalToken)
            }
        }
        .onChange(of: selectedBotId) { _, id in startBotArrival(id) }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
            // "Can't reach your computer" is a small chip above the composer.
            // ✕ and a tap off fold it into the dot on the composer's +, as on Home (item 57).
            ComputerChipSlot().padding(.horizontal, 14)
            BotLaunchComposer(
                draft: $draft,
                selectedBot: selectedBot,
                selectedStatus: selectedBot.map { statusOf($0) },
                mainBot: mainBot,
                mainBotName: mainBotName,
                ownBots: ownBots,
                accountBots: library.accountBots,
                busy: busy,
                hint: hint,
                onPick: { selectedBotId = $0; hint = nil },
                onAddBot: { isNewBotPresented = true },
                onSend: send
            )
            }
        }
        .refreshable { await refresh() }
        .task {
            await refresh()
            // The web refreshes threads + projects every 20 s while the hub is up.
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                if library.noComputer { continue }
                await store.refreshThreads()
                await store.refreshProjects()
            }
        }
        .sheet(isPresented: $isNewBotPresented) {
            NewBotSheet(onBrowseTemplates: { isTemplatesPresented = true }) { outcome in
                // A new bot opens straight into its first thread (useCreateBotSubmit).
                Task {
                    await refresh()
                    if let botId = outcome.botIds.first {
                        store.pendingOpenBotId = botId
                    } else if let id = BotFormModel.lastSavedAccountBotId {
                        // No computer: the bot was saved to the account; show its page
                        // once the form sheet is gone.
                        BotFormModel.lastSavedAccountBotId = nil
                        try? await Task.sleep(nanoseconds: 450_000_000)
                        accountDetail = library.accountBots.first { $0.id == id }
                    }
                }
            }
        }
        .sheet(isPresented: $isTemplatesPresented) {
            AgentTemplateSheet(onConfirm: createFromTemplate)
        }
        .sheet(item: $accountDetail) { AccountBotPage(bot: $0) }
        .alert("Couldn't create the bot", isPresented: Binding(
            get: { templateError != nil }, set: { if !$0 { templateError = nil } }
        )) {
            Button("OK", role: .cancel) { templateError = nil }
        } message: { Text(templateError ?? "") }
    }

    // MARK: - Session overview (I25, option E)

    private struct SessionGroup: Identifiable {
        let id: String
        let title: String
        let bots: [AgentRecord]
    }

    /// Latest thread of a bot (what its row's last line comes from).
    private func latestThread(_ bot: AgentRecord) -> BotThread? {
        store.threads(for: bot.id).max { $0.lastActivityAt < $1.lastActivityAt }
    }

    private func matches(_ bot: AgentRecord) -> Bool {
        let needle = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return needle.isEmpty || bot.botDisplayName.lowercased().contains(needle)
    }

    /// The user's groups, else projects, then Unassigned. A bot sits in the first group that has it.
    private var sessionGroups: [SessionGroup] {
        let others = bots.filter { !$0.isMainBot && matches($0) }
        func recent(_ list: [AgentRecord]) -> [AgentRecord] {
            list.sorted { (latestThread($0)?.lastActivityAt ?? "") > (latestThread($1)?.lastActivityAt ?? "") }
        }
        var placed = Set<String>()
        var out: [SessionGroup] = []
        if !store.groups.isEmpty {
            for group in store.groups.sorted(by: { $0.name.lowercased() < $1.name.lowercased() }) {
                let ids = Set(group.members.map(\.botId))
                let members = others.filter { ids.contains($0.id) && !placed.contains($0.id) }
                placed.formUnion(members.map(\.id))
                if !members.isEmpty { out.append(SessionGroup(id: "group-\(group.id)", title: group.name, bots: recent(members))) }
            }
        } else {
            for project in store.projects {
                let ids = Set(store.threads.filter { $0.projectId == project.id }.map(\.botId))
                let members = others.filter { ids.contains($0.id) && !placed.contains($0.id) }
                placed.formUnion(members.map(\.id))
                if !members.isEmpty { out.append(SessionGroup(id: "project-\(project.id)", title: project.title, bots: recent(members))) }
            }
        }
        out.append(SessionGroup(id: "unassigned", title: "Unassigned", bots: recent(others.filter { !placed.contains($0.id) })))
        return out
    }

    private var searching: Bool { !searchQuery.trimmingCharacters(in: .whitespaces).isEmpty }

    /// Option E always renders: the main bot big on top, then the grouped
    /// session rows. No sessions: one calm row and the templates as a section.
    @ViewBuilder
    private var overview: some View {
        let groups = sessionGroups.filter { !$0.bots.isEmpty }
        let hasSessions = !groups.isEmpty || !library.accountBots.isEmpty
        VStack(alignment: .leading, spacing: 18) {
            if let main = mainBot {
                if matches(main) { mainBotHeader(main) }
            } else if !searching || "gizzi".contains(searchQuery.trimmingCharacters(in: .whitespaces).lowercased()) {
                defaultMainBotHeader
            }
            ForEach(groups) { group in groupSection(group) }
            accountRows
            if !hasSessions {
                if searching {
                    emptyRow("No bots match \u{201C}\(searchQuery.trimmingCharacters(in: .whitespaces))\u{201D}")
                } else {
                    emptyRow(hub.isLoading ? "Loading your bots\u{2026}" : "No bot sessions yet")
                    if !hub.isLoading { templatesSection }
                }
            }
            newBotRow
        }
    }

    private func emptyRow(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 15))
            .foregroundColor(Color("TextTertiary"))
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(minHeight: 52, alignment: .leading)
            .padding(.horizontal, 2)
    }

    /// No main bot record yet (no computer, or no bots): the default Gizzi identity.
    private var defaultMainBotHeader: some View {
        VStack(spacing: 6) {
            Image("GizziMascot")
                .resizable()
                .scaledToFit()
                .frame(width: 64, height: 64)
                .accessibilityHidden(true)
            Text("Gizzi")
                .font(.system(size: 17, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            Text("Your main bot")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Gizzi, your main bot")
    }

    /// "Start from a template": a section under the rows, not the whole page.
    private var templatesSection: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("Start from a template")
                .font(.system(size: 13))
                .foregroundColor(Color("TextTertiary"))
                .frame(minHeight: 36, alignment: .leading)
            if hub.templates.isEmpty {
                // Offline or still loading: the templates the app ships.
                ForEach(MeetBotCatalog.shared.templates.prefix(3)) { template in
                    templateRow(name: template.name, detail: template.tagline) {
                        if library.noComputer {
                            saveToAccount(name: template.name, brief: template.tagline)
                        } else {
                            createFromBundled(template)
                        }
                    }
                }
            } else {
                ForEach(hub.templates.prefix(3)) { template in
                    templateRow(name: template.name, detail: template.description) {
                        if library.noComputer {
                            saveToAccount(name: template.name, brief: template.description)
                        } else {
                            createFromTemplate(template)
                        }
                    }
                }
            }
        }
        .task { hub.fetchTemplatesIfNeeded() }
    }

    private func mainBotHeader(_ bot: AgentRecord) -> some View {
        let st = statusOf(bot)
        let line = latestThread(bot).map { $0.statusLine ?? $0.displayTitle } ?? bot.botTagline
        return Button { navigator.open(.chat(botId: bot.id, sessionId: nil)) } label: {
            VStack(spacing: 6) {
                BotAvatarView(bot: bot, size: 64)
                    .overlay(alignment: .bottomTrailing) {
                        Circle().fill(st == .idle ? Color("TextTertiary") : st.tone)
                            .frame(width: 14, height: 14)
                            .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
                    }
                BotNameText(bot.botDisplayName, size: 17)
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text(line)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Open \(bot.botDisplayName), \(st.word)")
    }

    private func groupSection(_ group: SessionGroup) -> some View {
        let collapsed = collapsedGroups.contains(group.id)
        return VStack(alignment: .leading, spacing: 2) {
            Button {
                Haptics.selection()
                withAnimation(.easeOut(duration: 0.2)) {
                    if collapsed { collapsedGroups.remove(group.id) } else { collapsedGroups.insert(group.id) }
                }
            } label: {
                HStack(spacing: 4) {
                    Text(group.title)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .rotationEffect(.degrees(collapsed ? -90 : 0))
                    Spacer()
                }
                .font(.system(size: 13))
                .foregroundColor(Color("TextTertiary"))
                .frame(minHeight: 36)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(group.title), \(collapsed ? "collapsed" : "expanded")")
            if !collapsed { ForEach(group.bots) { sessionRow($0) } }
        }
    }

    /// Small badge naming how the bot runs (its harness), else Allternit.
    private func runtimeTag(_ bot: AgentRecord) -> String {
        let mode = bot.harness?.mode ?? ""
        return mode.isEmpty ? "Allternit" : mode.prefix(1).uppercased() + String(mode.dropFirst())
    }

    private func sessionRow(_ bot: AgentRecord) -> some View {
        let latest = latestThread(bot)
        let st = statusOf(bot)
        let line = latest.map { $0.statusLine ?? $0.displayTitle } ?? bot.botTagline
        return HStack(spacing: 12) {
            // The face opens the bot's page (its detail); the rest of the row opens its chat.
            Button { navigator.open(.page(bot.id)) } label: { BotAvatarView(bot: bot, size: 44) }
                .buttonStyle(.plain)
                .accessibilityLabel("\(bot.botDisplayName) bot page")
            Button { navigator.open(.chat(botId: bot.id, sessionId: nil)) } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        BotNameText(bot.botDisplayName, size: 16)
                            .font(.system(size: 16, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Text(runtimeTag(bot))
                            .font(.system(size: 11))
                            .foregroundColor(Color("TextTertiary"))
                            .lineLimit(1)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1)
                            .background(Capsule().fill(Color("FillNeutral")))
                    }
                    Text(line)
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                }
                Spacer(minLength: 6)
                VStack(alignment: .trailing, spacing: 6) {
                    Text(latest.map { BotTime.short($0.lastActivityAt) } ?? "")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                    Circle().fill(Color("AccentPrimary"))
                        .frame(width: 8, height: 8)
                        .opacity(st == .waiting ? 1 : 0)
                        .accessibilityHidden(true)
                }
            }
            .frame(minHeight: 60)
            .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(bot.botDisplayName), \(runtimeTag(bot)), \(st.word)")
            .accessibilityValue(st == .waiting ? "Unread" : "")
        }
    }

    /// Bots saved to the account while no computer is connected.
    private var accountRows: some View {
        ForEach(library.accountBots) { bot in
            Button {
                Haptics.light()
                accountDetail = bot
            } label: {
                HStack(spacing: 12) {
                    Text(String(bot.title.prefix(1)).uppercased())
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 44, height: 44)
                        .background(Circle().fill(Color("FillNeutral")))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(bot.title).font(.system(size: 16, weight: .medium))
                            .foregroundColor(Color("TextPrimary")).lineLimit(1)
                        Text(ProjectsLibraryStore.accountCountLine(bot)).font(.system(size: 14))
                            .foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                    Spacer()
                }
                .frame(minHeight: 60)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(bot.title), runs when a computer connects")
        }
    }

    /// The one New bot entry: the last row of the list.
    private var newBotRow: some View {
        Button { isNewBotPresented = true } label: {
            HStack(spacing: 12) {
                Image(systemName: "plus")
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(width: 44, height: 44)
                    .overlay(Circle().stroke(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                Text("New bot")
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextSecondary"))
                Spacer()
            }
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("New bot")
    }

    private func templateRow(name: String, detail: String?, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: "square.stack.3d.up")
                    .frame(width: 44, height: 44)
                    .background(Circle().fill(Color("FillNeutral")))
                    .foregroundColor(Color("TextSecondary"))
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).font(.system(size: 16, weight: .medium))
                        .foregroundColor(Color("TextPrimary")).lineLimit(1)
                    if let d = detail, !d.isEmpty {
                        Text(d).font(.system(size: 14)).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                }
                Spacer()
            }
            .frame(minHeight: 60)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func createFromBundled(_ template: MeetBotTemplate) {
        Task {
            do {
                let id = try await MeetTemplateCreate.create(template, makeMain: false)
                hub.fetchAgentsIfNeeded(force: true)
                await refresh()
                store.pendingOpenBotId = id
            } catch {
                templateError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    /// No computer: a template row saves an account bot (`/agents` answers 428)
    /// and shows its page. It runs once a computer connects.
    private func saveToAccount(name: String, brief: String?) {
        Task {
            do {
                let saved = try await library.createAccountProject(kind: .bot, title: name, description: nil, brief: brief)
                accountDetail = saved
            } catch {
                templateError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    // MARK: - Actions

    private var ownBots: [AgentRecord] {
        bots.sorted { a, b in a.isMainBot && !b.isMainBot }
    }

    private func statusOf(_ bot: AgentRecord) -> RosterStatus {
        if store.waitingCount(for: bot.id) > 0 || status.needsAttention(for: bot.id) { return .waiting }
        if store.workingCount(for: bot.id) > 0 || status.isWorking(for: bot.id) { return .working }
        return .idle
    }

    /// A bot was picked: wash in its colour, rise it out of a blur, settle it.
    private func startBotArrival(_ id: String?) {
        guard let id else { arrivingBotId = nil; return }
        arrivalToken = UUID()
        arrivingBotId = id
        let token = arrivalToken
        Task { @MainActor in
            await ModeIntroGate.shared.waitUntilClear()
            try? await Task.sleep(nanoseconds: 2_300_000_000)
            if arrivalToken == token { withAnimation(PolishTokens.arrivalBig) { arrivingBotId = nil } }
        }
    }

    private func toggleTo(_ bot: AgentRecord) {
        hint = nil
        selectedBotId = (selectedBotId == bot.id || bot.isMainBot) ? nil : bot.id
    }

    private func refresh() async {
        await store.refreshAll()
        // Bots saved to the account (no computer needed) + the no-computer state.
        await ProjectsLibraryStore.shared.load()
    }

    private func createFromTemplate(_ template: AgentTemplate) {
        Task {
            do {
                let agent = try await hub.createFromTemplate(templateId: template.id)
                hub.fetchAgentsIfNeeded(force: true)
                await refresh()
                // A new bot opens straight into its chat, like New bot does.
                store.pendingOpenBotId = agent.id
            } catch {
                templateError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    /// Send: one bot in To: starts a thread with it; otherwise the main bot
    /// takes it as a new project and plans the threads (startProjectWithAl).
    private func send() {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !busy else { return }
        hint = nil
        busy = true
        let bot = selectedBot
        let name = mainBotName
        Task {
            defer { busy = false }
            if let bot {
                do {
                    let sessionId = try await store.newThreadSession(for: bot, title: Self.projectTitle(from: text))
                    try await BotModeClient.shared.sendUserMessage(sessionId: sessionId, text: text)
                    draft = ""
                    navigator.open(.chat(botId: bot.id, sessionId: sessionId))
                    await store.refreshThreads()
                } catch {
                    hint = "\(bot.botDisplayName) couldn't start that. Try again."
                }
                return
            }
            do {
                guard case .botProject(let projectId) = try await library.createProject(
                    kind: .bot, title: Self.projectTitle(from: text), description: nil
                ) else { throw URLError(.cannotParseResponse) }
                try await BotModeClient.shared.sendToCoordinator(projectId: projectId, text: text)
                draft = ""
                await store.refreshProjects()
                if let project = store.projects.first(where: { $0.id == projectId }) {
                    navigator.open(.project(project))
                }
            } catch {
                hint = "\(name) couldn't start that project. Try again."
            }
        }
    }

    /// web coordinator.ts `projectTitleFrom`: first line, ≤ 60 characters.
    static func projectTitle(from text: String) -> String {
        let line = (text.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: "\n").first.map(String.init) ?? "")
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if line.count > 60 { return String(line.prefix(57)).trimmingCharacters(in: .whitespaces) + "…" }
        return line.isEmpty ? "New project" : line
    }
}

// MARK: - Roster pieces

typealias RosterLayout = OverviewLayout

/// Working · Needs you · Talking · Idle (roster-status.ts).
enum RosterStatus: Equatable {
    case waiting, talking, working, idle

    var word: String {
        switch self {
        case .waiting: return "Needs you"
        case .talking: return "Talking"
        case .working: return "Working"
        case .idle: return "Idle"
        }
    }

    /// The Bots home's neutral ink: Working wears the text colour, not an accent.
    var tone: Color {
        switch self {
        case .waiting: return Theme.statusWarning
        case .talking: return Theme.statusSuccess
        case .working: return Color("TextPrimary")
        case .idle: return Color("TextTertiary")
        }
    }
}

enum RosterRank { case main, pinned, rest, group }

enum RosterEntry: Identifiable {
    case bot(AgentRecord, rank: RosterRank, status: RosterStatus)
    case group(BotGroupChat, status: RosterStatus)

    var id: String {
        switch self {
        case .bot(let bot, _, _): return "bot:\(bot.id)"
        case .group(let group, _): return "group:\(group.id)"
        }
    }

    var name: String {
        switch self {
        case .bot(let bot, _, _): return bot.botDisplayName
        case .group(let group, _): return group.name
        }
    }

    var status: RosterStatus {
        switch self {
        case .bot(_, _, let status), .group(_, let status): return status
        }
    }

    var rank: RosterRank {
        switch self {
        case .bot(_, let rank, _): return rank
        case .group: return .group
        }
    }

    var bot: AgentRecord? {
        if case .bot(let bot, _, _) = self { return bot }
        return nil
    }

    var botId: String? { bot?.id }
}

struct RosterStatusWord: View {
    let status: RosterStatus
    var size: CGFloat = 11

    var body: some View {
        Text(status.word)
            .font(.system(size: size, weight: status == .idle ? .regular : .medium))
            .foregroundColor(status.tone)
            .lineLimit(1)
    }
}

/// A face in the roster: the bot's avatar (or a group's stacked members)
/// with Working's quiet ring, Needs you's amber dot and the pinned star.
struct RosterFace: View {
    let entry: RosterEntry
    let size: CGFloat

    var body: some View {
        ZStack {
            switch entry {
            case .bot(let bot, _, _):
                // Every bot sits in the same round tile, whatever its art
                // (orb, sprite, portrait, Gizzi), so the row reads even. All art is
                // trimmed and fitted alike, so one size keeps every face inside the circle.
                ZStack {
                    Circle().fill(Color("BgSecondary"))
                    BotAvatarView(bot: bot, size: size * 0.84, live: false)
                }
                .frame(width: size, height: size)
                .clipShape(Circle())
                .overlay(Circle().stroke(Color("BorderSubtle"), lineWidth: 1))
            case .group(let group, _):
                GroupAvatarStack(members: group.members, size: size * (group.members.count == 1 ? 0.86 : 0.68))
                    .frame(height: size)
            }
        }
        .overlay {
            if entry.status == .working {
                Group {
                    if entry.bot != nil {
                        Circle().stroke(Color("TextPrimary").opacity(0.75), lineWidth: 2)
                    } else {
                        RoundedRectangle(cornerRadius: 12).stroke(Color("TextPrimary").opacity(0.75), lineWidth: 2)
                    }
                }
                .padding(-3)
            }
        }
        .overlay(alignment: .topTrailing) {
            if entry.status == .waiting {
                Circle().fill(Theme.statusWarning)
                    .frame(width: 12, height: 12)
                    .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
                    .offset(x: 2, y: -2)
            }
        }
        .overlay(alignment: .topLeading) {
            if entry.rank == .pinned {
                Image(systemName: "star.fill")
                    .font(.system(size: 8))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 16, height: 16)
                    .background(Circle().fill(Color("BgPanel")))
                    .overlay(Circle().stroke(Color("BorderSubtle")))
                    .offset(x: -2, y: -2)
            }
        }
    }
}

/// The small @ that puts a bot in To:.
struct AtButton: View {
    let selected: Bool
    let name: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "at")
                .font(.system(size: 11, weight: .bold))
                .foregroundColor(selected ? Color("BgPrimary") : Color("TextTertiary"))
                .frame(width: 20, height: 20)
                .background(Circle().fill(selected ? Color("TextPrimary") : .clear))
                .frame(width: 32, height: 32)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(width: 20, height: 20)
        .accessibilityLabel(selected ? "Stop sending to \(name)" : "Send to \(name)")
    }
}

// MARK: - Launch composer

/// The launch composer resting at the bottom of the Bots home: the composer
/// card, whose mode orb row carries "To:" (who gets it, with the caret menu).
struct BotLaunchComposer: View {
    @Binding var draft: String
    let selectedBot: AgentRecord?
    let selectedStatus: RosterStatus?
    let mainBot: AgentRecord?
    let mainBotName: String
    let ownBots: [AgentRecord]
    /// Bots saved to the account with no computer yet: listed in To:, not pickable.
    var accountBots: [AccountProject] = []
    let busy: Bool
    let hint: String?
    let onPick: (String?) -> Void
    let onAddBot: () -> Void
    let onSend: () -> Void

    @StateObject private var dictation = DictationController()
    @StateObject private var attachments = AttachmentStore()
    @ObservedObject private var colors = BotColorStore.shared
    @State private var isDictating = false
    @State private var dictationBase = ""

    private var placeholder: String {
        selectedBot.map { "Ask \($0.botDisplayName) to…" }
            ?? "e.g. Get the pricing page ready for Monday and check we still beat Lambda on H100s…"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            card
            if let hint {
                Text(hint)
                    .font(.system(size: 12.5))
                    .foregroundColor(Theme.statusWarning)
                    .accessibilityAddTraits(.updatesFrequently)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 6)
        .padding(.bottom, 8)
        .background(
            // The blurred band the orb row (with the "To:" chip) rides in; content scrolls behind it.
            // web: inset -34px above the To: row, 96% page colour, 14px blur,
            // fading in over the first 22px.
            Rectangle().fill(.ultraThinMaterial)
                .overlay(Color("BgPrimary").opacity(0.96))
                .mask(VStack(spacing: 0) {
                    LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom).frame(height: 22)
                    Rectangle()
                })
                .padding(.top, -34)
                .ignoresSafeArea(edges: .bottom)
        )
        .onChange(of: dictation.transcript) { _, transcript in
            guard isDictating else { return }
            draft = dictationBase + transcript
        }
        .onChange(of: dictation.isRecording) { _, recording in
            guard !recording, isDictating else { return }
            draft = dictationBase + dictation.transcript
            isDictating = false
        }
    }

    private var toRow: some View {
        HStack(spacing: 8) {
            Text("To:").fixedSize()
            if let bot = selectedBot {
                Button { onPick(nil) } label: {
                    HStack(spacing: 4) {
                        BotAvatarView(bot: bot, size: 18)
                        BotNameText(bot.botDisplayName, size: 12.5, ink: "TextSecondary").foregroundColor(Color("TextSecondary")).lineLimit(1)
                        if let selectedStatus {
                            Text("· \(selectedStatus.word)")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundColor(selectedStatus.tone)
                        }
                        Text("×").foregroundColor(Color("TextSecondary")).fixedSize()
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Sending to \(bot.botDisplayName). Switch to \(mainBotName) as a new project")
            } else {
                BotNameText("\(mainBotName) · new project", size: 12.5, ink: "TextSecondary")
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
            }
            Menu {
                Button { onPick(nil) } label: {
                    checkLabel("\(mainBotName) · new project", on: selectedBot == nil)
                }
                if !ownBots.isEmpty {
                    Section("Send it to one bot") {
                        ForEach(ownBots) { bot in
                            Button { onPick(bot.isMainBot ? nil : bot.id) } label: {
                                checkLabel(bot.botDisplayName, on: selectedBot?.id == bot.id)
                            }
                        }
                    }
                }
                if !accountBots.isEmpty {
                    Section("Run when a computer connects") {
                        ForEach(accountBots) { bot in
                            Button {} label: { Text(bot.title) }.disabled(true)
                        }
                    }
                }
                Section {
                    Button(action: onAddBot) { Label("New bot…", systemImage: "plus") }
                }
            } label: {
                Image(systemName: "chevron.down")
                    .font(.system(size: 11))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 4)
                    .padding(.vertical, 3)
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color("BorderStrong")))
            }
            .accessibilityLabel("Choose who to send to")
        }
        .font(.system(size: 12.5))
        .foregroundColor(Color("TextTertiary"))
        .padding(.leading, 6)
    }

    @ViewBuilder
    private func checkLabel(_ title: String, on: Bool) -> some View {
        if on { Label(title, systemImage: "checkmark") } else { Text(title) }
    }

    /// The same composer as Home (web BotLaunchpadView mounts ChatComposer):
    /// + · model · voice/send, with the Agent mode / Plugins / Artifacts deck.
    private var card: some View {
        ComposerView(
            inputText: $draft,
            attachmentStore: attachments,
            isStreaming: false,
            isSendDisabled: busy,
            hasActiveSession: false,
            playGamesAnytime: true,
            deck: .full,
            onSend: { _ in attachments.clear(); onSend() },
            onStop: {},
            onVoiceMode: toggleDictation,
            placeholderOverride: placeholder,
            accentBorder: colors.hex(for: selectedBot).map { Color(hex: $0).opacity(0.6) },
            orbRowTrailing: AnyView(toRow),
            showsPermission: false,
            showsComputerChip: false   // the one chip sits above the composer (ComputerChipSlot)
        )
    }

    private func toggleDictation() {
        if isDictating {
            dictation.stop()
            return
        }
        var base = draft
        if !base.isEmpty, !base.hasSuffix(" ") { base += " " }
        dictationBase = base
        isDictating = true
        Task { await dictation.start() }
    }
}

extension AgentRecord {
    /// web `botProfile.chiefOfStaff === true` (the main bot). The typed
    /// profile drops unknown keys, so read the raw bot profile in config.
    var isMainBot: Bool {
        if case .object(let profile)? = config?["botProfile"], case .bool(true)? = profile["chiefOfStaff"] { return true }
        if case .object(let profile)? = config?["bot_profile"], case .bool(true)? = profile["chiefOfStaff"] { return true }
        return false
    }
}

// MARK: - Account bot page

/// The page of a bot saved to the account (no computer yet): its face,
/// name, brief and the one way forward, Connect. Account bots have no
/// threads, brain or tools until a computer adopts them (account_sync), so
/// this is the whole detail; once adopted it opens as a full bot page.
struct AccountBotPage: View {
    let bot: AccountProject

    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var library = ProjectsLibraryStore.shared

    private var brief: String {
        (bot.brief ?? bot.description ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    VStack(spacing: 6) {
                        Text(String(bot.title.prefix(1)).uppercased())
                            .font(.system(size: 26, weight: .semibold))
                            .foregroundColor(Color("TextSecondary"))
                            .frame(width: 64, height: 64)
                            .background(Circle().fill(Color("FillNeutral")))
                            .accessibilityHidden(true)
                        Text(bot.title)
                            .font(.system(size: 17, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                            .multilineTextAlignment(.center)
                        Text(ProjectsLibraryStore.accountCountLine(bot))
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                    }
                    .frame(maxWidth: .infinity)
                    .accessibilityElement(children: .combine)

                    VStack(alignment: .leading, spacing: 6) {
                        Text("What it does")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextTertiary"))
                        Text(brief.isEmpty ? "No brief yet. Add one in its settings once a computer runs it." : brief)
                            .font(.system(size: 15))
                            .foregroundColor(Color(brief.isEmpty ? "TextTertiary" : "TextPrimary"))
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    if library.noComputer {
                        NeedsComputerLine(text: "Bots run when a computer connects", style: .card)
                    } else {
                        Text("Your computer is picking this bot up. It shows in your bots in a moment.")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .padding(.bottom, 24)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    GlassCircleButton(systemImage: "xmark", label: "Close", size: 34) { dismiss() }
                }
            }
        }
        .presentationDetents([.medium, .large])
    }
}
