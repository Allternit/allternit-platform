import SwiftUI
import UIKit

/// Recents status filter (PhoneDrawer STATUS_OPTIONS). "All" hides archived
/// sessions (`active == false`), as on the web; "Completed" has no wire
/// signal for chats yet, so it reads like Archived.
enum RecentsStatusFilter: String, CaseIterable {
    case all = "All"
    case active = "Active"
    case completed = "Completed"
    case archived = "Archived"
}

/// Recents last-activity filter (PhoneDrawer DATE_OPTIONS).
enum RecentsDateFilter: String, CaseIterable {
    case all = "Any time"
    case today = "Today"
    case week = "Last 7 days"
    case month = "Last 30 days"
}

// MARK: - Pull to search (every rail)

/// Pull-to-search state for a rail list (Claude iOS: pull the rail down and
/// the search button grows into the blue Search pill; release opens search).
/// The distance comes from the list's real scroll position (RailPullProbe),
/// not from a marker row, so it works on an empty list and on any rail.
@MainActor
final class RailPullModel: ObservableObject {
    static let threshold: CGFloat = 60

    /// Points the list is pulled past its top while the finger is down.
    @Published private(set) var distance: CGFloat = 0
    /// Past the threshold: the button is the blue Search pill.
    @Published private(set) var armed = false
    /// Bumped on each release past the threshold; the rail opens search.
    @Published private(set) var opens = 0

    func update(_ pull: CGFloat) {
        let pull = max(0, pull)
        if abs(pull - distance) >= 0.5 || (pull == 0 && distance != 0) { distance = pull }
        if pull >= Self.threshold, !armed {
            armed = true
            Haptics.light()
        } else if pull < Self.threshold, armed {
            armed = false
        }
    }

    /// The finger lifted: past the threshold opens search, earlier does nothing.
    func release() {
        let open = armed
        reset()
        if open { opens += 1 }
    }

    func reset() {
        if distance != 0 { distance = 0 }
        if armed { armed = false }
    }
}

/// Put inside a rail's scroll content (List row or ScrollView content). It
/// finds the enclosing UIScrollView and reads the real pull from its offset
/// while the finger drags, and the release from its pan gesture. iOS 17 has
/// no onScrollGeometryChange, and a SwiftUI DragGesture on a List never sees
/// the end of a scroll, so this reads UIKit directly.
struct RailPullProbe: UIViewRepresentable {
    let model: RailPullModel

    func makeCoordinator() -> Coordinator { Coordinator(model: model) }

    func makeUIView(context: Context) -> ProbeView {
        let view = ProbeView()
        view.isUserInteractionEnabled = false
        view.coordinator = context.coordinator
        return view
    }

    func updateUIView(_ uiView: ProbeView, context: Context) {
        context.coordinator.model = model
    }

    static func dismantleUIView(_ uiView: ProbeView, coordinator: Coordinator) {
        coordinator.detach()
    }

    final class ProbeView: UIView {
        weak var coordinator: Coordinator?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            guard window != nil else { coordinator?.detach(); return }
            var ancestor = superview
            while let view = ancestor, !(view is UIScrollView) { ancestor = view.superview }
            coordinator?.attach(ancestor as? UIScrollView)
        }
    }

    @MainActor
    final class Coordinator: NSObject {
        var model: RailPullModel
        private weak var scrollView: UIScrollView?

        init(model: RailPullModel) { self.model = model }

        func attach(_ view: UIScrollView?) {
            guard let view, view !== scrollView else { return }
            detach()
            scrollView = view
            // A short or empty list can still be pulled.
            view.alwaysBounceVertical = true
            view.panGestureRecognizer.addTarget(self, action: #selector(handlePan(_:)))
            model.reset()
        }

        func detach() {
            scrollView?.panGestureRecognizer.removeTarget(self, action: #selector(handlePan(_:)))
            scrollView = nil
            model.reset()
        }

        @objc private func handlePan(_ pan: UIPanGestureRecognizer) {
            guard let view = scrollView else { return }
            switch pan.state {
            case .began, .changed:
                model.update(-(view.contentOffset.y + view.adjustedContentInset.top))
            case .ended:
                model.release()
            default:
                model.reset()
            }
        }
    }
}

extension View {
    /// Pull-to-search on a rail list: place on the list's first row or the
    /// scroll content. One model per rail host; the button reads it.
    func railPullToSearch(_ model: RailPullModel?) -> some View {
        background {
            if let model {
                RailPullProbe(model: model)
                    .frame(width: 1, height: 1)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .onAppear { model.reset() }
            }
        }
    }
}

/// The rail's search button. At rest it is the round glass button; pulled,
/// it widens with the finger, and past the threshold it is the blue Search
/// pill (one haptic, from the model). A tap always opens search.
struct RailPullSearchButton: View {
    @ObservedObject var pull: RailPullModel
    let action: () -> Void
    @ReducedMotion private var reduceMotion

    private static let label = "Search chats, projects and bots"

    var body: some View {
        Group {
            if pull.distance < 2 && !pull.armed {
                Button(action: action) {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 17, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Self.label)
            } else {
                // Reduced motion: no widening with the finger, only the pill.
                let progress = reduceMotion ? (pull.armed ? 1 : 0) : min(1, pull.distance / RailPullModel.threshold)
                Button(action: action) {
                    HStack(spacing: 6) {
                        Image(systemName: "magnifyingglass").font(.system(size: 15, weight: .semibold))
                        if progress >= 0.7 {
                            Text("Search").font(.system(size: 15, weight: .semibold)).lineLimit(1).fixedSize()
                        }
                    }
                    .foregroundColor(pull.armed ? .white : Color("TextPrimary"))
                    .frame(width: 40 + 56 * progress, height: 40)
                    .background(Capsule().fill(pull.armed ? Color.blue : Color("BgPrimary")))
                    .overlay(Capsule().strokeBorder(Color("BorderSubtle"), lineWidth: pull.armed ? 0 : 1))
                    .clipShape(Capsule())
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Self.label)
            }
        }
        .accessibilityIdentifier("drawerSearch")
        .animation(reduceMotion ? nil : .spring(response: 0.25, dampingFraction: 0.8), value: pull.armed)
    }
}

/// The phone drawer (allternit-ai src/fabric-session/phone/PhoneDrawer.tsx):
/// the active mode's rail, laid out like Claude iOS. Top line: the mode orb
/// (tap opens the four-mode pill over the line; Shelves is the composer
/// orb's hold only), the mode's wordmark and the mode orb. Then
/// sessions only (page rows live in the mode wordmark's pages menu), Pinned, and Recents with See all + a filter — swipe a recent left to
/// delete it, long-press to drag it into your own order. Pull the list down
/// for search. The list scrolls under a solid footer: the account avatar in its usage ring (opens
/// Settings), Search, and the New pill (a tap opens the New menu).
///
/// Bots mode shows the Bots rail (lane L4 owns its contents).
struct HistorySidebarView: View {
    @Binding var selectedSessionId: String?
    @Binding var isSidebarOpen: Bool
    /// Drawer width — min(92% of the screen, 440), set by MainWorkspaceView.
    var width: CGFloat = 320

    @EnvironmentObject private var modeStore: AppModeStore
    @EnvironmentObject private var authManager: AuthManager
    @State private var appShortcuts: [AppsShelfRow] = []
    @State private var shortcutOwner: String?
    @State private var openShortcut: AppsShelfView.OpenedApp?
    @StateObject private var pinsStore = RailPinsStore.shared
    /// The user's own sections and the Recents count (Shell IA I3).
    @ObservedObject private var railSections = RailSectionsStore.shared
    @ObservedObject private var railViewRows = RailViewsStore.shared
    @ObservedObject private var store = ShellSessionsStore.shared
    @ObservedObject private var usage = UsageStore.shared

    @State private var actionError: String? = nil
    @State private var renameTarget: AgentSession? = nil
    @State private var renameDraft = ""
    @State private var shareTarget: HoldShare? = nil
    @State private var deleteTarget: AgentSession? = nil
    @State private var statusFilter: RecentsStatusFilter = .all
    @State private var dateFilter: RecentsDateFilter = .all
    /// Home's type filter (PhoneDrawer TYPE_OPTIONS; tasks aren't recents here).
    @State private var typeFilter: Set<RecentType> = []
    /// Long-press reorder (phone-ui-store manualOrder): session ids first, in
    /// this order; the rest follow by recency.
    @AppStorage("allternit-phone-ui-manual-order") private var manualOrderRaw = ""

    enum RecentType: String, CaseIterable {
        case chat = "Chat", task = "Task", agent = "Agent"

        /// Old cowork sessions are chats (Cowork folded into Chat).
        static func of(_ session: AgentSession) -> RecentType {
            if let agentId = session.agentId, !agentId.isEmpty { return .agent }
            return .chat
        }
    }

    private var isRecentsFiltered: Bool {
        statusFilter != .all || dateFilter != .all || !typeFilter.isEmpty
    }

    @State private var isSettingsPresented = false
    @State private var isSearchPresented = false
    /// Customize mode (the ⋯ beside More): grip, +, −, ×, New section, Recents 3/5/10.
    @State private var isCustomizing = false
    /// Customize mode's tap path: the chat tapped first, waiting for a section tap.
    @State private var pendingSectionSessionId: String? = nil
    /// The section whose name field is open (a new section starts there).
    @State private var renamingSectionId: String? = nil
    /// The section the + picker adds to.
    @State private var pickerSection: RailPickerTarget? = nil
    /// Pull-to-search, shared by the Home/Code/ACI list and the Bots rail.
    /// Held in @State, not @StateObject, so a drag redraws only the search
    /// button (RailPullSearchButton observes it), never the whole rail.
    @State private var pull = RailPullModel()
    @State private var isQuickTaskPresented = false
    @State private var isNewBotPresented = false
    @State private var isScheduledTaskPresented = false
    @State private var isNewProjectPresented = false
    @State private var isMiniAppsPresented = false
    @State private var isComputersPresented = false
    @State private var isPhonesPresented = false
    @State private var isMeetingsPresented = false
    @State private var isFilesPresented = false
    /// The ACI list's "Views ⋯": the ACI home edit sheet (one store).
    @State private var isAciEditPresented = false
    @State private var isCustomizePresented = false
    @State private var isEditRailPresented = false
    /// Recents rows past the preview that "Show N more" has opened (Desktop recentsExtra).
    @State private var recentsExtra = 0
    private var recentsCount: Int { railViewRows.recentsCount(for: modeStore.shellMode) }
    private var recentsMore: Bool { railViewRows.recentsMore(for: modeStore.shellMode) }
    private var recentsSeeAll: Bool { railViewRows.recentsSeeAll(for: modeStore.shellMode) }
    @State private var isConnectorsPresented = false
    /// "Continue CLI session": the surface the picked-up session opens in.
    @State private var cliPickerSurface: CLIPickerSurface? = nil
    /// Coding-agent sessions running outside Allternit on the user's computer (Code mode's "On this computer" group).
    @State private var liveSessions = TerminalSessionsStore()
    @State private var liveSheetSession: LiveSession? = nil
    @ObservedObject private var phones = BotPhonesStore.shared

    struct CLIPickerSurface: Identifiable {
        let id: String
    }

    struct RailPickerTarget: Identifiable {
        let id: String
    }
    @ObservedObject private var botStore = BotModeStore.shared
    @ObservedObject private var botStatus = BotStatusStore.shared
    @State private var botsGlyphPlay = 0

    private let spring = Animation.spring(response: 0.35, dampingFraction: 0.86, blendDuration: 0)

    var body: some View {
        ZStack(alignment: .topLeading) {
            ZStack(alignment: .bottom) {
                VStack(alignment: .leading, spacing: 0) {
                    header
                    NativeWorkspaceSwitcher { go(.projects) }

                    if isCustomizing && hasSections {
                        RailCustomizeBanner(
                            hint: customizeHint,
                            onCancelHint: { pendingSectionSessionId = nil },
                            onDone: endCustomizing
                        )
                    }

                    if modeStore.shellMode == .bots {
                        botsRail
                    } else {
                        railList
                    }
                }
                // Content is proposed exactly the drawer width, so nothing
                // wider than the panel can push the rows past its edges.
                .frame(width: width, alignment: .leading)

                footer
                    .frame(width: width)
            }
            .frame(width: width, alignment: .leading)
        }
        // Pinned to the leading edge: content wider than the panel overflows
        // trailing (clipped) instead of spilling off the left of the screen.
        .frame(width: width, alignment: .topLeading)
        .clipped()
        // The layout stays safe-area-respecting so header and footer clear
        // the island and home indicator; MainWorkspaceView paints the
        // panel (rounded trailing corners) edge to edge behind it.
        .task(id: isSidebarOpen ? authManager.currentUserId : nil) {
            guard isSidebarOpen, let owner = authManager.currentUserId else { return }
            let shelf = try? await AppsShelfClient.shared.shelf()
            guard !Task.isCancelled, owner == authManager.currentUserId else { return }
            shortcutOwner = owner
            appShortcuts = ((shelf?.yours ?? []) + (shelf?.servers.filter(\.installed) ?? [])).filter(\.navigationPinned)
        }
        .fullScreenCover(item: $openShortcut) { app in
            AppsOpenedView(app: app) { openShortcut = nil }
        }
        .sheet(isPresented: $isSettingsPresented) {
            SettingsView()
                // Passed in, not inherited: Sign in closes this sheet and opens the
                // root sign-in sheet in the same tick, and SettingsView redraws
                // once more after its presenter's environment is gone (crash 11-22).
                .environmentObject(authManager)
                .environmentObject(modeStore)
        }
        // Connections › Runtimes "New chat on …" closes Settings onto the chat.
        .onReceive(NotificationCenter.default.publisher(for: .shellNewChatOnRuntime)) { _ in
            isSettingsPresented = false
        }
        .sheet(isPresented: $isQuickTaskPresented) {
            QuickTaskSheet()
        }
        .sheet(isPresented: $isNewBotPresented) {
            NewBotSheet { outcome in
                Task {
                    await botStore.refreshAll()
                    if let botId = outcome.botIds.first { openBotChat(botId) }
                }
            }
        }
        .sheet(isPresented: $isScheduledTaskPresented) {
            CreateAutomationTaskSheet { name, prompt, schedule in
                createScheduledTask(name: name, prompt: prompt, schedule: schedule)
            }
        }
        .sheet(isPresented: $isNewProjectPresented) {
            NewProjectSheet { title, description in
                Task {
                    if let project = try? await ProjectStore.shared.createProject(title: title, description: description) {
                        ProjectStore.shared.selectedProjectId = project.id
                        go(.projects)
                    }
                }
            }
        }
        .sheet(isPresented: $isMiniAppsPresented) {
            MiniAppsStoreView()
        }
        .sheet(isPresented: $isComputersPresented) {
            ConnectComputerSheet()
        }
        .sheet(isPresented: $isPhonesPresented) {
            PhonesSheet { botId in openBotPhone(botId) }
        }
        .sheet(isPresented: $isMeetingsPresented) {
            MeetingsView()
        }
        // Files: the Files dashboard, never Computers (Eoj 12-07).
        .sheet(isPresented: $isFilesPresented) {
            NavigationStack {
                FilesDashboardView()
                    .navigationTitle("Files")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { isFilesPresented = false }
                        }
                    }
            }
        }
        .sheet(isPresented: $isAciEditPresented) {
            EditRailSheet(chats: store.sessions.filter { $0.active && !$0.archived }, startTab: .rail)
                .environmentObject(modeStore)
        }
        .sheet(isPresented: $isCustomizePresented) {
            CustomizeSheet()
        }
        .sheet(isPresented: $isEditRailPresented) {
            EditRailSheet(chats: store.sessions.filter { $0.active && !$0.archived })
                .environmentObject(modeStore)
        }
        .sheet(isPresented: $isConnectorsPresented) {
            ConnectorsListView()
        }
        .sheet(item: $liveSheetSession) { session in
            // Same card and actions as the Sessions overview: Move here (confirms), Open a copy, New session here, steer.
            ScrollView {
                OnYourComputerRow(session: session, store: liveSessions, layout: .grid) { _, _ in
                    // The terminal itself opens from the Sessions overview.
                    liveSheetSession = nil
                    closeDrawer()
                    NotificationCenter.default.post(name: .shellOpenOverview, object: nil)
                }
                .padding(16)
            }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
        .sheet(item: $pickerSection) { target in
            RailAddToSectionSheet(store: railSections, sectionId: target.id, chats: sectionCandidates)
        }
        .sheet(item: $cliPickerSurface) { picker in
            NativeSessionPickerSheet(surface: picker.id) { sessionId in
                openPickedUpSession(sessionId, surface: picker.id)
            }
        }
        .task {
            // Teammates and the Bots badge read these.
            AgentHubStore.shared.fetchAgentsIfNeeded()
            await botStore.refreshThreads()
            // The Phones badge: unread across the bots' phones.
            await phones.refresh()
        }
        .fullScreenCover(isPresented: $isSearchPresented) {
            ShellSearchView(
                sessions: store.sessions,
                onOpenView: openSectionView,
                actions: newOptions.map { option in
                    ShellSearchAction(id: option.id, label: option.label, icon: option.icon, run: option.action)
                },
                onOpenSession: { open($0) },
                onOpenProject: { project in
                    ProjectStore.shared.selectedProjectId = project.id
                    go(.projects)
                },
                onOpenBot: { bot in openBotChat(bot.id) }
            )
        }
        .alert("Rename", isPresented: Binding(
            get: { renameTarget != nil },
            set: { if !$0 { renameTarget = nil } }
        )) {
            TextField("Name", text: $renameDraft)
            Button("Cancel", role: .cancel) { renameTarget = nil }
            Button("Save") { commitHoldRename() }
        }
        .confirmationDialog(
            "Delete “\(deleteTarget?.displayTitle ?? "this chat")”?",
            isPresented: Binding(get: { deleteTarget != nil }, set: { if !$0 { deleteTarget = nil } }),
            titleVisibility: .visible
        ) {
            Button(holdTitle: "Delete", role: .destructive) { [pendingTarget = deleteTarget] in if let s = pendingTarget { deleteTarget = nil; delete(s) } }
            Button("Cancel", role: .cancel) { deleteTarget = nil }
        } message: {
            Text("You have 10 seconds to Undo before deletion starts.")
        }
        .sheet(item: $shareTarget) { target in
            ThreadShareSheet(sessionId: target.id, title: target.title, messages: target.messages)
        }
        .alert("Something went wrong", isPresented: Binding(
            get: { actionError != nil },
            set: { if !$0 { actionError = nil } }
        )) {
            Button("OK", role: .cancel) { actionError = nil }
        } message: {
            Text(actionError ?? "")
        }
        .task {
            await store.load()
            #if DEBUG
            // `-open-settings` / `-open-settings-memory` / `-open-usage`
            // (DEBUG only): jump straight to the settings sheet for UI
            // testing/screenshots — no tap injection in simctl.
            if launchArgumentEnabled("open-settings")
                || launchArgumentEnabled("open-settings-memory")
                || launchArgumentEnabled("open-settings-privacy")
                || launchArgumentEnabled("open-settings-connections")
                || launchArgumentEnabled("open-settings-brain-spike")
                || launchArgumentEnabled("open-settings-meetings")
                || launchArgumentEnabled(LaunchArgument.calmSettings)
                || launchArgumentEnabled(LaunchArgument.calmSettingsAdvanced)
                || launchArgumentEnabled(LaunchArgument.calmSettingsInfo)
                || launchArgumentEnabled(LaunchArgument.calmUsage)
                || launchArgumentEnabled("open-usage") {
                isSettingsPresented = true
            }
            // Meetings (lane 2.11): the sheet, its live page / recap / paste
            // sheet, or the Connectors calendar prompt.
            if launchArgumentEnabled("open-meetings") || launchArgumentEnabled("open-meeting-live")
                || launchArgumentEnabled("open-meeting-recap") || launchArgumentEnabled("open-meetings-paste") {
                isMeetingsPresented = true
            }
            if launchArgumentEnabled("open-connectors-meetings") || launchArgumentEnabled("open-connectors") { isConnectorsPresented = true }
            if launchArgumentEnabled("open-search") || launchArgumentEnabled(LaunchArgument.calmSearch) { isSearchPresented = true }
            if launchArgumentEnabled(LaunchArgument.calmRecentsSelect) || launchArgumentEnabled(LaunchArgument.calmOverviewMenu) {
                // The shell presents the overview; give it a beat to subscribe.
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) {
                    NotificationCenter.default.post(name: .shellOpenOverview, object: nil)
                }
            }
            if launchArgumentEnabled("open-quick-task") { isQuickTaskPresented = true }
            // `-calm-rail-customize`: the drawer opens in customize mode (screenshots).
            if launchArgumentEnabled("calm-rail-customize") { isCustomizing = true }
            #endif
        }
        // Released past the threshold on either rail: the same full-screen
        // search the button opens.
        .onReceive(pull.$opens.dropFirst()) { _ in isSearchPresented = true }
        .onChange(of: isSidebarOpen) { _, isOpen in
            pull.reset()
            if !isOpen { endCustomizing() }
            // Refresh each time the drawer is revealed so new chats show up.
            if isOpen {
                Task { await store.load() }
                Task { await phones.refresh() }
            }
        }
        .onChange(of: modeStore.shellMode) { _, _ in
            // Filters belong to the mode's list; a mode switch starts clean.
            if !hasSections { endCustomizing() }
            pendingSectionSessionId = nil
            statusFilter = .all
            dateFilter = .all
            typeFilter = []
            recentsExtra = 0
        }
        .onReceive(NotificationCenter.default.publisher(for: .historyMutated)) { _ in
            Task { await store.load() }
        }
    }

    // MARK: - Header

    /// Wordmark · the mode orb (Shell IA 12-04). Inbox is not in the drawer. The solid 41 pt orb sits at the trailing
    /// edge and opens LEFT over the wordmark, so the pill never clips right.
    private var header: some View {
        ZStack(alignment: .leading) {
            HStack(spacing: 8) {
                ShellWordmark(mode: modeStore.shellMode)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .clipped()
                // Reserves the orb's slot; the orb itself is the overlay below.
                Color.clear.frame(width: ModeHubSpec.orbSize, height: ModeHubSpec.orbSize)
            }
            .overlay(alignment: .trailing) {
                ShellModeOrb(opensShelves: false, inRail: true)
            }
            .zIndex(1)
        }
        .frame(minHeight: 44)
        .padding(.leading, 12)
        .padding(.trailing, 14)
        .padding(.top, 6)
        .padding(.bottom, 10)
    }

    /// The search button. While the list is pulled down it grows; past the
    /// threshold it is the blue "Search" pill, and releasing opens search.
    private var pullSearchButton: some View {
        RailPullSearchButton(pull: pull) { isSearchPresented = true }
    }

    /// 40pt glass circle (GlassCircleButton), red count top-right.
    private func roundButton(systemName: String, label: String, id: String, badge: Int = 0, action: @escaping () -> Void) -> some View {
        GlassCircleButton(systemImage: systemName, label: label, size: 40, action: action)
            .overlay(alignment: .topTrailing) {
                if badge > 0 {
                    Text(badge > 99 ? "99+" : "\(badge)")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundColor(.white)
                        .padding(.horizontal, 4)
                        .frame(minWidth: 16, minHeight: 16)
                        .background(Capsule().fill(Theme.statusError))
                        .offset(x: 4, y: -4)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .accessibilityIdentifier(id)
    }


    // MARK: - Home / Code / ACI list

    private var railList: some View {
        List {
            // Top row: carries the pull probe (it reads the list's real
            // scroll position, so an empty list pulls too).
            Color.clear
                .frame(height: 1)
                .railPullToSearch(pull)
                .listRowInsets(EdgeInsets())
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
            .accessibilityHidden(true)

            if let owner = shortcutOwner, owner == authManager.currentUserId, !appShortcuts.isEmpty,
               modeStore.shellMode == .home || modeStore.shellMode == .aci {
                sectionLabel("Pinned apps")
                ForEach(appShortcuts) { row in
                    Button {
                        Task {
                            let link = await AppsShelfClient.shared.openLink(for: row)
                            guard owner == authManager.currentUserId else { return }
                            if let url = AppsShelfLinks.openURL(for: link) {
                                openShortcut = AppsShelfView.OpenedApp(url: url, name: row.name)
                            } else { actionError = "Couldn’t open this app." }
                        }
                    } label: {
                        Label(row.name, systemImage: "app").lineLimit(1).frame(minHeight: 44)
                    }.buttonStyle(DrawerRowPressStyle()).drawerRow()
                }
            }
            if modeStore.shellMode == .aci {
                // ACI has no sessions: one ordered tab list, then the selected widgets.
                ACIDrawerViewList(onOpen: openSectionView, onEdit: { isAciEditPresented = true })
                    .drawerRow()
            } else {
                // Views added in Edit > Rail: plain rows, one per view (Eoj 12-07: not a folder).
                ForEach(railViewRows.views(for: modeStore.shellMode), id: \.self) { id in
                    Button {
                        Haptics.light()
                        openSectionView(id)
                    } label: {
                        HStack(spacing: 10) {
                            Image(systemName: RailViewMeta.symbol(id))
                                .font(.system(size: 15))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 22)
                            Text(RailViewMeta.label(id))
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 12)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(DrawerRowPressStyle())
                    .drawerRow()
                    .accessibilityIdentifier("railViewRow-\(id)")
                }

                RailBigPreviews(onOpen: openSectionView)
                    .drawerRow()

                if !pinnedSessions.isEmpty {
                    sectionLabel("Pinned")
                    ForEach(pinnedSessions) { session in
                        Button {
                            Haptics.light()
                            pickOrOpen(session)
                        } label: {
                            recentRowBody(session)
                                .overlay(pickedOutline(session))
                        }
                        .buttonStyle(DrawerRowPressStyle())
                        .drawerRow()
                        .accessibilityIdentifier("pinnedRow\(session.id)")
                    }
                }

                if hasSections {
                    RailSectionsView(
                        store: railSections,
                        customizing: isCustomizing,
                        sessionsById: sessionsById,
                        sessionRow: { session in
                            Button {
                                Haptics.light()
                                open(session)
                            } label: {
                                recentRowBody(session)
                            }
                            .buttonStyle(DrawerRowPressStyle())
                            .accessibilityIdentifier("sectionChatRow\(session.id)")
                        },
                        onOpenView: openSectionView,
                        onAdd: { pickerSection = RailPickerTarget(id: $0) },
                        pendingSession: isCustomizing ? pendingSectionSession : nil,
                        onPendingConsumed: { pendingSectionSessionId = nil },
                        renamingId: $renamingSectionId,
                        onNewSection: createSection
                    )
                }

                recentsLabel
                recentsContent
                seeAllRow
            }

            if modeStore.shellMode == .code { onThisComputerGroup }

            // Room for the floating footer (More row + footer line).
            Color.clear.frame(height: 140).drawerRow()
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .environment(\.defaultMinListRowHeight, 0)
        .scrollDismissesKeyboard(.interactively)
        .scrollBounceBehavior(.always)
    }

    /// "On <computer>" in the Code drawer: sessions outside Allternit, one row each (runtime logo,
    /// title = doing / name / folder, folder line). A tap opens the card with the actions.
    @ViewBuilder
    private var onThisComputerGroup: some View {
        let rows = liveSessions.rowSessions
        // Polls only while the drawer is in Code mode on screen; hidden when empty or unsupported.
        Color.clear.frame(height: 0).drawerRow()
            .onAppear { liveSessions.setActive(true) }
            .onDisappear { liveSessions.setActive(false) }
        if liveSessions.adoptSupport == .yes, !rows.isEmpty {
            let name = liveSessions.machineName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            sectionLabel(name.isEmpty ? "On this computer" : "On \(name)")
            ForEach(rows) { session in
                Button {
                    Haptics.light()
                    liveSheetSession = session
                } label: {
                    HStack(spacing: 10) {
                        SessionRuntimeMark(runtime: session.harness.lowercased(), size: 24)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(OnYourComputer.displayName(session))
                                .font(.system(size: 16))
                                .foregroundColor(Color("TextPrimary"))
                                .lineLimit(1)
                            Text(OnYourComputer.bodyLines(session).first ?? OnYourComputer.harnessName(session.harness))
                                .font(.system(size: 12))
                                .foregroundColor(Color("TextTertiary"))
                                .lineLimit(1)
                                .truncationMode(.head)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 12)
                    .frame(minHeight: 48)
                    .contentShape(Rectangle())
                }
                .buttonStyle(DrawerRowPressStyle())
                .drawerRow()
                .accessibilityIdentifier("onComputerRow\(session.sessionId)")
            }
        }
    }

    /// The Bots row: the animated Bots mode glyph and "Bots" in the drawer
    /// row type (QuietSessionRow .nav), with the count of bots waiting on you.
    /// Opens the Bots rail over the picked mode (the call has no argument, so
    /// closing Bots returns to where you were, decision O6).
    private var botsRow: some View {
        let waiting = botStore.waitingCount
        return Button {
            Haptics.light()
            botsGlyphPlay += 1
            withAnimation(spring) { modeStore.openBotsRail() }
        } label: {
            QuietSessionRow(
                title: "Bots",
                metrics: .nav,
                leading: {
                    ModeGlyphView(kind: .bots, size: 19, play: botsGlyphPlay)
                        .foregroundStyle(Color("TextPrimary"))
                        .frame(width: 24)
                },
                status: {
                    if waiting > 0 {
                        Text(waiting > 99 ? "99+" : "\(waiting)")
                            .font(.system(size: 11, weight: .bold))
                            .foregroundColor(Color("OnAccent"))
                            .padding(.horizontal, 6)
                            .frame(minWidth: 18, minHeight: 18)
                            .background(Capsule().fill(PolishTokens.coral))
                    }
                }
            )
        }
        .buttonStyle(DrawerRowPressStyle())
        .drawerRow()
        .onAppear { botsGlyphPlay += 1 }
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(waiting > 0 ? "Bots, \(waiting) unread" : "Bots")
        .accessibilityIdentifier("drawerBotsRow")
    }

    /// Use the current drawer's saved count, including the legacy fallback.
    private var recentsLimit: Int { recentsCount }


    /// "See all in Sessions" / "See all in Code sessions": that mode's
    /// Sessions view (List · Grid · Deck), through the shell's overview.
    @ViewBuilder
    private var seeAllRow: some View {
        if recentsSeeAll && !recentSessions.isEmpty {
            Button {
                Haptics.light()
                NotificationCenter.default.post(name: .shellOpenOverview, object: nil)
            } label: {
                HStack(spacing: 4) {
                    Text(modeStore.shellMode == .code ? "See all in Code sessions" : "See all in Sessions")
                    Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold))
                    Spacer(minLength: 0)
                }
                .font(.system(size: 14))
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 12)
                .frame(minHeight: 40)
                .contentShape(Rectangle())
            }
            .buttonStyle(DrawerRowPressStyle())
            .drawerRow()
            .accessibilityIdentifier("recentsSeeAll")
            .accessibilityHint("Shows all your sessions")
        }
    }

    /// Recents · filter. "See all" is the row under the list (`seeAllRow`).
    private var recentsLabel: some View {
        HStack(spacing: 2) {
            Text("Recents")
                .frame(maxWidth: .infinity, minHeight: 32, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
            recentsFilterMenu
        }
        .font(.system(size: 14))
        .foregroundColor(Color("TextSecondary"))
        .padding(.leading, 20)
        .padding(.trailing, 14)
        .padding(.top, 12)
        .padding(.bottom, 2)
        .frame(minHeight: 34)
        .drawerRow(inset: false)
    }

    @ViewBuilder
    private var recentsContent: some View {
        if store.isLoading && !store.hasLoaded {
            HStack {
                Spacer()
                ProgressView().padding(.vertical, 24)
                Spacer()
            }
            .drawerRow()
        } else if let loadError = store.loadError, store.sessions.isEmpty, AuthManager.shared.isSignedIn {
            // Signed out can only be the DEBUG "Continue without signing in"
            // preview (release builds always sign in first): there are no
            // conversations to load, so it falls through to the plain empty state.
            FriendlyInlineStateView(
                style: .offline,
                icon: "wifi.slash",
                title: "Couldn't load conversations",
                message: signedInUnauthorized(loadError) ? "" : FriendlyErrorMessage.from(loadError),
                actionTitle: "Retry",
                action: { Task { await store.load() } }
            )
            .frame(maxWidth: .infinity)
            .padding(.vertical, 16)
            .drawerRow()
        } else if recentSessions.isEmpty && pinnedSessions.isEmpty {
            emptyState.drawerRow()
        } else {
            ForEach(visibleRecents) { recentRow($0) }
                .onMove { from, to in
                    var ids = visibleRecents.map(\.id)
                    ids.move(fromOffsets: from, toOffset: to)
                    manualOrderRaw = ids.joined(separator: ",")
                }
            recentsMoreRows
        }
    }

    /// What Recents shows: the preview count, plus what "Show N more" opened.
    private var visibleRecents: [AgentSession] {
        Array(recentSessions.prefix(recentsLimit + (recentsMore ? recentsExtra : 0)))
    }

    /// One drawer row, the same size as a recent: glyph, title, optional trailing text.
    private func railActionRow(_ title: String, glyph: String, trailing: String = "", id: String,
                               hint: String? = nil, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            QuietSessionRow(title: title, glyph: glyph, time: trailing) { EmptyView() }
        }
        .buttonStyle(DrawerRowPressStyle())
        .drawerRow()
        .accessibilityIdentifier(id)
        .accessibilityLabel(title)
        .accessibilityHint(hint ?? "")
    }

    /// "Show N more" (N = min(10, left)), then "Show less" (Eoj 12-05, Desktop R1); `seeAllRow`
    /// follows. Show more and See all can be switched off in Edit rail.
    @ViewBuilder
    private var recentsMoreRows: some View {
        let total = recentSessions.count
        let remaining = total - visibleRecents.count
        if recentsMore, remaining > 0 {
            railActionRow("Show \(min(RailRecentsPrefs.moreStep, remaining)) more", glyph: "chevron.down",
                          id: "recentsShowMore") {
                recentsExtra += RailRecentsPrefs.moreStep
            }
        } else if recentsMore, recentsExtra > 0 {
            railActionRow("Show less", glyph: "chevron.up", id: "recentsShowLess") { recentsExtra = 0 }
        }
    }

    private func openAci() {
        ACINavStore.shared.open(.agent)
        go(.aci)
    }

    /// The Arc empty state: icon tile, title, line, and the mode's New button.
    private var emptyState: some View {
        let filtered = isRecentsFiltered
        let mode = modeStore.shellMode
        return VStack(spacing: 0) {
            EmptyArt(kind: mode == .aci ? .bell : .envelope, size: 80)
            Text(filtered ? "Nothing matches" : Self.emptyTitle(for: mode))
                .font(.system(size: 16, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .padding(.top, 20)
            Text(filtered ? "Try another filter." : Self.emptyMessage(for: mode))
                .font(.system(size: 14))
                .foregroundColor(Color("TextSecondary"))
                .multilineTextAlignment(.center)
                .padding(.top, 8)
            Button {
                Haptics.light()
                newItem()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "square.and.pencil").font(.system(size: 13, weight: .medium))
                    Text(newLabel).font(.system(size: 13, weight: .medium))
                }
                .foregroundColor(Color("OnAccent"))
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("AccentPrimary")))
            }
            .buttonStyle(.plain)
            .padding(.top, 20)
            .accessibilityIdentifier("drawerEmptyNew")
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .padding(.horizontal, 20)
    }

    private var recentsFilterMenu: some View {
        let filtered = isRecentsFiltered
        return Menu {
            if modeStore.shellMode == .home {
                Section("Type") {
                    ForEach(RecentType.allCases, id: \.self) { type in
                        Toggle(type.rawValue, isOn: Binding(
                            get: { typeFilter.contains(type) },
                            set: { on in
                                if on { typeFilter.insert(type) } else { typeFilter.remove(type) }
                            }
                        ))
                    }
                }
            }
            Picker("Status", selection: $statusFilter) {
                ForEach(RecentsStatusFilter.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.inline)
            Picker("Last activity", selection: $dateFilter) {
                ForEach(RecentsDateFilter.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.inline)
        } label: {
            Image(systemName: "slider.horizontal.3")
                .font(.system(size: 15))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 36, height: 36)
                .overlay(alignment: .topTrailing) {
                    if filtered { PhoneRoundDot().offset(x: -6, y: 6) }
                }
                .contentShape(Circle())
        }
        .accessibilityLabel(filtered ? "Filter recents (filtered)" : "Filter recents")
        .accessibilityIdentifier("recentsFilter")
    }

    /// Gray section label (`phone-rail-label`).
    private func sectionLabel(_ text: String, alert: String? = nil) -> some View {
        HStack(spacing: 6) {
            Text(text)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let alert {
                Text(alert)
                    .font(.system(size: 12.5))
                    .foregroundColor(Color("BrandAccent"))
            }
        }
        .font(.system(size: 14))
        .foregroundColor(Color("TextSecondary"))
        .padding(.leading, 20)
        .padding(.trailing, 14)
        .padding(.top, 12)
        .padding(.bottom, 2)
        .frame(minHeight: 34)
        .drawerRow(inset: false)
        .accessibilityAddTraits(.isHeader)
    }

    /// Claude-iOS row body: icon, title, preview line, and time / Working /
    /// unread dot (PhoneDrawer RecentRowBody).
    private func recentRowBody(_ session: AgentSession) -> some View {
        let working = store.isStreaming(session.id)
        let unread = store.isUnread(session)
        let time = ShellSessionsStore.relativeTime(ShellSessionsStore.timestamp(of: session))
        // C6 (9a server flags): Needs input / Ready for review ride on the row.
        let codeStatus = codeSessionFilterStatus(session, streaming: working)
        let asks = codeStatus.asksForUser
        return QuietSessionRow(
            title: session.displayTitle,
            glyph: ShellSearchView.icon(for: session),
            time: time,
            isSelected: selectedSessionId == session.id,
            emphasized: unread
        ) {
            // Only what the data says: running, asking, or unread.
            if working {
                ProgressView()
                    .controlSize(.mini)
                    .tint(Self.workingCoral)
                    .accessibilityLabel("Working")
            } else if asks {
                CodeSessionStatusIcon(status: codeStatus)
                    .imageScale(.small)
                    .accessibilityLabel(codeStatus.label)
            } else if unread {
                Circle()
                    .fill(Color.blue)
                    .frame(width: 8, height: 8)
                    .accessibilityLabel("Unread")
            }
        }
        .accessibilityElement(children: .combine)
    }

    /// The web's working accent (#D97757, `.phone-rail-working`).
    static let workingCoral = Color(red: 0xD9 / 255, green: 0x77 / 255, blue: 0x57 / 255)

    /// One recent. Swipe left (a long swipe commits) deletes it; long-press
    /// lifts it to drag into your own order; a tap opens it.
    private func recentRow(_ session: AgentSession) -> some View {
        Button {
            Haptics.light()
            pickOrOpen(session)
        } label: {
            recentRowBody(session)
                .overlay(pickedOutline(session))
        }
        .buttonStyle(DrawerRowPressStyle())
        .drawerRow()
        .swipeActions(edge: .trailing, allowsFullSwipe: true) {
            Button(holdRole: .destructive) {
                delete(session)
            } label: {
                Label("Delete chat", systemImage: "trash")
            }
        }
        .sessionHold(id: session.id, title: session.displayTitle, actions: holdActions(session))
        .accessibilityIdentifier("recentRow\(session.id)")
        .accessibilityHint("Swipe left to delete. Hold for Pin, Rename, Share and Archive")
    }

    // MARK: - Hold menu (lifted preview)

    private struct HoldShare: Identifiable {
        let id: String
        let title: String
        let messages: [MessageRecord]
    }

    /// Only what exists for this session: agent runs (ACI) cannot be renamed
    /// or archived here, and no phone handler moves a session to a project yet.
    private func holdActions(_ session: AgentSession) -> SessionHoldActions {
        let editable = !ShellSessionsStore.belongs(session, to: .aci)
        let kind = ShellSessionsStore.belongs(session, to: .code) ? "code" : "chat"
        return SessionHoldActions(
            isPinned: pinsStore.isPinned(session.id),
            onPin: {
                Haptics.selection()
                pinsStore.toggle(id: session.id, kind: kind, mode: kind)
            },
            onRename: editable ? {
                renameDraft = session.name ?? ""
                renameTarget = session
            } : nil,
            onShare: { shareHold(session) },
            onMoveToProject: nil,
            onArchive: editable ? {
                Haptics.light()
                Task {
                    do { try await store.archive(id: session.id) }
                    catch { actionError = FriendlyErrorMessage.from(error.localizedDescription) }
                }
            } : nil,
            onDelete: { deleteTarget = session }
        )
    }

    private func commitHoldRename() {
        guard let session = renameTarget else { return }
        renameTarget = nil
        let next = renameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !next.isEmpty, next != (session.name ?? "") else { return }
        Task {
            do { try await store.rename(id: session.id, to: next) }
            catch { actionError = FriendlyErrorMessage.from(error.localizedDescription) }
        }
    }

    private func shareHold(_ session: AgentSession) {
        Haptics.light()
        Task {
            do {
                let all = try await AgentChatClient().listMessages(sessionId: session.id)
                let records = all.map { MessageRecord(id: $0.id, role: $0.role, content: $0.content) }
                shareTarget = HoldShare(id: session.id, title: session.displayTitle, messages: records)
            } catch {
                actionError = "Couldn't load “\(session.displayTitle)” to share: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    // MARK: - Bots rail

    /// The desktop Bots rail, touch-sized (PhoneDrawer BotRail).
    private var botsRail: some View {
        BotsDrawerRail(
            onOpen: { openBotRoute($0) },
            onOpenBot: { openBotChat($0) },
            pull: pull,
            onOpenView: { openSectionView($0) }
        )
    }

    private func openBotRoute(_ route: BotRoute?) {
        if let route {
            botStore.pendingRoute = route
        } else {
            botStore.pendingHome = true
        }
        go(.agents)
    }

    // MARK: - Footer

    /// `phone-rail-foot`: avatar bottom-left, the New pill bottom-right, on
    /// the rail's own solid colour. No gradient: the sidebar is clipped to
    /// the safe area, so a gradient stopped at the home indicator and left a
    /// second colour under it. The rail (MainWorkspaceView) paints the same
    /// BgPrimary edge to edge, so the footer has no seam.
    private var footer: some View {
        VStack(spacing: 0) {
            moreRow
            HStack(spacing: 10) {
                accountAvatar
                roundButton(systemName: "slider.horizontal.3", label: "Edit drawer", id: "drawerEdit") {
                    Haptics.light()
                    isEditRailPresented = true
                }
                // The pull-to-search button, now the footer's Search icon.
                pullSearchButton
                Spacer(minLength: 0)
                newPill
            }
            .padding(.horizontal, 14)
            // Centre on the page's orb line (ShellOrbLine: bottom 6 + orb 41 / 2).
            .padding(.bottom, ShellOrbLineMetrics.bottom + ModeHubSpec.orbSize / 2 - 22)
        }
        .padding(.top, 28)
        // The drawer's own colour (WorkspaceShell paints BgPrimary), so rows
        // never show through the buttons and there is no second-colour band.
        .background(Color("BgPrimary").allowsHitTesting(false))
    }

    /// Fixed final tabs: ACI in Home/Code, Group chats in Bots.
    @ViewBuilder
    private var moreRow: some View {
        if hasSections || modeStore.shellMode == .bots {
            VStack(alignment: .leading, spacing: 0) {
                if modeStore.shellMode == .bots {
                    BotsGroupChatsRow(onOpen: { openBotRoute($0) })
                }
                if modeStore.shellMode != .bots {
                    DrawerAciRow(
                        onOpenAci: {
                            selectedSessionId = nil
                            ACINavStore.shared.goHome()
                            go(.aci)
                        },
                        onMore: { isEditRailPresented = true }
                    )
                }
            }
        }
    }

    /// The account avatar inside the usage ring (PhoneAccountAvatar): 40pt
    /// ring, 2.5pt stroke, the plan's weekly use as the arc. Opens Settings.
    private var accountAvatar: some View {
        let ratio = min(1, max(0, (usage.percentUsed ?? 0) / 100))
        let stroke: Color = ratio >= 1 ? Theme.statusError : (ratio >= 0.8 ? Theme.statusWarning : Color("TextPrimary"))
        let usageText = usage.percentUsed.map { ", Allternit Cloud \(Int(($0).rounded()))% used" } ?? ""
        return Button {
            Haptics.light()
            isSettingsPresented = true
        } label: {
            ZStack {
                Circle()
                    .stroke(Color("BorderSubtle"), lineWidth: 2.5)
                    .frame(width: 37.5, height: 37.5)
                if usage.percentUsed != nil, ratio > 0 {
                    Circle()
                        .trim(from: 0, to: ratio)
                        .stroke(stroke, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                        .rotationEffect(.degrees(-90))
                        .frame(width: 37.5, height: 37.5)
                }
                Text(authManager.avatarInitial)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(width: 30, height: 30)
                    .background(Circle().fill(Color("BorderStrong")))
            }
            .frame(width: 44, height: 44)
            .contentShape(Circle())
        }
        .buttonStyle(DrawerCirclePressStyle())
        .accessibilityLabel("\(authManager.displayName). Settings\(usageText)")
        .accessibilityIdentifier("drawerSettings")
    }

    private struct NewOption: Identifiable {
        let id: String
        let label: String
        let icon: String
        let action: () -> Void
    }

    private var newLabel: String {
        switch modeStore.shellMode {
        case .home: return "New chat"
        case .code, .aci: return "New session"
        case .bots: return "New thread"
        }
    }

    /// Press-and-hold ways to start (PhoneDrawer newOptions). "Continue CLI
    /// session" picks up a Claude Code, Codex, Grok… session from your computer.
    private var newOptions: [NewOption] {
        let quickTask = NewOption(id: "quick-task", label: "Quick task", icon: "pip") { isQuickTaskPresented = true }
        switch modeStore.shellMode {
        case .home, .code:
            // The contract's New menu (ShellIA.newMenuItems), then the phone's
            // two extras (Eoj 12-04): Quick task and Continue CLI session.
            let surface = modeStore.shellMode == .code ? "code" : "chat"
            let continueCLI = NewOption(id: "continue-cli", label: "Continue CLI session", icon: "apple.terminal") {
                cliPickerSurface = CLIPickerSurface(id: surface)
            }
            return ShellIA.newMenuItems.compactMap { item -> NewOption? in
                switch item.id {
                case "new-chat":
                    return NewOption(id: item.id, label: item.label, icon: "bubble.left.and.text.bubble.right") {
                        selectedSessionId = nil
                        modeStore.selectBarItem(.chats)
                        NotificationCenter.default.post(name: .shellNewChat, object: nil)
                        closeDrawer()
                    }
                case "new-code-session":
                    return NewOption(id: item.id, label: item.label, icon: "chevron.left.forwardslash.chevron.right") {
                        selectedSessionId = nil
                        modeStore.selectBarItem(.code)
                        closeDrawer()
                    }
                case "new-automation-task":
                    return NewOption(id: item.id, label: item.label, icon: "clock") { isScheduledTaskPresented = true }
                case "new-project":
                    return NewOption(id: item.id, label: item.label, icon: "folder.badge.plus") { isNewProjectPresented = true }
                case "new-section":
                    return NewOption(id: item.id, label: item.label, icon: "rectangle.stack.badge.plus") { createSection() }
                default:
                    return nil
                }
            } + [quickTask, continueCLI]
        case .aci:
            return [NewOption(id: "session", label: "New session", icon: "globe") { newItem() }, quickTask]
        case .bots:
            return [NewOption(id: "thread", label: "New thread", icon: "bubble.left.and.text.bubble.right") { newItem() }, quickTask,
                    NewOption(id: "create-bot", label: "Create bot", icon: "plus") { isNewBotPresented = true }]
        }
    }

    /// The floating New pill: 44pt, elevated surface, hairline and soft
    /// shadow. A tap opens the New menu, as on the phone web drawer (Shell IA
    /// 12-04, P3): the mode's new item is its first row.
    private var newPill: some View {
        Menu {
            ForEach(newOptions) { option in
                Button(action: option.action) {
                    Label(option.label, systemImage: option.icon)
                }
            }
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "plus")
                    .font(.system(size: 17, weight: .semibold))
                Text("New")
                    .font(.system(size: 16, weight: .medium))
            }
            .foregroundColor(Color("BgPrimary"))
            .padding(.horizontal, 18)
            .frame(height: 44)
            .background(Capsule().fill(Color("TextPrimary")))
            .shadow(color: Color.black.opacity(0.10), radius: 8, x: 0, y: 4)
        }
        .simultaneousGesture(TapGesture().onEnded { Haptics.light() })
        .buttonStyle(DrawerCirclePressStyle(scale: PolishTokens.pressPill))
        .accessibilityLabel("New")
        .accessibilityHint("Opens ways to start")
        .accessibilityIdentifier("drawerNewPill")
    }

    // MARK: - Actions

    private func closeDrawer() {
        withAnimation(spring) { isSidebarOpen = false }
    }

    /// Opens a bot's main chat in Bots mode (search, Teammates).
    private func openBotChat(_ botId: String) {
        botStore.pendingOpenBotId = botId
        go(.agents)
    }

    /// Opens a bot's phone in Bots mode (the Phones list).
    private func openBotPhone(_ botId: String) {
        botStore.pendingOpenPhoneBotId = botId
        go(.agents)
    }

    /// A CLI session was picked up: open it where it belongs.
    private func openPickedUpSession(_ sessionId: String, surface: String) {
        modeStore.selectBarItem(surface == "code" ? .code : .chats)
        selectedSessionId = sessionId
        closeDrawer()
        Task { await store.load() }
    }


    private func go(_ tab: ModeBarItem) {
        // In-app Bots taps open the rail over the current mode (decision O6).
        if tab == .agents { modeStore.openBotsRail() } else { modeStore.selectBarItem(tab) }
        closeDrawer()
    }

    /// Opens a session on its own surface: bot threads via the shared
    /// open-chat notification, code threads in Code, ACI runs in ACI, the
    /// rest in Home.
    private func open(_ session: AgentSession) {
        if session.agentId != nil {
            NotificationCenter.default.post(name: .openChatSession, object: nil, userInfo: [
                "sessionId": session.id,
                "agentId": session.agentId ?? "",
            ])
            closeDrawer()
            return
        }
        switch session.originSurface ?? "" {
        case "code": modeStore.selectBarItem(.code)
        case "browser": modeStore.selectBarItem(.aci)
        default: modeStore.selectBarItem(.chats)
        }
        selectedSessionId = session.id
        store.markSeen(session.id)
        closeDrawer()
    }

    /// The New pill's tap: the mode's new item.
    private func newItem() {
        switch modeStore.shellMode {
        case .home:
            selectedSessionId = nil
            modeStore.selectBarItem(.chats)
            NotificationCenter.default.post(name: .shellNewChat, object: nil)
        case .code:
            selectedSessionId = nil
            modeStore.selectBarItem(.code)
        case .aci:
            selectedSessionId = nil
            ACINavStore.shared.open(.agent)
            modeStore.selectBarItem(.aci)
        case .bots:
            modeStore.openBotsRail()
            botStore.pendingNewThread = true
        }
        closeDrawer()
    }

    private func delete(_ session: AgentSession) {
        Haptics.medium()
        let removed = store.remove(id: session.id)
        pinsStore.remove(id: session.id)
        railSections.removeSession(session.id)
        manualOrderRaw = manualOrder.filter { $0 != session.id }.joined(separator: ",")
        if selectedSessionId == session.id {
            selectedSessionId = nil
            NotificationCenter.default.post(name: .shellNewChat, object: nil)
        }
        // Plan chats (pth_…) live in the cloud plan chat store (§9.10): delete
        // the stored thread, or it returns on the next list refresh.
        if PlanThreadClient.isThreadId(session.id) {
            Task {
                do {
                    try await PlanThreadClient.shared.delete(id: session.id)
                } catch {
                    store.restore(removed)
                    actionError = "Couldn't delete “\(session.name ?? "Untitled")”: \(FriendlyErrorMessage.from(error.localizedDescription))"
                }
            }
            return
        }
        Task {
            do {
                // DELETE /api/v1/agent-sessions/:id (same call as Settings'
                // bulk delete and ChatViewModel's incognito purge).
                let escaped = session.id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? session.id
                try await APIClient.shared.delete(path: "agent-sessions/\(escaped)")
            } catch {
                store.restore(removed)
                actionError = "Couldn't delete “\(session.name ?? "Untitled")”: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    private func createScheduledTask(name: String, prompt: String, schedule: String) {
        Task {
            do {
                try await CronJobStore.shared.createAgentJob(name: name, prompt: prompt, schedule: schedule)
                modeStore.automationKind = .cron
                go(.automation)
            } catch {
                actionError = "Couldn't create the scheduled task: \(FriendlyErrorMessage.from(error.localizedDescription))"
            }
        }
    }

    // MARK: - Sections (Shell IA I3)

    /// Sections live in the Home and Code drawers (one list for both).
    private var hasSections: Bool {
        modeStore.shellMode == .home || modeStore.shellMode == .code
    }

    private var sessionsById: [String: AgentSession] {
        Dictionary(store.sessions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
    }

    /// Chats that can go in a section: this mode's open chats, not ACI runs.
    private var sectionCandidates: [AgentSession] {
        store.sessions.filter {
            belongsToMode($0) && !ShellSessionsStore.belongs($0, to: .aci) && $0.active && !$0.archived
        }
    }

    private var pendingSectionSession: AgentSession? {
        pendingSectionSessionId.flatMap { id in store.sessions.first { $0.id == id } }
    }

    private var customizeHint: String? {
        guard let session = pendingSectionSession else { return nil }
        return railSections.sections.isEmpty
            ? "Make a section first, then tap it"
            : "Tap a section to add “\(session.displayTitle)”"
    }

    /// New section (New menu or customize): added at the end with its name field open.
    private func createSection() {
        Haptics.light()
        let id = railSections.addSection()
        renamingSectionId = id
    }

    private func endCustomizing() {
        isCustomizing = false
        pendingSectionSessionId = nil
    }

    /// Customize mode: a tap on a chat picks it for a section (tap again to
    /// unpick); otherwise it opens.
    private func pickOrOpen(_ session: AgentSession) {
        if isCustomizing && hasSections && !ShellSessionsStore.belongs(session, to: .aci) {
            pendingSectionSessionId = pendingSectionSessionId == session.id ? nil : session.id
        } else {
            open(session)
        }
    }

    /// Dashed outline on the chat that waits for a section tap.
    @ViewBuilder
    private func pickedOutline(_ session: AgentSession) -> some View {
        if isCustomizing && pendingSectionSessionId == session.id {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Color("AccentPrimary"), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                .allowsHitTesting(false)
                .accessibilityLabel("Picked. Tap a section to add it")
        }
    }

    /// A view item opens its existing iOS screen (CONTRACT.md view targets).
    /// Files lives inside a computer, so it opens Computers (as on the web).
    private func openSectionView(_ id: String) {
        switch id {
        case "meetings": isMeetingsPresented = true; return
        case "phones": isPhonesPresented = true; return
        case "files": isFilesPresented = true; return
        case "mode.home", "mode.bots", "mode.code":
            ACIViewRoute.open(id, store: modeStore)
            closeDrawer()
            return
        default: break
        }
        selectedSessionId = nil
        switch id {
        case "browser":
            // The browser itself (ACI home is ACI's own home, from the wordmark or the orb).
            ACINavStore.shared.open(.agent)
            modeStore.selectBarItem(.aci)
        case "computers": PhonePagesButton.go(.computers, store: modeStore)
        case "projects": PhonePagesButton.go(.projects, store: modeStore)
        case "artifacts": PhonePagesButton.go(.artifacts, store: modeStore)
        case "automation": PhonePagesButton.go(.automation, store: modeStore)
        case "catalog": PhonePagesButton.go(.catalog, store: modeStore)
        case "extensions": PhonePagesButton.go(.extensions, store: modeStore)
        case "teach": PhonePagesButton.go(.teach, store: modeStore)
        case "freeweights": modeStore.selectBarItem(.models)
        default: return
        }
        closeDrawer()
    }

    // MARK: - Filtering

    private func belongsToMode(_ session: AgentSession) -> Bool {
        ShellSessionsStore.belongsToRecents(session, mode: modeStore.shellMode)
    }

    /// Home's pins (desktop rail pins), newest first, at most 10.
    private var pinnedSessions: [AgentSession] {
        guard modeStore.shellMode == .home else { return [] }
        let byId = Dictionary(store.sessions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return pinsStore.pins
            .sorted { $0.pinnedAt > $1.pinnedAt }
            .compactMap { byId[$0.id] }
            .filter { belongsToMode($0) }
            .prefix(10)
            .map { $0 }
    }

    private var manualOrder: [String] {
        manualOrderRaw.split(separator: ",").map(String.init)
    }

    /// A 401 while signed in is a load failure, not a sign-in prompt.
    private func signedInUnauthorized(_ raw: String) -> Bool {
        guard AuthManager.shared.isSignedIn else { return false }
        let t = raw.lowercased()
        return t.contains("401") || t.contains("unauthorized") || FriendlyErrorMessage.from(raw) == statusSentence(401)
    }

    private var recentSessions: [AgentSession] {
        let pinnedIds = Set(pinnedSessions.map(\.id))
        let calendar = Calendar.current
        let startOfToday = calendar.startOfDay(for: Date())
        let weekAgo = calendar.date(byAdding: .day, value: -7, to: startOfToday) ?? startOfToday
        let monthAgo = calendar.date(byAdding: .month, value: -1, to: startOfToday) ?? startOfToday
        let filtered = store.sessions
            .filter { session in
                guard belongsToMode(session), !pinnedIds.contains(session.id) else { return false }
                if modeStore.shellMode == .home, !typeFilter.isEmpty, !typeFilter.contains(RecentType.of(session)) {
                    return false
                }
                let isOpen = session.active && !session.archived
                switch statusFilter {
                case .all, .active: if !isOpen { return false }
                case .completed, .archived: if isOpen { return false }
                }
                let date = ShellSessionsStore.timestamp(of: session)
                switch dateFilter {
                case .all: return true
                case .today: return date >= startOfToday
                case .week: return date >= weekAgo
                case .month: return date >= monthAgo
                }
            }
            .prefix(40)
        // orderRecents: manual keys first, in that order; the rest by recency.
        var rank: [String: Int] = [:]
        for (index, id) in manualOrder.enumerated() where rank[id] == nil { rank[id] = index }
        let manual = filtered.filter { rank[$0.id] != nil }.sorted { (rank[$0.id] ?? 0) < (rank[$1.id] ?? 0) }
        let rest = filtered.filter { rank[$0.id] == nil }
        return manual + rest
    }

    // MARK: - Helpers

    private static func emptyTitle(for mode: ShellMode) -> String {
        switch mode {
        case .home: return "No chats yet"
        case .bots: return "No threads yet"
        case .code: return "No code threads yet"
        case .aci: return "No runs yet"
        }
    }

    private static func emptyMessage(for mode: ShellMode) -> String {
        switch mode {
        case .home: return "Your chats show up here."
        case .bots: return "Your bot threads show up here."
        case .code: return "Your code threads show up here."
        case .aci: return "Your agent runs show up here."
        }
    }
}

extension View {
    /// A drawer List row: no separator or background, 8pt side margins
    /// (`phone-nav` / `phone-rail-row`), or edge to edge for labels and strips.
    func drawerRow(inset: Bool = true) -> some View {
        self
            .listRowInsets(EdgeInsets(top: 0, leading: inset ? 8 : 0, bottom: 0, trailing: inset ? 8 : 0))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
    }
}

/// Drawer row press: a rounded neutral highlight under the finger.
struct DrawerRowPressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .fill(configuration.isPressed ? Color("FillNeutral") : Color.clear)
            )
    }
}

/// Press scale for the drawer's glass controls (off under Reduce Motion).
private struct DrawerCirclePressStyle: ButtonStyle {
    var scale: CGFloat = PolishTokens.pressButton
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? scale : 1)
            .animation(reduceMotion ? nil : PolishTokens.press, value: configuration.isPressed)
    }
}

extension Notification.Name {
    /// Posted by bulk data-control operations (archive/delete all chats) so
    /// the history sidebar refreshes instead of showing stale rows.
    static let historyMutated = Notification.Name("com.allternit.historyMutated")
    /// Posted by Bot Home to open a chat session (userInfo: sessionId, agentId).
    static let openChatSession = Notification.Name("com.allternit.openChatSession")
    /// The drawer's New chat: ChatView starts a fresh conversation even when
    /// the selection was already nil.
    static let shellNewChat = Notification.Name("com.allternit.shellNewChat")
    /// The header count button and the drawer's "See all": open the mode's
    /// session overview (MainWorkspaceView presents it).
    static let shellOpenOverview = Notification.Name("com.allternit.shellOpenOverview")
    /// Open the drawer from anywhere (overview ☰, section screens).
    static let shellOpenDrawer = Notification.Name("com.allternit.shellOpenDrawer")
}

extension Notification {
    /// The non-empty `sessionId` of an `.openChatSession` post, else nil.
    var openChatSessionId: String? {
        guard let id = userInfo?["sessionId"] as? String, !id.isEmpty else { return nil }
        return id
    }
}

// MARK: - Edit rail

/// Recents choices for the drawer (Desktop rail-model recentsCount / recentsMore / recentsSeeAll,
/// per device).
enum RailRecentsPrefs {
    static let countKey = "allternit-rail-recents-count"
    static let moreKey = "allternit-rail-recents-more"
    static let seeAllKey = "allternit-rail-recents-see-all"
    static let options = [3, 5, 10]
    static let defaultCount = 10
    /// How many rows one "Show more" opens.
    static let moreStep = 10
}

/// Edit (Eoj 12-07; web EditSheet): the ONE editor for the drawer, widgets, dock, modes and recents. It replaces
/// Edit rail and Edit ACI home. Every entry point opens the current mode. Four mode orbs select the
/// drawer to edit; one scrolling list contains tabs, widgets and that mode's settings.
struct EditRailSheet: View {
    /// Chats that can be pinned or put in a section (this mode's open chats).
    let chats: [AgentSession]
    /// Kept for existing entry points; the unified sheet always opens on the current mode.
    var startTab: EditTab = .rail

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var modeStore: AppModeStore
    @ObservedObject private var sessionStore = ShellSessionsStore.shared
    @ObservedObject private var sections = RailSectionsStore.shared
    @ObservedObject private var pins = RailPinsStore.shared
    @ObservedObject private var aciStore = ACIHomeStore.shared
    @ObservedObject private var railViews = RailViewsStore.shared
    @ObservedObject private var modes = ModesPrefs.shared
    @State private var selectedMode: ShellMode = .home
    @State private var didInitialize = false
    @State private var confirmReset = false
    @State private var pinsPickerOpen = false

    @State private var bigSlot = 0
    @State private var bigPickerOpen = false
    @State private var pickerSectionId: String? = nil
    @State private var renameId: String? = nil
    @State private var renameDraft = ""
    @State private var isNewPresented = false
    @State private var newDraft = ""
    @State private var deleteId: String? = nil

    private struct PickerTarget: Identifiable { let id: String }

    private var modeChats: [AgentSession] {
        let candidates = sessionStore.hasLoaded ? sessionStore.sessions : chats
        return candidates.filter { $0.active && !$0.archived && ShellSessionsStore.belongs($0, to: selectedMode) }
    }

    private var pinnedChats: [AgentSession] {
        let ids = Set(pins.pins.map(\.id))
        return modeChats.filter { ids.contains($0.id) }
    }

    private static let widgetLabels: [String: String] = [
        "computers": "Computers online", "needs-you": "Needs you", "usage": "Usage", "next-task": "Next task",
    ]

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                modeOrbs
                List {
                    tabsSection
                    widgetsTab
                    if selectedMode == .home || selectedMode == .code {
                        recentsTab
                        sectionsSection
                    }
                    if selectedMode == .aci { dockTab }
                    modesTab
                }
            }
            .environment(\.editMode, .constant(.inactive))
            .navigationTitle("Edit")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(isPresented: $bigPickerOpen) { BigPreviewPickerView(slot: bigSlot) }
            .navigationDestination(isPresented: $pinsPickerOpen) { RailPinPickerView(chats: modeChats).environment(\.editMode, .constant(.inactive)) }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Reset") { confirmReset = true }.accessibilityIdentifier("editReset")
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .confirmationDialog("Reset \(selectedMode.label) drawer?", isPresented: $confirmReset, titleVisibility: .visible) {
                Button("Reset", role: .destructive) { reset() }
            }
            .sheet(item: Binding(
                get: { pickerSectionId.map { PickerTarget(id: $0) } },
                set: { pickerSectionId = $0?.id }
            )) { target in
                RailAddToSectionSheet(store: sections, sectionId: target.id, chats: modeChats)
            }
            .alert("Rename section", isPresented: Binding(get: { renameId != nil }, set: { if !$0 { renameId = nil } })) {
                TextField("Name", text: $renameDraft)
                Button("Cancel", role: .cancel) { renameId = nil }
                Button("Save") {
                    if let id = renameId { sections.renameSection(id, to: renameDraft) }
                    renameId = nil
                }
            }
            .alert("New section", isPresented: $isNewPresented) {
                TextField("Name", text: $newDraft)
                Button("Cancel", role: .cancel) {}
                Button("Add") { sections.addSection(name: newDraft) }
            }
            .alert("Delete this section?", isPresented: Binding(get: { deleteId != nil }, set: { if !$0 { deleteId = nil } })) {
                Button("Cancel", role: .cancel) { deleteId = nil }
                Button("Delete", role: .destructive) {
                    if let id = deleteId { sections.removeSection(id) }
                    deleteId = nil
                }
            } message: {
                Text("The views and chats in it stay where they are.")
            }
        }
        .onAppear {
            guard !didInitialize else { return }
            didInitialize = true
            selectedMode = modeStore.shellMode
            aciStore.bigEditScope = modeStore.shellMode
        }
        .task { if !sessionStore.hasLoaded { await sessionStore.load() } }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }

    private var modeOrbs: some View {
        HStack(spacing: 12) {
            ForEach([ShellMode.home, .code, .aci, .bots], id: \.self) { mode in
                Button {
                    Haptics.selection()
                    selectedMode = mode
                    aciStore.bigEditScope = mode
                } label: {
                    VStack(spacing: 6) {
                        ModeGlyphView(kind: mode.glyph, size: 24)
                            .foregroundColor(Color("TextPrimary"))
                            .frame(width: 46, height: 46)
                            .background(Circle().fill(Color(selectedMode == mode ? "FillNeutral" : "BgPanel")))
                            .overlay(Circle().stroke(Color(selectedMode == mode ? "TextPrimary" : "BorderSubtle"), lineWidth: 1))
                        Text(mode.label).font(.system(size: 12, weight: selectedMode == mode ? .semibold : .regular))
                            .foregroundColor(Color("TextPrimary"))
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Edit \(mode.label) drawer")
                .accessibilityAddTraits(selectedMode == mode ? .isSelected : [])
                .accessibilityIdentifier("editModeOrb-\(mode.rawValue)")
            }
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 20)
        .padding(.vertical, 6)
    }

    private func reset() {
        railViews.reset(selectedMode)
        if selectedMode == .aci { aciStore.resetAciLayout() }
        else { aciStore.resetBig(for: selectedMode) }
    }

    private var tabIds: [String] {
        selectedMode == .aci ? aciStore.visible : railViews.views(for: selectedMode)
    }
    private var addableIds: [String] {
        selectedMode == .aci ? aciStore.order.filter(aciStore.isHidden) : ShellIA.aciViewIds.filter { !tabIds.contains($0) }
    }

    @ViewBuilder private var tabsSection: some View {
        Section {
            ForEach(tabIds, id: \.self) { id in
                HStack(spacing: 12) {
                    ACIViewIcon(id: id).foregroundColor(Color("TextSecondary")).frame(width: 24)
                    Text(ACIViewMeta.label(id)).foregroundColor(Color("TextPrimary"))
                    Spacer()
                    Button {
                        Haptics.selection()
                        if selectedMode == .aci { aciStore.toggleHidden(id) }
                        else { railViews.toggle(id, in: selectedMode) }
                    } label: {
                        Image(systemName: "minus.circle.fill").font(.system(size: 20))
                            .foregroundColor(Color("TextTertiary")).frame(width: 36, height: 36)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Remove \(ACIViewMeta.label(id)) tab")
                }
                .accessibilityIdentifier("editTabRow-\(id)")
            }
            .onMove { source, destination in
                if selectedMode == .aci { aciStore.moveVisible(fromOffsets: source, toOffset: destination) }
                else { railViews.move(fromOffsets: source, toOffset: destination, in: selectedMode) }
            }
            if selectedMode != .aci {
                HStack {
                    Label(selectedMode == .bots ? "Group chats" : "ACI", systemImage: selectedMode == .bots ? "person.2" : "square.grid.2x2")
                    Spacer()
                    Image(systemName: "lock.fill").foregroundColor(Color("TextTertiary"))
                }
                .moveDisabled(true)
                .accessibilityLabel(selectedMode == .bots ? "Group chats, fixed last tab" : "ACI, fixed last tab")
            }
            if !addableIds.isEmpty {
                Menu {
                    ForEach(addableIds, id: \.self) { id in
                        Button {
                            if selectedMode == .aci { aciStore.toggleHidden(id) }
                            else { railViews.toggle(id, in: selectedMode) }
                        } label: { Label(ACIViewMeta.label(id), systemImage: ACIViewMeta.symbol(id)) }
                    }
                } label: { Label("Add a tab", systemImage: "plus") }
                .environment(\.editMode, .constant(.inactive))
                .accessibilityIdentifier("editAddTab")
                .moveDisabled(true)
            }
        } header: { Text("Tabs") } footer: { Text("Drag to reorder. Remove a tab with minus, or add it back below.") }
        .environment(\.editMode, .constant(.active))
    }

    @ViewBuilder private var sectionsSection: some View {
        Section {
            Button { pinsPickerOpen = true } label: {
                HStack {
                    Label("Pinned chats", systemImage: "pin")
                    Spacer()
                    if !pinnedChats.isEmpty { Text("\(pinnedChats.count)").foregroundColor(Color("TextTertiary")) }
                }
            }
            .buttonStyle(.borderless)
            .accessibilityIdentifier("editRailPins")
        }
        Section {
            ForEach(Array(sections.sections.enumerated()), id: \.element.id) { index, section in
                sectionRow(section, index: index)
            }
            Button {
                Haptics.light()
                newDraft = ""
                isNewPresented = true
            } label: {
                Label("New section", systemImage: "plus")
            }
            .accessibilityIdentifier("editRailNewSection")
        } header: {
            Text("Sections")
        } footer: {
            Text("A section is a folder of views and chats. Home and Code share the same sections.")
        }
    }

    @ViewBuilder private var widgetsTab: some View {
        Section {
            BigPreviewSlots(onPick: { bigSlot = $0; bigPickerOpen = true }, mode: selectedMode)
        }
        if selectedMode == .aci {
            Section("ACI home widgets") {
                ForEach(ACIHomeStore.widgetIds, id: \.self) { id in
                    Toggle(Self.widgetLabels[id] ?? id, isOn: Binding(get: { aciStore.showsWidget(id) }, set: { _ in aciStore.toggleWidget(id) }))
                        .tint(Color("AccentPrimary"))
                }
            }
        }
    }

    @ViewBuilder private var dockTab: some View {
        Section {
            ForEach(aciStore.visible, id: \.self) { id in
                Toggle(isOn: Binding(get: { aciStore.dock.contains(id) }, set: { _ in Haptics.selection(); aciStore.toggleDock(id) })) {
                    HStack(spacing: 10) {
                        ACIViewIcon(id: id).foregroundColor(Color("TextSecondary")).frame(width: 24)
                        Text(ACIViewMeta.label(id))
                    }
                }
                .tint(Color("AccentPrimary"))
                .accessibilityIdentifier("editDock-\(id)")
            }
        } header: {
            Text("In the dock · rail order")
        } footer: {
            Text("The dock follows the tab order above and fits the number of pinned icons.")
        }
    }

    private var modesTab: some View {
        Section {
            Picker("Mode switcher", selection: Binding(
                get: { modes.inComposer && modes.inRail ? "both" : modes.inComposer ? "composer" : "drawer" },
                set: { place in
                    if place == "both" {
                        modes.setInRail(true)
                        modes.setInComposer(true)
                    } else if place == "composer" {
                        modes.setInComposer(true)
                        modes.setInRail(false)
                    } else {
                        modes.setInRail(true)
                        modes.setInComposer(false)
                    }
                }
            )) {
                Text("In the drawer").tag("drawer")
                Text("Above the composer").tag("composer")
                Text("In both places").tag("both")
            }
            .pickerStyle(.menu)
            .accessibilityIdentifier("editModeSwitcherPlace")
        } footer: {
            Text("Home, Code, ACI and Bots stay available in the switcher.")
        }
    }

    @ViewBuilder private var recentsTab: some View {
        Section {
            Picker("Recents shown", selection: Binding(get: { railViews.recentsCount(for: selectedMode) }, set: { railViews.set("recentsCount", $0, in: selectedMode) })) {
                ForEach(RailRecentsPrefs.options, id: \.self) { Text("\($0)").tag($0) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("editRailCount")
            Toggle("Show more in the drawer", isOn: Binding(get: { railViews.recentsMore(for: selectedMode) }, set: { railViews.set("recentsMore", $0, in: selectedMode) }))
                .accessibilityIdentifier("editRailMore")
            Toggle("See all", isOn: Binding(get: { railViews.recentsSeeAll(for: selectedMode) }, set: { railViews.set("recentsSeeAll", $0, in: selectedMode) }))
                .accessibilityIdentifier("editRailSeeAll")
        } header: {
            Text("Recents")
        }
    }

    private func sectionRow(_ section: RailSection, index: Int) -> some View {
        HStack(spacing: 4) {
            Button {
                Haptics.light()
                renameDraft = section.name
                renameId = section.id
            } label: {
                VStack(alignment: .leading, spacing: 1) {
                    Text(section.name)
                        .font(.system(size: 16))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(section.items.isEmpty ? "Empty" : "\(section.items.count) in this section")
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Rename \(section.name)")
            Button {
                Haptics.light()
                pickerSectionId = section.id
            } label: {
                Image(systemName: "plus")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 36, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Add to \(section.name)")
            RailGripMenu(
                label: section.name,
                canUp: index > 0,
                canDown: index < sections.sections.count - 1,
                onMove: { sections.moveSection(from: index, to: index + $0) }
            )
            Button {
                Haptics.light()
                deleteId = section.id
            } label: {
                Image(systemName: "trash")
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(width: 36, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Delete \(section.name)")
        }
    }
}

/// Edit > Rail > Add a view: tap an ACI view to add it to the drawer as its own row, or take it off (Eoj 12-07:
/// plain rows, not a folder; sections hold folders).
struct RailViewsPickerView: View {
    var mode: ShellMode = .home
    @ObservedObject private var railViews = RailViewsStore.shared

    var body: some View {
        List {
            Section("Views from ACI") {
                ForEach(ShellIA.aciViewIds, id: \.self) { id in
                    let isIn = railViews.views(for: mode).contains(id)
                    Button {
                        Haptics.selection()
                        railViews.toggle(id, in: mode)
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: RailViewMeta.symbol(id))
                                .foregroundColor(Color("TextSecondary"))
                                .frame(width: 22)
                            Text(RailViewMeta.label(id))
                                .foregroundColor(Color("TextPrimary"))
                            Spacer()
                            Image(systemName: isIn ? "checkmark" : "plus")
                                .foregroundColor(isIn ? Color("AccentPrimary") : Color("TextTertiary"))
                        }
                        .frame(minHeight: 36)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(isIn ? .isSelected : [])
                    .accessibilityIdentifier("editRailView-\(id)")
                }
            }
        }
        .navigationTitle("Add a view")
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// Edit rail > Pinned chats: tap a chat to pin it to the top of the drawer (or unpin it).
struct RailPinPickerView: View {
    let chats: [AgentSession]
    @ObservedObject private var pins = RailPinsStore.shared

    var body: some View {
        List {
            if chats.isEmpty {
                Text("No chats to pin yet")
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity, alignment: .center)
                    .listRowBackground(Color.clear)
            }
            ForEach(chats) { session in
                let on = pins.isPinned(session.id)
                Button {
                    Haptics.selection()
                    let kind = ShellSessionsStore.belongs(session, to: .code) ? "code" : "chat"
                    pins.toggle(id: session.id, kind: kind, mode: kind)
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: on ? "pin.fill" : "bubble.left")
                            .foregroundColor(Color("TextSecondary"))
                            .frame(width: 22)
                        Text(session.displayTitle)
                            .foregroundColor(Color("TextPrimary"))
                            .lineLimit(1)
                        Spacer()
                        Image(systemName: on ? "checkmark" : "plus")
                            .foregroundColor(on ? Color("AccentPrimary") : Color("TextTertiary"))
                    }
                    .frame(minHeight: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .navigationTitle("Pinned chats")
        .navigationBarTitleDisplayMode(.inline)
    }
}
