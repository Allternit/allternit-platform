import SwiftUI

/// A bot project's page (views/bots/ProjectHomeView.tsx in BaseProjectView's
/// launch layout), part for part in the web's order: breadcrumb, serif title,
/// actions, chips, the To: row and composer to the coordinator, the bot
/// launcher, the Team · Campaign · Delegate · Threads · Artifacts · Routines ·
/// Status · Memory · Context cards, then the conversation with Al. Polls every
/// 5 s like the web. The web's phone squeezes the title beside the actions;
/// here the title gets the full width and the actions their own row.
struct BotProjectPage: View {
    private let projectId: String

    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var hub = AgentHubStore.shared
    @ObservedObject private var backdrops = StageBackdropStore.shared
    @ObservedObject private var botColors = BotColorStore.shared
    @EnvironmentObject private var navigator: BotNavigator
    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore
    @Environment(\.dismiss) private var dismiss
    @StateObject private var dictation = DictationController()
    @StateObject private var attachments = AttachmentStore()

    // The list row captured on push; edits land here at once.
    @State private var title: String
    @State private var details: String?
    @State private var favorite: Bool
    @State private var archived: Bool
    @State private var botIds: [String]

    @State private var threads: [BotThread] = []
    @State private var messages: [ProjectMessage] = []
    @State private var artifacts: [ArtifactV2Summary] = []
    @State private var isLoading = true
    @State private var loadError: String?
    @State private var status: String?
    @State private var draft = ""
    @State private var sending = false
    /// Holds the thread being created for a "To: <runtime>" send until it opens.
    @State private var runtimeThread: ChatViewModel?
    @State private var dictationBase = ""
    @State private var isDictating = false
    @State private var startingBotId: String?
    @State private var sheet: PageSheet?
    @State private var confirmDelete = false
    @State private var statusRecord: ProjectStatusRecord?
    @State private var showMore = false
    @State private var connectionsOpen = false
    @State private var pickingFolder = false
    @StateObject private var looks: ProjectLookStore
    // The project pad (tab card, Pad | List, edit sheet). `looks` stays for
    // projects that still draw an old Style.
    @StateObject private var padStore: ProjectPadStore
    @ObservedObject private var padTemplates = PadTemplatesStore.shared
    @State private var folderAppearance: Appearance? = nil

    private enum PageSheet: Identifiable {
        case customize, padEdit, settings, edit, template, graph, memory, needsYou, addBot, statusPage
        case artifact(ArtifactV2Summary)
        /// The Team map sheet opened on this bot's node (flag `team.map`).
        case teamMap(botId: String)

        var id: String {
            switch self {
            case .customize: return "customize"
            case .padEdit: return "padEdit"
            case .settings: return "settings"
            case .edit: return "edit"
            case .template: return "template"
            case .graph: return "graph"
            case .memory: return "memory"
            case .needsYou: return "needsYou"
            case .addBot: return "addBot"
            case .statusPage: return "statusPage"
            case .artifact(let item): return "artifact-\(item.id)"
            case .teamMap(let botId): return "teamMap-\(botId)"
            }
        }
    }

    init(project: BotProjectSummary) {
        projectId = project.id
        _looks = StateObject(wrappedValue: ProjectLookStore(scope: "project:bot:\(project.id)"))
        // Same scope and mode string as the web bot project page (projectMode="bot"); an old local look under this scope is converted.
        _padStore = StateObject(wrappedValue: ProjectPadStore(
            scope: ProjectPadStore.scope(mode: "bot", id: project.id),
            mode: .bot,
            defaultTemplate: PadTemplatesStore.shared.loaded ? PadTemplatesStore.shared.defaultTemplate(for: .bot) : nil))
        _title = State(initialValue: project.title)
        _details = State(initialValue: project.description)
        _favorite = State(initialValue: project.favorite)
        _archived = State(initialValue: project.archived)
        _botIds = State(initialValue: project.botIds)
    }

    private var context: ProjectPaneContext { ProjectPaneContext(id: projectId, title: title, botIds: botIds) }
    private var team: [AgentRecord] { botIds.compactMap { store.bot($0) } }
    private var otherBots: [AgentRecord] { store.bots.filter { !botIds.contains($0.id) } }
    private var waiting: [BotThread] {
        threads.filter(\.isWaitingOnYou).sorted { $0.lastActivityAt > $1.lastActivityAt }
    }

    private var scope: BackdropScope { .project(projectId) }
    @Environment(\.activeLook) private var activeLook
    private var lookPage: LookScreen {
        LookScreen(surface: .project, scope: .project(mode: "bot", id: projectId))
    }
    private var backdropVariant: String { backdrops.variant(for: .project, scope: scope) }
    private var sessionIds: Set<String> { Set(threads.compactMap(\.currentSessionId)) }
    private var sessionKey: String { sessionIds.sorted().joined(separator: "|") }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    breadcrumb
                    header
                    projectPadCard
                    NavigationLink("Drive · read only") { NativeDriveView(targetKind: "project", targetId: projectId) }
                    Button { withAnimation(.easeOut(duration: 0.2)) { showMore.toggle() } } label: {
                        HStack(spacing: 6) {
                            Image(systemName: showMore ? "chevron.up" : "chevron.down").font(.system(size: 12))
                            Text("Memory, files and more").font(.system(size: 13, weight: .medium))
                        }
                        .foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 14)
                        .frame(minHeight: 44)
                        .background(Capsule().fill(Color("BgPanel")))
                    }
                    .buttonStyle(.plain)
                    if showMore {
                        launcher
                        cards
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 32)
            }
            .onChange(of: messages.count) { before, after in
                guard after > before, sending else { return }
                withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo("conversation", anchor: .bottom) }
            }
        }
        .background {
            if activeLook != nil {
                LookPageBackground(today: .clear)
            } else if backdropVariant == "plain" {
                Color("BgPrimary").ignoresSafeArea()
            } else {
                StageBackdropView(variant: backdropVariant)
                    .ignoresSafeArea()
                    .allowsHitTesting(false)
            }
        }
        .backdropTouches(backdropVariant != "plain")
        .lookScreen(lookPage)
        .safeAreaInset(edge: .bottom) { launchComposer.padding(.horizontal, 12).padding(.bottom, 6) }
        .navigationTitle("Project")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await refreshAll() }
        .task { await pollLoop() }
        #if DEBUG
        // `-open-project-customize`: opens Customize, for simulator checks (no tap injection in simctl).
        .task {
            if UserDefaults.standard.bool(forKey: "open-project-customize") { sheet = .customize }
        }
        #endif
        .task {
            padStore.load()
            if !padTemplates.loaded && !padTemplates.loading { padTemplates.load() }
            folderAppearance = try? await AppearanceClient(client: .shared).appearance(key: AppearanceClient.projectKey(mode: "bot", id: projectId))
        }
        .onChange(of: padTemplates.doc) { _, _ in
            padStore.setDefaultTemplate(padTemplates.loaded ? padTemplates.defaultTemplate(for: .bot) : nil)
        }
        .onDisappear { Task { await padStore.flush() } }
        .task(id: sheet?.id) { await loadStatus() }
        .task(id: sessionKey) { await loadArtifacts() }
        .onChange(of: dictation.transcript) { _, transcript in
            if isDictating { draft = dictationBase + transcript }
        }
        .onChange(of: dictation.isRecording) { _, recording in
            if !recording && isDictating {
                draft = dictationBase + dictation.transcript
                isDictating = false
            }
        }
        .alert("Delete project", isPresented: $confirmDelete) {
            Button(holdTitle: "Delete", role: .destructive) { deleteProject() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Delete \"\(title)\"? Supported projects and captured children move to Recently deleted for up to 30 days. Older runtimes may delete permanently after the cancellation window.")
        }
        .fullScreenCover(isPresented: Binding(get: { sheet?.id == PageSheet.customize.id }, set: { if !$0 { sheet = nil } })) {
            sheetContent(.customize)
        }
        .sheet(item: Binding(get: { sheet?.id == PageSheet.customize.id ? nil : sheet }, set: { sheet = $0 })) { which in
            sheetContent(which)
        }
    }

    // MARK: - Header

    private var breadcrumb: some View {
        HStack(spacing: 6) {
            Button("Projects") { dismiss() }
                .buttonStyle(.plain)
                .foregroundStyle(LookMuted())
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            Image(systemName: "chevron.right")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(LookMuted(today: "TextTertiary"))
            Text(title)
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
        }
        .font(.system(size: 13))
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 4) {
                Button { sheet = .edit } label: {
                    Text(title)
                        .font(.system(size: 26, design: .serif))
                        .foregroundColor(Color("TextPrimary"))
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .buttonStyle(.plain)
                .accessibilityHint("Rename project")
                actionsRow
            }
            if let details, !details.isEmpty {
                Text(details)
                    .font(.system(size: 13.5))
                    .foregroundStyle(LookMuted())
                    .fixedSize(horizontal: false, vertical: true)
            }
            chips
            if let loadError {
                ProjectInlineError(text: loadError) { Task { await refreshAll() } }
            }
        }
    }

    private var actionsRow: some View {
        HStack(spacing: 2) {
            ProjectIconButton(systemName: favorite ? "pin.fill" : "pin",
                              label: favorite ? "Unpin project" : "Pin project") { toggleFavorite() }
            Button { sheet = .customize } label: {
                Image(systemName: "slider.horizontal.3")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 44, height: 44)
                    .background(Circle().fill(Color("BgPanel")))
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Catalog")
        }
    }

    private var projectPadCard: some View {
        let data = boardData
        return ProjectPadCard(
            store: padStore,
            looks: looks,
            data: data,
            threads: padThreads,
            title: title,
            modeLabel: "Bot project",
            colorHex: folderAppearance?.color ?? Appearance.defaultColor,
            onEdit: { sheet = .padEdit },
            onNeeds: { if waiting.isEmpty { (data.needsYou.first?.open ?? { sheet = .statusPage })() } else { openWaiting() } },
            onStatus: { sheet = .statusPage },
            alContent: AnyView(VStack(alignment: .leading, spacing: 12) {
                if let loadError { Text(loadError).font(.footnote).foregroundStyle(Theme.statusError) }
                ProjectStatusCard(projectId: projectId) { sheet = .statusPage }
                NativeProjectStatusTable(data: data)
                conversation.id("conversation")
            }),
            threadsContent: AnyView(NativeProjectThreadsView(scope: "bot:\(projectId)", threads: threads, artifacts: artifacts,
                extra: AnyView(Button("Thread graph") { sheet = .graph }.frame(minHeight: 44)),
                onReopen: { reopen($0) }, onChanged: { await refresh() }))
        )
    }

    private var padThreads: [PadThread] {
        threads.filter { !$0.incognito }.map { t in
            PadThread(id: t.id, title: t.displayTitle, at: ProjectBoardData.date(t.lastActivityAt), open: { navigator.openThread(t) })
        }
    }

    private var boardData: ProjectBoardData {
        let columns: [String: ProjectBoardWork.Column] = ["waiting": .needsYou, "working": .working, "queued": .queued, "idle": .queued, "resolved": .done]
        let visible = threads.filter { !$0.incognito }
        let work = visible.map { t in
            ProjectBoardWork(id: t.id, title: t.displayTitle, column: columns[t.group] ?? .queued, owner: store.bot(t.botId)?.botDisplayName,
                             at: ProjectBoardData.date(t.lastActivityAt), open: { navigator.openThread(t) })
        }
        let people = team.map { bot -> ProjectBoardPerson in
            let own = visible.filter { $0.botId == bot.id }
            let needs = own.first { $0.group == "waiting" }
            let busy = own.first { $0.group == "working" }
            let now = needs ?? busy
            return ProjectBoardPerson(id: bot.id, name: bot.botDisplayName, doing: now.map { $0.statusLine ?? $0.displayTitle },
                                      state: needs != nil ? "needs_you" : busy != nil ? "working" : "idle", bot: bot,
                                      open: now.map { thread in { navigator.openThread(thread) } })
        }
        let made = artifacts.map { item in ProjectBoardMade(id: item.id, name: item.title, kind: item.kind.capitalized, open: { sheet = .artifact(item) }) }
        return ProjectBoardData(status: statusRecord, work: work, people: people, made: made)
    }

    private var chips: some View {
        HStack(spacing: 8) {
            HStack(spacing: 6) {
                AProtocolMark(height: 7, label: "Al")
                Text("Coordinator · Al")
            }
            .font(.system(size: 11.5))
            .foregroundStyle(LookMuted())
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
        }
    }

    // MARK: - Composer + launcher

    private var launchComposer: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let status {
                Text(status)
                    .font(.system(size: 12))
                    .foregroundColor(Theme.statusError)
            }
            ComposerView(
                inputText: $draft,
                attachmentStore: attachments,
                isStreaming: false,
                isSendDisabled: sending,
                hasActiveSession: false,
                playGamesAnytime: true,
                // The launch deck, as on Home (item 64).
                deck: .full,
                onSend: { staged in send(staged) },
                onStop: {},
                onVoiceMode: toggleDictation,
                placeholderOverride: "Ask Al or start a task…",
                showsPermission: false,
                showsAttach: true
            )
            .onAppear { BotAttachmentUpload.bind(attachments) }
        }
    }

    private var launcher: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: 4) {
                ForEach(team) { bot in
                    Button { startThread(bot) } label: {
                        VStack(spacing: 2) {
                            BotAvatarView(bot: bot, size: 36)
                                .frame(width: 44, height: 44)
                            Text(startingBotId == bot.id ? "Starting…" : bot.botDisplayName)
                                .font(.system(size: 11.5))
                                .foregroundStyle(LookMuted())
                                .lineLimit(1)
                        }
                        .frame(width: 64)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(startingBotId != nil)
                    .accessibilityLabel("Start \(bot.botDisplayName) on a new thread in this project")
                }
                if !otherBots.isEmpty {
                    Button { sheet = .addBot } label: {
                        VStack(spacing: 2) {
                            Circle()
                                .strokeBorder(Color("BorderStrong"), style: StrokeStyle(lineWidth: 1, dash: [3]))
                                .frame(width: 36, height: 36)
                                .overlay(Image(systemName: "plus").font(.system(size: 13)).foregroundStyle(LookMuted(today: "TextTertiary")))
                                .frame(width: 44, height: 44)
                            Text("Add a bot")
                                .font(.system(size: 11.5))
                                .foregroundStyle(LookMuted(today: "TextTertiary"))
                                .lineLimit(1)
                        }
                        .frame(width: 64)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(startingBotId != nil)
                    .accessibilityLabel("Add a bot to this project")
                }
            }
        }
    }

    // MARK: - Cards

    private var cards: some View {
        VStack(alignment: .leading, spacing: 12) {
            Group {
                ProjectTeamCard(context: context, team: team, threads: threads,
                                onOpenThread: { navigator.openThread($0) },
                                onOpenPane: { navigator.open(.projectPane(context, $0)) },
                                onOpenNode: { navigator.open(.projectNode(dagId: $0.dagId, nodeId: $0.nodeId, title: $0.title)) })
                if TeamMapFlag.isOn, !team.isEmpty {
                    levelsCard
                }
            }
            ProjectCampaignCard(projectId: projectId) { navigator.open(.projectPane(context, $0)) }
            ProjectCard(title: "Delegate") {
                ProjectTextButton("Open") { navigator.open(.projectPane(context, .delegate)) }
            } content: {
                ProjectCardNote("List tasks and hand each one to a bot, or turn on Auto to give them to whoever is free first.")
            }
            threadsCard
            ProjectArtifactsCard(items: artifacts, onOpen: { sheet = .artifact($0) },
                                 onLibrary: { navigator.open(.projectPane(context, .library)) })
            ProjectRoutinesCard(projectId: projectId) { navigator.open(.projectPane(context, .routines)) }
            ProjectStatusCard(projectId: projectId) { sheet = .statusPage }
            ProjectCard(title: "Memory") {
                ProjectTextButton("View memory") { sheet = .memory }
            } content: {
                ProjectCardNote("Project memory will show here after a few chats.")
            }
            ProjectContextFilesCard(projectId: projectId)
            ProjectFolderCard(projectId: projectId, title: title)
        }
    }

    /// Each team bot → its node on the Team map: levels per app, who it reports to, its rules.
    private var levelsCard: some View {
        ProjectCard(title: "Levels and rules") {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(team) { bot in
                    Button { sheet = .teamMap(botId: bot.id) } label: {
                        HStack(spacing: 10) {
                            BotAvatarView(bot: bot, size: 28)
                            Text(bot.botDisplayName)
                                .font(.subheadline)
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Spacer(minLength: 8)
                            Text("Team map")
                                .font(.footnote)
                                .foregroundStyle(LookMuted())
                            Image(systemName: "chevron.right")
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(LookMuted(today: "TextTertiary"))
                        }
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(bot.botDisplayName): levels and rules on the team map")
                }
                ProjectCardNote("What each bot may do in each app, and who approves what.")
            }
        }
    }

    private var threadsCard: some View {
        ProjectCard(title: "Threads") {
            Button { sheet = .graph } label: {
                HStack(spacing: 4) {
                    Image(systemName: "point.3.connected.trianglepath.dotted").font(.system(size: 12))
                    Text("Graph").font(.system(size: 12.5))
                }
                .foregroundColor(threads.isEmpty ? Color("TextTertiary") : Color("TextPrimary"))
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(threads.isEmpty)
        } content: {
            if threads.isEmpty {
                if isLoading {
                    ProgressView().frame(maxWidth: .infinity).padding(.vertical, 8)
                } else {
                    ProjectCardNote("Threads show here once Al starts them.")
                }
            } else {
                BotThreadsPanel(
                    botId: nil,
                    greeting: waiting.isEmpty ? "All on track" : "Needs you",
                    threadsOverride: threads,
                    onOpen: { navigator.openThread($0) },
                    onReopen: { reopen($0) },
                    onChanged: { await refresh() }
                )
                .padding(.horizontal, -8)
            }
        }
    }

    private var conversation: some View {
        let hasGreeting = messages.contains { $0.kind == "greeting" }
        return ProjectConversationView(
            messages: messages,
            threads: threads,
            artifacts: artifacts,
            welcomeTeam: hasGreeting ? nil : team.map(\.botDisplayName),
            onOpenThread: { navigator.openThread($0) },
            onOpenArtifact: { sheet = .artifact($0) },
            extraRow: { message in alRow(message) }
        )
        .sheet(isPresented: $connectionsOpen) { NavigationStack { ConnectionsSettingsView() } }
        .sheet(isPresented: $pickingFolder) {
            ProjectFolderPickerSheet(title: title) { folder in
                ProjectFolderStore.shared.set(folder, for: projectId)
                pickingFolder = false
            }
        }
    }

    private func alRow(_ message: ProjectMessage) -> AnyView? {
        switch message.kind {
        case "greeting":
            guard let payload = message.greeting else { return nil }
            return AnyView(ProjectAlGreeting(payload: payload) { starter in
                switch starter {
                case "weekly_update": navigator.open(.projectPane(context, .routines))
                case "add_repo": pickingFolder = true
                default:
                    if let bot = team.first { startThread(bot) }
                    else { withAnimation(.easeOut(duration: 0.2)) { showMore = true } }
                }
            })
        case "working":
            guard let payload = message.working else { return nil }
            return AnyView(ProjectAlWorking(payload: payload))
        case "action":
            guard let payload = message.action else { return nil }
            return AnyView(ProjectAlActionCard(projectId: projectId, payload: payload,
                                               onChanged: { Task { await refresh() } },
                                               onConnectGithub: { connectionsOpen = true },
                                               onOpenRoutines: { navigator.open(.projectPane(context, .routines)) }))
        case "watch":
            return AnyView(
                (Text("Watch reported").font(.system(size: 12.5, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    + Text(message.text.isEmpty ? "" : " · \(message.text)").font(.system(size: 12.5)).foregroundStyle(LookMuted()))
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading))
        case "synthesis":
            let refs = message.payload?.threadRefs ?? []
            guard !refs.isEmpty else { return nil }
            return AnyView(ProjectAlThreadChips(refs: refs, ready: Set(message.payload?.readyForReview ?? []),
                                                onOpen: { id in
                                                    if let thread = threads.first(where: { $0.id == id }) { navigator.openThread(thread) }
                                                }))
        default: return nil
        }
    }

    // MARK: - Sheets

    @ViewBuilder
    private func sheetContent(_ which: PageSheet) -> some View {
        switch which {
        case .customize:
            ProjectCustomizeView(
                title: title, mode: "bot",
                key: AppearanceClient.projectKey(mode: "bot", id: projectId),
                initial: folderAppearance,
                screen: lookPage, pad: padStore,
                onSaved: { folderAppearance = $0 }
            ) {
                NativeProjectDetailsView(projectId: projectId, title: title, description: details ?? "") { Task { await reloadLists() } }
            } manage: {
                ProjectMembershipView(projectId: projectId, onOpen: openNativeProjectSession)
                Button(archived ? "Unarchive" : "Archive") { toggleArchived() }.frame(minHeight: 44)
                Button("Save as template") { sheet = .template }.frame(minHeight: 44)
                Button("Delete", role: .destructive) { sheet = nil; confirmDelete = true }.frame(minHeight: 44)
            }
        case .padEdit:
            PadEditSheet(store: padStore, templates: padTemplates, isStyle: padStore.pad.layout.style != nil)
        case .settings:
            ProjectSettingsSheet(projectId: projectId, screen: lookPage,
                                 colors: botIds.map { botColors.hex(for: store.bot($0)) },
                                 note: "Appearance is saved on this device. Instructions are saved with the project. Al and its threads run on the team bots' own models, so there are no model or permission settings here.",
                                 placeholder: "How should Al manage this project?")
        case .edit:
            ProjectEditDetailsSheet(title: title, details: details ?? "") { newTitle, newDetails in
                try await BotProjectClient.shared.saveDetails(projectId: projectId, title: newTitle, description: newDetails)
                title = newTitle
                details = newDetails.isEmpty ? nil : newDetails
                await reloadLists()
            }
        case .template:
            ProjectSaveTemplateSheet(projectId: projectId, title: title, details: details, botIds: botIds, threads: threads)
        case .graph:
            ProjectThreadGraphSheet(threads: threads) { thread in
                sheet = nil
                navigator.openThread(thread)
            }
        case .memory:
            ProjectMemorySheet(sessionIds: sessionIds)
        case .needsYou:
            ProjectNeedsYouSheet(threads: waiting) { thread in
                sheet = nil
                navigator.openThread(thread)
            }
        case .addBot:
            ProjectAddBotSheet(bots: otherBots) { bot in
                sheet = nil
                startThread(bot)
            }
        case .statusPage:
            ProjectStatusSheet(projectId: projectId) { await reloadLists() }
        case .artifact(let item):
            V2ArtifactView(artifactId: item.id, initialTitle: item.title) {
                artifacts.removeAll { $0.id == item.id }
            }
        case .teamMap(let botId):
            TeamMapSheet(focus: "b:\(botId)")
                .presentationDetents([.large])
                .presentationDragIndicator(.visible)
        }
    }

    // MARK: - Loading

    private func pollLoop() async {
        hub.fetchAgentsIfNeeded()
        await loadSummary()
        await refresh()
        while !Task.isCancelled {
            // Quicker while Al's working checklist is on screen.
            let working = messages.contains { $0.kind == "working" }
            try? await Task.sleep(nanoseconds: working ? 2_000_000_000 : 5_000_000_000)
            if Task.isCancelled { break }
            await refresh()
        }
    }

    private func refreshAll() async {
        await loadSummary()
        await refresh()
        await loadArtifacts()
    }

    /// The project's own row, as the web reads it on mount (not every poll,
    /// so a flag just written isn't overwritten mid-flight).
    private func loadStatus() async {
        if let record = try? await BotProjectClient.shared.status(projectId: projectId) { statusRecord = record }
    }

    private func loadSummary() async {
        guard let all = try? await BotModeClient.shared.listBotProjects(),
              let row = all.first(where: { $0.id == projectId }) else { return }
        title = row.title
        details = row.description
        favorite = row.favorite
        archived = row.archived
        botIds = row.botIds
    }

    private func refresh() async {
        defer { isLoading = false }
        do {
            let loadedMessages = try await BotProjectClient.shared.messages(projectId: projectId)
            let loadedThreads = try await BotModeClient.shared.listProjectThreads(projectId: projectId)
            messages = loadedMessages
            threads = loadedThreads
            loadError = nil
        } catch is CancellationError {
        } catch {
            loadError = "Couldn't load this project. Check the connection and try again."
        }
    }

    /// What the project's threads made (ProjectArtifacts.tsx reads each
    /// thread's window); here the artifact rows made in those sessions.
    private func loadArtifacts() async {
        let sessions = sessionIds
        guard !sessions.isEmpty else {
            artifacts = []
            return
        }
        var query = ArtifactV2ListQuery()
        query.limit = 100
        guard let page = try? await ArtifactsV2Client.shared.list(query) else { return }
        artifacts = page.items.filter { $0.origin?.sessionId.map(sessions.contains) ?? false }
    }

    private func reloadLists() async {
        await store.refreshProjects()
        await ProjectsLibraryStore.shared.loadBotProjects()
    }

    // MARK: - Actions

    private func decorated(_ text: String) -> String {
        let surface = modeStore.mode
        guard agentModeStore.isAgentEnabled(for: surface),
              let mode = ChatDeckMode.forTile(agentModeStore.selectedTile(for: surface)) else { return text }
        return "[Execute in \(mode.label) mode]\n\n\(text)"
    }

    /// Files upload first and ride the send. The composer empties its strip as
    /// this returns, so a send that fails (or never starts) puts them back.
    private func send(_ staged: [StagedAttachment]) {
        let raw = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty, !sending else { Task { attachments.restore(staged) }; return }
        // Contract E: a "To: <runtime>" chip sends this project's message to that runtime
        // (the same picker, chip and `sendToRuntime` path as chat), in a new thread of the project.
        if staged.isEmpty, let runtimeId = RuntimeTargetStore.shared.target?.id {
            guard let bot = team.first ?? store.bots.first else {
                status = "Add a bot to this project to send to a runtime."
                return
            }
            sending = true
            status = nil
            draft = ""
            let model = ChatViewModel()
            runtimeThread = model
            model.sessionContext.originSurface = "cowork"
            model.sessionContext.projectId = projectId
            model.sessionContext.agentId = bot.id
            model.sessionContext.agentName = bot.botDisplayName
            model.sendToRuntime(
                raw, runtimeId: runtimeId,
                onStarted: { session in
                    sending = false
                    runtimeThread = nil
                    guard let session else { return }
                    // As startThread: the thread joins this project before its chat opens.
                    ProjectFolderStore.shared.remember(sessionId: session.id, projectId: projectId)
                    Task { try? await BotProjectClient.shared.adoptThread(botId: bot.id, title: "New thread", sessionId: session.id, projectId: projectId) }
                    navigator.open(.chat(botId: bot.id, sessionId: session.id))
                },
                onFailed: { message in
                    sending = false
                    runtimeThread = nil
                    draft = raw
                    status = FriendlyErrorMessage.from(message)
                }
            )
            return
        }
        let text = decorated(raw)
        sending = true
        status = nil
        draft = ""
        let pending = ProjectMessage(id: "pending-\(UUID().uuidString)", role: "user", text: text,
                                     createdAt: ISO8601DateFormatter().string(from: Date()))
        messages.append(pending)
        Task {
            defer { sending = false }
            do {
                let refs = try await BotAttachmentUpload.refs(for: staged, store: attachments)
                // The folder goes on the request, never into the visible message.
                if refs.isEmpty {
                    // Batched: Al may still be working on an earlier message; the composer stays open.
                    _ = try await BotModeClient.shared.sendToCoordinatorBatched(projectId: projectId, text: text,
                                                                                workdir: ProjectFolderStore.shared.folder(for: projectId)?.path)
                } else {
                    // A batch carries text only, so a send with files posts on its own.
                    try await BotModeClient.shared.sendToCoordinator(projectId: projectId, text: text,
                                                                     workdir: ProjectFolderStore.shared.folder(for: projectId)?.path,
                                                                     attachments: refs)
                }
                attachments.release(staged.map(\.id))
                await refresh()
            } catch {
                messages.removeAll { $0.id == pending.id }
                draft = raw
                attachments.restore(staged)
                status = (error as? BotAttachmentUpload.Failure)?.errorDescription ?? "Al didn't get that. Try sending it again."
            }
        }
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

    /// ProjectBotLauncher + createBotThread: a new session, adopted as a
    /// server thread in this project, then its chat.
    private func startThread(_ bot: AgentRecord) {
        guard startingBotId == nil else { return }
        startingBotId = bot.id
        status = nil
        Task {
            defer { startingBotId = nil }
            do {
                let sessionId = try await store.newThreadSession(for: bot)
                // The chat opens before the thread list knows it's in this project.
                ProjectFolderStore.shared.remember(sessionId: sessionId, projectId: projectId)
                // As on the web, the chat still opens if the server thread can't be made.
                try? await BotProjectClient.shared.adoptThread(botId: bot.id, title: "New thread", sessionId: sessionId, projectId: projectId)
                navigator.open(.chat(botId: bot.id, sessionId: sessionId))
                await refresh()
            } catch {
                status = "Couldn't start \(bot.botDisplayName) on a new thread. Try again."
            }
        }
    }

    private func openWaiting() {
        if waiting.count == 1, let only = waiting.first {
            navigator.openThread(only)
        } else {
            sheet = .needsYou
        }
    }

    private func reopen(_ thread: BotThread) {
        Task {
            do {
                try await BotProjectClient.shared.reopenThread(thread)
                await refresh()
            } catch {
                status = "Couldn't reopen \(thread.displayTitle). Try again."
            }
        }
    }

    private func toggleFavorite() {
        let next = !favorite
        favorite = next
        Task {
            do {
                try await BotProjectClient.shared.setFlags(projectId: projectId, favorite: next)
                await reloadLists()
            } catch {
                favorite = !next
                status = "Couldn't update the project. Try again."
            }
        }
    }

    private func toggleArchived() {
        let next = !archived
        archived = next
        Task {
            do {
                try await BotProjectClient.shared.setFlags(projectId: projectId, archived: next)
                await reloadLists()
            } catch {
                archived = !next
                status = "Couldn't update the project. Try again."
            }
        }
    }

    private func deleteProject() {
        Task {
            do {
                try await ProjectStore.shared.deleteProject(id: projectId)
                await reloadLists()
                dismiss()
            } catch {
                status = "Couldn't delete the project. Try again."
            }
        }
    }
}

extension BackdropScope {
    /// A project's own look (web appearanceKey), kept apart from the Settings default.
    static func project(_ id: String) -> BackdropScope { BackdropScope(raw: "project:\(id)") }
}


// MARK: - Al's coordinator cards (projects gaps G1, G3, G4)

private struct ProjectAlGreeting: View {
    let payload: ProjectGreetingPayload
    let onStarter: (String) -> Void

    private func icon(_ id: String) -> String {
        switch id {
        case "add_repo": return "arrow.triangle.branch"
        case "start_thread": return "bubble.left"
        default: return "bell"
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                AProtocolMark(height: 8, label: "Al")
                Text("Al").font(.system(size: 12, weight: .semibold)).foregroundColor(Color("TextPrimary"))
                Text("· coordinator").font(.system(size: 12)).foregroundStyle(LookMuted(today: "TextTertiary"))
            }
            Text("Ask me anything and I answer here. For bigger work I start threads and hand them to a bot or an agent. When a thread finishes I post an update in this chat. You can change my instructions, add repos, or ask me for scheduled updates.")
                .font(.system(size: 13.5))
                .foregroundStyle(LookMuted())
                .fixedSize(horizontal: false, vertical: true)
            VStack(spacing: 0) {
                ForEach(Array(payload.starters.enumerated()), id: \.element.id) { index, starter in
                    if index > 0 { Divider() }
                    Button { onStarter(starter.id) } label: {
                        HStack(spacing: 10) {
                            Image(systemName: icon(starter.id)).font(.system(size: 14))
                                .foregroundStyle(LookMuted()).frame(width: 20)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(starter.title).font(.system(size: 13.5, weight: .medium)).foregroundColor(Color("TextPrimary"))
                                if let hint = starter.hint {
                                    Text(hint).font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary"))
                                }
                            }
                            Spacer(minLength: 4)
                            Image(systemName: "chevron.right").font(.system(size: 11)).foregroundStyle(LookMuted(today: "TextTertiary"))
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
    }
}

private struct ProjectAlWorking: View {
    let payload: ProjectWorkingPayload
    @ReducedMotion private var reduceMotion

    private static let order = ["reading", "planned", "starting"]
    private func plural(_ n: Int, _ one: String, _ many: String) -> String { "\(n) \(n == 1 ? one : many)" }

    var body: some View {
        let at = max(0, Self.order.firstIndex(of: payload.phase ?? "reading") ?? 0)
        let tasks = payload.tasks ?? []
        let threadCount = tasks.filter { !$0.kept }.count
        let steps = [
            "Reading \(plural(payload.messageCount ?? 0, "message", "messages"))",
            "Planned \(plural(tasks.count, "task", "tasks"))",
            "Starting \(plural(threadCount, "thread", "threads"))",
        ]
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "sparkle").font(.system(size: 11))
                Text(steps[at])
            }
            .font(.system(size: 12.5))
            .foregroundStyle(LookMuted())
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(steps.enumerated()), id: \.offset) { i, text in
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: i < at ? "checkmark.circle.fill" : (i == at ? "circle.lefthalf.filled" : "circle"))
                            .font(.system(size: 14))
                            .foregroundColor(i == at ? Color("TextPrimary") : Color("TextTertiary"))
                        Text(text).font(.system(size: 13))
                            .foregroundColor(i > at ? Color("TextTertiary") : Color("TextPrimary"))
                    }
                }
            }
            if at >= 1, !tasks.isEmpty {
                Divider()
                ForEach(Array(tasks.enumerated()), id: \.offset) { _, task in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(task.title).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                        HStack(spacing: 8) {
                            Text("from message\(task.fromMessages.count == 1 ? "" : "s") \(task.fromMessages.map(String.init).joined(separator: ", "))")
                            if let worker = task.worker { Text(worker) }
                            if task.kept {
                                Text("Al keeps this")
                                    .padding(.horizontal, 7).padding(.vertical, 1)
                                    .background(Capsule().fill(Color("FillNeutral")))
                            }
                        }
                        .font(.system(size: 11.5))
                        .foregroundStyle(LookMuted(today: "TextTertiary"))
                    }
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: 360, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
        .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: at)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Al is working. \(steps[at])")
    }
}

private struct ProjectAlActionCard: View {
    let projectId: String
    let payload: ProjectActionPayload
    let onChanged: () -> Void
    let onConnectGithub: () -> Void
    let onOpenRoutines: () -> Void

    @State private var current: ProjectActionPayload
    @State private var busy = false
    @State private var note: String?
    @State private var needsGithub = false
    private let paused = false

    init(projectId: String, payload: ProjectActionPayload, onChanged: @escaping () -> Void, onConnectGithub: @escaping () -> Void,
         onOpenRoutines: @escaping () -> Void) {
        self.onOpenRoutines = onOpenRoutines
        self.projectId = projectId
        self.payload = payload
        self.onChanged = onChanged
        self.onConnectGithub = onConnectGithub
        _current = State(initialValue: payload)
    }

    private var isMerge: Bool { current.type == "merge" }
    private var prs: [ProjectMergePr] { current.merge?.prs ?? [] }
    private var pending: Bool { current.state == "pending" }

    /// Why a PR cannot merge now, or nil when it is open, green and mergeable.
    private func blocker(_ pr: ProjectMergePr) -> String? {
        let state = pr.state ?? "open"
        if state != "open" { return state == "draft" ? "is a draft" : "is \(state)" }
        let failed = pr.checks?.failed ?? 0
        let running = pr.checks?.running ?? 0
        if failed > 0 { return "\(failed) check\(failed == 1 ? "" : "s") failed" }
        if running > 0 { return "\(running) of \(pr.checks?.total ?? running) checks still running" }
        if pr.mergeable == false { return "has a merge conflict" }
        return nil
    }

    private var hasBlocker: Bool { prs.contains { blocker($0) != nil } }
    private var canApprove: Bool { pending && !busy && (isMerge ? !prs.isEmpty && !hasBlocker : true) }

    private func everyText(_ every: String) -> String {
        let t = every.trimmingCharacters(in: .whitespaces)
        guard let unit = t.last, let n = Int(t.dropLast()) else { return "every \(every)" }
        switch unit {
        case "m": return n >= 60 && n % 60 == 0 ? "every \(n / 60) h" : "every \(n) min"
        case "h": return "every \(n) h"
        case "d": return "every \(n) day\(n == 1 ? "" : "s")"
        default: return "every \(every)"
        }
    }

    private var stateText: String {
        switch current.state {
        case "approved": return "Approved. Working on it…"
        case "denied": return "Denied. Nothing was changed."
        case "done": return "Done" + (paused ? " · paused" : "")
        case "failed": return current.result?.error.map { "Failed: \($0)" } ?? "Failed"
        case "expired": return "This request expired. Ask Al again."
        default: return "Waiting for your OK"
        }
    }

    private func skipText(_ reason: String?) -> String {
        switch reason {
        case "stale": return "moved since you saw it"
        case "checks": return "checks not green"
        default: return "closed"
        }
    }

    private func run(_ call: @escaping () async throws -> ProjectActionPayload) {
        busy = true; note = nil; needsGithub = false
        Task {
            defer { busy = false }
            do {
                current = try await call()
                onChanged()
            } catch let gap as ProjectsGapError {
                switch gap {
                case .stale:
                    note = "This changed while you were looking. Showing the latest."
                    if let latest = try? await BotProjectClient.shared.action(projectId: projectId, actionId: current.actionId) {
                        current = latest
                    } else { note = "This changed and I could not reload it. Try again." }
                case .personRequired: note = "Approve this from a signed-in app."
                case .githubNotConnected: needsGithub = true; note = "GitHub is not connected."
                case .expired: note = "This request expired. Ask Al again."
                default: note = gap.errorDescription ?? "That did not go through. Try again."
                }
            } catch {
                note = "That did not go through. Try again."
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: isMerge ? "arrow.triangle.merge" : "binoculars").font(.system(size: 13))
                Text(isMerge ? "Merge pull requests" : "Keep watch: \(current.watch?.name ?? "")")
                    .font(.system(size: 13.5, weight: .medium))
            }
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 12).padding(.vertical, 10)
            Divider()
            if isMerge {
                ForEach(Array(prs.enumerated()), id: \.offset) { _, pr in
                    prRow(pr)
                    Divider()
                }
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    if let prompt = current.watch?.prompt {
                        Text(prompt).font(.system(size: 13)).foregroundStyle(LookMuted())
                    }
                    if let every = current.watch?.every {
                        Text(everyText(every)).font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary"))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12).padding(.vertical, 8)
            }
            footer
        }
        .background(RoundedRectangle(cornerRadius: 12).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .onChange(of: payload) { _, next in current = next }
    }

    private func prRow(_ pr: ProjectMergePr) -> some View {
        let why = blocker(pr)
        let merged = current.result?.merged?.contains { $0.repo == pr.repo && $0.number == pr.number } ?? false
        let skipped = current.result?.skipped?.first { $0.repo == pr.repo && $0.number == pr.number }
        let c = pr.checks
        return VStack(alignment: .leading, spacing: 3) {
            (Text("\(pr.repo)#\(pr.number) ").font(.system(size: 12, design: .monospaced)).foregroundStyle(LookMuted())
                + Text(pr.title ?? "").font(.system(size: 13, weight: .medium)).foregroundColor(Color("TextPrimary")))
            Text("\(c?.passed ?? 0) passed · \(c?.failed ?? 0) failed · \(c?.running ?? 0) running · \(c?.total ?? 0) total · \(pr.mergeable == false ? "conflict" : (pr.mergeable == true ? "mergeable" : "mergeable unknown"))")
                .font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary"))
            if merged { Text("merged").font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary")) }
            if let skipped { Text("skipped: \(skipText(skipped.reason))").font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary")) }
            if pending, let why { Text(why).font(.system(size: 11.5)).foregroundColor(Theme.statusWarning) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                if pending {
                    Button(isMerge ? "Merge \(prs.count)" : "Start watching") {
                        run {
                            let approvals: [BotProjectClient.ActionApproval]? = isMerge
                                ? prs.map { .init(repo: $0.repo, number: $0.number, headSha: $0.headSha ?? "") } : nil
                            return try await BotProjectClient.shared.approveAction(projectId: projectId, actionId: current.actionId, prs: approvals)
                        }
                    }
                    .buttonStyle(.borderedProminent).tint(Color("TextPrimary"))
                    .disabled(!canApprove)
                    Button("Deny") {
                        run { try await BotProjectClient.shared.denyAction(projectId: projectId, actionId: current.actionId) }
                    }
                    .buttonStyle(.bordered).tint(Color("TextPrimary"))
                    .disabled(busy)
                    if busy { ProgressView().controlSize(.small) }
                } else {
                    Text(stateText).font(.system(size: 12.5)).foregroundStyle(LookMuted())
                }
                if !isMerge, current.state == "done", current.result?.routineId != nil, !paused {
                    // No pause call on iOS yet: the Routines pane pauses it.
                    Button("Pause in Routines", action: onOpenRoutines).buttonStyle(.bordered).tint(Color("TextPrimary"))
                }
                if needsGithub {
                    Button("Connect GitHub", action: onConnectGithub).buttonStyle(.borderedProminent).tint(Color("TextPrimary"))
                }
            }
            .font(.system(size: 12.5, weight: .medium))
            if pending, isMerge, hasBlocker {
                Text("Approve is off until every listed PR is green and mergeable. Ask Al to check again.")
                    .font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary"))
            }
            if let note {
                Text(note).font(.system(size: 12)).foregroundStyle(LookMuted())
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(Color("FillNeutral"))
    }
}

private struct ProjectAlThreadChips: View {
    let refs: [ProjectThreadRef]
    let ready: Set<String>
    let onOpen: (String) -> Void

    var body: some View {
        FlowLayoutChips {
            ForEach(refs, id: \.id) { ref in
                Button { onOpen(ref.id) } label: {
                    HStack(spacing: 6) {
                        Text(ref.title ?? "Thread").font(.system(size: 12.5, weight: .medium)).lineLimit(1)
                        if let pr = ref.prs?.first {
                            Label("#\(pr.number)", systemImage: "arrow.triangle.pull").font(.system(size: 11))
                                .foregroundStyle(LookMuted())
                        }
                        if let status = ref.status {
                            Text(status).font(.system(size: 11.5)).foregroundStyle(LookMuted(today: "TextTertiary"))
                        }
                        if ready.contains(ref.id) {
                            Text("Ready for your review").font(.system(size: 11, weight: .medium))
                                .padding(.horizontal, 7).padding(.vertical, 1)
                                .background(Capsule().fill(Color("FillNeutral")))
                        }
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: 9).fill(Color("BgPanel")))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(Color("BorderSubtle"), lineWidth: 1))
                }
                .buttonStyle(.plain)
            }
        }
    }
}

/// Plain vertical stack of chips (a wrapping layout is not worth a new type).
private struct FlowLayoutChips<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 6) { content }
    }
}
