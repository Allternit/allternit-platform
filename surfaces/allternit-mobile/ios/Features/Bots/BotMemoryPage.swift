import SwiftUI

// The bot's Memory page (Shell IA M6 option 1, 2I1-5; web BotMemoryPage.tsx).
// Opened by the Memory tile on the bot page (BotSummaryTiles) and by the
// Memory row of the bot settings hub (BotSettingsHubCard): both open
// BotRoute.memory, so no new tab. Same capsule as Settings › Memory
// (Search · Summary | Saved · Ask/Add), scoped to this bot (`?bot=<id>`).
// - Summary: four tiles lead (About <bot> and About you open Saved at their
//   group; Files opens the bot's personality files, SOUL included; Behavior
//   opens the bot's own Behavior), then the Upkeep lines (Sleep, Memory
//   Drive), then "What <bot> knows" (the bot's SUMMARY.md) with the pinned
//   Ask or update box.
// - Saved: the bot's saved list in two groups. "About <bot>" is what the bot
//   keeps under its own principal (store `bot`, with Share with every bot);
//   "About you" is the rest. The memory map, Tidy now and stored sizes sit
//   under the list.

struct BotMemoryPage: View {
    let bot: AgentRecord
    @EnvironmentObject private var navigator: BotNavigator

    private enum Sheet: String, Identifiable {
        case sleep, drive, files
        var id: String { rawValue }
    }

    @StateObject private var upkeep = MemoryUpkeepModel()
    @StateObject private var summary: MemorySummaryModel
    @StateObject private var saved: SavedMemoriesModel

    @State private var tab: MemoryHubTab = .summary
    @State private var query = ""
    @State private var searching = false
    @State private var sheet: Sheet? = nil
    @State private var focusGroup: String? = nil
    @State private var filesTile: String? = nil
    @State private var behaviorTile: String? = nil
    @State private var stored: BotSummary? = nil
    @State private var mapOpen = false
    @State private var tidying = false
    @State private var notice: String? = nil
    @State private var addDraft = ""
    @State private var adding = false
    @FocusState private var askFocused: Bool
    @FocusState private var addFocused: Bool

    /// Personality files in the order the Files tile names them.
    private static let fileOrder = ["SOUL", "AGENTS", "USER", "TOOLS", "HEARTBEAT"]

    init(bot: AgentRecord) {
        self.bot = bot
        _summary = StateObject(wrappedValue: MemorySummaryModel(botId: bot.id))
        _saved = StateObject(wrappedValue: SavedMemoriesModel(botId: bot.id))
    }

    private var name: String { bot.botDisplayName }

    var body: some View {
        ScrollViewReader { proxy in
            DockingTitleScrollView(title: "Memory", chrome: .navigationBar) {
                VStack(alignment: .leading, spacing: 0) {
                    switch tab {
                    case .summary: summaryTab
                    case .saved: savedTab
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 20)
            }
            .onChange(of: saved.state) { _, state in
                guard state == .ready, let g = focusGroup else { return }
                scroll(proxy, to: g)
            }
            .onChange(of: tab) { _, now in
                guard now == .saved, saved.state == .ready, let g = focusGroup else { return }
                scroll(proxy, to: g)
            }
        }
        .refreshable { await reloadAll() }
        .safeAreaInset(edge: .bottom, spacing: 0) { pinnedBar }
        .background(Color("BgPrimary"))
        .dockLeadingReserve(PhoneHeaderMetrics.toolbarLeadEnd)
        .dockTrailingReserve(MemoryCapsuleBar.reserve)
        .phoneTopSearch(active: $searching, query: $query, placeholder: "Search \(name)'s memory")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                MemoryCapsuleBar(tab: $tab, searchLabel: "Search \(name)'s memory", busy: summary.regenerating,
                                 onSearch: { searching = true }) {
                    if tab == .summary { askFocused = true } else { addFocused = true }
                }
            }
        }
        .sheet(item: $sheet, onDismiss: {
            upkeep.paused = false
            Task {
                await upkeep.load()
                await loadFilesTile()
            }
        }) { which in
            switch which {
            case .sleep: MemorySleepSheet()
            case .drive: MemoryDriveSheet()
            case .files: BotWorkspaceFilesSheet(agent: bot)
            }
        }
        .task {
            summary.onChanged = { Task { await saved.reload() } }
            saved.onChanged = { Task { await summary.reload() } }
            await reloadAll()
        }
        .task { await upkeep.pollWhileSleeping() }
        // Back from the bot's Behavior page: show what it saved.
        .onAppear { Task { await loadBehaviorTile() } }
        #if DEBUG
        .accessibilityIdentifier("bot-memory-page")
        #endif
    }

    private func scroll(_ proxy: ScrollViewProxy, to group: String) {
        focusGroup = nil
        withAnimation(.easeOut(duration: 0.25)) { proxy.scrollTo("memory-group-\(group)", anchor: .top) }
    }

    // MARK: Summary

    @ViewBuilder private var summaryTab: some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
            tile("About \(name)", icon: "person.crop.square", value: countText(own: true)) { openSaved("bot") }
            tile("About you", icon: "person", value: countText(own: false)) { openSaved("you") }
            tile("Files", icon: "doc.text", value: filesTile) { sheet = .files }
            tile("Behavior", icon: "slider.horizontal.3", value: behaviorTile) { navigator.open(.botSettings(bot.id, .behavior)) }
        }
        MemoryStatusStrip(lines: [
            MemoryStatusLine(id: "sleep", name: "Sleep", icon: "moon.zzz", text: upkeep.sleep,
                             attention: upkeep.sleepAttention, live: upkeep.sleeping) {
                upkeep.paused = true
                sheet = .sleep
            },
            MemoryStatusLine(id: "drive", name: "Memory Drive", icon: "externaldrive", text: upkeep.drive,
                             attention: upkeep.driveAttention) { sheet = .drive },
        ], title: "Upkeep")
        .padding(.top, 20)
        Text("What \(name) knows")
            .font(.headline)
            .foregroundColor(Color("TextPrimary"))
            .padding(.top, 24)
            .padding(.bottom, 8)
        MemorySummaryBody(
            model: summary, query: query,
            emptyHint: "What \(name) learns in its chats, and what you ask it to remember, shows up here as a short summary. Use Ask to tell it something."
        )
    }

    private func openSaved(_ group: String) {
        focusGroup = group
        withAnimation(.easeOut(duration: 0.16)) { tab = .saved }
    }

    /// "n saved", "Sign in", "Needs an update", "Needs a computer", "Couldn't load"; nil while loading.
    private func countText(own: Bool) -> String? {
        switch saved.state {
        case .loading: return nil
        case .ready:
            let mine = saved.rows.filter(\.isBotOwn).count
            return "\(own ? mine : saved.rows.count - mine) saved"
        case .failure(.signedOut): return "Sign in"
        case .failure(.oldRuntime): return "Needs an update"
        case .failure(.noEngine): return "Needs a computer"
        case .failure: return "Couldn't load"
        }
    }

    private func tile(_ title: String, icon: String, value: String?, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                BotGlyphTile(systemImage: icon, size: 30)
                Text(title)
                    .font(.body.weight(.semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Group {
                    if let value {
                        Text(value).foregroundColor(Color("TextTertiary"))
                    } else {
                        RoundedRectangle(cornerRadius: 4).fill(Color("FillNeutral")).frame(width: 64, height: 10)
                    }
                }
                .font(.footnote)
                .lineLimit(2)
                .frame(minHeight: 14, alignment: .leading)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(value.map { "\(title), \($0)" } ?? title)
    }

    // MARK: Saved

    @ViewBuilder private var savedTab: some View {
        SavedMemoriesList(
            model: saved, query: query,
            groups: [
                SavedMemoryGroup(id: "bot", label: "About \(name)") { $0.isBotOwn },
                SavedMemoryGroup(id: "you", label: "About you") { _ in true },
            ],
            emptyHint: "What \(name) learns about itself and about you is saved here. Use Add to save one yourself.",
            rowAction: { row in
                guard row.isBotOwn else { return nil }
                return AnyView(
                    Button {
                        Haptics.light()
                        Task { await share(row) }
                    } label: {
                        Image(systemName: "person.2")
                            .font(.system(size: 14))
                            .foregroundColor(Color("TextTertiary"))
                            .frame(width: 32, height: 32)
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Share with every bot")
                )
            }
        )
        HStack(spacing: 8) {
            Button(mapOpen ? "Close map" : "Open map") { withAnimation(.easeOut(duration: 0.2)) { mapOpen.toggle() } }
                .buttonStyle(.bordered)
            Button(tidying ? "Tidying…" : "Tidy now") { Task { await tidy() } }
                .buttonStyle(.bordered)
                .disabled(tidying)
        }
        .font(.subheadline)
        .padding(.top, 20)
        if mapOpen {
            ImpactMapView(
                botId: bot.id,
                openAction: { BotMapOpen.action(bot: bot, navigator: navigator, item: $0) },
                onChanged: { Task { await saved.reload() } }
            )
            .padding(.top, 12)
        }
        if stored != nil {
            VStack(alignment: .leading, spacing: 8) {
                Text("Stored memory").font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary"))
                StoredMemorySizes(summary: stored).font(.subheadline)
            }
            .padding(.top, 20)
        }
    }

    // MARK: Pinned bar

    @ViewBuilder private var pinnedBar: some View {
        switch tab {
        case .summary:
            MemoryPinnedBar(notice: notice) {
                MemoryAskBar(model: summary, focused: $askFocused, placeholder: "Ask or update what \(name) knows")
            }
        case .saved:
            MemoryPinnedBar(notice: notice) {
                MemoryInputRow(text: $addDraft, placeholder: "Something \(name) should always know…",
                               label: "New memory", sendLabel: "Remember", busy: adding, focused: $addFocused) {
                    Task { await add() }
                }
            }
        }
    }

    // MARK: Loading and actions

    @MainActor
    private func reloadAll() async {
        // Models are main-actor classes: hand them to the child tasks, not the view.
        let (u, m, v) = (upkeep, summary, saved)
        async let one: Void = u.load()
        async let two: Void = m.reload()
        async let three: Void = v.reload()
        await loadFilesTile()
        await loadBehaviorTile()
        await loadStored()
        _ = await (one, two, three)
    }

    @MainActor
    private func loadStored() async {
        stored = try? await HermesClient.shared.summary(botId: bot.id)
    }

    @MainActor
    private func loadFilesTile() async {
        do {
            let files = try await AgentClient().listWorkspaceFiles(agentId: bot.id)
            let names = Set(files.map { (($0.path as NSString).lastPathComponent as NSString).deletingPathExtension.uppercased() })
            let shown = Self.fileOrder.filter { names.contains($0) }
            if shown.isEmpty { filesTile = "Not set up yet" }
            else if shown.count > 3 { filesTile = shown.prefix(3).joined(separator: ", ") + " +\(shown.count - 3)" }
            else { filesTile = shown.joined(separator: ", ") }
        } catch is CancellationError {
        } catch {
            filesTile = "Personality files"
        }
    }

    @MainActor
    private func loadBehaviorTile() async {
        do {
            let b = try await BotSettingsClient.behavior(botId: bot.id)
            behaviorTile = b.setsOwn
                ? UserBehaviorStyle(stops: b.stops, instructions: b.instructions).line
                : "Inherits Gizzi"
        } catch is CancellationError {
        } catch {
            switch MemoryHubFailure.from(error) {
            case .signedOut: behaviorTile = "Sign in"
            case .oldRuntime: behaviorTile = "Needs an update"
            case .noEngine: behaviorTile = "Needs a computer"
            case .failed: behaviorTile = "Couldn't load"
            }
        }
    }

    @MainActor
    private func share(_ row: SavedMemory) async {
        do {
            try await MemoryHubClient.shareWithEveryBot(id: row.id)
            notice = "Shared with every bot: “\(String(row.text.prefix(60)))”"
            await saved.reload()
        } catch {
            notice = "Couldn't share that entry."
        }
    }

    @MainActor
    private func tidy() async {
        tidying = true
        defer { tidying = false }
        do {
            let r = try await MemoryHubClient.tidyBotMemory(botId: bot.id)
            notice = r.merged > 0 || r.dropped > 0 ? "Tidied: \(r.merged) merged, \(r.dropped) removed." : "Nothing to tidy."
            await saved.reload()
            await summary.reload()
        } catch {
            notice = "Couldn't tidy the memory right now."
        }
    }

    @MainActor
    private func add() async {
        let text = addDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        adding = true
        notice = nil
        defer { adding = false }
        do {
            try await BotModeClient.shared.addMemory(botId: bot.id, content: text)
            addDraft = ""
            notice = "Added to memory."
            await saved.reload()
            await summary.reload()
        } catch {
            notice = "Couldn't save that. Try again."
        }
    }
}
