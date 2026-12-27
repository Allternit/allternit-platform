import SwiftUI
import UIKit

/// The drawer in Bots mode: the desktop Bots rail, touch-sized (PhoneDrawer
/// BotRail → ShellRail mode="bot" → BotModeRail). Top to bottom: the main
/// bot tile (Home, Office and the old ⋯ moved to the Pages menu, the "+" on
/// BOTS and the Bots gallery, R75), the promoted row, the bots in project
/// folders (R76, bot-rail-groups.ts) and "Not in a project", and one Group
/// chats row (count + "+") mounted at the bottom above the drawer's footer,
/// no divider, the list fading out above it.
struct BotsDrawerRail: View {
    /// Opens a Bots screen and closes the drawer (nil route = the Bots home).
    let onOpen: (BotRoute?) -> Void
    /// A bot opens on its main chat.
    let onOpenBot: (String) -> Void
    /// Pull-to-search: the drawer's model (its search button grows into the
    /// blue Search pill and a release opens search). Not observed here.
    var pull: RailPullModel? = nil
    /// Opens ACI: the row under Group chats (Eoj 12-05, same as Desktop's Bots rail).
    var onOpenAci: (() -> Void)? = nil
    /// Opens a Big preview's view (the drawer's section opener; closes the drawer).
    var onOpenView: ((String) -> Void)? = nil
    /// Height of the drawer's bottom tabs, which sit above Group chats in the footer.
    var bottomInset: CGFloat = 0

    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var railViews = RailViewsStore.shared
    @AppStorage("allternit-rail-bot-bots") private var botsExpanded = true
    /// Read marks per group chat (JSON); the Group chats row counts what is newer.
    @AppStorage(GroupReadMarks.key) private var groupMarksJSON = ""

    @State private var isNewBotPresented = false
    @State private var isVendorPresented = false
    @State private var isTemplatesPresented = false
    @State private var isMainSetupPresented = false
    @State private var startingFolderBot: String?
    @State private var railError: String?
    @State private var shareTarget: BotHoldShare? = nil
    /// Index in `promoted` under the finger while scrubbing the promoted row (nil = not scrubbing).
    @State private var scrubIndex: Int?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let maxPromoted = 3

    private var bots: [AgentRecord] { store.bots }
    private var mainBot: AgentRecord? { bots.first(where: \.isMainBot) }
    private var promoted: [AgentRecord] {
        store.pinnedBotIds
            .filter { $0 != mainBot?.id }
            .compactMap { id in bots.first { $0.id == id } }
            .prefix(Self.maxPromoted)
            .map { $0 }
    }
    /// Every bot that is neither main nor promoted, latest activity first.
    private var listBots: [AgentRecord] {
        let promotedIds = Set(promoted.map(\.id))
        return bots
            .filter { $0.id != mainBot?.id && !promotedIds.contains($0.id) }
            .sorted { a, b in
                let aa = latestLiveThread(a.id)?.lastActivityAt ?? "", ba = latestLiveThread(b.id)?.lastActivityAt ?? ""
                if aa != ba { return aa > ba }
                return a.botDisplayName.localizedCaseInsensitiveCompare(b.botDisplayName) == .orderedAscending
            }
    }
    private func latestLiveThread(_ id: String) -> BotThread? {
        store.threads(for: id)
            .filter { !$0.incognito && $0.group != "resolved" && $0.archived != true && $0.archivedAt == nil }
            .max { $0.lastActivityAt < $1.lastActivityAt }
    }

    /// bot-rail-groups.ts groupBotsForRail, ported. A bot belongs to every live
    /// project whose botIds hold it (empty botIds: bots with a live thread in
    /// it); the main bot has only its tile; promoted bots keep folder rows but
    /// stay out of "Not in a project"; empty folders are hidden.
    private var railGroups: (folders: [RailFolder], notInProject: [AgentRecord]) {
        let rosterIds = Set(bots.map(\.id))
        let mainId = mainBot?.id
        let promotedIds = Set(promoted.map(\.id))
        func ms(_ iso: String?) -> Double { iso.flatMap { BotTime.date($0)?.timeIntervalSince1970 } ?? 0 }
        let live = store.threads.filter { !$0.incognito && $0.group != "resolved" && $0.archived != true && $0.archivedAt == nil }
        var botActivity: [String: Double] = [:]
        var projectBot: [String: [String: Double]] = [:]
        for t in live {
            let at = ms(t.lastActivityAt)
            botActivity[t.botId] = max(botActivity[t.botId] ?? 0, at)
            if let pid = t.projectId {
                projectBot[pid, default: [:]][t.botId] = max(projectBot[pid]?[t.botId] ?? -1, at)
            }
        }
        func byActivity(_ a: AgentRecord, _ b: AgentRecord) -> Bool {
            let x = botActivity[a.id] ?? 0, y = botActivity[b.id] ?? 0
            if x != y { return x > y }
            return a.botDisplayName.localizedCaseInsensitiveCompare(b.botDisplayName) == .orderedAscending
        }
        var inAnyProject = Set<String>()
        var folders: [RailFolder] = []
        for project in store.projects where !project.archived {
            var stored: [String] = []
            for id in project.botIds where !stored.contains(id) { stored.append(id) }
            let members = stored.isEmpty ? Array((projectBot[project.id] ?? [:]).keys) : stored
            for id in members where rosterIds.contains(id) { inAnyProject.insert(id) }
            let listed = members.filter { rosterIds.contains($0) && $0 != mainId }
                .compactMap { id in bots.first { $0.id == id } }
                .sorted(by: byActivity)
            if listed.isEmpty { continue }
            let threadAt = (projectBot[project.id] ?? [:]).values.max() ?? 0
            folders.append(RailFolder(project: project, bots: listed,
                                      activity: max(ms(project.lastActivityAt), threadAt)))
        }
        folders.sort { a, b in
            a.activity != b.activity ? a.activity > b.activity
                : a.project.title.localizedCaseInsensitiveCompare(b.project.title) == .orderedAscending
        }
        let unfiled = bots
            .filter { $0.id != mainId && !promotedIds.contains($0.id) && !inAnyProject.contains($0.id) }
            .sorted(by: byActivity)
        return (folders, unfiled)
    }

    private struct RailFolder: Identifiable {
        let project: BotProjectSummary
        let bots: [AgentRecord]
        let activity: Double
        var id: String { project.id }
    }

    /// Total bot messages newer than each group's read mark (99+ shown above 99).
    private var groupUnread: Int { GroupReadMarks.unread(in: store.groups, json: groupMarksJSON) }

    private var groups: [BotGroupChat] {
        store.groups.sorted { $0.updatedAt > $1.updatedAt }
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let onOpenView {
                        ForEach(railViews.tabs(for: .bots).top, id: \.self) { id in
                            Button { onOpenView(id) } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: RailViewMeta.symbol(id)).frame(width: 22)
                                    Text(RailViewMeta.label(id)).lineLimit(1)
                                    Spacer(minLength: 0)
                                }
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextPrimary"))
                                .padding(.horizontal, 12).frame(minHeight: 44)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(DrawerRowPressStyle())
                            .accessibilityIdentifier("botsRailViewRow-\(id)")
                        }
                    }
                    if let onOpenView {
                        RailBigPreviews(onOpen: onOpenView)
                            .padding(.top, 6)
                    }
                    mainBotTile
                    promotedRow
                    botsSection
                }
                .padding(.horizontal, 6)
                .padding(.bottom, 12)
                .railPullToSearch(pull)
            }
            .scrollBounceBehavior(.always)
            // Group chats + ACI are pinned by the drawer's footer block (same height as Home/Code).
            Color.clear.frame(height: 84 + 48 + 44 + bottomInset)
        }
        .task {
            await store.refreshAll()
            GroupReadMarks.seed(store.groups)
        }
        .onChange(of: store.groups.count) { _, _ in GroupReadMarks.seed(store.groups) }
        .sheet(isPresented: $isNewBotPresented) {
            NewBotSheet { outcome in
                // A new bot opens straight into its first thread (useCreateBotSubmit).
                Task {
                    await store.refreshAll()
                    if let botId = outcome.botIds.first { onOpenBot(botId) }
                }
            }
        }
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
        .sheet(isPresented: $isTemplatesPresented) {
            AgentTemplateSheet { template in
                Task {
                    do {
                        _ = try await hub.createFromTemplate(templateId: template.id)
                        hub.fetchAgentsIfNeeded(force: true)
                    } catch {
                        railError = FriendlyErrorMessage.from(error.localizedDescription)
                    }
                }
            }
        }
        .sheet(isPresented: $isMainSetupPresented) {
            MainBotSetupSheet(bots: bots, onDone: { botId in
                hub.fetchAgentsIfNeeded(force: true)
                onOpenBot(botId)
            }, onNewBot: {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { isTemplatesPresented = true }
            })
            .presentationDetents([.large])
        }
        .sheet(item: $shareTarget) { target in
            ThreadShareSheet(sessionId: target.id, title: target.title, messages: target.messages)
        }
        .alert("Something went wrong", isPresented: Binding(
            get: { railError != nil }, set: { if !$0 { railError = nil } }
        )) {
            Button("OK", role: .cancel) { railError = nil }
        } message: { Text(railError ?? "") }
    }

    // MARK: - Main bot

    @ViewBuilder
    private var mainBotTile: some View {
        if let mainBot {
            Button { onOpenBot(mainBot.id) } label: {
                VStack(spacing: 6) {
                    LiveBotStatusAvatar(bot: mainBot, size: 92)
                        .overlay(alignment: .bottomTrailing) {
                            Image(systemName: "crown.fill")
                                .font(.system(size: 11))
                                .foregroundColor(.white)
                                .frame(width: 24, height: 24)
                                .background(Circle().fill(Theme.statusInfo))
                                .overlay(Circle().stroke(Color("BgPrimary"), lineWidth: 2))
                                .offset(x: 2, y: 2)
                        }
                    BotNameText(mainBot.botDisplayName, size: 13)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                }
                .padding(.horizontal, 8)
                .padding(.top, 10)
                .padding(.bottom, 8)
                .frame(width: 136)
                .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            }
            .buttonStyle(.plain)
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
            .padding(.bottom, 8)
            .accessibilityLabel("Open \(mainBot.botDisplayName), your main bot")
        } else {
            // Everyone gets a main bot: the empty tile opens its setup.
            Button { isMainSetupPresented = true } label: {
                VStack(spacing: 6) {
                    Image(systemName: "crown")
                        .font(.system(size: 19))
                        .foregroundColor(Color.lookSecondary)
                        .frame(width: 56, height: 56)
                        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("FillNeutral")))
                    Text("Set up your main bot")
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .multilineTextAlignment(.center)
                }
                .padding(.horizontal, 8)
                .padding(.top, 10)
                .padding(.bottom, 8)
                .frame(width: 132)
                .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .stroke(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
                .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            }
            .buttonStyle(.plain)
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
            .padding(.bottom, 8)
        }
    }

    // MARK: - Promoted

    /// Up to three promoted bots under the main bot (the roster's pins), then
    /// a Promote slot. Nothing to promote and nothing promoted: no row.
    @ViewBuilder
    private var promotedRow: some View {
        let candidates = listBots
        if !promoted.isEmpty || !candidates.isEmpty {
            HStack(alignment: .top, spacing: 4) {
                ForEach(Array(promoted.enumerated()), id: \.element.id) { index, bot in
                    VStack(spacing: 4) {
                        Button { onOpenBot(bot.id) } label: {
                            LiveBotStatusAvatar(bot: bot, size: 60, tiled: true)
                                .scaleEffect(scrubScale(index))
                                .overlay(alignment: .top) {
                                    if scrubIndex == index {
                                        Text(bot.botDisplayName)
                                            .font(.system(size: 11, weight: .semibold))
                                            .foregroundColor(Color("BgPrimary"))
                                            .lineLimit(1)
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 3)
                                            .background(Capsule().fill(Color("TextPrimary")))
                                            .fixedSize()
                                            .offset(y: -34)
                                            .transition(.opacity)
                                            .accessibilityHidden(true)
                                    }
                                }
                                .zIndex(scrubIndex == index ? 1 : 0)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Open \(bot.botDisplayName)")
                        BotNameText(bot.botDisplayName, size: 11)
                            .font(.system(size: 11, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                    }
                    .frame(width: 84)
                    .overlay(alignment: .topTrailing) {
                        Menu {
                            Button { store.togglePin(bot.id) } label: { Label("Unpromote", systemImage: "pin.slash") }
                        } label: {
                            Image(systemName: "ellipsis")
                                .font(.system(size: 10, weight: .bold))
                                .foregroundColor(Color.lookTertiary)
                                .frame(width: 20, height: 20)
                                .background(Circle().fill(Color("BgPanel")))
                                .overlay(Circle().stroke(Color("BorderSubtle")))
                                .frame(width: 32, height: 32)
                                .contentShape(Rectangle())
                        }
                        .offset(x: 6, y: -8)
                        .accessibilityLabel("More for \(bot.botDisplayName)")
                    }
                }
                if promoted.count < Self.maxPromoted {
                    Menu {
                        Section("Promoted bots sit here, up to \(Self.maxPromoted).") {
                            if candidates.isEmpty {
                                Text("No other bots to promote yet.")
                            } else {
                                ForEach(candidates) { bot in
                                    Button(bot.botDisplayName) { store.togglePin(bot.id) }
                                }
                            }
                        }
                    } label: {
                        VStack(spacing: 4) {
                            Image(systemName: "plus")
                                .font(.system(size: 13))
                                .foregroundColor(Color.lookTertiary)
                                .frame(width: 60, height: 60)
                                .overlay(Circle().stroke(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [3, 3])))
                            Text("Promote")
                                .font(.system(size: 11, weight: .medium))
                                .foregroundColor(Color.lookTertiary)
                        }
                        .frame(width: 84)
                    }
                    .accessibilityLabel("Promote a bot")
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8)
            .padding(.bottom, 8)
            // Touch and hold, then slide along the row: the avatar under the finger grows
            // and names itself. A plain tap still opens the bot.
            .simultaneousGesture(
                LongPressGesture(minimumDuration: 0.25)
                    .sequenced(before: DragGesture(minimumDistance: 0))
                    .onChanged { value in
                        guard case .second(true, let drag?) = value else { return }
                        // Items are 84pt wide with 4pt gaps, inside 8pt padding.
                        let raw = Int(((drag.location.x - 8) / 88).rounded(.down))
                        let index = min(max(raw, 0), max(promoted.count - 1, 0))
                        guard promoted.indices.contains(index), index != scrubIndex else { return }
                        UISelectionFeedbackGenerator().selectionChanged()
                        withAnimation(reduceMotion ? nil : .spring(response: 0.25, dampingFraction: 0.8)) { scrubIndex = index }
                    }
                    .onEnded { _ in
                        withAnimation(reduceMotion ? nil : .spring(response: 0.3, dampingFraction: 0.85)) { scrubIndex = nil }
                    }
            )
        }
    }

    /// The focused avatar grows and its neighbours ease down a little.
    private func scrubScale(_ index: Int) -> CGFloat {
        guard let focus = scrubIndex else { return 1 }
        return focus == index ? 1.3 : 0.92
    }

    // MARK: - Sections

    private func sectionHeader(_ title: String, expanded: Binding<Bool>, onTitle: (() -> Void)? = nil,
                               addLabel: String? = nil, onAdd: (() -> Void)? = nil) -> some View {
        HStack(spacing: 0) {
            Button {
                withAnimation(.easeOut(duration: 0.16)) { expanded.wrappedValue.toggle() }
            } label: {
                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundColor(Color.lookTertiary)
                    .rotationEffect(.degrees(expanded.wrappedValue ? 90 : 0))
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(expanded.wrappedValue ? "Collapse \(title.lowercased())" : "Expand \(title.lowercased())")
            Button {
                if let onTitle { onTitle() } else {
                    withAnimation(.easeOut(duration: 0.16)) { expanded.wrappedValue.toggle() }
                }
            } label: {
                Text(title.uppercased())
                    .font(.system(size: 11, weight: .semibold))
                    .tracking(0.66)
                    .foregroundColor(Color.lookTertiary)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if let onAdd {
                Button(action: onAdd) {
                    Image(systemName: "plus")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundColor(Color.lookTertiary)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(addLabel ?? "Add")
            }
        }
    }

    private var botsSection: some View {
        VStack(alignment: .leading, spacing: 0) {
            sectionHeader("Bots", expanded: $botsExpanded, addLabel: "Create bot") { isNewBotPresented = true }
            if botsExpanded {
                if bots.isEmpty {
                    Button { isNewBotPresented = true } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            EmptyArt(kind: .gizzi, size: .panel)
                            Text("No bots yet. Create a bot")
                                .font(.system(size: 12.5))
                                .foregroundColor(Color.lookTertiary)
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44, alignment: .leading)
                    }
                    .buttonStyle(.plain)
                } else {
                    let groups = railGroups
                    ForEach(groups.folders) { folder in
                        folderSection(folder)
                    }
                    if !groups.notInProject.isEmpty {
                        Text("Not in a project")
                            .font(.system(size: 11, weight: .semibold))
                            .tracking(0.66)
                            .foregroundColor(Color.lookTertiary)
                            .padding(.horizontal, 12)
                            .frame(minHeight: 32, alignment: .leading)
                        ForEach(groups.notInProject) { bot in
                            botRow(bot)
                        }
                    }
                }
            }
        }
    }

    /// A project folder: caret, label, "+" (new thread in this project), then its bots.
    private func folderSection(_ folder: RailFolder) -> some View {
        RailFolderBox(
            projectId: folder.project.id,
            title: folder.project.title,
            waiting: folder.project.counts.waiting,
            addMenu: {
                if folder.bots.count == 1, let only = folder.bots.first {
                    Button { startThread(only, in: folder.project) } label: { Label("New thread with \(only.botDisplayName)", systemImage: "plus") }
                } else {
                    ForEach(folder.bots) { bot in
                        Button(bot.botDisplayName) { startThread(bot, in: folder.project) }
                    }
                }
            },
            onTitleLongPress: { onOpen(.project(folder.project)) }
        ) {
            ForEach(folder.bots) { bot in botRow(bot) }
        }
    }

    /// ProjectBotLauncher: a new session adopted as a thread in the project, then its chat.
    private func startThread(_ bot: AgentRecord, in project: BotProjectSummary) {
        guard startingFolderBot == nil else { return }
        startingFolderBot = bot.id
        Haptics.light()
        Task {
            defer { startingFolderBot = nil }
            do {
                let sessionId = try await store.newThreadSession(for: bot)
                ProjectFolderStore.shared.remember(sessionId: sessionId, projectId: project.id)
                try? await BotProjectClient.shared.adoptThread(botId: bot.id, title: "New thread", sessionId: sessionId, projectId: project.id)
                onOpen(.chat(botId: bot.id, sessionId: sessionId))
            } catch {
                railError = "Couldn't start \(bot.botDisplayName) on a new thread. Try again."
            }
        }
    }

    /// One bot (R77, as the desktop BotRailRow): avatar with its status dot, name,
    /// relative time, the status line of its latest live session, and a Needs-you badge.
    private func botRow(_ bot: AgentRecord) -> some View {
        let latest = latestLiveThread(bot.id)
        let waitingCount = store.waitingCount(for: bot.id)
        let waiting = waitingCount > 0 || BotStatusStore.shared.needsAttention(for: bot.id)
        let working = !waiting && (store.workingCount(for: bot.id) > 0 || BotStatusStore.shared.isWorking(for: bot.id))
        let line = latest.map { $0.statusLine?.nilIfBlank ?? $0.displayTitle } ?? bot.botTagline
        return Button { onOpenBot(bot.id) } label: {
            HStack(spacing: 12) {
                LiveBotStatusAvatar(bot: bot, size: 60, tiled: true)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        BotNameText(bot.botDisplayName, size: 15)
                            .font(.system(size: 15, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        if let at = latest?.lastActivityAt {
                            Text(BotTime.short(at))
                                .font(.system(size: 11))
                                .monospacedDigit()
                                .foregroundColor(Color.lookTertiary)
                        }
                    }
                    HStack(spacing: 6) {
                        Text(line.isEmpty ? (working ? "Working" : "No sessions yet") : line)
                            .font(.system(size: 12.5))
                            .foregroundColor(waiting ? Theme.statusWarning : Color.lookSecondary)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                        if waiting {
                            Text(waitingCount > 1 ? "\(waitingCount) need you" : "Needs you")
                                .font(.system(size: 10.5, weight: .semibold))
                                .foregroundColor(Theme.statusWarning)
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Capsule().fill(Theme.statusWarning.opacity(0.14)))
                                .lineLimit(1)
                                .fixedSize()
                        }
                    }
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .sessionHold(id: latest?.currentSessionId ?? "", title: bot.botDisplayName, actions: botHoldActions(bot, sessionId: latest?.currentSessionId))
        .accessibilityLabel(bot.botDisplayName + (waiting ? ", needs you" : working ? ", working" : ""))
    }

    private func emptyLine(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundColor(Color.lookTertiary)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
    }

    // MARK: - Helpers

    private struct BotHoldShare: Identifiable {
        let id: String
        let title: String
        let messages: [MessageRecord]
    }

    /// A bot row: Pin is the rail's Promote; Share sends its latest chat.
    /// Bots have no rename, archive or move here (those live in the bot's settings).
    private func botHoldActions(_ bot: AgentRecord, sessionId: String?) -> SessionHoldActions {
        SessionHoldActions(
            isPinned: store.isPinned(bot.id),
            onPin: { Haptics.selection(); store.togglePin(bot.id) },
            onShare: sessionId == nil ? nil : { shareBotChat(bot, sessionId: sessionId ?? "") }
        )
    }

    private func shareBotChat(_ bot: AgentRecord, sessionId: String) {
        Haptics.light()
        Task {
            do {
                let all = try await AgentChatClient().listMessages(sessionId: sessionId)
                let records = all.map { MessageRecord(id: $0.id, role: $0.role, content: $0.content) }
                shareTarget = BotHoldShare(id: sessionId, title: bot.botDisplayName, messages: records)
            } catch {
                railError = "Couldn't load the chat with \(bot.botDisplayName) to share: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

}

/// One project folder in the Bots rail: caret, label, "+" menu; the fold state is
/// stored per project id (default open). The label opens the project on long press.
private struct RailFolderBox<AddMenu: View, Content: View>: View {
    let title: String
    let waiting: Int
    let addMenu: AddMenu
    let onTitleLongPress: () -> Void
    let content: Content
    @AppStorage private var expanded: Bool

    init(projectId: String, title: String, waiting: Int,
         @ViewBuilder addMenu: () -> AddMenu, onTitleLongPress: @escaping () -> Void,
         @ViewBuilder content: () -> Content) {
        self.title = title
        self.waiting = waiting
        self.addMenu = addMenu()
        self.onTitleLongPress = onTitleLongPress
        self.content = content()
        _expanded = AppStorage(wrappedValue: true, "allternit-rail-bot-folder-\(projectId)")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Button { withAnimation(.easeOut(duration: 0.16)) { expanded.toggle() } } label: {
                    HStack(spacing: 0) {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                            .foregroundColor(Color.lookTertiary)
                            .rotationEffect(.degrees(expanded ? 90 : 0))
                            .frame(width: 32, height: 44)
                        Image(systemName: "folder")
                            .font(.system(size: 13))
                            .foregroundColor(Color.lookSecondary)
                            .padding(.trailing, 8)
                        Text(title)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(Color.lookSecondary)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                    }
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .simultaneousGesture(LongPressGesture(minimumDuration: 0.45).onEnded { _ in onTitleLongPress() })
                .accessibilityLabel(expanded ? "Collapse \(title)" : "Expand \(title)")
                Menu { addMenu } label: {
                    Image(systemName: "plus")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundColor(Color.lookTertiary)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("New thread in \(title)")
            }
            if expanded { content }
        }
    }
}

/// Per-group read marks for the Group chats row's unread count (the ai rail's
/// lastReadAt): unread = bot messages newer than the mark. `GroupChatView`
/// marks a room read when it shows; unmarked rooms are seeded as read.
enum GroupReadMarks {
    static let key = "allternit-group-read-marks"

    private static func decode(_ json: String) -> [String: Double] {
        (try? JSONDecoder().decode([String: Double].self, from: Data(json.utf8))) ?? [:]
    }

    private static func write(_ marks: [String: Double]) {
        if let data = try? JSONEncoder().encode(marks), let s = String(data: data, encoding: .utf8) {
            UserDefaults.standard.set(s, forKey: key)
        }
    }

    static func markRead(_ groupId: String) {
        var marks = decode(UserDefaults.standard.string(forKey: key) ?? "")
        marks[groupId] = Date().timeIntervalSince1970
        write(marks)
    }

    static func seed(_ groups: [BotGroupChat]) {
        var marks = decode(UserDefaults.standard.string(forKey: key) ?? "")
        var changed = false
        for g in groups where marks[g.id] == nil {
            let newest = g.log.compactMap { BotTime.date($0.timestamp)?.timeIntervalSince1970 }.max()
            marks[g.id] = newest ?? Date().timeIntervalSince1970
            changed = true
        }
        if changed { write(marks) }
    }

    static func unread(in groups: [BotGroupChat], json: String) -> Int {
        let marks = decode(json)
        return groups.reduce(0) { total, g in
            guard let mark = marks[g.id] else { return total }
            return total + g.log.filter { $0.from == "bot" && (BotTime.date($0.timestamp)?.timeIntervalSince1970 ?? 0) > mark }.count
        }
    }
}

/// "Set up your main bot" (PrimaryBotSetupDialog, phone layout BotSetupPhone):
/// dot-word MAIN BOT title, a large character stage, look tiles (A:// as it
/// comes, or one of your bots, + New bot, Import), then Set up / Not now.
/// The main bot sits at the top of the Bots rail.
struct MainBotSetupSheet: View {
    let bots: [AgentRecord]
    let onDone: (String) -> Void
    /// "+ New bot": the caller closes this sheet and opens its own creator.
    var onNewBot: (() -> Void)? = nil

    @Environment(\.dismiss) private var dismiss
    @State private var selectedId = "primary"
    @State private var busy = false
    @State private var done = false
    @State private var error: String?

    private var selectedBot: AgentRecord? { bots.first { $0.id == selectedId } }
    private var selectedName: String { selectedBot?.botDisplayName ?? "A://" }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    VStack(alignment: .leading, spacing: 10) {
                        Text("Bots \u{00B7} main bot")
                            .font(.system(size: 12, weight: .medium))
                            .foregroundColor(Color.lookSecondary)
                            .padding(.horizontal, 10).padding(.vertical, 4)
                            .background(Capsule().fill(Color("FillNeutral")))
                        BlockText("MAIN BOT", height: 26, isHeader: true)
                    }
                    stage
                    VStack(spacing: 8) {
                        tile(id: "primary", title: "A://", subtitle: "Allternit's own main bot", bot: nil)
                        ForEach(bots) { bot in
                            tile(id: bot.id, title: bot.botDisplayName, subtitle: bot.botTagline, bot: bot)
                        }
                        if let onNewBot {
                            Button {
                                Haptics.light()
                                dismiss()
                                onNewBot()
                            } label: {
                                HStack(spacing: 12) {
                                    Image(systemName: "plus")
                                        .font(.system(size: 16, weight: .semibold))
                                        .foregroundColor(Color("TextPrimary"))
                                        .frame(width: 40, height: 40)
                                        .background(Circle().fill(Color("FillNeutral")))
                                    Text("New bot").font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                                    Spacer(minLength: 0)
                                    Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold))
                                        .foregroundColor(Color.lookTertiary)
                                }
                                .padding(.horizontal, 14).padding(.vertical, 10)
                                .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous)
                                    .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(busy)
                        }
                    }
                    if let error {
                        Text(error).font(.footnote).foregroundColor(Theme.statusError)
                    }
                }
                .padding(.horizontal, 20)
                .padding(.top, 22)
                .padding(.bottom, 16)
            }
            VStack(spacing: 8) {
                // Pinned above the buttons so the whole line always shows.
                Text("Your main bot sits at the top of the Bots rail and is your first stop for anything.")
                    .font(.system(size: 14))
                    .foregroundColor(Color.lookSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.bottom, 4)
                if done {
                    Label("Main bot set \u{00B7} Pinned to the top of the Bots rail.", systemImage: "checkmark.circle.fill")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 50)
                } else {
                    Button {
                        setUp()
                    } label: {
                        HStack(spacing: 8) {
                            if busy { ProgressView().tint(Color("BgPrimary")) }
                            BotNameText("Set up \(selectedName)", size: 16, ink: "BgPrimary").font(.system(size: 16, weight: .semibold))
                        }
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 50)
                        .background(Capsule().fill(Color("TextPrimary")))
                    }
                    .buttonStyle(.plain)
                    .disabled(busy)
                    Button("Not now") { dismiss() }
                        .font(.system(size: 15, weight: .medium))
                        .foregroundColor(Color.lookSecondary)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .disabled(busy)
                }
            }
            .padding(.horizontal, 20)
            .padding(.bottom, 12)
        }
        .background(Color("BgPrimary").ignoresSafeArea())
    }

    /// The large character stage: the chosen look, big.
    private var stage: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 24, style: .continuous).fill(Color("FillNeutral"))
            Group {
                if let bot = selectedBot {
                    BotAvatarView(bot: bot, size: 112, live: true)
                } else {
                    AllternitOrbView(state: .idle, size: 96, label: "A://")
                }
            }
            .id(selectedId)
            .transition(.opacity)
        }
        .frame(height: 150)
        .animation(.easeOut(duration: 0.18), value: selectedId)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Main bot look: \(selectedName)")
    }

    private func tile(id: String, title: String, subtitle: String, bot: AgentRecord?) -> some View {
        let on = selectedId == id
        return Button {
            Haptics.light()
            selectedId = id
        } label: {
            HStack(spacing: 12) {
                if let bot {
                    BotAvatarView(bot: bot, size: 40)
                } else {
                    AllternitOrbView(state: .idle, size: 26, label: "A://")
                        .frame(width: 40, height: 40)
                        .background(Circle().fill(Color("FillNeutral")))
                }
                VStack(alignment: .leading, spacing: 2) {
                    BotNameText(title, size: 15).font(.system(size: 15, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    if !subtitle.isEmpty {
                        Text(subtitle).font(.system(size: 12.5)).foregroundColor(Color.lookSecondary).lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 20))
                    .foregroundColor(on ? Color("TextPrimary") : Color.lookTertiary)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Color("FillNeutral")))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(on ? Color("TextPrimary") : Color.clear, lineWidth: 1.5))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func setUp() {
        busy = true
        error = nil
        let id = selectedId
        Task {
            do {
                let roster = (try? await MeetAgentsAPI.roster()) ?? []
                let botId: String
                if id == "primary" {
                    botId = try await MeetMainBot.setUpPrimary(name: nil, avatar: nil, dress: false, bots: roster)
                } else {
                    try await MeetMainBot.set(id, in: roster)
                    botId = id
                }
                busy = false
                done = true
                try? await Task.sleep(nanoseconds: 900_000_000)
                dismiss()
                onDone(botId)
            } catch {
                busy = false
                self.error = "Couldn't set the main bot: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }
}

private extension String {
    var nilIfBlank: String? {
        let t = trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }
}

/// Group chats: ONE row directly above the ACI row in the drawer's pinned bottom block: icon,
/// label, total unread (hidden at 0, 99+), "+". A tap opens Group chats.
struct BotsGroupChatsRow: View {
    let onOpen: (BotRoute?) -> Void
    @ObservedObject private var store = BotModeStore.shared
    @AppStorage(GroupReadMarks.key) private var groupMarksJSON = ""

    private var groupUnread: Int { GroupReadMarks.unread(in: store.groups, json: groupMarksJSON) }

    var body: some View {
        HStack(spacing: 0) {
            Button { onOpen(.groups) } label: {
                HStack(spacing: QuietSessionRowMetrics.session.gap) {
                    Image(systemName: "person.3")
                        .font(.system(size: 16))
                        .foregroundColor(Color.lookSecondary)
                        .frame(width: 20)
                    Text("Group chats")
                        .font(.system(size: QuietSessionRowMetrics.session.titleSize))
                        .foregroundColor(Color("TextPrimary"))
                    if groupUnread > 0 {
                        Text(groupUnread > 99 ? "99+" : "\(groupUnread)")
                            .font(.system(size: 11, weight: .semibold))
                            .monospacedDigit()
                            .foregroundColor(Color("BgPrimary"))
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(Capsule().fill(Color("TextPrimary")))
                    }
                    Spacer(minLength: 0)
                }
                .padding(.leading, 12)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(groupUnread > 0 ? "Group chats, \(groupUnread) unread" : "Group chats")
            Button { onOpen(.groups) } label: {
                Image(systemName: "plus")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundColor(Color.lookTertiary)
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("New group chat")
        }
        .padding(.horizontal, 14)
        .background(Color("BgPrimary"))
        .overlay(alignment: .top) {
            LinearGradient(colors: [Color("BgPrimary").opacity(0), Color("BgPrimary")],
                           startPoint: .top, endPoint: .bottom)
                .frame(height: 22)
                .offset(y: -22)
                .allowsHitTesting(false)
        }
    }
}
