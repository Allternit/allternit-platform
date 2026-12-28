import SwiftUI
import UIKit

/// A bot chat (allternit-ai src/views/bots/BotChatSessionView.tsx), hosted
/// on the shared chat stack: `ChatContentView` + `ChatViewModel` (agent
/// session SSE via AgentChatClient). With no explicit session it opens the
/// bot's main chat, recovering it before ever creating one
/// (BotModeStore.mainChatSessionId).
///
/// The phone thread header (ThreadHeader.tsx, phone): Back, the bot chip in
/// the middle (avatar with its status dot, name, what it is doing; a tap
/// opens the bot page) and ⋯ with the rest. The chat opens on the bot's live
/// stage (BotChatStage); a swipe up or a send flies it into the chip's
/// avatar. The composer is the thread composer: the thread's tabs in the
/// tray above the card (BotThreadTopDeck: the open thread · Threads · Tasks
/// · Bot) and the compact deck (Agent mode · Plugins · Artifacts) under it.
struct BotChatSessionView: View {
    let bot: AgentRecord
    let explicitSessionId: String?

    enum DeckTab: Hashable { case thread, threads, tasks, bot }

    @StateObject private var viewModel = ChatViewModel()
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var status = BotStatusStore.shared
    @ObservedObject private var desktop = BotDesktopStore.shared
    @ObservedObject private var colors = BotColorStore.shared
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @ObservedObject private var looks = BotLookStore.shared
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @ObservedObject private var folders = ProjectFolderStore.shared
    @ObservedObject private var registry = RuntimeRegistryStore.shared
    @ObservedObject private var hubStore = AgentHubStore.shared
    /// People who joined through this bot's invite (BotCallButton); the ⋯
    /// menu's Call on the Threads and Tasks tabs.
    @ObservedObject private var calls = InappCallStore.shared
    @State private var isCallChooserPresented = false
    /// The View switch (Allternit / Runtime) and the look (terminal /
    /// desktop), saved to `config.agentView`; nil until changed here.
    @State private var viewChoice: String? = nil
    @State private var lookChoice: String? = nil
    @State private var viewSaveError: String? = nil
    @EnvironmentObject private var navigator: BotNavigator
    @State private var isCustomizePresented = false
    @State private var isEditFormPresented = false
    @State private var isAccountPresented = false
    @State private var isDetailsPresented = false
    @State private var threadEnvironment: ThreadEnvironment? = nil
    @State private var threadEnvironmentState: BotThreadDetailsSheet.LoadState = .loading
    #if DEBUG
    @State private var isAccentDebugPresented = false
    @State private var debugAccent = BotAccentPalette.graphite
    #endif
    @State private var isDeleteConfirmPresented = false
    @State private var deleteError: String?
    @State private var sessionId: String? = nil
    @State private var resolveError: String? = nil
    @State private var deckTab: DeckTab = .thread
    @State private var actionError: String? = nil
    @State private var isActing = false
    /// The bot has flown off its stage into the thread top.
    @State private var docked = false
    /// Threads and Tasks tabs (FEEDBACK 101-102): the dot-word title has
    /// started docking, so the header shows ‹ · small avatar · title · capsule.
    @State private var listDocking = false
    /// The tabs' Search · Filter · Layout · New capsule.
    @State private var listSearching = false
    @State private var listQuery = ""
    @State private var listStatus: String? = nil
    @State private var tasksFolded = false
    /// The same stored layout as the other bot thread overviews.
    @AppStorage("allternit.session-overview.layout.bot-threads") private var threadsLayoutRaw = OverviewLayout.list.rawValue
    @AppStorage("allternit.session-overview.layout.bot-tasks") private var tasksLayoutRaw = OverviewLayout.list.rawValue
    @Environment(\.dismiss) private var dismiss
    @ReducedMotion private var reduceMotion

    private var isMainChat: Bool { explicitSessionId == nil }

    private var thread: BotThread? {
        guard let sessionId else { return nil }
        return store.threads.first { $0.currentSessionId == sessionId }
    }

    /// The bot project this thread belongs to.
    private var threadProjectId: String? {
        thread?.projectId ?? sessionId.flatMap { ProjectFolderStore.shared.project(forSession: $0) }
    }

    /// The project's folder, shown in the thread as Code threads show theirs.
    private var folderLabel: some View {
        Group {
            if let threadProjectId, let folder = folders.folder(for: threadProjectId) {
                HStack(spacing: 4) {
                    Image(systemName: "folder").font(.system(size: 10.5))
                    Text(folder.name).font(.system(size: 11.5)).lineLimit(1)
                }
                .foregroundColor(Color.lookSecondary)
                .padding(.horizontal, 8)
                .padding(.vertical, 2)
                .background(Capsule().fill(Color("BgPanel")))
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Working folder: \(folder.path)")
            }
        }
    }

    /// The bot stands on its stage (the thread tab, not yet docked).
    private var onStage: Bool { deckTab == .thread && !docked && sessionId != nil && runtimeTokens == nil }

    private var placeholder: String {
        switch deckTab {
        case .threads: return "Start a new thread…"
        case .tasks: return "Ask for a task in this thread…"
        default: return thread != nil && !isMainChat ? "Steer this thread…" : "Message \(bot.botDisplayName)…"
        }
    }

    /// This bot's background: its own look, else Settings (Plain when off).
    /// The bot's look: the open Look sheet's draft, else `botProfile.stage`, else the device copy.
    private var look: BotLook { looks.resolve(bot: bot, backdrops: backdrops) }
    private var backdropVariant: String { look.variant }
    private var lookScheme: ColorScheme {
        guard let own = look.color else { return systemScheme }
        return BotAccentPalette.prefersLightText(on: own) ? .dark : .light
    }
    @Environment(\.colorScheme) private var systemScheme
    @Environment(\.activeLook) private var activeLook

    private var lookPage: LookScreen {
        LookScreen(surface: .bot, scope: .bot(bot.id), botStage: looks.stage(for: bot),
                   colors: [colors.hex(for: bot)].compactMap { $0 })
    }

    var body: some View {
        content
            // A Look background colour decides the text: light text on a dark colour, dark text
            // on a light one, whatever the app theme (a light Mist page in dark mode stays readable).
            .environment(\.colorScheme, activeLook == nil ? lookScheme : systemScheme)
            // The bot's colour: a wash at the top of its chat (and its bar), your
            // bubbles, and the drawer while this chat is open. With a stage
            // background the screens above draw only the wash over it.
            .background {
                if activeLook != nil {
                    LookPageBackground(today: .clear)
                } else if let own = look.color {
                    // The Look's background colour is the page; the look draws over it.
                    ZStack {
                        Color(hex: own)
                        if backdropVariant != "plain" {
                            StageBackdropView(variant: backdropVariant, colors: [colors.hex(for: bot)], veilColor: Color(hex: own))
                        }
                    }
                    .ignoresSafeArea()
                } else if backdropVariant == "plain" {
                    BotWashedBackground().ignoresSafeArea()
                } else {
                    StageBackdropView(variant: backdropVariant, colors: [colors.hex(for: bot)]).ignoresSafeArea()
                }
            }
            .environment(\.botTint, colors.hex(for: bot))
            .claimsBotTint(bot.id)
            // The phone thread header (ThreadHeader, phone): round Back · bot
            // chip · ⋯, drawn by the view instead of the system bar.
            .toolbar(.hidden, for: .navigationBar)
            .safeAreaInset(edge: .top, spacing: 0) { threadTop }
            .backdropTouches(backdropVariant != "plain")
            .environment(\.backdropUnderneath, activeLook != nil || backdropVariant != "plain")
            .lookOnGlass()
            .lookScreen(lookPage)
            .publishesRailBackdrop(activeLook != nil || backdropVariant == "plain" ? nil : RailBackdropStore.Look(
                colors: [colors.hex(for: bot)].compactMap { $0 }, variant: backdropVariant, mode: .bots))
            .sheet(isPresented: $isDetailsPresented) {
                if let thread {
                    BotThreadDetailsSheet(
                        title: thread.displayTitle,
                        status: thread.status,
                        kind: thread.kind,
                        botName: bot.botDisplayName,
                        orderedBy: thread.kind == "task" ? thread.orderedBy : nil,
                        environmentState: threadEnvironmentState,
                        environment: threadEnvironment,
                        resolvable: thread.kind == "task" && thread.group != "resolved" && thread.status != "proposed",
                        acting: isActing,
                        onResolve: { act(thread, .resolve) })
                        .task(id: thread.id) {
                            threadEnvironmentState = .loading
                            do {
                                threadEnvironment = try await ThreadsClient.shared.environment(threadId: thread.id)
                                threadEnvironmentState = .loaded
                            } catch {
                                threadEnvironmentState = .failed
                            }
                        }
                } else {
                    // No thread behind this chat: still show the bot, never a blank sheet.
                    BotThreadDetailsSheet(
                        title: bot.botDisplayName, status: "", kind: "chat", botName: bot.botDisplayName,
                        environmentState: .loaded, environment: nil, resolvable: false, acting: false, onResolve: {})
                }
            }
            .sheet(isPresented: $isAccountPresented) {
                BotAccountSheet(bot: currentBot, sessionId: sessionId, isStreaming: viewModel.isStreaming)
            }
            .sheet(isPresented: $isEditFormPresented) {
                EditBotSheet(botId: bot.id) { Task { await store.refreshAll() } }
            }
            .confirmationDialog("Delete \(bot.botDisplayName)?", isPresented: $isDeleteConfirmPresented, titleVisibility: .visible) {
                Button(holdTitle: "Delete bot", role: .destructive) { deleteBot() }
            } message: {
                Text("Its chats, routines and files go with it. This can't be undone.")
            }
            .alert("Couldn't delete the bot", isPresented: Binding(get: { deleteError != nil }, set: { if !$0 { deleteError = nil } })) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(deleteError ?? "")
            }
            .sheet(isPresented: $isCustomizePresented) {
                CustomizePanel(target: .bot(id: bot.id, screen: lookPage), tab: .this)
            }
            .background(KeepsSwipeBack())
            #if DEBUG
            .sheet(isPresented: $isAccentDebugPresented) {
                ScrollView { BotAccentPicker(accent: debugAccent) { debugAccent = $0 }.padding(16) }
                    .presentationDetents([.medium])
            }
            // `-open-bot-look 1` / `-open-bot-edit 1`: open Customize or the edit form (screenshots).
            .task {
                try? await Task.sleep(nanoseconds: 1_500_000_000)
                if UserDefaults.standard.string(forKey: "open-bot-look") != nil { isCustomizePresented = true }
                if UserDefaults.standard.string(forKey: "open-bot-edit") != nil { isEditFormPresented = true }
                if UserDefaults.standard.string(forKey: "open-bot-account") != nil { isAccountPresented = true }
                if UserDefaults.standard.string(forKey: "open-bot-accent") != nil { isAccentDebugPresented = true }
            }
            #endif
            .task {
                status.subscribe(botId: bot.id)
                desktop.fetchStatusIfNeeded(botId: bot.id)
                await resolve()
            }
            .task { await InappCallStore.shared.loadCallableContacts(botId: bot.id) }
            .onChange(of: threadProjectId, initial: true) { _, projectId in viewModel.threadProjectId = projectId }
            .onDisappear { status.unsubscribe(botId: bot.id) }
            .onChange(of: viewModel.transientError) { _, error in
                // A main-chat pin whose session is gone: drop it so the next
                // open recovers or recreates (web resolveCanonicalChatSession).
                if isMainChat, let error, error.hasPrefix("Couldn't load the conversation") {
                    store.forgetMainChat(for: bot.id)
                }
            }
            // Sending (a prompt, a suggestion, a hand-off) flies the bot up.
            .onChange(of: viewModel.isStreaming) { _, streaming in
                if streaming { dock() }
            }
            .onChange(of: sessionId) { _, _ in docked = false }
            .onChange(of: deckTab) { _, _ in
                // Each tab opens at rest, with no search or filter left over.
                listDocking = false
                listSearching = false
                listQuery = ""
                listStatus = nil
            }
            .alert("Something went wrong", isPresented: Binding(
                get: { actionError != nil }, set: { if !$0 { actionError = nil } }
            )) {
                Button("OK", role: .cancel) { actionError = nil }
            } message: { Text(actionError ?? "") }
    }

    /// The flight between the stage and the thread top (FLIGHT: 0.44s).
    private var flight: Animation? {
        reduceMotion ? nil : .timingCurve(0.65, 0, 0.35, 1, duration: 0.44)
    }

    private func showAccount() {
        Haptics.light()
        isAccountPresented = true
    }

    private func dock() {
        guard !docked else { return }
        withAnimation(flight) { docked = true }
    }

    private func undock() {
        withAnimation(flight) {
            deckTab = .thread
            docked = false
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        switch deckTab {
        case .thread:
            chat
        case .threads:
            VStack(spacing: 0) {
                // The standard view frame (FEEDBACK 101): the dot-word THREADS
                // with the capsule on its rest row, docking into the header.
                BotThreadsOverview(botId: bot.id, title: "Threads", showsTitleRow: false,
                                   externalQuery: listQuery, statusFilter: listStatus,
                                   onOpen: { open($0) },
                                   dockChrome: listDockChrome, dockOptions: listDockOptions,
                                   layoutOptions: Self.threadsLayouts)
                    .dockTrailingReserve(listTrailingReserve)
                BotTabComposer(placeholder: placeholder, topDeck: AnyView(deck), onSend: startThread)
                    .environment(\.chatBot, bot)
                    .environment(\.chatBotOpen, { other in navigator.open(.chat(botId: other.id, sessionId: nil)) })
            }
        case .tasks:
            VStack(spacing: 0) {
                // Same frame as Threads (FEEDBACK 102): dot-word TASKS + capsule.
                BotThreadTasksView(bot: bot, currentSessionId: sessionId, onOpen: { open($0) },
                                   dockTitle: "Tasks", dockChrome: listDockChrome, dockOptions: listDockOptions,
                                   showsProgressLine: true, query: listQuery, statusFilter: listStatus,
                                   stepsFolded: tasksFolded,
                                   layout: OverviewLayout(stored: tasksLayoutRaw) ?? .list)
                    .dockTrailingReserve(listTrailingReserve)
                BotTabComposer(placeholder: placeholder, topDeck: AnyView(deck)) { text in
                    // A task asked for here goes into this thread's chat.
                    deckTab = .thread
                    viewModel.sendMessage(text)
                }
                .environment(\.chatBot, bot)
                .environment(\.chatBotOpen, { other in navigator.open(.chat(botId: other.id, sessionId: nil)) })
            }
        case .bot:
            VStack(spacing: 0) {
                BotPageView(bot: bot,
                            onOpenThreads: { deckTab = .threads },
                            onOpenTasks: { deckTab = .tasks })
                // The Bot tab is the bot's own page, not a chat: only the
                // deck stays, to switch back. The tabs fit the width, so no
                // sideways scroll.
                deck.padding(.horizontal, 8)
                .frame(maxWidth: .infinity, minHeight: 46, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 16).fill(Color("BgPanel")))
                .overlay(RoundedRectangle(cornerRadius: 16).stroke(Color("BorderSubtle")))
                .padding(.horizontal, 14)
                .padding(.top, 6)
                .padding(.bottom, 8)
            }
        }
    }

    @ViewBuilder
    private var chat: some View {
        if let sessionId {
            VStack(spacing: 0) {
                ChatContentView(sessionId: sessionId, viewModel: viewModel,
                                composerTopDeck: AnyView(deck), composerPlaceholder: placeholder,
                                transcriptHeader: onStage ? AnyView(stage(sessionId: sessionId)) : nil,
                                hidesStageHint: stageHasCards(sessionId: sessionId),
                                hidesTranscriptForGreeting: onStage && stageGreeting(sessionId: sessionId) != nil)
                    .environment(\.chatBot, bot)
                    .environment(\.chatBotOnStage, onStage)
                    .environment(\.chatBotOpen, { other in navigator.open(.chat(botId: other.id, sessionId: nil)) })
                    // The Runtime view draws over the chat, which stays mounted:
                    // remounting it reloads the session and stops a running reply.
                    .opacity(runtimeTokens == nil ? 1 : 0)
                    .allowsHitTesting(runtimeTokens == nil)
                    .accessibilityHidden(runtimeTokens != nil)
                    .overlay {
                        if let runtime = threadRuntime, let tokens = runtimeTokens {
                            RuntimeLookView(
                                runtime: runtime, tokens: tokens,
                                messages: viewModel.messages, isStreaming: viewModel.isStreaming,
                                onSend: { text in
                                    let models = ModelStore.shared
                                    viewModel.sendMessage(text, runtimeModelId: models.didManuallySelectModel ? models.selectedModelId : nil,
                                                          effort: models.effortForSend)
                                },
                                onStop: { viewModel.stopStreaming() }
                            )
                            .transition(reduceMotion ? .identity : .opacity)
                        }
                    }
            }
            .safeAreaInset(edge: .top, spacing: 0) {
                if threadLooks.isEmpty == false { viewSwitch }
            }
        } else if let resolveError {
            FriendlyStateView(
                style: .error,
                icon: "exclamationmark.bubble",
                title: "Couldn't open \(bot.botDisplayName)",
                message: resolveError,
                actionTitle: "Try again",
                action: { Task { await resolve() } }
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            VStack(spacing: 12) {
                BotAvatarView(bot: bot, size: 72, live: true)
                ProgressView()
                BotNameText("Opening \(bot.botDisplayName)…", size: 13, ink: "TextSecondary")
                    .font(.footnote)
                    .foregroundColor(Color.lookSecondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// The bot's stage: hero, status, Needs you, Plan. It is the top of the
    /// chat's own scroll, so the plan shows in full and scrolls with the page.
    private func stage(sessionId: String) -> some View {
        BotChatStage(
            bot: bot,
            statusLine: stageStatus,
            working: status.isWorking(for: bot.id) || viewModel.isStreaming,
            needs: store.threads(for: bot.id).filter { $0.group == "waiting" && $0.currentSessionId != sessionId },
            suggestions: store.threads(for: bot.id).filter { $0.status == "proposed" },
            onOpen: { open($0) },
            onApprove: { act($0, .approve) },
            onDecline: { act($0, .decline) },
            onHandoff: { text, files in viewModel.sendMessage(text, attachments: files) },
            onDock: dock,
            sessionId: sessionId,
            liveSteps: viewModel.isStreaming
                ? BotStageLiveModel.liveSteps(viewModel.messages.last { $0.role == "assistant" })
                : [],
            onStop: viewModel.isStreaming ? { viewModel.stopStreaming() } : nil,
            // Take over: the bot's computer, as the web opens its computer pane.
            onTakeOver: { navigator.open(.botComputer(bot.id)) },
            greeting: stageGreeting(sessionId: sessionId),
            onAvatar: showAccount
        )
    }

    /// The bot's main chat before anyone speaks: its hello (the stored first
    /// message, else the bot's greeting) goes under the avatar as a bubble
    /// (web BotChatSessionView `greeting`, transcript empty).
    private func stageGreeting(sessionId: String) -> String? {
        guard store.canonicalChatIds[bot.id] == sessionId, !viewModel.isStreaming,
              !viewModel.messages.contains(where: { $0.role == "user" }) else { return nil }
        let replies = viewModel.messages.filter { $0.role == "assistant" }
        guard replies.count <= 1 else { return nil }
        let stored = replies.first?.content.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return stored.isEmpty ? currentBot.botGreeting : stored
    }

    /// Needs-you, suggestions or a plan are showing: the empty-chat hint stays out.
    private func stageHasCards(sessionId: String) -> Bool {
        let threads = store.threads(for: bot.id)
        if threads.contains(where: { ($0.group == "waiting" && $0.currentSessionId != sessionId) || $0.status == "proposed" }) { return true }
        let thread = threads.first { $0.currentSessionId == sessionId }
        return !BotStageLiveModel.visibleSteps(thread?.todo).isEmpty
    }

    /// Under the bot on its stage: what it is doing, or nothing when idle.
    private var stageStatus: String? {
        let live = liveText
        return live.live ? live.text : nil
    }

    // MARK: - View switch (Allternit / Runtime)

    /// The freshest copy of the bot (a picker save refreshes the hub row).
    private var currentBot: AgentRecord { hubStore.agents.first { $0.id == bot.id } ?? bot }

    private var savedAgentView: [String: JSONValue] { currentBot.config?["agentView"]?.jObject ?? [:] }

    /// The thread's runtime, from the bot's brain (contract normalizer).
    private var threadRuntime: RuntimeEntry? {
        let brain = RuntimeRegistry.resolveRuntime(currentBot.config?["botBrain"]?.jObject ?? [:], in: registry.runtimes)
        return registry.runtime(brain["runtime"]?.jString)
    }

    /// Looks the runtime has; none (Allternit) means no switch.
    private var threadLooks: [String] { RuntimeLookTokens.looks(threadRuntime) }

    private var viewMode: String {
        let v = viewChoice ?? savedAgentView["view"]?.jString ?? "allternit"
        // Split is not offered on a phone; a saved Split shows the Runtime view.
        return v == "split" ? "runtime" : v
    }

    private var lookMode: String {
        let want = lookChoice ?? savedAgentView["look"]?.jString ?? threadRuntime?.defaultLook ?? "terminal"
        return threadLooks.contains(want) ? want : (threadLooks.first ?? "terminal")
    }

    /// The look to draw, only while the Runtime view is on.
    private var runtimeTokens: RuntimeLookTokens? {
        guard viewMode == "runtime", deckTab == .thread else { return nil }
        return RuntimeLookTokens.of(threadRuntime, look: lookMode)
    }

    private var viewSwitch: some View {
        HStack(spacing: 8) {
            Text(threadRuntime?.name ?? "")
                .font(.footnote)
                .foregroundColor(Color.lookTertiary)
                .lineLimit(1)
            Spacer(minLength: 4)
            if viewMode == "runtime", threadLooks.count > 1 {
                Picker("Look", selection: Binding(get: { lookMode }, set: { saveView(view: viewMode, look: $0) })) {
                    Image(systemName: "terminal").accessibilityLabel("Terminal").tag("terminal")
                    Image(systemName: "macwindow").accessibilityLabel("Desktop").tag("desktop")
                }
                .pickerStyle(.segmented)
                .frame(width: 96)
                .accessibilityLabel("Look")
            }
            Picker("View", selection: Binding(get: { viewMode }, set: { saveView(view: $0, look: lookMode) })) {
                Text("Allternit").tag("allternit")
                Text("Runtime").tag("runtime")
            }
            .pickerStyle(.segmented)
            .fixedSize()
            .accessibilityLabel("View")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 4)
        .frame(minHeight: 44)
        .overlay(alignment: .bottomLeading) {
            if let viewSaveError {
                Text(viewSaveError)
                    .font(.caption2)
                    .foregroundColor(Theme.statusWarning)
                    .padding(.horizontal, 14)
                    .offset(y: 12)
                    .accessibilityAddTraits(.isStaticText)
            }
        }
    }

    /// Shows the choice at once and saves it to `config.agentView` (whole
    /// config, unknown keys kept), as the picker's View switch does.
    private func saveView(view: String, look: String) {
        Haptics.selection()
        withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.2)) {
            viewChoice = view
            lookChoice = look
        }
        viewSaveError = nil
        var config = currentBot.config ?? [:]
        config["agentView"] = .object(["view": .string(view), "look": .string(look)])
        let id = bot.id
        Task {
            do {
                try await hubStore.updateAgent(id: id, config: config)
            } catch {
                viewSaveError = "Couldn't save the view. \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    // MARK: - Deck

    private var deckThreadName: String {
        if isMainChat { return "Main chat" }
        if let title = thread?.displayTitle, !title.isEmpty { return title }
        return "Thread"
    }

    /// The thread's tabs (Desktop BotThreadTopDeck, item 64), in the tray
    /// above the composer card: the open thread · Threads · Tasks · Bot, each
    /// with its icon, 13 pt, 2 pt apart. All four always fit on one line: the
    /// open thread's tab shrinks and truncates (never under 60 pt), the other
    /// three keep their size, so Bot is never cut off.
    private var deck: some View {
        let waiting = store.waitingCount(for: bot.id)
        return DeckTabsFit(spacing: 2) {
            deckButton(.thread, label: deckThreadName, icon: { Image(systemName: "bubble.left") }, truncates: true)
                .layoutValue(key: DeckTabShrinks.self, value: true)
            deckButton(.threads, label: "Threads", icon: { Image(systemName: "bubble.left.and.bubble.right") },
                       dot: waiting > 0 ? waiting : nil)
            deckButton(.tasks, label: "Tasks", icon: { Image(systemName: "checklist") }, meta: thread?.progressLabel)
            deckButton(.bot, label: "Bot", icon: { DeckBotGlyph() })
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Bot thread")
    }

    private func deckButton<Icon: View>(_ tab: DeckTab, label: String, @ViewBuilder icon: () -> Icon,
                                        truncates: Bool = false, meta: String? = nil, dot: Int? = nil) -> some View {
        let on = deckTab == tab
        return Button { deckTab = tab } label: {
            HStack(spacing: 6) {
                icon()
                    .font(.system(size: 12, weight: on ? .semibold : .regular))
                    .frame(width: 14, height: 14)
                    .accessibilityHidden(true)
                Text(label)
                    .font(.system(size: 13, weight: on ? .semibold : .regular))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    // The open thread's name: at most 120 pt, less when the row
                    // is short of room (DeckTabsFit offers it what is left).
                    .frame(maxWidth: truncates ? DeckTabsLayout.labelMax : nil, alignment: .leading)
                    .fixedSize(horizontal: !truncates, vertical: false)
                if let meta {
                    Text(meta)
                        .font(.system(size: 11).monospacedDigit())
                        .foregroundColor(Color.lookTertiary)
                }
                if let dot {
                    Circle().fill(Theme.statusWarning).frame(width: 6, height: 6)
                        .accessibilityLabel("\(dot) waiting on you")
                }
            }
            .foregroundColor(on ? Color("TextPrimary") : Color.lookSecondary)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            // 26 pt drawn, so the row clears the chip on the card's top
            // border; the touch area still reaches 44 pt tall.
            .frame(minHeight: 26)
            // Liquid glass on the selected tab only (Shell IA M5); solid under Reduce Transparency.
            .background {
                if on {
                    if reduceTransparency {
                        RoundedRectangle(cornerRadius: 8).fill(Color("BorderStrong"))
                    } else {
                        Color.clear.glassSurface(cornerRadius: 8)
                    }
                }
            }
            .contentShape(DeckTabHitShape())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? [.isSelected] : [])
    }

    // MARK: - Header

    /// What the bot is doing now (live-status.ts), else "Ready".
    private var liveText: (text: String, waiting: Bool, live: Bool) {
        if let thread, thread.group == "waiting" {
            return (thread.statusLine ?? "Needs you", true, true)
        }
        if status.needsAttention(for: bot.id) { return ("Needs you", true, true) }
        if let thread, thread.group == "working" {
            return (thread.statusLine ?? "Working", false, true)
        }
        if status.isWorking(for: bot.id) { return ("Working", false, true) }
        return ("Ready", false, false)
    }

    /// Round Back, the bot chip in the middle (avatar, name, what it is
    /// doing; a tap opens the Bot tab), and ⋯ with everything else. On the
    /// Threads and Tasks tabs, once the title docks: ‹ · small avatar · the
    /// docked title (drawn by the page) · the tab's capsule. Search takes the
    /// row's place while it is open.
    private var threadTop: some View {
        Group {
            if isListTab && (listSearching || !listQuery.isEmpty) {
                listSearchRow
            } else {
                HStack(spacing: 8) {
                    Button { dismiss() } label: {
                        Image(systemName: "chevron.left")
                            .font(.system(size: 16, weight: .bold))
                            .modifier(ThreadRoundButton())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Back")
                    botChip
                    Spacer(minLength: 0)
                    // The standard top-right capsule, always in the top row.
                    if isListTab {
                        listCapsule
                    } else {
                        HStack(spacing: 6) {
                            BotCallButton(botId: bot.id, style: .round)
                            threadMenu
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.top, 4)
                .padding(.bottom, 6)
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: listDocked)
                .overlay(alignment: .bottom) {
                    // The open thread's folder; the Threads and Tasks lists are not one thread.
                    if !isListTab { folderLabel.offset(y: 14).allowsHitTesting(false) }
                }
            }
        }
    }

    // MARK: - Threads / Tasks frame

    private var isListTab: Bool { deckTab == .threads || deckTab == .tasks }
    private var listDocked: Bool { isListTab && listDocking }

    /// Threads and Tasks tab layouts: List · Grid · Deck (Eoj 12-05: Deck added back).
    private static let threadsLayouts: [OverviewLayout] = OverviewLayout.allCases
    /// The small avatar before the docked title.
    private static let dockAvatar: CGFloat = 24
    /// Search · Filter · Layout · New.
    /// Search · Filter · Layout (+ Fold on Tasks). No New: the composer starts a thread.
    private var listCapsuleIcons: Int { deckTab == .tasks ? 4 : 3 }

    /// The header row is drawn by this view (no nav bar), so the title docks
    /// as an overlay: the layer starts at the status bar and the row sits right
    /// under it, centred on the row's 44 pt controls (4 pt top padding),
    /// starting 12 pt after ‹ (12 + 44) and the small avatar (8 + 24).
    private var listDockChrome: DockChrome {
        .overlayBelowStatusBar(barOffset: 4 + PhoneHeaderMetrics.barHeight / 2,
                               leading: 12 + 44 + 8 + Self.dockAvatar + PolishTokens.dockLeadGap)
    }

    /// The docked title stops left of the capsule (its 12 pt inset included).
    private var listTrailingReserve: CGFloat {
        PhoneHeaderMetrics.capsuleWidth(icons: listCapsuleIcons) + 12
    }

    /// The capsule on the title's rest row, the header swap and the bot's
    /// backdrop running on under the header.
    private var listDockOptions: DockPageOptions {
        DockPageOptions(onDocking: { listDocking = $0 },
                        showsBackdrop: true)
    }

    private var listNoun: String { deckTab == .tasks ? "tasks" : "threads" }

    /// The tab's capsule: Search · Filter · Layout · New.
    private var listCapsule: some View {
        PhoneHeaderCapsule {
            PhoneCapsuleIcon(systemName: "magnifyingglass", label: "Search \(listNoun)") { listSearching = true }
            Menu {
                ForEach(BotSessionsScreen.statuses, id: \.label) { option in
                    Button { listStatus = option.id } label: {
                        if listStatus == option.id { Label(option.label, systemImage: "checkmark") }
                        else { Label(option.label, systemImage: option.icon) }
                    }
                }
                if deckTab == .tasks {
                    Divider()
                    Button {
                        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.16)) { tasksFolded.toggle() }
                    } label: {
                        Label(tasksFolded ? "Unfold all steps" : "Fold all steps",
                              systemImage: tasksFolded ? "list.bullet.indent" : "list.bullet")
                    }
                }
            } label: {
                Image(systemName: "slider.horizontal.3")
                    .font(.system(size: 17))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: PhoneHeaderMetrics.capsuleIcon, height: PhoneHeaderMetrics.barHeight)
                    .overlay(alignment: .topTrailing) {
                        if listStatus != nil { PhoneRoundDot().offset(x: -7, y: 9) }
                    }
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Filter \(listNoun)")
            if deckTab == .tasks {
                PhoneViewButton(raw: $tasksLayoutRaw, fallback: .list, options: Self.threadsLayouts)
            } else {
                PhoneViewButton(raw: $threadsLayoutRaw, fallback: .list, options: Self.threadsLayouts)
            }
        }
    }

    /// Search in the header row's place (the Bots pattern), the same height.
    private var listSearchRow: some View {
        HStack(spacing: 0) {
            ProjectsSearchField(query: $listQuery, placeholder: "Search \(listNoun)")
            Button("Cancel") {
                listQuery = ""
                listSearching = false
            }
            .font(.system(size: 16))
            .foregroundColor(Color("TextPrimary"))
            .frame(minHeight: 44)
            .padding(.trailing, 16)
            .padding(.bottom, 6)
        }
        .padding(.top, 4)
    }

    /// The bot pill: avatar and name only. On the Threads and Tasks tabs it
    /// shrinks to the bare avatar once the title docks (the capsule on the
    /// right never moves); with Reduce Motion the swap is instant.
    private var botChip: some View {
        let live = liveText
        let compact = listDocked
        return HStack(spacing: compact ? 0 : 8) {
            // The bot's spot in the thread top: empty while it stands on its
            // stage; once docked, a tap opens its card (plan usage, account).
            // ⋯ › Show brings it back out.
            Button(action: showAccount) {
                BotAvatarView(bot: bot, size: compact ? Self.dockAvatar : 28)
                    .overlay(alignment: .bottomTrailing) {
                        if !compact {
                            Circle()
                                .fill(live.waiting ? Theme.statusWarning : live.live ? Theme.statusInfo : Color.lookTertiary)
                                .frame(width: 8, height: 8)
                                .overlay(Circle().stroke(Color("BgPanel"), lineWidth: 2))
                                .offset(x: 2, y: 2)
                        }
                    }
                    .opacity(onStage ? 0 : 1)
                    .scaleEffect(onStage ? 0.4 : 1)
            }
            .buttonStyle(.plain)
            .disabled(onStage)
            .accessibilityLabel("\(bot.botDisplayName), usage and account")
            .accessibilityHidden(onStage)
            if !compact {
                Button { deckTab = .bot } label: {
                    BotNameText(bot.botDisplayName, size: 14)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Open \(bot.botDisplayName), \(live.text)")
                .transition(.opacity)
            }
        }
        .padding(.leading, compact ? 0 : 6)
        .padding(.trailing, compact ? 0 : 14)
        .padding(.vertical, 4)
        .frame(minHeight: 40)
        .background(Capsule().fill(Color("BgPanel").opacity(compact ? 0 : 0.88)))
        .overlay(Capsule().stroke(Color("BorderSubtle").opacity(compact ? 0 : 1)))
        .shadow(color: .black.opacity(compact ? 0 : 0.06), radius: 4, y: 1)
        .layoutPriority(-1)
    }

    /// ⋯: everything else — computer, switch thread, the stage, Go ahead /
    /// Not now on a suggestion, Resolve, bot settings.
    private var threadMenu: some View {
        Menu {
            if isListTab && !callContacts.isEmpty {
                Button { isCallChooserPresented = true } label: {
                    Label("Call…", systemImage: "phone")
                }
                .disabled(calls.active != nil)
            }
            Button { navigator.open(.botComputer(bot.id)) } label: {
                Label(desktop.entry(for: bot.id)?.status?.status == .running ? "Computer · running" : "Computer",
                      systemImage: "desktopcomputer")
            }
            if store.bots.contains(where: { $0.id != bot.id }) {
                Menu("Switch bot") {
                    ForEach(store.bots.filter { $0.id != bot.id }, id: \.id) { other in
                        Button(other.botDisplayName) { navigator.open(.chat(botId: other.id, sessionId: nil)) }
                    }
                }
            }
            Button { deckTab = .threads } label: {
                Label("Switch thread", systemImage: "list.bullet")
            }
            Button { undock() } label: {
                Label("Show \(bot.botDisplayName)", systemImage: "sparkles")
            }
            if let thread {
                if thread.status == "proposed" {
                    Button { act(thread, .approve) } label: { Label("Go ahead", systemImage: "play") }
                    Button { act(thread, .decline) } label: { Label("Not now", systemImage: "xmark") }
                }
                // Runs on, Tools and Resolve live in Details, not the header (Shell IA D3).
                Button { isDetailsPresented = true } label: { Label("Details", systemImage: "info.circle") }
            }
            Button { isCustomizePresented = true } label: {
                Label("Customize", systemImage: "paintbrush")
            }
            Button { isEditFormPresented = true } label: {
                Label("Edit bot", systemImage: "pencil")
            }
            // The same Bot page the bot chip and the deck's Bot tab open, in
            // this view (web: the gear sets the deck to Bot), not a second page.
            Button { deckTab = .bot } label: {
                Label("Bot settings", systemImage: "gearshape")
            }
            // The main bot can't be deleted here (web BotActionsMenu).
            if !bot.isPrimaryTemplateBot {
                Button(role: .destructive) { isDeleteConfirmPresented = true } label: {
                    Label("Delete bot", systemImage: "trash")
                }
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 16, weight: .bold))
                .modifier(ThreadRoundButton())
        }
        .disabled(isActing)
        .accessibilityLabel("Thread actions")
        // The same chooser as BotCallButton: who to ring, over the free in-app path.
        .confirmationDialog("Call on Allternit", isPresented: $isCallChooserPresented, titleVisibility: .visible) {
            ForEach(callContacts) { contact in
                Button(contact.label) {
                    Task { await calls.call(contact, botId: bot.id) }
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Free calls with people who joined through this bot's invite.")
        }
    }

    private var callContacts: [InappCallsClient.Contact] { calls.callableContacts[bot.id] ?? [] }

    private func deleteBot() {
        isActing = true
        Task {
            defer { isActing = false }
            do {
                try await AgentHubStore.shared.deleteAgent(id: bot.id)
                await store.refreshAll()
                dismiss()
            } catch {
                deleteError = FriendlyErrorMessage.from(error.localizedDescription)
            }
        }
    }

    private enum ThreadAction { case approve, decline, resolve }

    private func act(_ thread: BotThread, _ action: ThreadAction) {
        isActing = true
        Task {
            defer { isActing = false }
            do {
                switch action {
                case .approve: try await store.approve(thread)
                case .decline: try await store.decline(thread)
                case .resolve: try await store.resolve(thread)
                }
            } catch {
                switch action {
                case .approve: actionError = "Couldn't start it. Try again."
                case .decline: actionError = "Couldn't close the suggestion. Try again."
                case .resolve: actionError = "Couldn't resolve the thread. Try again."
                }
            }
        }
    }

    // MARK: - Actions

    /// From the Threads tab, what you type starts a new thread.
    private func startThread(_ text: String) async throws {
        let id = try await store.newThreadSession(for: bot, title: BotLaunchpadView.projectTitle(from: text))
        try await BotModeClient.shared.sendUserMessage(sessionId: id, text: text)
        navigator.open(.chat(botId: bot.id, sessionId: id))
        await store.refreshThreads()
    }

    /// A thread picked from the Threads tab opens in its own chat.
    private func open(_ thread: BotThread) {
        // A thread with no chat yet opens its waiting page.
        guard let id = thread.currentSessionId else { return navigator.openThread(thread) }
        if id == sessionId {
            deckTab = .thread
        } else {
            navigator.open(.chat(botId: bot.id, sessionId: id))
        }
    }

    private func resolve() async {
        resolveError = nil
        if let explicitSessionId {
            sessionId = explicitSessionId
            return
        }
        do {
            sessionId = try await store.mainChatSessionId(for: bot)
        } catch is CancellationError {
        } catch {
            resolveError = FriendlyErrorMessage.from(error.localizedDescription)
        }
    }
}

/// The phone thread header's round buttons (PHONE_ROUND_BUTTON): 40pt,
/// hairline, the panel at 88%, a soft shadow.
struct ThreadRoundButton: ViewModifier {
    func body(content: Content) -> some View {
        content
            .foregroundColor(Color("TextPrimary"))
            .frame(width: 40, height: 40)
            .background(Circle().fill(Color("BgPanel").opacity(0.88)))
            .overlay(Circle().stroke(Color("BorderSubtle")))
            .shadow(color: .black.opacity(0.06), radius: 4, y: 1)
            .frame(width: 44, height: 44)
            .contentShape(Circle())
    }
}

/// Keeps the edge swipe back working on a pushed screen that hides the
/// system bar (SwiftUI turns it off with the bar). Only pops when there is
/// somewhere to go back to.
struct KeepsSwipeBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Controller { Controller() }
    func updateUIViewController(_ controller: Controller, context: Context) {}

    final class Controller: UIViewController, UIGestureRecognizerDelegate {
        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            navigationController?.interactivePopGestureRecognizer?.isEnabled = true
            navigationController?.interactivePopGestureRecognizer?.delegate = self
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            (navigationController?.viewControllers.count ?? 0) > 1
        }
    }
}

// MARK: - Deck tabs fit

/// Marks the one deck tab that gives way when the row is short of room.
private struct DeckTabShrinks: LayoutValueKey {
    static let defaultValue = false
}

/// The bot thread's tabs on one line that always fits the width offered:
/// every tab at its own size, except the one marked `DeckTabShrinks`, which
/// gets what is left (never under `shrinkMin`), so its label truncates and
/// the tabs after it (Bot last) are never cut off.
private struct DeckTabsLayout: Layout {
    static let shrinkMin: CGFloat = 60
    static let labelMax: CGFloat = 120
    var spacing: CGFloat
    /// The width to fit when the parent offers none (a sideways ScrollView).
    var fallbackWidth: CGFloat?

    private func widths(_ proposal: ProposedViewSize, _ subviews: Subviews) -> [CGFloat] {
        var widths = subviews.map { $0.sizeThatFits(.unspecified).width }
        guard let shrink = subviews.firstIndex(where: { $0[DeckTabShrinks.self] }) else { return widths }
        let offered = proposal.width.flatMap { $0.isFinite ? $0 : nil } ?? fallbackWidth
        guard let offered else { return widths }
        let gaps = spacing * CGFloat(max(0, subviews.count - 1))
        let others = widths.indices.filter { $0 != shrink }.reduce(CGFloat(0)) { $0 + widths[$1] }
        widths[shrink] = min(widths[shrink], max(Self.shrinkMin, offered - gaps - others))
        return widths
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let widths = widths(proposal, subviews)
        let height = zip(subviews, widths)
            .map { $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height }
            .max() ?? 0
        let gaps = spacing * CGFloat(max(0, subviews.count - 1))
        return CGSize(width: widths.reduce(0, +) + gaps, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        // Placed by the width actually given, which is what sizeThatFits returned.
        let widths = widths(ProposedViewSize(width: bounds.width, height: bounds.height), subviews)
        var x = bounds.minX
        for (subview, width) in zip(subviews, widths) {
            subview.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading,
                          proposal: ProposedViewSize(width: width, height: nil))
            x += width + spacing
        }
    }
}

/// `DeckTabsLayout` wherever the tray puts it: a fixed-width tray offers the
/// width; a sideways ScrollView offers none, so the row fits the scroll
/// view's visible width less the padding either side of the row.
private struct DeckTabsFit<Content: View>: View {
    var spacing: CGFloat
    @ViewBuilder let content: () -> Content
    @State private var scrollWidth: CGFloat? = nil

    var body: some View {
        DeckTabsLayout(spacing: spacing, fallbackWidth: scrollWidth) { content() }
            .onGeometryChange(for: CGFloat?.self) { proxy in
                // In this view's space: minX is minus the row's leading inset.
                guard let visible = proxy.bounds(of: .scrollView) else { return nil }
                return visible.width - 2 * max(0, -visible.minX)
            } action: { scrollWidth = $0 }
    }
}

/// A deck tab's touch area: its own width, at least 44 pt tall.
private struct DeckTabHitShape: Shape {
    func path(in rect: CGRect) -> Path {
        Path(rect.insetBy(dx: 0, dy: -max(0, (44 - rect.height) / 2)))
    }
}

/// The Bot tab's robot (Desktop Phosphor Robot): a rounded head with two
/// eyes and an antenna, drawn in the text colour. SF Symbols has no robot.
private struct DeckBotGlyph: View {
    var body: some View {
        Canvas { ctx, size in
            let w = size.width, h = size.height
            let head = CGRect(x: w * 0.1, y: h * 0.3, width: w * 0.8, height: h * 0.62)
            ctx.stroke(Path(roundedRect: head, cornerRadius: w * 0.16), with: .foreground, lineWidth: 1.1)
            var antenna = Path()
            antenna.move(to: CGPoint(x: w / 2, y: head.minY))
            antenna.addLine(to: CGPoint(x: w / 2, y: h * 0.1))
            ctx.stroke(antenna, with: .foreground, lineWidth: 1.1)
            let eye = w * 0.14
            for x in [w * 0.35, w * 0.65] {
                ctx.fill(Path(ellipseIn: CGRect(x: x - eye / 2, y: head.midY - eye / 2, width: eye, height: eye)), with: .foreground)
            }
        }
    }
}
