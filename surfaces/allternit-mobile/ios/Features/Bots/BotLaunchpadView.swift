import SwiftUI

/// The Bots home on a phone (allternit-ai src/views/bots/BotLaunchpadView.tsx
/// as the phone shell lays it out), kept calm on purpose (Eoj, 2026-10-29):
/// a session overview (the main bot big on top, up to three promoted bots
/// under it, bots grouped, one row each; I25 option E) and the launch
/// composer resting at the bottom ("To: A:// · new project", or one bot picked
/// with its @). Threads open from the header; projects and group chats live in
/// the Bots rail. The template gallery (Bot templates · Marketplace ·
/// Routines, web BotsHomeGallery) opens from the deck's Templates chip or as
/// soon as the person types.
struct BotLaunchpadView: View {
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var status = BotStatusStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @ObservedObject private var library = ProjectsLibraryStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Filters the roster; set by the Bots header's search pill.
    var searchQuery: String = ""

    /// Which group headers are folded.
    @State private var collapsedGroups: Set<String> = []
    /// The bot in To: (nil = the main bot plans it as a new project).
    @State private var selectedBotId: String?
    @State private var draft = ""
    @State private var busy = false
    /// Holds the thread being created for a "To: <runtime>" send until it opens.
    @State private var runtimeThread: ChatViewModel?
    @State private var hint: String?
    @State private var isNewBotPresented = false
    @State private var isTemplatesPresented = false
    @State private var isVendorPresented = false
    @State private var templateError: String?
    /// An account bot's page (no computer): what it is and that it runs once one connects.
    @State private var accountDetail: AccountProject?
    // Arrivals (I13): a picked bot rises into place.
    @Namespace private var arrivalSpace
    @State private var arrivingBotId: String?
    @State private var arrivalToken = UUID()
    /// No main-bot record yet: the Gizzi placeholder opens its setup (PrimaryBotSetupDialog).
    @State private var isMainSetupPresented = false
    /// The promoted slot (or the Promote slot) a dragged bot hovers over.
    @State private var dropTargetId: String?
    /// Gallery picks: a bot template to confirm, a team template's page.
    @State private var pendingBotTemplate: GalleryBotTemplate?
    @State private var teamDetail: MeetTeamTemplate?
    @State private var startedTeam: String?
    /// Enabled routines for the gallery's Routines tab (bot-routine.service).
    @State private var routines: [AutomationRoutine] = []

    private var bots: [AgentRecord] { store.bots }
    private var promoted: [AgentRecord] { searching ? [] : store.promotedBots }
    private var promotedIds: Set<String> { Set(promoted.map(\.id)) }
    /// Bots that could be promoted: not the main bot, not already promoted.
    private var promoteCandidates: [AgentRecord] {
        bots.filter { !$0.isMainBot && !promotedIds.contains($0.id) }
    }
    private var mainBot: AgentRecord? { bots.first(where: \.isMainBot) }
    private var mainBotName: String { mainBot?.botDisplayName ?? "Gizzi" }
    private var selectedBot: AgentRecord? { selectedBotId.flatMap { id in bots.first { $0.id == id } } }

    var body: some View {
        ScrollViewReader { proxy in
        ScrollView {
            overview
            .padding(.horizontal, 14)
            .padding(.top, 8)
            .padding(.bottom, 24)
            .keyboardTapOffPage()
        }
        .scrollDismissesKeyboard(.interactively)
        // The gallery sits at the end of the page, right above the composer:
        // opening it brings it into view (web: it opens under the composer).
        .onChange(of: draft) { old, new in
            if old.isEmpty, !new.isEmpty { store.templatesGalleryDismissed = false }
        }
        .onChange(of: galleryOpen) { _, open in
            guard open, hasSessions else { return }
            Task { @MainActor in
                try? await Task.sleep(nanoseconds: 120_000_000)
                withAnimation(reduceMotion ? nil : .spring(response: 0.35, dampingFraction: 0.9)) {
                    proxy.scrollTo(Self.galleryAnchor, anchor: .top)
                }
            }
        }
        }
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
                onSend: { staged, files in send(staged, files) }
            )
            }
        }
        .refreshable { await refresh() }
        // A gift-email template link: open the first template we know, else
        // the gallery (unknown ids).
        .onAppear { openLinkedTemplate() }
        .onReceive(NotificationCenter.default.publisher(for: .openBotTemplateLink)) { _ in openLinkedTemplate() }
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
        .sheet(isPresented: $isVendorPresented) {
            NavigationStack {
                VendorConnectView { _, _ in
                    isVendorPresented = false
                    hub.fetchAgentsIfNeeded(force: true)
                }
                .navigationTitle("Add a Connected bot")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Close") { isVendorPresented = false } }
                }
            }
        }
        .sheet(isPresented: $isMainSetupPresented) {
            MainBotSetupSheet(bots: bots.filter { !$0.isMainBot }) { botId in
                hub.fetchAgentsIfNeeded(force: true)
                Task { await refresh() }
                navigator.open(.chat(botId: botId, sessionId: nil))
            }
            .presentationDetents([.medium, .large])
        }
        .sheet(item: $teamDetail) { team in
            NavigationStack {
                TeamTemplateDetailView(template: team, starter: TeamTemplateStarterImpl(onStarted: { projectId, title, _ in
                    teamDetail = nil
                    startedTeam = title
                    Task {
                        await store.refreshProjects()
                        if let project = store.projects.first(where: { $0.id == projectId }) {
                            navigator.open(.project(project))
                        }
                    }
                }))
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        GlassCircleButton(systemImage: "xmark", label: "Close", size: 34) { teamDetail = nil }
                    }
                }
            }
        }
        .sheet(item: $pendingBotTemplate) { template in
            BotTemplateDetailView(template: template, noComputer: library.noComputer) {
                pendingBotTemplate = nil
                useBotTemplate(template)
            }
        }
        .alert("Team started", isPresented: Binding(
            get: { startedTeam != nil }, set: { if !$0 { startedTeam = nil } }
        )) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("\(startedTeam ?? "") is in your Projects. Its routines are paused until you turn them on.")
        }
        // The promote cap (from here or the drawer's hold menu) shows under the composer.
        .onChange(of: store.promoteNotice) { _, notice in
            guard let notice else { return }
            store.promoteNotice = nil
            Haptics.warning()
            hint = notice
            Task { @MainActor in
                try? await Task.sleep(nanoseconds: 4_000_000_000)
                if hint == notice { hint = nil }
            }
        }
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
    /// Promoted bots sit in their slots instead of the list (web BotModeRail listBots).
    private var sessionGroups: [SessionGroup] {
        let promotedIds = self.promotedIds
        let others = bots.filter { !$0.isMainBot && !promotedIds.contains($0.id) && matches($0) }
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

    /// Any bot rows on the page (promoted, grouped or saved to the account).
    private var hasSessions: Bool {
        !promoted.isEmpty || sessionGroups.contains { !$0.bots.isEmpty } || !library.accountBots.isEmpty
    }

    /// web `galleryIsOpen`: the Templates chip or any text in the composer. A
    /// page with no bots yet keeps it open at rest (what it showed before).
    private var galleryOpen: Bool {
        !store.templatesGalleryDismissed
            && (store.templatesGalleryOpen || !draft.isEmpty || (!hasSessions && !searching && !hub.isLoading))
    }

    /// A visible close (Desktop toggles the Templates chip): hides the gallery
    /// even while text or an empty page would keep it open.
    private func closeGallery() {
        store.templatesGalleryOpen = false
        store.templatesGalleryDismissed = true
    }

    private static let galleryAnchor = "bots-home-gallery"

    /// Option E always renders: the main bot big on top, its promoted bots,
    /// then the grouped session rows; the template gallery at the end, right
    /// above the composer, while it is open.
    @ViewBuilder
    private var overview: some View {
        let groups = sessionGroups.filter { !$0.bots.isEmpty }
        VStack(alignment: .leading, spacing: 18) {
            VStack(spacing: 10) {
                if let main = mainBot {
                    if matches(main) { mainBotHeader(main) }
                } else if !searching || "gizzi".contains(searchQuery.trimmingCharacters(in: .whitespaces).lowercased()) {
                    defaultMainBotHeader
                }
                if !searching { promotedRow }
            }
            ForEach(groups) { group in groupSection(group) }
            accountRows
            if !hasSessions {
                if searching {
                    emptyRow("No bots match \u{201C}\(searchQuery.trimmingCharacters(in: .whitespaces))\u{201D}")
                } else {
                    emptyRow(hub.isLoading ? "Loading your bots\u{2026}" : "No bot sessions yet")
                }
            }
            newBotRow
            if galleryOpen {
                BotsHomeGallery(
                    hubTemplates: hub.templates,
                    bots: bots,
                    routines: routines,
                    modeTile: galleryModeTile,
                    onPickBotTemplate: { pendingBotTemplate = $0 },
                    onPickTeam: { teamDetail = $0 },
                    onOpenRoutine: { routine in
                        guard let botId = routine.agentId else { return }
                        navigator.open(.chat(botId: botId, sessionId: nil))
                    },
                    onPickModeTemplate: { draft = $0.prompt },
                    onAddConnected: { isVendorPresented = true },
                    onClose: { closeGallery() }
                )
                .id(Self.galleryAnchor)
                .transition(reduceMotion ? .opacity : .opacity.combined(with: .move(edge: .bottom)))
                .task {
                    hub.fetchTemplatesIfNeeded()
                    await loadRoutines()
                }
            }
        }
        .animation(reduceMotion ? .easeOut(duration: 0.12) : .spring(response: 0.32, dampingFraction: 0.86), value: galleryOpen)
        .animation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.85), value: store.pinnedBotIds)
    }

    /// The deck's mode, when it has its own templates (web isGalleryMode):
    /// the gallery then shows "<Mode> templates" instead of the three tabs.
    private var galleryModeTile: AgentModeTile? {
        // Only a mode the deck actually shows (agent mode on) counts, as on web.
        guard agentModeStore.isAgentEnabled(for: modeStore.mode) else { return nil }
        let tile = agentModeStore.selectedTile(for: modeStore.mode)
        return ArtifactTemplate.templates(for: tile).isEmpty ? nil : tile
    }

    private func loadRoutines() async {
        guard !library.noComputer,
              let rows = try? await AutomationClient.shared.listRoutines(recentRuns: 0) else { return }
        routines = rows.filter { $0.isEnabled && $0.agentId != nil }
    }

    private func openLinkedTemplate() {
        let ids = DeepLinkRouter.shared.takePendingTemplates()
        guard !ids.isEmpty else { return }
        if let t = ids.compactMap({ MeetBotCatalog.shared.template($0) }).first {
            pendingBotTemplate = .bundled(t)
        } else {
            store.templatesGalleryOpen = true
        }
    }

    /// A bot template from the gallery: create it (or save it to the account
    /// with no computer) and open it, like the old template rows did.
    private func useBotTemplate(_ template: GalleryBotTemplate) {
        store.templatesGalleryOpen = false
        if library.noComputer {
            saveToAccount(name: template.name, brief: template.line)
            return
        }
        switch template {
        case .hub(let t): createFromTemplate(t)
        case .bundled(let t): createFromBundled(t)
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

    /// No main bot record yet (no computer, or no bots): the default Gizzi
    /// identity. A tap opens the main bot setup (web BotModeRail opens
    /// PrimaryBotSetupDialog when there is no main bot).
    private var defaultMainBotHeader: some View {
        Button {
            Haptics.light()
            isMainSetupPresented = true
        } label: {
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
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Gizzi, your main bot")
        .accessibilityHint("Sets up your main bot")
    }

    // MARK: - Promoted bots (web PromotedBotsRow)

    /// Up to three promoted bots under the main bot, round faces with names,
    /// then one Promote slot while there is room. Hold a bot row and drag it
    /// onto a slot to promote it; onto a filled slot to swap. Nothing promoted
    /// and nothing to promote: no row.
    @ViewBuilder
    private var promotedRow: some View {
        let candidates = promoteCandidates
        if !promoted.isEmpty || !candidates.isEmpty {
            HStack(alignment: .top, spacing: 6) {
                ForEach(promoted) { bot in promotedSlot(bot) }
                if promoted.count < BotModeStore.maxPromoted {
                    promoteSlot(candidates)
                }
            }
            .frame(maxWidth: .infinity)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Promoted bots")
        }
    }

    private func promotedSlot(_ bot: AgentRecord) -> some View {
        let targeted = dropTargetId == bot.id
        return VStack(spacing: 4) {
            Button {
                Haptics.light()
                navigator.open(.chat(botId: bot.id, sessionId: nil))
            } label: {
                RosterFace(entry: .bot(bot, rank: .rest, status: statusOf(bot)), size: 52)
                    .overlay(Circle().stroke(Color("TextPrimary"), lineWidth: 2).padding(-4).opacity(targeted ? 1 : 0))
                    .scaleEffect(targeted ? 1.08 : 1)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(bot.botDisplayName), \(statusOf(bot).word)")
            BotNameText(bot.botDisplayName, size: 11)
                .font(.system(size: 11, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
        }
        .frame(width: 76)
        .padding(.top, 4)
        .overlay(alignment: .topTrailing) {
            Menu {
                Button { store.unpromote(bot.id) } label: { Label("Unpromote", systemImage: "pin.slash") }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(width: 20, height: 20)
                    .background(Circle().fill(Color("BgPanel")))
                    .overlay(Circle().stroke(Color("BorderSubtle")))
                    .frame(width: 32, height: 32)
                    .contentShape(Rectangle())
            }
            .offset(x: 4, y: -6)
            .accessibilityLabel("More for \(bot.botDisplayName)")
        }
        .draggable(bot.id) { dragPreview(bot) }
        .dropDestination(for: String.self) { items, _ in
            dropTargetId = nil
            guard let id = items.first, id != bot.id else { return false }
            Haptics.selection()
            store.placeBot(id, onto: bot.id)
            return true
        } isTargeted: { over in
            if over { dropTargetId = bot.id } else if dropTargetId == bot.id { dropTargetId = nil }
        }
    }

    private static let promoteSlotId = "promote-slot"

    /// The empty slot: a tap lists the bots to promote; a dropped bot is promoted.
    private func promoteSlot(_ candidates: [AgentRecord]) -> some View {
        let targeted = dropTargetId == Self.promoteSlotId
        return Menu {
            Section("Promoted bots sit here, up to \(BotModeStore.maxPromoted). You can also drag a bot here.") {
                if candidates.isEmpty {
                    Text("No other bots to promote yet.")
                } else {
                    ForEach(candidates) { bot in
                        Button(bot.botDisplayName) {
                            Haptics.selection()
                            store.promote(bot.id)
                        }
                    }
                }
            }
        } label: {
            VStack(spacing: 4) {
                Image(systemName: "plus")
                    .font(.system(size: 14))
                    .foregroundColor(Color(targeted ? "TextPrimary" : "TextTertiary"))
                    .frame(width: 52, height: 52)
                    .overlay(Circle().stroke(Color(targeted ? "TextPrimary" : "BorderStrong"),
                                             style: StrokeStyle(lineWidth: targeted ? 2 : 1, dash: targeted ? [] : [3, 3])))
                    .scaleEffect(targeted ? 1.08 : 1)
                Text("Promote")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            .frame(width: 76)
            .padding(.top, 4)
            .contentShape(Rectangle())
        }
        .accessibilityLabel("Promote a bot")
        .dropDestination(for: String.self) { items, _ in
            dropTargetId = nil
            guard let id = items.first else { return false }
            Haptics.selection()
            return store.promote(id)
        } isTargeted: { over in
            if over { dropTargetId = Self.promoteSlotId } else if dropTargetId == Self.promoteSlotId { dropTargetId = nil }
        }
    }

    /// What follows the finger while a bot is dragged: its face and name.
    private func dragPreview(_ bot: AgentRecord) -> some View {
        VStack(spacing: 4) {
            BotAvatarView(bot: bot, size: 48, live: false)
            BotNameText(bot.botDisplayName, size: 12)
                .font(.system(size: 12, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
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
            // The drag's VoiceOver twin.
            .accessibilityAction(named: "Promote") { store.promote(bot.id) }
        }
        // Hold and drag onto a promoted slot (web: drag a rail row onto a slot).
        .draggable(bot.id) { dragPreview(bot) }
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

    private func createFromBundled(_ template: MeetBotTemplate) {
        Task {
            do {
                let id = try await MeetTemplateCreate.create(template, makeMain: false)
                ProductActivity.track("bot.created", ["template_id": template.id])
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
                ProductActivity.track("bot.created", ["template_id": template.id])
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
    /// Files upload first and ride the send; if anything fails they come back
    /// into the strip (`files.restore`) with the text, and only a landed send
    /// forgets their uploads.
    private func send(_ staged: [StagedAttachment], _ files: AttachmentStore) {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        // The composer empties its strip right after this returns, so a send
        // that does not start puts the files back on the next turn.
        guard !busy else { Task { files.restore(staged) }; return }
        guard !text.isEmpty else {
            Task { files.restore(staged) }
            if !staged.isEmpty { hint = "Add a few words about the files first." }
            return
        }
        hint = nil
        // "To: <runtime>" (set from @ or the To: menu): a new bot thread, then the text goes to that runtime.
        if staged.isEmpty, let runtimeId = RuntimeTargetStore.shared.target?.id {
            guard let host = selectedBot ?? mainBot else { hint = "Pick a bot to start the thread."; return }
            busy = true
            draft = ""
            let model = ChatViewModel()
            runtimeThread = model
            model.sessionContext.originSurface = "cowork"
            model.sessionContext.agentId = host.id
            model.sessionContext.agentName = host.botDisplayName
            model.sendToRuntime(
                text, runtimeId: runtimeId,
                onStarted: { session in
                    busy = false
                    runtimeThread = nil
                    guard let session else { return }
                    RuntimeTargetStore.shared.clear()
                    navigator.open(.chat(botId: host.id, sessionId: session.id))
                },
                onFailed: { message in
                    busy = false
                    runtimeThread = nil
                    draft = text
                    hint = FriendlyErrorMessage.from(message)
                }
            )
            return
        }
        busy = true
        let bot = selectedBot
        let name = mainBotName
        Task {
            defer { busy = false }
            let refs: [AttachmentRef]
            do {
                refs = try await BotAttachmentUpload.refs(for: staged, store: files)
            } catch {
                files.restore(staged)
                hint = FriendlyErrorMessage.from(error.localizedDescription)
                return
            }
            if let bot {
                do {
                    let sessionId = try await store.newThreadSession(for: bot, title: Self.projectTitle(from: text))
                    try await BotModeClient.shared.sendUserMessage(sessionId: sessionId, text: text, attachments: refs)
                    files.release(staged.map(\.id))
                    draft = ""
                    navigator.open(.chat(botId: bot.id, sessionId: sessionId))
                    await store.refreshThreads()
                } catch {
                    files.restore(staged)
                    hint = "\(bot.botDisplayName) couldn't start that. Try again."
                }
                return
            }
            do {
                guard case .botProject(let projectId) = try await library.createProject(
                    kind: .bot, title: Self.projectTitle(from: text), description: nil
                ) else { throw URLError(.cannotParseResponse) }
                try await BotModeClient.shared.sendToCoordinator(projectId: projectId, text: text, attachments: refs)
                files.release(staged.map(\.id))
                draft = ""
                await store.refreshProjects()
                if let project = store.projects.first(where: { $0.id == projectId }) {
                    navigator.open(.project(project))
                }
            } catch {
                files.restore(staged)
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
    let onSend: ([StagedAttachment], AttachmentStore) -> Void

    @StateObject private var dictation = DictationController()
    @StateObject private var attachments = AttachmentStore()
    @ObservedObject private var colors = BotColorStore.shared
    @ObservedObject private var runtimeTargetStore = RuntimeTargetStore.shared
    @ObservedObject private var runtimeRegistry = RuntimeRegistryStore.shared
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
        .onAppear { BotAttachmentUpload.bind(attachments) }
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
            if let runtime = runtimeTargetStore.target {
                Button { runtimeTargetStore.clear() } label: {
                    HStack(spacing: 4) {
                        if let logo = RuntimeLogo.image(for: runtime.id) {
                            logo.resizable().scaledToFit().frame(width: 16, height: 16)
                        }
                        Text("\(runtime.name) · new thread")
                            .foregroundColor(Color("TextSecondary")).lineLimit(1)
                        Text("×").foregroundColor(Color("TextSecondary")).fixedSize()
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 2)
                    .background(RoundedRectangle(cornerRadius: 6).fill(Color("FillNeutral")))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Sending to \(runtime.name). Switch back")
            } else if let bot = selectedBot {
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
                Button { runtimeTargetStore.clear(); onPick(nil) } label: {
                    checkLabel("\(mainBotName) · new project", on: selectedBot == nil && runtimeTargetStore.target == nil)
                }
                if !ownBots.isEmpty {
                    Section("Send it to one bot") {
                        ForEach(ownBots) { bot in
                            Button { runtimeTargetStore.clear(); onPick(bot.isMainBot ? nil : bot.id) } label: {
                                checkLabel(bot.botDisplayName, on: selectedBot?.id == bot.id && runtimeTargetStore.target == nil)
                            }
                        }
                    }
                }
                let installedRuntimes = runtimeRegistry.runtimes.filter {
                    $0.category != "native" && runtimeRegistry.installed?[$0.id]?.installed == true
                }
                if !installedRuntimes.isEmpty {
                    Section("Runtimes") {
                        ForEach(installedRuntimes, id: \.id) { entry in
                            Button { runtimeTargetStore.set(RuntimeTarget(id: entry.id, name: entry.name)) } label: {
                                checkLabel("\(entry.name) · new thread", on: runtimeTargetStore.target?.id == entry.id)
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
            onSend: { staged in onSend(staged, attachments) },
            onStop: {},
            onVoiceMode: toggleDictation,
            placeholderOverride: placeholder,
            accentBorder: colors.hex(for: selectedBot).map { Color(hex: $0).opacity(0.6) },
            orbRowTrailing: AnyView(toRow),
            hidesRuntimeChip: true,
            showsPermission: false,
            // Templates ⌃ opens the Bots home gallery (web galleryOpen), not a sheet.
            onTemplates: {
                // BotLaunchComposer has no gallery state of its own: toggle the
                // shared store the Bots home gallery reads.
                let store = BotModeStore.shared
                if store.templatesGalleryOpen && !store.templatesGalleryDismissed {
                    store.templatesGalleryOpen = false
                    store.templatesGalleryDismissed = true
                } else {
                    store.templatesGalleryDismissed = false
                    store.templatesGalleryOpen = true
                }
            },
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

// MARK: - Template gallery (web BotsHomeGallery + bots-home-gallery.ts)

/// The Bots home template gallery. Agent (auto): Bot templates (the catalog
/// the app ships, web BUILTIN_CATALOG bots), Marketplace (team templates,
/// "N bots · tagline") and Routines (enabled routines; a tap opens the bot's
/// chat). A deck mode with its own templates (Docs, Slides, Sites, Sheets…)
/// shows "<Mode> templates" instead. Two columns on the phone. No invented
/// items: everything comes from the catalog or the routine store.
/// A pick on the Bot templates tab: the hub's catalog (`hub.templates`), or,
/// offline or still loading, the catalog the app ships (MeetBotCatalog).
enum GalleryBotTemplate: Identifiable {
    case hub(AgentTemplate)
    case bundled(MeetBotTemplate)

    var id: String {
        switch self {
        case .hub(let t): return "hub-\(t.id)"
        case .bundled(let t): return "bundled-\(t.id)"
        }
    }
    var name: String {
        switch self {
        case .hub(let t): return t.name
        case .bundled(let t): return t.name
        }
    }
    var category: String {
        switch self {
        case .hub(let t): return t.category
        case .bundled(let t): return t.category
        }
    }
    var line: String {
        switch self {
        case .hub(let t): return t.description ?? ""
        case .bundled(let t): return t.tagline
        }
    }
}

struct BotsHomeGallery: View {
    /// The hub's bot templates; empty = offline or loading (MeetBotCatalog then).
    let hubTemplates: [AgentTemplate]
    let bots: [AgentRecord]
    let routines: [AutomationRoutine]
    /// The deck's mode when it has templates; nil = Agent (auto).
    let modeTile: AgentModeTile?
    let onPickBotTemplate: (GalleryBotTemplate) -> Void
    let onPickTeam: (MeetTeamTemplate) -> Void
    let onOpenRoutine: (AutomationRoutine) -> Void
    let onPickModeTemplate: (ArtifactTemplate) -> Void
    /// The first Marketplace card: opens the Add a Connected bot sheet (R75).
    var onAddConnected: (() -> Void)? = nil
    let onClose: () -> Void

    enum TabId: Hashable { case bots, marketplace, routines, mode }

    @State private var picked: TabId?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Card: Identifiable {
        let id: String
        let name: String
        let line: String
        let tile: AnyView
        var chip: String? = nil
        let onPick: () -> Void
    }

    /// web galleryTabsForMode.
    private var tabs: [(id: TabId, label: String)] {
        if let modeTile { return [(.mode, "\(modeTile.label) templates")] }
        return [(.bots, "Bot templates"), (.marketplace, "Marketplace"), (.routines, "Routines")]
    }

    /// web resolveGalleryTab: the picked tab if this mode has it, else the first.
    private var tab: TabId {
        tabs.first { $0.id == picked }?.id ?? tabs[0].id
    }

    private var botTemplates: [GalleryBotTemplate] {
        hubTemplates.isEmpty
            ? MeetBotCatalog.shared.templates.map(GalleryBotTemplate.bundled)
            : hubTemplates.map(GalleryBotTemplate.hub)
    }

    private var botIds: Set<String> { Set(bots.map(\.id)) }
    private var liveRoutines: [AutomationRoutine] {
        routines.filter { $0.isEnabled && botIds.contains($0.agentId ?? "") }
    }

    private func count(_ id: TabId) -> Int {
        switch id {
        case .bots: return botTemplates.count
        case .marketplace: return MeetBotCatalogData.teams.count + (onAddConnected == nil ? 0 : 1)
        case .routines: return liveRoutines.count
        case .mode: return modeTile.map { ArtifactTemplate.templates(for: $0).count } ?? 0
        }
    }

    private var cards: [Card] {
        switch tab {
        case .bots:
            return botTemplates.map { pick in
                let tint: Color
                if case .bundled(let t) = pick { tint = Color(hex: t.color) } else { tint = Color("TextSecondary") }
                return Card(id: pick.id, name: pick.name, line: pick.line, tile: AnyView(
                    Text(String(pick.name.prefix(1)).uppercased())
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(.white)
                        .frame(width: 36, height: 36)
                        .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(tint))
                        .accessibilityHidden(true)
                ), chip: pick.category.isEmpty ? nil : pick.category.capitalized, onPick: { onPickBotTemplate(pick) })
            }
        case .marketplace:
            let connect: [Card] = onAddConnected.map { open in
                [Card(id: "connected-add", name: "Add a connected bot",
                      line: "Bring a bot from Claude Code, Codex or another vendor",
                      tile: Self.iconTile("powerplug"), onPick: open)]
            } ?? []
            return connect + MeetBotCatalogData.teams.map { team in
                let n = team.bots.count
                let steps = team.plan.isEmpty ? "standing" : "\(team.plan.count) threads"
                return Card(id: "team-\(team.id)", name: team.title,
                            line: "\(n) \(n == 1 ? "bot" : "bots") · \(steps) · \(team.tagline)",
                            tile: Self.avatarStack(team), onPick: { onPickTeam(team) })
            }
        case .routines:
            let byId = Dictionary(bots.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
            return liveRoutines.map { r in
                let bot = byId[r.agentId ?? ""]
                return Card(id: "routine-\(r.id)", name: Self.routineTitle(r.name),
                            line: [bot?.botDisplayName, Self.scheduleLine(r)].compactMap { $0 }.joined(separator: " · "),
                            tile: Self.iconTile("arrow.triangle.2.circlepath"), onPick: { onOpenRoutine(r) })
            }
        case .mode:
            guard let modeTile else { return [] }
            return ArtifactTemplate.templates(for: modeTile).map { t in
                Card(id: "mode-\(t.id)", name: t.title, line: t.description,
                     tile: Self.iconTile(Self.modeIcon(modeTile)), onPick: { onPickModeTemplate(t) })
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 16) {
                ForEach(tabs, id: \.id) { t in
                    let on = tab == t.id
                    Button {
                        Haptics.selection()
                        picked = t.id
                    } label: {
                        HStack(spacing: 3) {
                            Text(t.label)
                                .font(.system(size: 13, weight: on ? .semibold : .regular))
                                .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
                            Text("\(count(t.id))")
                                .font(.system(size: 11))
                                .foregroundColor(Color("TextTertiary"))
                        }
                        .padding(.bottom, 4)
                        .overlay(alignment: .bottom) {
                            Rectangle().fill(Color("TextPrimary")).frame(height: 2).opacity(on ? 1 : 0)
                        }
                        .frame(minHeight: 32)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? [.isSelected, .isHeader] : [])
                    .accessibilityLabel("\(t.label), \(count(t.id))")
                }
                Spacer(minLength: 0)
                Button {
                    Haptics.light()
                    onClose()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundColor(Color("TextSecondary"))
                        .frame(width: 32, height: 32)
                        .background(Circle().fill(Color("FillNeutral")))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Close templates")
            }
            let list = cards
            if list.isEmpty {
                Text(tab == .routines
                     ? "No routines yet. A bot's routines run on their own and post in its main thread."
                     : "No templates here yet.")
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(12)
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            } else {
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                    ForEach(Array(list.enumerated()), id: \.element.id) { index, card in
                        cardView(card, index: index)
                    }
                }
                .id(tab)
            }
        }
        .padding(.top, 4)
    }

    private func cardView(_ card: Card, index: Int) -> some View {
        Button {
            Haptics.light()
            card.onPick()
        } label: {
            VStack(alignment: .leading, spacing: 0) {
                card.tile.padding(.bottom, 8)
                Text(card.name)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Text(card.line)
                    .font(.system(size: 11.5))
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                if let chip = card.chip {
                    Text(chip)
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Capsule().fill(Color("FillNeutral")))
                        .padding(.top, 6)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle")))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(GalleryCardPressStyle())
        .accessibilityLabel("\(card.name), \(card.line)")
        .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 6)))
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2).delay(Double(min(index, 8)) * 0.03), value: tab)
    }

    /// Desktop's team tile: the team's bots as overlapping initials.
    private static func avatarStack(_ team: MeetTeamTemplate) -> AnyView {
        let all = MeetBotCatalog.shared.templates
        let shown = Array(team.bots.prefix(4))
        return AnyView(
            HStack(spacing: -8) {
                ForEach(Array(shown.enumerated()), id: \.offset) { index, id in
                    let t = all.first { $0.id == id }
                    Text(String((t?.name ?? id).prefix(1)).uppercased())
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundColor(.white)
                        .frame(width: 30, height: 30)
                        .background(Circle().fill(t.map { Color(hex: $0.color) } ?? Color("TextSecondary")))
                        .overlay(Circle().stroke(Color("BgPanel"), lineWidth: 2))
                        .zIndex(Double(shown.count - index))
                }
            }
            .frame(height: 36, alignment: .leading)
            .accessibilityHidden(true)
        )
    }

    private static func iconTile(_ systemName: String) -> AnyView {
        AnyView(
            Image(systemName: systemName)
                .font(.system(size: 13))
                .foregroundColor(Color("TextPrimary"))
                .frame(width: 28, height: 28)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("FillNeutral")))
        )
    }

    private static func modeIcon(_ tile: AgentModeTile) -> String {
        switch tile {
        case .docs: return "doc.text"
        case .data: return "tablecells"
        case .slides: return "rectangle.on.rectangle"
        case .website: return "globe"
        default: return "sparkles"
        }
    }

    /// "[bot:Name] Morning note" → "Morning note" (routines are named per bot).
    private static func routineTitle(_ name: String) -> String {
        guard name.hasPrefix("[bot:"), let end = name.firstIndex(of: "]") else { return name }
        return name[name.index(after: end)...].trimmingCharacters(in: .whitespaces)
    }

    /// web scheduleLine: the schedule in plain words, the event for an event routine.
    private static func scheduleLine(_ r: AutomationRoutine) -> String {
        if let event = r.eventTrigger { return EventRoutine.label(event) }
        return RoutineRule(cron: r.scheduleExpression)?.label ?? r.scheduleExpression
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

/// Press feedback for a gallery card: the neutral fill Desktop shows on hover.
private struct GalleryCardPressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.7 : 1)
            .scaleEffect(configuration.isPressed ? 0.985 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}
