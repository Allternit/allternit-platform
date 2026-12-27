import SwiftUI
import UIKit

// MARK: - Mode host shell

/// Top-level shell (the PWA phone shell, allternit-ai
/// src/fabric-session/phone/PhoneShell.tsx): one section fills the screen,
/// no bottom bar and no banner above it (the computer chip rides above the
/// composer, ComputerChipSlot). The menu is the
/// Arc drawer (HistorySidebarView): min(80% of the screen, 360) wide (D5). It
/// springs in from the left edge and the page pushes right with it, scaled to
/// 0.94 with ~36 pt corners (the menu button rides on the page). It closes
/// with a tap on the visible page strip or a drag/flick back to the edge. The drawer's mode orb opens the three-mode pill (Home · Code · ACI; Bots is a rail, AppModeStore.botsRail); only a hold on the composer (or ACI) mode orb opens Shelves. Cowork is NOT a mode; it's a composer-level toggle inside Home.
struct MainWorkspaceView: View {
    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var computeGate = ComputeStatusStore.shared
    @ReducedMotion private var reduceMotion
    @State private var isModeHubPresented = false
    /// A page (Code's terminal look) asked for terminal black behind the
    /// status bar and home indicator.
    @State private var terminalChrome = false
    /// A view intro is open: the shell orb hides so it never sits on the sheet.
    @State private var introShowing = false
    @State private var isMeetingsPresented = false
    @ObservedObject private var meetings = MeetingsStore.shared
    @ObservedObject private var hubAgents = AgentHubStore.shared
    @ObservedObject private var hubBots = BotModeStore.shared
    @ObservedObject private var hubSessions = ShellSessionsStore.shared
    @State private var isSidebarOpen = false
    @State private var dragOffset: CGFloat = 0
    @State private var selectedSessionId: String? = nil
    @State private var screenWidth: CGFloat = 390
    @State private var isOverviewPresented = false
    @State private var artifactSession: ArtifactStudioSession?
    /// A Recents row from another install, while the server says what it opens as.
    @State private var sessionLookup: SessionLookupState? = nil
    /// The section last drawn. `.shellModeReset` arrives inside
    /// `setShellMode`, before this follows `activeTab`, so the reset can tell
    /// a re-pick of the mode on screen from an arrival from elsewhere.
    @State private var shownTab: ModeBarItem? = nil

    /// PhoneShell DRAWER_FRACTION / DRAWER_MAX.
    private var sidebarWidth: CGFloat { min(screenWidth * 0.80, 360) }

    /// Drawer position from 0 (closed) to 1 (open), tracking live drags.
    private var sidebarProgress: CGFloat {
        let base = isSidebarOpen ? sidebarWidth : 0
        return min(max(base + dragOffset, 0), sidebarWidth) / sidebarWidth
    }

    /// Arc spring.smooth: critically damped, never overshoots the edge.
    private var drawerAnimation: Animation {
        Motion.pick(PolishTokens.push, reduced: reduceMotion)
    }

    /// `-AgentsWallDemo`: ACI on Computers, with fake agents. A method of its own because the
    /// launch-argument closure below is at the compiler's type-check limit.
    private func openAgentsWallDemoIfRequested() {
        #if DEBUG
        guard launchArgumentEnabled("AgentsWallDemo") else { return }
        // Later too: the shell restores its own mode after first appear and would undo a single early pick.
        Task { @MainActor in
            for delay in [0.0, 1.5, 3.5] {
                try? await Task.sleep(for: .seconds(delay))
                modeStore.selectBarItem(.aci)
                ACINavStore.shared.open(.computers)
            }
        }
        #endif
    }

    var body: some View {
        shellBody
            .background(OpenComputerAgentListener())
            // 409 compute_required from any agent route opens the gate.
            .sheet(isPresented: $computeGate.showGateSheet) { ComputeGateSheet() }
            // New pill → Incognito (kept off shellBody's long chain so it type-checks in time).
            .onReceive(NotificationCenter.default.publisher(for: .composerNewIncognito)) { _ in openIncognito() }
    }

    /// New pill → Incognito: a private chat (Home) or a private thread
    /// with the main bot (Bots), like web NewOrb `startIncognitoThread`.
    private func openIncognito() {
        switch modeStore.shellMode {
        case .home:
            selectedSessionId = nil
            modeStore.selectBarItem(.chats)
            NotificationCenter.default.post(name: .shellNewIncognitoChat, object: nil)
        case .bots:
            modeStore.openBotsRail()
            hubBots.pendingIncognitoThread = true
        case .code, .aci:
            break
        }
    }

    private var shellBody: some View {
        ZStack(alignment: .leading) {
            // Root backdrop. The page paints its own status bar and home
            // indicator strips (pageView's mask covers the full screen); this
            // only shows behind the page's rounded corners while the rail is
            // out, where it must match the rail.
            // While a Look is on, its wallpaper is here instead, behind the
            // page and the rail alike, and both are glass over it.
            LookRootLayer(today: terminalChrome && sidebarProgress == 0 ? TerminalPalette.background : Color("BgPrimary"))
                .ignoresSafeArea()

            pageView

            // The drawer panel slides in from the leading edge.
            HistorySidebarView(
                selectedSessionId: $selectedSessionId,
                isSidebarOpen: $isSidebarOpen,
                width: sidebarWidth
            )
            .frame(width: sidebarWidth, alignment: .leading)
            .lookEnvironment()
            // One solid rail colour from the status bar through the home
            // indicator (the Claude iOS rail): no bot wash, no frosted page
            // show-through, nothing that turns clear rows into pale patches.
            // With a Look on, the rail is glass over the wallpaper; under
            // Reduce Motion it covers the page, so it stays solid.
            .background(LookPartFill(part: .rail, today: Color("BgPrimary"), solid: reduceMotion).ignoresSafeArea())
            // The rail's edge tracks the page's edge: no strip between them
            // while dragging. Closed, it sits exactly one width off screen.
            .offset(x: reduceMotion ? 0 : (sidebarProgress - 1) * sidebarWidth)
            .opacity(reduceMotion ? Double(sidebarProgress) : 1)
            .simultaneousGesture(drawerGesture, including: isSidebarOpen ? .all : .subviews)
            .accessibilityHidden(!isSidebarOpen)
            .accessibilityAddTraits(.isModal)
            .accessibilityLabel("\(modeStore.shellMode.label) menu")
        }
        .onAppear {
            #if DEBUG
            if launchArgumentEnabled("calm-drawer-open") { isSidebarOpen = true }
            #endif
        }
        .background(
            GeometryReader { proxy in
                Color.clear
                    .onAppear { screenWidth = proxy.size.width }
                    .onChange(of: proxy.size.width) { _, width in screenWidth = width }
            }
        )
        .environment(\.modeHubPresented, isModeHubPresented)
        .overlay {
            if isModeHubPresented {
                ModeHubSheet(isPresented: $isModeHubPresented,
                             currentMode: modeStore.shellMode,
                             baseMode: modeStore.pickedMode,
                             items: hubItems,
                             enabledFlags: meetings.isEnabled ? ["meetings"] : [],
                             onOpen: openHubSection,
                             onOpenMode: selectHubMode)
                    .accessibilityAddTraits(.isModal)
                    .zIndex(20)
            }
        }
        .sheet(isPresented: $isMeetingsPresented) { MeetingsView() }
        .onReceive(NotificationCenter.default.publisher(for: ModeHubSpec.openModeHub)) { _ in
            // Dismiss the keyboard before the bottom sheet takes focus.
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            setSidebar(false)
            isModeHubPresented = true
            Task { await ShellSessionsStore.shared.load() }
            AgentHubStore.shared.fetchAgentsIfNeeded()
            Task { await hubBots.refreshAll() }
        }
        .onReceive(NotificationCenter.default.publisher(for: .composerNewItem)) { _ in
            switch modeStore.shellMode {
            case .home:
                selectedSessionId = nil
                modeStore.selectBarItem(.chats)
                NotificationCenter.default.post(name: .shellNewChat, object: nil)
            case .bots:
                modeStore.openBotsRail()
                hubBots.pendingNewThread = true
            case .code, .aci:
                break // Their live hosts reset their own session, even if selection is already nil.
            }
        }
        .onChange(of: isSidebarOpen) { _, open in
            if open { Haptics.light(); isModeHubPresented = false }
        }
        // The waiting games window, over every mode (WaitingGamesLayer).
        .overlay { WaitingGamesLayer() }
        // Pet offers: the bot offers help when a run fails off-screen.
        .overlay { PetOfferBannerLayer() }
        // Long jobs: a quiet capsule above the composer.
        .overlay { JobBannerLayer() }
        .overlay { sessionLookupCover }
        // Recents and the overviews open an artifact session in its studio,
        // with its editor or pane, not as a plain chat.
        .onChange(of: selectedSessionId) { _, id in
            guard let id else {
                sessionLookup = nil
                return
            }
            openEditorSession(id: id)
        }
        .fullScreenCover(item: $artifactSession) { session in
            ArtifactStudioView(studio: session)
                // Nothing carries over from another session's view.
                .id(session.sessionId)
        }
        .fullScreenCover(isPresented: $isOverviewPresented) {
            SessionOverviewView(
                mode: modeStore.shellMode,
                onOpen: { session in
                    isOverviewPresented = false
                    switch session.originSurface ?? "" {
                    case "code": modeStore.selectBarItem(.code)
                    case "browser": modeStore.selectBarItem(.aci)
                    default: modeStore.selectBarItem(.chats)
                    }
                    selectedSessionId = session.id
                    setSidebar(false)
                },
                onNew: {
                    isOverviewPresented = false
                    selectedSessionId = nil
                    modeStore.selectBarItem(modeStore.shellMode == .code ? .code : modeStore.shellMode == .aci ? .aci : .chats)
                    if modeStore.shellMode == .home || modeStore.shellMode == .bots {
                        NotificationCenter.default.post(name: .shellNewChat, object: nil)
                    }
                    setSidebar(false)
                },
                onMenu: {
                    isOverviewPresented = false
                    setSidebar(true)
                }
            )
            .environmentObject(modeStore)
        }
        .onReceive(NotificationCenter.default.publisher(for: .shellModeReset)) { _ in
            selectedSessionId = nil
            artifactSession = nil
            isOverviewPresented = false
            resetModeHome(was: shownTab)
        }
        .onAppear { shownTab = modeStore.activeTab }
        .onChange(of: modeStore.activeTab) { _, tab in shownTab = tab }
        .onReceive(NotificationCenter.default.publisher(for: .shellOpenOverview)) { _ in
            Task { await ShellSessionsStore.shared.load() }
            isOverviewPresented = true
        }
        .onReceive(NotificationCenter.default.publisher(for: .shellOpenDrawer)) { _ in
            setSidebar(true)
        }
        // Connections › Runtimes "New chat on <Runtime>": a fresh chat on Chats
        // (ChatRuntimeStore already holds the runtime).
        .onReceive(NotificationCenter.default.publisher(for: .shellNewChatOnRuntime)) { _ in
            isOverviewPresented = false
            selectedSessionId = nil
            modeStore.selectBarItem(.chats)
            setSidebar(false)
            NotificationCenter.default.post(name: .shellNewChat, object: nil)
        }
        // Host overlays (deep links, island bar + strip, calls, intros, arrivals), one modifier so the body chain type-checks.
        .modifier(ShellHostOverlays())
        .onReceive(NotificationCenter.default.publisher(for: .openChatSession)) { note in
            // Bot Home / quick task post this: land on Chats with that
            // session loaded, from whichever section is showing.
            guard let sessionId = note.openChatSessionId else { return }
            selectedSessionId = sessionId
            switch note.userInfo?["originSurface"] as? String {
            case "code": modeStore.selectBarItem(.code)
            case "browser": modeStore.selectBarItem(.aci)
            default: modeStore.selectBarItem(.chats)
            }
            setSidebar(false)
        }
        .onAppear {
            // Projects feed the cowork top deck and the Projects section;
            // load once per launch (ProjectStore dedupes).
            ProjectStore.shared.fetchProjectsIfNeeded()
            // Usage meter (Phase 5): one fetch per launch; streams refresh
            // it on completion (ChatViewModel.finishStreaming).
            UsageStore.shared.fetchUsageIfNeeded()
            // Response-style preferences: loaded here so the very first
            // send can already inject the directive (plan Phase 6).
            PreferencesStore.shared.fetchIfNeeded()
            if launchArgumentEnabled("sidebar") {
                isSidebarOpen = true
            }
            applyDebugLaunchArguments()
        }
    }

    /// DEBUG-only launch arguments (`-mode`, `-shell-mode`, `-open-<section>`), kept out of `body` so the closure type-checks.
    private func applyDebugLaunchArguments() {
        #if DEBUG
        // `-mode <chat|cowork|code|browser>` (DEBUG only): pre-select a
        // mode for UI testing — launch args land in UserDefaults.
        if let modeArg = UserDefaults.standard.string(forKey: "mode"),
           let mode = AppMode(rawValue: modeArg) {
            modeStore.selectBarItem(ModeBarItem.tab(for: mode))
            modeStore.mode = mode
        }
        // `-shell-mode <home|code|aci>` (DEBUG only): pick the orb mode. A legacy
        // `bots` opens Home with the Bots rail (Shell IA decision 2, setShellMode).
        if let shellArg = UserDefaults.standard.string(forKey: "shell-mode"),
           let shell = ShellMode(rawValue: shellArg) {
            modeStore.setShellMode(shell)
        }
        // `-open-<section>` (DEBUG only): land on a section directly
        // (no tap injection in simctl). `-open-settings` and friends are
        // handled by the drawer, which owns the Settings sheet.
        if launchArgumentEnabled("open-projects") || launchArgumentEnabled("calm-projects-pill")
            || launchArgumentEnabled("calm-projects-explainer") || launchArgumentEnabled("calm-new-project") {
            modeStore.selectBarItem(.projects)
        }
        if launchArgumentEnabled("open-artifacts") || launchArgumentValue("calm-artifacts-filter") != nil
            || launchArgumentEnabled("calm-artifacts-list") || CalmArtifactLaunch.isActive {
            modeStore.selectBarItem(.artifacts)
        }
        if launchArgumentEnabled("open-automation") {
            modeStore.selectBarItem(.automation)
        }
        if launchArgumentEnabled("open-customize") {
            modeStore.selectBarItem(.customize)
        }
        // `-customize-mcp-apps` / `-open-mcp-maker`: Catalog › MCP › MCP Apps
        // (the maker sheet opens from ACIMcpAppsView).
        if launchArgumentEnabled("customize-mcp-apps") || launchArgumentEnabled("open-mcp-maker") || launchArgumentEnabled("mcp-sample-apps")
            || UserDefaults.standard.string(forKey: "open-mcp-app") != nil {
            CatalogTabRequest.open(.mcp, page: .mcpApps)
            modeStore.selectBarItem(.customize)
        }
        if launchArgumentEnabled("open-tasks") {
            modeStore.selectBarItem(.tasks)
        }
        if launchArgumentEnabled("open-models") {
            modeStore.selectBarItem(.models)
        }
        if launchArgumentEnabled("open-agent-hub") || launchArgumentEnabled("open-bots") {
            // The Bots root opens the Bots rail over Home (Shell IA decision 2).
            modeStore.selectBarItem(.agents)
        }
        if launchArgumentEnabled("open-aci") {
            modeStore.selectBarItem(.aci)
        }
        openAgentsWallDemoIfRequested()
        // `-open-aci-teach`: ACI with Teach open over the Agent.
        if launchArgumentEnabled("open-aci-teach") {
            modeStore.selectBarItem(.aci)
            ACINavStore.shared.openTeach()
        }
        // `-open-code-filter` (DEBUG only): land on Code — CodeModeView
        // presents the Phase-8 status filter sheet itself.
        if launchArgumentEnabled("open-code-filter") {
            modeStore.selectBarItem(.code)
        }
        #endif
    }

    /// Item 60: picking a mode, the one on screen included, lands on that
    /// mode's home. `setShellMode` already puts the mode's root section back
    /// (that undoes a shared page such as Artifacts); this also clears what a
    /// root section pushed inside itself, which the root tab alone never
    /// reset: ACI's Apps / Computers / Extensions pane and Teach
    /// (ACINavStore), the Bots stack, a just-sent Home chat. Code clears its
    /// own thread on the same notification (CodeModeView).
    private func resetModeHome(was previous: ModeBarItem?) {
        switch modeStore.shellMode {
        case .aci:
            ACINavStore.shared.goHome()
        case .bots:
            // Only when the Bots stack is on screen: a stale flag would pop a
            // bot the drawer opens later, when Bots mounts.
            if previous == .agents { hubBots.pendingHome = true }
        case .home:
            // A just-sent chat has no selection to clear; start fresh as the
            // drawer's New chat does (ChatView is only there on Chats).
            if previous == .chats { NotificationCenter.default.post(name: .shellNewChat, object: nil) }
        case .code:
            break
        }
    }

    private func selectHubMode(_ mode: ShellMode) {
        let from = modeStore.shellMode
        modeStore.setShellMode(mode)
        if from != mode {
            NotificationCenter.default.post(name: ModeHubSpec.modeArrive, object: nil,
                userInfo: ["from": from.hubId, "to": mode.hubId])
        }
    }

    private func hubItems(_ section: ModeHubSection) -> [ModeHubItem] {
        switch section.id {
        case "recents", "sessions":
            let rows = section.id == "recents" ? hubSessions.recentSessions(for: section.mode) : hubSessions.openSessions(for: section.mode)
            return rows.prefix(4).map {
                ModeHubItem(id: $0.id, title: $0.displayTitle)
            }
        default:
            return [] // Sections without a loaded preview still open their real list.
        }
    }

    private func openHubSection(_ section: ModeHubSection, _ item: ModeHubItem?) {
        guard let target = section.target else { return }
        selectHubMode(section.mode)
        switch target {
        case .tab(let tab):
            modeStore.selectBarItem(tab)
            if section.id == "recents" || section.id == "sessions" {
                if let item {
                    // A code or terminal session in Home recents opens in Code.
                    if hubSessions.sessions.first(where: { $0.id == item.id })?.originSurface == "code" { modeStore.selectBarItem(.code) }
                    selectedSessionId = item.id
                }
                else { isOverviewPresented = true }
            }
        case .meetingsSheet:
            isMeetingsPresented = true
        case .aci(let part):
            modeStore.selectBarItem(.aci)
            switch part {
            case .computers: ACINavStore.shared.open(.computers)
            case .extensions: ACINavStore.shared.open(.extensions)
            case .teach: ACINavStore.shared.openTeach()
            }
        }
    }

    private enum SessionLookupState: Equatable {
        case loading(String)
        case unlinked(id: String, noun: String)
    }

    /// Opens an artifact session in its studio. One from another install is
    /// looked up behind a cover, so a plain chat doesn't flash first.
    private func openEditorSession(id: String) {
        let launcher = ArtifactStudioLauncher.shared
        if let session = launcher.session(for: id) {
            selectedSessionId = nil
            artifactSession = session
            return
        }
        guard launcher.needsLookup(id: id) else { return }
        sessionLookup = .loading(id)
        Task {
            // A slow server gets the chat rather than a spinner.
            try? await Task.sleep(for: .seconds(6))
            if sessionLookup == .loading(id) { sessionLookup = nil }
        }
        Task {
            let result = await launcher.lookUpSession(id: id)
            guard selectedSessionId == id else { return }
            switch result {
            case .editor(let session):
                sessionLookup = nil
                selectedSessionId = nil
                artifactSession = session
            case .unlinked(let noun):
                sessionLookup = .unlinked(id: id, noun: noun)
            case .chat:
                sessionLookup = nil
            }
        }
    }

    @ViewBuilder
    private var sessionLookupCover: some View {
        switch sessionLookup {
        case .loading?:
            ZStack {
                Color("BgPrimary").ignoresSafeArea()
                ProgressView("Opening…")
            }
        case .unlinked(let id, let noun)?:
            ZStack {
                Color("BgPrimary").ignoresSafeArea()
                VStack(spacing: 8) {
                    FriendlyStateView(
                        style: .empty,
                        icon: "doc.questionmark",
                        title: "Couldn't find this \(noun)",
                        message: "This chat was started on another install before chats were linked to their files. The \(noun) may still be in Artifacts.",
                        actionTitle: "Open as chat",
                        action: {
                            ArtifactStudioLauncher.shared.treatAsChat(id: id)
                            sessionLookup = nil
                        }
                    )
                    Button("Back") {
                        sessionLookup = nil
                        selectedSessionId = nil
                    }
                    .font(.system(size: 15, weight: .medium))
                    .foregroundColor(Color.lookSecondary)
                    .frame(minHeight: 44)
                }
            }
        case nil:
            EmptyView()
        }
    }

    @ViewBuilder
    private var activeSection: some View {
        switch modeStore.activeTab {
        case .chats:
            ChatView(
                selectedSessionId: $selectedSessionId,
                isSidebarOpen: $isSidebarOpen
            )
        case .projects:
            ProjectsListView(
                onNewChatInProject: { project in
                    // "+ New chat" in a project: select it (the next session
                    // create is stamped via SessionContext.projectId) and
                    // start a fresh Home conversation.
                    ProjectStore.shared.selectedProjectId = project.id
                    selectedSessionId = nil
                    modeStore.selectBarItem(.chats)
                    NotificationCenter.default.post(name: .shellNewChat, object: nil)
                },
                onOpenChat: { session in
                    selectedSessionId = session.id
                    switch session.originSurface {
                    case "code": modeStore.selectBarItem(.code)
                    case "browser": modeStore.selectBarItem(.aci)
                    default: modeStore.selectBarItem(.chats)
                    }
                },
                onOpenSidebar: { setSidebar(true) }
            )
        case .artifacts:
            ArtifactsLibraryView(isSidebarOpen: $isSidebarOpen)
        case .agents:
            BotsModeRootView(onOpenSidebar: { setSidebar(true) })
        case .automation:
            AutomationTasksPhoneView(isSidebarOpen: $isSidebarOpen)
        case .customize:
            CustomizeSheet(isSidebarOpen: $isSidebarOpen)
        case .tasks:
            TasksBoardScreen(isSidebarOpen: $isSidebarOpen)
        case .models:
            ModelsTabView(isSidebarOpen: $isSidebarOpen)
        case .code:
            CodeModeView(isSidebarOpen: $isSidebarOpen, selectedSessionId: $selectedSessionId)
        case .aci:
            ACITabView(isSidebarOpen: $isSidebarOpen, selectedSessionId: $selectedSessionId)
        }
    }

    /// Tabs with no composer of their own. Home, Bots and Code carry the orb in
    /// the composer's orb row; ACI places its own on the same line (it hides
    /// it inside a browser or a run, which carry their own bottom bars).
    private var shellOwnsOrb: Bool {
        switch modeStore.activeTab {
        case .projects, .artifacts, .automation, .customize, .tasks, .models: return true
        case .chats, .agents, .code, .aci: return false
        }
    }

    /// The tab's screen for Look, until a page inside reports its own. ACI
    /// (browsers and desktops) and Code drawn as a terminal are always solid.
    private var lookTab: LookScreen {
        if terminalChrome { return .solidScreen }
        switch modeStore.activeTab {
        case .chats: return .home
        case .code: return LookScreen(surface: .code)
        // The `view:` ids are the web's view types, so a look saved for one shows on every device.
        case .projects: return LookScreen(surface: .project)
        case .agents: return LookScreen(surface: .bot)
        case .artifacts: return .view("library")
        case .automation: return .view("goals-list")
        case .customize: return .view("customize")
        case .tasks: return .view("cowork-tasks")
        case .models: return .view("model-lab")
        case .aci: return .solidScreen
        }
    }

    /// The page: pushed right, scaled and rounded by the drawer progress.
    private var pageView: some View {
        let p = sidebarProgress
        return VStack(spacing: 0) {
            // `phone-main`: the section alone. No top strip (C4): the
            // computer chip sits above each composer instead.
            activeSection
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                // Views without a composer get the orb from the shell, on the
                // composer orb row's line. Composer views keep their own.
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    if shellOwnsOrb && !introShowing {
                        ShellOrbLine()
                    }
                }
                // PhoneNewPill centres on the orb line under these (ACI's
                // panes sit over ACI's own line).
                .environment(\.phoneOrbLineBelow, shellOwnsOrb || modeStore.activeTab == .aci)
                .onPreferenceChange(TerminalChromeKey.self) { terminalChrome = $0 }
                .onPreferenceChange(IntroShowingKey.self) { introShowing = $0 }
                .lookHost(tab: lookTab)
        }
        // Edge to edge, so the pushed page carries its own status bar and
        // home indicator strips.
        .background(LookPartFill(part: .main, today: terminalChrome ? TerminalPalette.background : Color("BgPrimary"))
            .ignoresSafeArea())
        // Hidden from VoiceOver while the menu is open (useInert).
        .accessibilityHidden(isSidebarOpen || isModeHubPresented)
        .allowsHitTesting(!isSidebarOpen && !isModeHubPresented)
        // Left-edge pan opens the menu (useDrawerEdgeOpen, 24pt strip).
        .overlay(alignment: .leading) {
            if !isSidebarOpen {
                Color.clear
                    .frame(width: 24)
                    .contentShape(Rectangle())
                    .ignoresSafeArea()
                    .gesture(drawerGesture)
            }
        }
        // Push: page slides to the drawer width at full size (no scale),
        // radius 38, thin edge, and one light even dim over the whole page,
        // status bar and home indicator included. A tap on it closes the
        // drawer.
        .overlay {
            PolishTokens.pushDim
                .opacity(p)
                .ignoresSafeArea()
                .contentShape(Rectangle())
                .allowsHitTesting(isSidebarOpen)
                .onTapGesture { setSidebar(false) }
                .gesture(drawerGesture, including: isSidebarOpen ? .all : .none)
                .accessibilityLabel("Close menu")
                .accessibilityAddTraits(.isButton)
                .accessibilityHidden(!isSidebarOpen)
        }
        // A mask, not clipShape: clipShape cuts at the safe-area frame, which
        // left the status bar and home indicator strips behind (undimmed,
        // unmoved: the white band at the bottom of the pushed page). The
        // mask shape ignores the safe area, so the page's background and
        // dim travel with it edge to edge.
        .mask {
            RoundedRectangle(cornerRadius: reduceMotion ? 0 : PolishTokens.pushCornerRadius * p, style: .continuous)
                .ignoresSafeArea()
        }
        .overlay {
            RoundedRectangle(cornerRadius: reduceMotion ? 0 : PolishTokens.pushCornerRadius * p, style: .continuous)
                .strokeBorder(Color("BorderSubtle"), lineWidth: 1)
                .opacity(p)
                .ignoresSafeArea()
                .allowsHitTesting(false)
        }
        .offset(x: reduceMotion ? 0 : p * sidebarWidth)
    }

    private func setSidebar(_ open: Bool) {
        if open != isSidebarOpen { open ? Haptics.light() : Haptics.soft() }
        withAnimation(drawerAnimation) {
            isSidebarOpen = open
            dragOffset = 0
        }
    }

    /// Drawer drag: a pan from the left edge opens (past a quarter of the
    /// panel or a quick flick); dragging an open drawer left closes it past
    /// a third, or on a flick toward the edge, else it springs back.
    private var drawerGesture: some Gesture {
        DragGesture(minimumDistance: 10, coordinateSpace: .global)
            .onChanged { gesture in
                // Horizontal pans only: vertical scrolls stay with the lists.
                guard abs(gesture.translation.width) > abs(gesture.translation.height) else { return }
                if isSidebarOpen {
                    dragOffset = min(0, gesture.translation.width)
                } else if gesture.translation.width > 0 {
                    dragOffset = gesture.translation.width
                }
            }
            .onEnded { gesture in
                let velocity = gesture.predictedEndTranslation.width - gesture.translation.width
                let open: Bool
                if isSidebarOpen {
                    open = !(-gesture.translation.width > sidebarWidth / 3 || velocity < -120)
                } else {
                    open = gesture.translation.width > sidebarWidth * 0.25 || velocity > 120
                }
                setSidebar(open)
            }
    }
}

// MARK: - Mode placeholders (UX-4 fills these)

/// Intentional placeholder for surfaces not yet built on iOS — centered
/// mode icon + label, tinted with the mode accent.
struct ModePlaceholderView: View {
    let mode: AppMode

    var body: some View {
        FriendlyStateView(
            style: .empty,
            icon: mode.theme.icon,
            title: "\(mode.label) mode — coming in UX-4",
            message: "This surface isn't part of the iOS app yet."
        )
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color("BgSecondary"))
    }
}



/// The one orb line: the composer orb row's horizontal and bottom padding.
/// The shell's orb, ACI's orb and the composers all use these.
enum ShellOrbLineMetrics {
    static let horizontal: CGFloat = 16
    static let bottom: CGFloat = 6
}

/// The shell's orb for views that have no composer. It reports the orb's
/// on-screen centre to `ShellOrbLineTracker` so `PhoneNewPill` can sit on
/// the same line whatever its own container's bottom edge is.
struct ShellOrbLine: View {
    @State private var id = UUID()
    /// No orb line inside an ACI home live preview: the page's own bar is the one (I5b).
    @Environment(\.isViewPreview) private var isViewPreview

    var body: some View {
        if isViewPreview { EmptyView() } else { line }
    }

    private var line: some View {
        HStack {
            ShellModeOrb()
                .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).midY } action: {
                    ShellOrbLineTracker.shared.report(id, centerY: $0)
                }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, ShellOrbLineMetrics.horizontal)
        .padding(.bottom, ShellOrbLineMetrics.bottom)
        .onDisappear { ShellOrbLineTracker.shared.report(id, centerY: nil) }
    }
}

/// Where the shell's orb line is on screen (global y of the orb's centre),
/// or nil when no `ShellOrbLine` is drawn. Keyed per line so a tab
/// crossfade (the shell's line leaving as ACI's arrives) never clears the
/// one still showing.
@MainActor @Observable
final class ShellOrbLineTracker {
    static let shared = ShellOrbLineTracker()

    private var lines: [UUID: CGFloat] = [:]

    var centerY: CGFloat? { lines.values.max() }

    func report(_ id: UUID, centerY: CGFloat?) {
        if lines[id] != centerY { lines[id] = centerY }
    }
}

/// A page sets this while it is drawn as a terminal; the shell's root backdrop
/// (the strips behind the status bar and home indicator) follows it.
struct TerminalChromeKey: PreferenceKey {
    static let defaultValue = false
    static func reduce(value: inout Bool, nextValue: () -> Bool) { value = value || nextValue() }
}


/// A chat line's Open (`ACINavStore.focusAgent`) switches the shell to ACI. Kept as its
/// own view so the shell's long modifier chain does not grow.
private struct OpenComputerAgentListener: View {
    @EnvironmentObject private var modeStore: AppModeStore
    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .onReceive(NotificationCenter.default.publisher(for: .openComputerAgent)) { _ in
                modeStore.selectBarItem(.aci)
            }
    }
}

/// The shell's host overlays, grouped so `WorkspaceShell.body` stays inside the compiler's type-check budget.
private struct ShellHostOverlays: ViewModifier {
    func body(content: Content) -> some View {
        content
            // Universal Links + push taps (DeepLinkRouter) and the Meet your bots intro.
            .modifier(DeepLinkHost())
            // The in-app island bar (Features/IslandBar): pill at the top of the
            // app, `allternit://bar`, "Do with Allternit". No rail tab.
            .islandBar()
            // The Island strip (D2-15h): idle / working / approval card under the status bar. No rail tab.
            .islandStrip()
            // Allternit calls: ring polling + the incoming / live call screens.
            .modifier(InappCallHost())
            .modifier(MeetYourBotsHost())
            // First-visit intro for each mode, driven by the shell mode store (D2).
            .modeIntros()
            // Team + bot arrivals follow the intros (I13).
            .modeArrivals()
    }
}
