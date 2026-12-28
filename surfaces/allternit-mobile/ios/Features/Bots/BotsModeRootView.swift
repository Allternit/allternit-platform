import SwiftUI

/// Every screen Bot Mode can push (the PWA's FabricBotView + the bot page
/// sections).
enum BotRoute: Hashable {
    /// A bot chat; nil session = the bot's main chat.
    case chat(botId: String, sessionId: String?)
    case page(String)
    /// All bots' threads, or one bot's.
    case threads(botId: String?)
    case project(BotProjectSummary)
    case groups
    case group(String)
    /// A chat with coding agents (Features/Bots/Rooms).
    case room(String)
    case computers
    case computer(ComputerRecord)
    case botComputer(String)
    case tasks(String)
    case routines(String)
    case memory(String)
    case channels(String)
    /// Hermes parity: the pages the bot page tiles open.
    case soul(String)
    case skills(String)
    case usage(String)
    /// The bot page's Model row.
    case model(String)
    /// The bot's phone: its number, address and channel conversations.
    case phone(String)
    case stage(String)
    /// The existing full Bot Home dashboard (artifacts, automation, files).
    case home(String)
    /// The existing agent editor (Features/Agents/AgentDetailView).
    case settings(String)
    /// A bot settings hub page (Behavior, Abilities, Triggers, Limits, Runs on).
    case botSettings(String, BotSettingsPage)
    /// The account-wide Notifications screen (Quiet hours), from a bot's Limits.
    case quietHours
    /// What the bot made in its chats.
    case artifacts(String)
    /// A project's pane, full screen (openPhonePane on the web).
    case projectPane(ProjectPaneContext, ProjectPaneKind)
    /// A project thread with no chat yet (ProjectSidePanel's waiting state);
    /// it becomes the chat as soon as the thread has a session.
    case projectThread(BotThread)
    /// A Factory node (factoryNodePane).
    case projectNode(dagId: String, nodeId: String, title: String)
    /// Office: the company's pages.
    case office
    /// The same company as a 3D office, over the page it was opened from.
    case officeTower
    /// One of the company's pages.
    case company(CompanyPage)
}

extension BotRoute {
    /// The bot this screen belongs to, for the mode orb's face. Team-level
    /// screens (groups, computers, projects, office) have none.
    var focusedBotId: String? {
        switch self {
        case .chat(let id, _), .page(let id), .botComputer(let id), .tasks(let id), .routines(let id),
             .memory(let id), .channels(let id), .soul(let id), .skills(let id), .usage(let id),
             .model(let id), .phone(let id), .stage(let id), .home(let id), .settings(let id),
             .artifacts(let id), .botSettings(let id, _):
            return id
        case .threads(let id):
            return id
        default:
            return nil
        }
    }
}

/// Bot Mode's navigation path, shared with every pushed screen so async
/// work (a created group, a resolved chat) can push the next screen.
@MainActor
final class BotNavigator: ObservableObject {
    @Published var path: [BotRoute] = []

    func open(_ route: BotRoute) {
        path.append(route)
    }

    /// Every thread row opens: its chat, or its waiting page when the thread
    /// has no session yet.
    func openThread(_ thread: BotThread) {
        if let sessionId = thread.currentSessionId {
            open(.chat(botId: thread.botId, sessionId: sessionId))
        } else {
            open(.projectThread(thread))
        }
    }
}

/// Bot Mode root — public entry, no required init params (lane L3 mounts
/// it as the Bots mode root). The PWA's BotsScreen on the hub: header
/// "Bots" with Connections and Replay intro, and the bots launchpad
/// (BotLaunchpadView). The drawer is the bots rail while this mode is open.
struct BotsModeRootView: View {
    @StateObject private var store = BotModeStore.shared
    @StateObject private var hub = AgentHubStore.shared
    @StateObject private var auth = AuthManager.shared
    @StateObject private var navigator = BotNavigator()
    @ObservedObject private var colors = BotColorStore.shared
    @State private var isConnectionsPresented = false
    /// DEBUG `-open-bot-detail`: the page opens once per launch.
    @State private var openedBotDetail = false
    @StateObject private var pause = BotPauseModel()
    @EnvironmentObject private var modeStore: AppModeStore

    /// Opens the shell drawer (the edge swipe also works).
    var onOpenSidebar: (() -> Void)?

    init(onOpenSidebar: (() -> Void)? = nil) {
        self.onOpenSidebar = onOpenSidebar
    }

    var body: some View {
        NavigationStack(path: $navigator.path) {
            content
                // The web's PhoneHeader (plain icons, no bar chrome); pushed
                // screens keep their own navigation bars.
                .toolbar(.hidden, for: .navigationBar)
                .safeAreaInset(edge: .top, spacing: 0) {
                    // Batch 2 standard header: ☰, the BOTS wordmark, and the
                    // capsule with Sessions · Pages. No Search or Filter on a
                    // mode home: search lives in the Bot sessions view. Office,
                    // Pause all and Connections (the old sliders popover) are
                    // rows under the pages.
                    PhoneHeader(title: "Bots", wordmark: .bots, onMenu: { onOpenSidebar?() }) {
                        PhoneHeaderCapsule {
                            CodeSessionsButton(label: store.waitingCount > 0
                                               ? "Bot sessions, \(store.waitingCount) waiting on you" : "Bot sessions") {
                                navigator.open(.threads(botId: nil))
                            }
                            .overlay(alignment: .topTrailing) {
                                if store.waitingCount > 0 {
                                    Circle().fill(Theme.statusWarning).frame(width: 7, height: 7)
                                        .offset(x: -8, y: 9).accessibilityHidden(true)
                                }
                            }
                        }
                        .padding(.trailing, 10)
                    }
                    .environment(\.botTint, colors.activeHex)
                }
                .safeAreaInset(edge: .top, spacing: 0) {
                    if pause.paused { PausedBanner() }
                }
                .task { await pause.refresh() }
                .lookTabPage(today: .clear)
                .navigationDestination(for: BotRoute.self) { route in
                    BotRouteDestination(route: route)
                }
        }
        .environmentObject(navigator)
        .tint(Color("AccentPrimary"))
        .sheet(isPresented: $isConnectionsPresented) {
            ConnectorsListView()
        }
        .onAppear(perform: openPendingBot)
        .onChange(of: navigator.path) { _, path in store.focusedBotId = path.last?.focusedBotId }
        .onDisappear { store.focusedBotId = nil }
        #if DEBUG
        // `-open-bot-chat <name>`: opens that bot's chat once bots load (screenshots).
        .onChange(of: store.bots.count, initial: true) { _, _ in
            guard let name = UserDefaults.standard.string(forKey: "open-bot-chat"),
                  navigator.path.isEmpty,
                  let bot = store.bots.first(where: { $0.botDisplayName == name }) else { return }
            UserDefaults.standard.removeObject(forKey: "open-bot-chat")
            navigator.path = [.chat(botId: bot.id, sessionId: nil)]
        }
        // `-open-bot-detail[=<name>]`: opens that bot's detail page once bots load.
        .onChange(of: store.bots.count) { _, _ in
            guard launchArgumentEnabled(LaunchArgument.openBotDetail),
                  navigator.path.isEmpty, !openedBotDetail else { return }
            let name = launchArgumentValue(LaunchArgument.openBotDetail)
            guard let bot = store.bots.first(where: { $0.botDisplayName == name })
                ?? store.bots.first(where: { $0.botDisplayName == "Goldie" })
                ?? store.bots.dropFirst().first ?? store.bots.first else { return }
            openedBotDetail = true
            navigator.path = [.page(bot.id)]
            // `-open-bot-settings <behavior|abilities|triggers|limits|runs-on>`: one hub page on top.
            if let raw = UserDefaults.standard.string(forKey: "open-bot-settings"), let page = BotSettingsPage(rawValue: raw) {
                navigator.path.append(.botSettings(bot.id, page))
            }
        }
        // `-open-bot-project <title>`: opens that project once projects load.
        .onChange(of: store.projects.count) { _, _ in
            guard let title = UserDefaults.standard.string(forKey: "open-bot-project"),
                  navigator.path.isEmpty,
                  let project = store.projects.first(where: { $0.title == title }) else { return }
            UserDefaults.standard.removeObject(forKey: "open-bot-project")
            navigator.path = [.project(project)]
        }
        // `-open-office-company <page>`: opens that company page (home, team:support, thing:t1; screenshots).
        .onChange(of: store.bots.count, initial: true) { _, _ in
            guard let raw = UserDefaults.standard.string(forKey: "open-office-company"), !store.bots.isEmpty,
                  navigator.path.isEmpty else { return }
            // `floor`: Office itself, as the Bots menu opens it.
            guard let route = raw == "floor" ? BotRoute.office : CompanyPage(debugName: raw).map(BotRoute.company) else { return }
            UserDefaults.standard.removeObject(forKey: "open-office-company")
            navigator.path = [route]
            // `-office-3d YES`: that page's place in the 3D office, as the switch opens it.
            if UserDefaults.standard.bool(forKey: "office-3d") {
                UserDefaults.standard.removeObject(forKey: "office-3d")
                if case .company(let page) = route { navigator.showTower(at: CompanyStore.shared.place(page)) } else { navigator.showTower(at: .lobby) }
            }
            // `-open-office-company setup:making`: the teams being made, answered by the sample only.
            if raw == "setup:making", SampleWorkspace.isEnabled {
                Task { await CompanyStore.shared.open(); CompanyStore.shared.build() }
            }
        }
        // `-open-group-chat <name>`: opens that room once groups load.
        .onChange(of: store.groups.count) { _, _ in
            guard let name = UserDefaults.standard.string(forKey: "open-group-chat"),
                  navigator.path.isEmpty,
                  let group = store.groups.first(where: { $0.name == name }) ?? store.groups.first else { return }
            UserDefaults.standard.removeObject(forKey: "open-group-chat")
            navigator.path = [.group(group.id)]
        }
        #endif
        .onChange(of: store.pendingOpenBotId) { _, _ in openPendingBot() }
        .onChange(of: store.pendingNewThread) { _, _ in openPendingBot() }
        .onChange(of: store.pendingIncognitoThread) { _, _ in openPendingBot() }
        .onChange(of: store.pendingOpenPhoneBotId) { _, _ in openPendingBot() }
        .onChange(of: store.pendingRoute) { _, _ in openPendingBot() }
        .onChange(of: store.pendingHome) { _, _ in openPendingBot() }
    }

    private func openPendingBot() {
        if let botId = store.pendingOpenBotId {
            store.pendingOpenBotId = nil
            navigator.path = [.chat(botId: botId, sessionId: nil)]
        }
        if let botId = store.pendingOpenPhoneBotId {
            store.pendingOpenPhoneBotId = nil
            navigator.path = [.phone(botId)]
        }
        if store.pendingHome {
            store.pendingHome = false
            navigator.path = []
        }
        if let route = store.pendingRoute {
            store.pendingRoute = nil
            navigator.path = [route]
        }
        if store.pendingNewThread {
            store.pendingNewThread = false
            guard let bot = store.bots.first else { return }
            Task {
                // If the thread can't be made, the bot's main chat still opens.
                let sessionId = try? await store.newThreadSession(for: bot)
                navigator.path = [.chat(botId: bot.id, sessionId: sessionId)]
            }
        }
        if store.pendingIncognitoThread {
            store.pendingIncognitoThread = false
            guard let bot = store.bots.first(where: \.isMainBot) else { return }
            Task {
                // No fallback to the main chat: an incognito pick never lands
                // in a thread that keeps history.
                guard let sessionId = try? await store.newThreadSession(for: bot, title: "Incognito", incognito: true) else { return }
                navigator.path = [.chat(botId: bot.id, sessionId: sessionId)]
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        if !auth.isSignedIn && !auth.isSkippingAuth {
            FriendlyStateView(
                style: .empty,
                icon: "person.crop.circle",
                title: "Sign in to meet your bots",
                message: "Your bots, their threads and group chats live in your account.",
                actionTitle: "Sign in",
                action: { auth.isPresentingAuth = true }
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .lookClearPage()
            // The launchpad owns the orb; without it the shell's orb line
            // keeps the mode button on screen.
            .safeAreaInset(edge: .bottom, spacing: 0) { ShellOrbLine() }
        } else {
            BotLaunchpadView(searchQuery: "")
        }
    }
}

/// Amber "needs you" count (the rail's waiting badge).
struct WaitingBadge: View {
    let count: Int
    var body: some View {
        Text("\(count)")
            .font(.caption2.weight(.semibold))
            .foregroundColor(Theme.statusWarning)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(Theme.statusWarning.opacity(0.18))
            .clipShape(Capsule())
            .accessibilityLabel("\(count) waiting on you")
    }
}

/// Resolves a route to its screen.
struct BotRouteDestination: View {
    let route: BotRoute
    @ObservedObject private var store = BotModeStore.shared
    @ObservedObject private var hub = AgentHubStore.shared

    /// Pages that draw their own look; the rest stay solid.
    var body: some View {
        switch route {
        case .chat, .page, .project, .group: destination
        default: destination.lookSolid()
        }
    }

    @ViewBuilder
    private var destination: some View {
        switch route {
        case .chat(let botId, let sessionId):
            withBot(botId) { BotChatSessionView(bot: $0, explicitSessionId: sessionId) }
        case .page(let botId):
            withBot(botId) { BotPageView(bot: $0) }
        case .threads(let botId):
            BotThreadsView(botId: botId)
        case .project(let project):
            BotProjectPage(project: project)
        case .groups:
            GroupsListView().modifier(OfficeSwitchFromOffice(place: .init(kind: "rooms"), ownRow: true))
        case .office:
            CompanyOfficeView()
        case .officeTower:
            OfficeTowerView()
        case .company(let page):
            CompanyPageView(page: page)
        case .group(let id):
            GroupChatView(groupId: id).modifier(OfficeSwitchFromOffice(place: .init(kind: "room", id: id), ownRow: true))
        case .room(let id):
            RoomView(roomId: id)
        case .computers:
            ComputersListView().modifier(OfficeSwitchFromOffice(place: .init(kind: "computers")))
        case .computer(let computer):
            ComputerDriveView(computer: computer)
        case .botComputer(let botId):
            withBot(botId) { BotComputerView(bot: $0) }.modifier(OfficeSwitchFromOffice(place: .init(kind: "bot", id: botId)))
        case .tasks(let botId):
            withBot(botId) { bot in
                BotThreadTasksView(bot: bot, dockTitle: "Tasks")
                    .background { BotWashedBackground(color: .some(BotColorStore.shared.hex(for: bot))).ignoresSafeArea() }
            }
        case .routines(let botId):
            withBot(botId) { BotRoutinesView(bot: $0) }
        case .memory(let botId):
            withBot(botId) { BotMemoryPage(bot: $0) }
        case .channels(let botId):
            withBot(botId) { BotChannelsView(bot: $0) }
        case .soul(let botId):
            withBot(botId) { BotSoulPage(bot: $0) }
        case .skills(let botId):
            withBot(botId) { BotSkillsPage(bot: $0) }
        case .usage(let botId):
            withBot(botId) { BotUsagePage(bot: $0) }
        case .model(let botId):
            withBot(botId) { AgentDetailView(initialAgent: $0) }
        case .phone(let botId):
            withBot(botId) { BotPhoneView(bot: $0) }
        case .stage(let botId):
            withBot(botId) { BotLiveStageView(bot: $0) }
        case .home(let botId):
            withBot(botId) { BotHomeView(initialAgent: $0) }
        case .settings(let botId):
            withBot(botId) { AgentDetailView(initialAgent: $0) }
        case .botSettings(let botId, let page):
            withBot(botId) { BotSettingsPageView(bot: $0, page: page) }
        case .quietHours:
            NotificationsSettingsView()
        case .artifacts(let botId):
            withBot(botId) { BotArtifactsList(bot: $0) }
        case .projectPane(let context, let kind):
            ProjectPaneScreen(context: context, initialKind: kind)
        case .projectThread(let thread):
            BotProjectThreadPage(thread: thread)
        case .projectNode(let dagId, let nodeId, let title):
            ProjectNodePageView(dagId: dagId, nodeId: nodeId, title: title)
        }
    }

    @ViewBuilder
    private func withBot<Content: View>(_ botId: String, @ViewBuilder _ content: (AgentRecord) -> Content) -> some View {
        if let bot = store.bot(botId) {
            content(bot)
        } else if hub.isLoading {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            FriendlyStateView(style: .empty, icon: "questionmark.circle", title: "Bot not found",
                              message: "This bot was removed or isn't shared with you.")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}


/// The Bots screen's pause state (`GET`/`PUT /api/v1/bots/pause`, by "ios").
@MainActor
final class BotPauseModel: ObservableObject {
    @Published private(set) var paused = false
    private let client = BotModeClient.shared

    func refresh() async {
        guard let state = try? await client.botPauseState() else { return }
        apply(state.paused)
    }

    func toggle() async {
        let target = !paused
        guard let state = try? await client.setBotPaused(target, by: "ios") else { return }
        apply(state.paused)
    }

    private func apply(_ value: Bool) {
        paused = value
        // The widget and the Pause control read the same flag.
        if var snap = AppGroupStore.snapshot {
            snap.paused = value
            AppGroupStore.saveSnapshot(snap)
            StatusSnapshotWriter.write(snap)
        }
    }
}

struct PausedBanner: View {
    var body: some View {
        Text("All bots are paused. Routines and automatic replies are on hold. Your own messages still run.")
            .font(.system(size: 13))
            .foregroundColor(Color("TextPrimary"))
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(Theme.statusWarning.opacity(0.18))
            .accessibilityAddTraits(.isStaticText)
    }
}
