import SwiftUI

/// Settings opened by a link, on the page it names (`/settings/billing`); nil or unknown = the root.
private struct SettingsLink: Identifiable {
    let id = UUID()
    let page: SettingsPageID?
}

/// Acts on `DeepLinkRouter.pending` once the workspace is on screen
/// (attached to `MainWorkspaceView`). A link that arrived during a cold
/// launch, sign-in or onboarding waits in the router until this appears.
///
/// - session → Chats with that session (`.openChatSession`)
/// - thread  → the thread's current chat session, else the bot's page
/// - call    → the incoming-call screen (InappCallStore); a ring that already
///             ended opens its thread, where the missed call is
/// - bot     → the bot's page in a sheet
/// - channel → the bots hub
/// - settings → Settings
/// - invite  → the web invite page in-app
/// - computers → the Computers list (Settings → Devices) in a sheet
/// - decisions → Decisions in a sheet
/// - computerRun → the live agent browser run on that computer, in a sheet
/// - phoneRun → that run's status, steps and Review in a sheet
/// - bar     → the in-app bar, filled in (`DeepLinkRouter.barRequest`)
struct DeepLinkHost: ViewModifier {
    @ObservedObject private var router = DeepLinkRouter.shared
    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var agentModeStore: AgentModeStore

    @State private var botSheet: AgentRecord?
    @State private var settings: SettingsLink?
    @State private var isComputersPresented = false
    @State private var consoleComputer: ConsoleComputerLink?
    @State private var isDecisionsPresented = false
    @State private var isInboxPresented = false
    @State private var routineSheet: Routine?
    @State private var runSheet: PhoneRunLink?
    @State private var agentRun: AgentRunLink?
    @State private var inviteURL: IdentifiableURL?
    @State private var linkError: String?
    @State private var isResolving = false
    @State private var meetingsLink: MeetingsLink?
    struct AccountAppLink: Identifiable { let id: String }
    @State private var accountApp: AccountAppLink?
    @State private var deliveryLink: DeliveryLink?
    struct DeliveryLink: Identifiable { let id = UUID(); let intake: String?; let workspace: String? }
    @State private var connectLink: ConnectLink?

    struct AgentRunLink: Identifiable {
        let computerId: String
        let runId: String
        var id: String { "\(computerId)/\(runId)" }
    }

    struct ConnectLink: Identifiable {
        let connectorId: String
        var id: String { connectorId }
    }

    struct MeetingsLink: Identifiable {
        let id = UUID()
        let meetingId: String?
    }

    func body(content: Content) -> some View {
        content
            // Files shortcuts (Open Files on, Scan to): FilesDrive.launch.
            .modifier(FilesLaunchHost())
            .onAppear { takePending() }
            .onChange(of: router.pending) { _, _ in takePending() }
            .overlay(alignment: .top) {
                if isResolving {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Opening…")
                            .font(.subheadline)
                            .foregroundColor(Color("TextPrimary"))
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    .background(Color("BgPanel"))
                    .clipShape(Capsule())
                    .shadow(color: .black.opacity(0.12), radius: 8, y: 2)
                    .padding(.top, 8)
                    .transition(.opacity)
                }
            }
            .fullScreenCover(item: $accountApp) { link in
                ArtifactWorkspaceHost(id: link.id, enabled: true) {
                    V2ArtifactView(artifactId: link.id)
                }
            }
            .sheet(item: $deliveryLink) { link in
                NavigationStack {
                    DeliveryNativeAppView(intake: link.intake, requestedWorkspace: link.workspace)
                        .toolbar { ToolbarItem(placement: .topBarLeading) { Button("Done") { deliveryLink = nil } } }
                }
            }
            .sheet(item: $connectLink) { link in
                ConnectorsListView(initialConnectorId: link.connectorId)
            }
            .sheet(item: $meetingsLink) { link in
                MeetingsView(focusMeetingId: link.meetingId)
            }
            .sheet(item: $botSheet) { agent in
                NavigationStack {
                    BotHomeView(initialAgent: agent)
                        .toolbar {
                            ToolbarItem(placement: .topBarLeading) {
                                Button("Done") { botSheet = nil }
                            }
                        }
                }
                .environmentObject(modeStore)
                .environmentObject(agentModeStore)
            }
            .sheet(item: $settings) { link in
                SettingsView(startPage: link.page)
                    // Passed in, not inherited: Sign in closes this sheet and opens the
                    // root sign-in sheet in the same tick, and SettingsView redraws
                    // once more after its presenter's environment is gone (crash 11-22).
                    .environmentObject(AuthManager.shared)
                    .environmentObject(modeStore)
            }
            // Connections › Runtimes "New chat on …" closes Settings onto the chat.
            .onReceive(NotificationCenter.default.publisher(for: .shellNewChatOnRuntime)) { _ in
                settings = nil
            }
            .sheet(isPresented: $isComputersPresented) {
                NavigationStack {
                    DevicePairingView()
                        .toolbar {
                            ToolbarItem(placement: .topBarLeading) {
                                Button("Done") { isComputersPresented = false }
                            }
                        }
                }
            }
            .sheet(item: $consoleComputer) { ACIConsoleDeepLinkSheet(computerId: $0.id) }
            .sheet(isPresented: $isDecisionsPresented) {
                DecisionsScreen()
            }
            .sheet(isPresented: $isInboxPresented) {
                InboxSheet()
            }
            .sheet(item: $routineSheet) { routine in
                NavigationStack {
                    RoutineDetailView(routine: routine)
                        .toolbar {
                            ToolbarItem(placement: .topBarLeading) {
                                Button("Done") { routineSheet = nil }
                            }
                        }
                }
            }
            .sheet(item: $agentRun) { link in
                ACIAgentRunView(goal: "", computerId: link.computerId, runId: link.runId, onExit: { agentRun = nil })
            }
            .sheet(item: $runSheet) { link in
                PhoneRunSheet(runId: link.id)
            }
            .sheet(item: $inviteURL) { item in
                SafariView(url: item.url)
                    .ignoresSafeArea()
            }
            .alert(
                "Couldn't open that link",
                isPresented: Binding(get: { linkError != nil }, set: { if !$0 { linkError = nil } })
            ) {
                Button("OK", role: .cancel) { linkError = nil }
            } message: {
                Text(linkError ?? "")
            }
    }

    private func takePending() {
        guard let link = router.consume() else { return }
        // A new link replaces whatever a previous link opened.
        botSheet = nil
        settings = nil
        isComputersPresented = false
        consoleComputer = nil
        isDecisionsPresented = false
        isInboxPresented = false
        routineSheet = nil
        runSheet = nil
        agentRun = nil
        inviteURL = nil
        meetingsLink = nil
        connectLink = nil
        accountApp = nil
        switch link {
        case .accountApp(let id):
            accountApp = AccountAppLink(id: id)
        case .delivery(let intake, let workspace):
            deliveryLink = DeliveryLink(intake: intake, workspace: workspace)
        case .template(let ids):
            ProductActivity.track("deeplink.opened", ["link": "template", "target_id": ids.first ?? ""])
            modeStore.selectBarItem(.agents)
            router.setPendingTemplates(ids)
        case .connect(let id):
            ProductActivity.track("deeplink.opened", ["link": "connect", "target_id": id])
            connectLink = ConnectLink(connectorId: id)
        case .session(let id):
            openSession(id)
        case .thread(let botId, let threadId):
            Task { await openThread(botId: botId, threadId: threadId) }
        case .call(let room, _, let threadId, let botId):
            Task {
                isResolving = true
                let ringing = await InappCallStore.shared.showRing(room: room)
                isResolving = false
                if !ringing, !botId.isEmpty, !threadId.isEmpty {
                    await openThread(botId: botId, threadId: threadId)
                }
            }
        case .bot(let id):
            Task { await openBot(id) }
        case .channel:
            modeStore.selectBarItem(.agents)
        case .settings(let page):
            settings = SettingsLink(page: page.flatMap(SettingsPageID.init(rawValue:)))
        case .invite(let url):
            inviteURL = IdentifiableURL(url: url)
        case .computers:
            // ACI Computers, the same page the drawer opens (was Settings › Devices).
            modeStore.selectBarItem(.aci)
            ACINavStore.shared.open(.computers)
        case .computerConsole(let id):
            consoleComputer = ConsoleComputerLink(id: id)
        case .computerRun(let computerId, let runId):
            agentRun = AgentRunLink(computerId: computerId, runId: runId)
        case .decisions:
            isDecisionsPresented = true
        case .inbox:
            isInboxPresented = true
        case .inboxItem(let id):
            InboxStore.shared.focusedId = id
            isInboxPresented = true
        case .kernelApproval(let runtimeId, let requestId):
            InboxStore.shared.focusedKernel = KernelApproval.key(runtimeId: runtimeId, requestId: requestId)
            isInboxPresented = true
        case .botChat(let id, let prompt):
            // Filled into the composer; the owner sends it.
            router.setComposerPrefill(prompt)
            Task { await openBot(id) }
        case .phoneTask(let goal, let source):
            Task { await PhoneRunStore.shared.startForMessages(goal: goal, source: source) }
        case .phoneRun(let id):
            runSheet = PhoneRunLink(id: id)
        case .callMain:
            if let main = AgentHubStore.shared.agents.first(where: \.isMainBot) {
                botSheet = main
            } else {
                modeStore.selectBarItem(.agents)
            }
        case .routine(let id):
            Task { await openRoutine(id) }
        case .meetings(let id):
            meetingsLink = MeetingsLink(meetingId: id)
        case .bar(let request):
            // The in-app bar (Features/IslandBar) opens on this with the
            // values filled in; nothing runs until the person reviews it.
            router.setBarRequest(request)
        case .liveWatch(let runId):
            NotificationCenter.default.post(name: .liveRunWatchRequested, object: nil, userInfo: ["runId": runId])
        case .liveSession(let target):
            // A blocked pane: Code opens its terminal or its "On your computer" row.
            router.pendingLiveTarget = target
            modeStore.selectBarItem(.code)
            NotificationCenter.default.post(name: .codeOpenLiveSession, object: nil)
        case .handoff:
            // The bots launchpad composer hands a task to the team (a new bot
            // project + its coordinator), same as HandOffTaskIntent.
            modeStore.selectBarItem(.agents)
        }
    }

    private func openSession(_ id: String, agentId: String? = nil) {
        var info: [String: String] = ["sessionId": id]
        if let agentId { info["agentId"] = agentId }
        NotificationCenter.default.post(name: .openChatSession, object: nil, userInfo: info)
    }

    private func openThread(botId: String, threadId: String) async {
        isResolving = true
        defer { isResolving = false }
        if let threads = try? await ThreadsClient.shared.listThreads(botId: botId),
           let thread = threads.first(where: { $0.id == threadId }),
           let sessionId = thread.currentSessionId, !sessionId.isEmpty {
            openSession(sessionId, agentId: botId)
            return
        }
        // No live session for the thread (or the computer is offline): the
        // bot's page lists its threads.
        await openBot(botId, resolving: false)
    }

    private func openRoutine(_ id: String) async {
        if RoutineStore.shared.routine(withId: id) == nil {
            isResolving = true
            await RoutineStore.shared.refresh()
            isResolving = false
        }
        if let routine = RoutineStore.shared.routine(withId: id) {
            routineSheet = routine
        } else {
            linkError = "That routine isn't on this computer, or your computer is offline."
        }
    }

    private func openBot(_ id: String, resolving: Bool = true) async {
        // `allternit://bot/main/chat` (widgets, controls): the main bot.
        if id == "main" {
            if let main = AgentHubStore.shared.agents.first(where: \.isMainBot) { botSheet = main }
            else { modeStore.selectBarItem(.agents) }
            return
        }
        if let known = AgentHubStore.shared.agent(withId: id) {
            botSheet = known
            return
        }
        if resolving { isResolving = true }
        defer { if resolving { isResolving = false } }
        do {
            botSheet = try await AgentHubStore.shared.refreshAgent(id: id)
        } catch {
            linkError = "That bot isn't on this account, or your computer is offline. (\(error.localizedDescription))"
        }
    }
}
