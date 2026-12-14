import SwiftUI

/// The Projects section as on m.allternit.com (allternit-ai ProjectView with
/// `phoneChrome`): ☰ · "Projects" · plain search and Filter icons (G1). Search
/// is the shared top field; Filter is the shared `PhoneFilterMenu` (Who,
/// Kind, Sort, View, Show archived); "+ New project" is the dark pill. Each card's ⋯ menu has
/// Open, Pin, Edit details, Archive and Delete.
///
/// Data: chat projects from `ProjectStore` (`/api/v1/cowork/projects`), bot
/// projects from `/api/v1/bot-projects` and code and design projects from
/// `/api/v1/project-workspaces` (ProjectsLibraryStore).
struct ProjectsListView: View {
    /// Detail's "+ New chat": selects the project and starts a fresh Chats
    /// conversation stamped with it (the shell owns the session binding).
    let onNewChatInProject: (CoworkProject) -> Void
    /// Tapping a chat row opens it in Chats (same wiring as the history list).
    let onOpenChat: (AgentSession) -> Void
    /// Opens the shell drawer (☰).
    var onOpenSidebar: (() -> Void)? = nil

    @StateObject private var projectStore = ProjectStore.shared
    @AppStorage("allternit.spaces.beta") private var spacesEnabled = false
    @ObservedObject private var workspaceContext = NativeWorkspaceContext.shared
    private var spaceSelection: String { workspaceContext.activeSelection }
    @State private var teamProjectIds: Set<String> = []
    @State private var barHidden = false
    @StateObject private var library = ProjectsLibraryStore.shared
    @ObservedObject private var auth = AuthManager.shared
    @StateObject private var navigator = BotNavigator()
    @Environment(\.isViewPreview) private var isViewPreview
    @Environment(\.dismiss) private var dismiss

    @AppStorage("allternit-overview-layout:phone:projects") private var layoutRaw = LibraryLayout.grid.rawValue
    @State private var searchText = ""
    @State private var category: Category = .all
    @State private var sortBy: Sort = .created
    // G6: Your projects / Organization, per-project visibility, read-only shared summary.
    @State private var scope: Scope = .mine
    @State private var orgList: OrgProjectList? = nil
    @State private var visibilityOverride: [String: ProjectVisibility] = [:]
    @State private var visibilityMessage: [String: String] = [:]
    @State private var sharedSummary: SharedProjectSummary? = nil
    /// The scope row is pinned under the docked title; a pick there keeps room to stay pinned.
    @State private var scopePinned = false
    @State private var pinnedPick = false
    @State private var showArchived = false
    @State private var detailProject: CoworkProject? = nil
    @State private var codeDetail: WorkspaceLibraryProject? = nil
    @State private var designCanvas: WorkspaceLibraryProject? = nil
    @State private var newDesignProjectId: String? = nil
    /// The code project just made here: it opens asking for a folder.
    @State private var newCodeProjectId: String? = nil
    /// Which kind the New project sheet is making.
    @State private var newMode: LibraryProject.Mode = .chat
    @State private var isCreateSheetPresented = false
    @State private var isSearching = false
    @State private var filterOpen = false
    /// A first-visit intro is up: the floating pill and Filter step aside.
    @State private var introShowing = false
    /// Who: Pinned shows only pinned (favourite) projects.
    @State private var pinnedOnly = false
    @State private var showExplainer = false
    /// "Cover and pad": the detail opens with its cover and pad editor.
    @State private var openLookProjectId: String? = nil
    @ReducedMotion private var reduced
    @State private var editing: LibraryProject? = nil
    @State private var deleting: LibraryProject? = nil
    @State private var createError: String? = nil
    /// Bot picked in New project with a computer: the bot form opens next.
    @State private var opensBotForm = false
    @State private var isNewBotPresented = false
    /// The Start a project hero is creating (A-H): Start waits.
    @State private var heroBusy = false

    /// The Show menu (ProjectView CATEGORY_CONFIG, the kinds iOS has).
    private enum Category: String, CaseIterable {
        case all, chat, code, design, bot

        var label: String {
            switch self {
            case .all: return "All Projects"
            case .chat: return "Chat"
            case .code: return "Code"
            case .design: return "Design"
            case .bot: return "Bot"
            }
        }

        var icon: String {
            switch self {
            case .all: return "folder"
            case .chat: return "bubble.left"
            case .code: return "chevron.left.forwardslash.chevron.right"
            case .design: return "paintpalette"
            case .bot: return "cpu"
            }
        }
    }

    /// PROJECT_SORT_OPTIONS.
    private enum Scope: String, CaseIterable { case mine = "Your projects", org = "Organization" }

    private enum Sort: String, CaseIterable {
        case recent, name, created

        var label: String {
            switch self {
            case .recent: return "Recently updated"
            case .name: return "Name"
            case .created: return "Date created"
            }
        }
    }

    private var layout: LibraryLayout {
        get { LibraryLayout(rawValue: layoutRaw) ?? .grid }
    }

    private var allProjects: [LibraryProject] {
        library.projects(from: projectStore.projects)
    }

    private var filteredProjects: [LibraryProject] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return allProjects
            .filter { !spacesEnabled || !teamProjectIds.contains($0.canonicalProjectId) }
            .filter { project in
                if !showArchived && project.isArchived { return false }
                if pinnedOnly && !project.isFavorite { return false }
                if category != .all && project.mode.rawValue != category.rawValue { return false }
                if !query.isEmpty && !project.title.lowercased().contains(query) { return false }
                return true
            }
            .sorted { a, b in
                switch sortBy {
                case .recent:
                    if a.isFavorite != b.isFavorite { return a.isFavorite }
                    return (a.updatedAt ?? .distantPast) > (b.updatedAt ?? .distantPast)
                case .name:
                    return a.title.localizedCompare(b.title) == .orderedAscending
                case .created:
                    return (a.createdAt ?? .distantPast) > (b.createdAt ?? .distantPast)
                }
            }
    }

    /// "N projects" from the loaded list (archived excluded); nil while loading, errored or none.
    private var barSubtitle: String? {
        guard !projectStore.isLoading, projectStore.loadError == nil else { return nil }
        let n = allProjects.filter { !$0.isArchived }.count
        return n > 0 ? (n == 1 ? "1 project" : "\(n) projects") : nil
    }

    private func count(_ category: Category) -> Int {
        allProjects.filter { category == .all || $0.mode.rawValue == category.rawValue }.count
    }


    var body: some View {
        NavigationStack(path: $navigator.path) {
            ZStack(alignment: .bottom) {
                PolishedTabPage(
                    title: "Projects",
                    description: "Keep a job's chats, tasks and board together, and see what is working.",
                    barSubtitle: barSubtitle,
                    introKey: .projects,
                    hero: { ProjectsIntroHero() }
                ) {
                    pageContent
                }
                .refreshable { await reload() }
                .tracksScrollForHide($barHidden)
                .phoneTopSearch(active: $isSearching, query: $searchText, placeholder: "Search projects")
                // The docked title sits between ☰ and the three-icon capsule.
                .phoneToolbarDock(icons: 3)
                PhoneNewPill(title: "New project", hidden: barHidden) { newProjectTapped() }
                    .opacity(introShowing ? 0 : 1)
                    .allowsHitTesting(!introShowing)
                if showExplainer {
                    ProjectsExplainerCard(
                        onOK: {
                            ProjectsExplainer.markSeen()
                            withAnimation(reduced ? Motion.fade : .easeOut(duration: 0.2)) { showExplainer = false }
                            startNew(.chat)
                        },
                        onDismiss: {
                            ProjectsExplainer.markSeen()
                            withAnimation(reduced ? Motion.fade : .easeOut(duration: 0.2)) { showExplainer = false }
                        }
                    )
                    .zIndex(5)
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    PhoneMenuButton(round: true, onOpen: openMenu)
                }
                ToolbarItem(placement: .topBarTrailing) {
                    // The capsule: Search, Filter (its menu is the overlay on
                    // the stack and drops from the capsule), then View (List → Grid → Deck).
                    HStack(spacing: 8) {
                        Button {
                            Haptics.light()
                            filterOpen = false
                            isSearching = true
                        } label: {
                            Image(systemName: "magnifyingglass")
                                .font(.system(size: 17))
                                .foregroundColor(Color("TextPrimary"))
                                .frame(width: 44, height: 44)
                                .contentShape(Circle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Search projects")
                        PhoneFilterSlotButton(open: $filterOpen, activeIcon: category == .all ? nil : category.icon,
                                              dot: pinnedOnly || sortBy != .created || showArchived,
                                              accessibilityLabelText: "Filter projects")
                        PhoneViewButton(raw: $layoutRaw, fallback: .grid)
                            .frame(width: 44, height: 44)
                    }
                    .blur(radius: introShowing ? PolishTokens.introScrimBlur : 0)
                    .allowsHitTesting(!introShowing)
                }
            }
            .navigationDestination(item: $detailProject) { project in
                ProjectDetailView(
                    project: project,
                    onNewChat: onNewChatInProject,
                    onOpenChat: onOpenChat,
                    opensLook: project.id == openLookProjectId
                )
            }
            .navigationDestination(item: $codeDetail) { project in
                CodeProjectDetailView(project: project, asksForFolder: project.id == newCodeProjectId)
            }
            .navigationDestination(for: BotRoute.self) { route in
                BotRouteDestination(route: route)
            }
        }
        .onPreferenceChange(IntroShowingKey.self) { introShowing = $0 }
        .overlay {
            // Only on the list itself: hidden on a pushed page and while searching.
            if onRoot && !introShowing && !(isSearching || !searchText.isEmpty) {
                PhoneFilterMenu(open: $filterOpen, activeIcon: category == .all ? nil : category.icon,
                                dot: pinnedOnly || sortBy != .created || showArchived,
                                accessibilityLabelText: "Filter projects", inHeader: true) { filterMenuRows }
            }
        }
        .environmentObject(navigator)
        .sheet(isPresented: $isCreateSheetPresented, onDismiss: {
            if opensBotForm { opensBotForm = false; isNewBotPresented = true }
        }) {
            NewProjectSheet(
                onCreate: { title, description in
                    createProject(mode: .chat, title: title, description: description)
                },
                onCreateAndStyle: { title, description in
                    createProject(mode: .chat, title: title, description: description, opensLook: true)
                },
                kind: nil
            )
        }
        .sheet(isPresented: $isNewBotPresented) {
            NewBotSheet { _ in Task { await library.load() } }
        }
        .fullScreenCover(item: $designCanvas) { project in
            DesignProjectCanvasView(project: project, createdHere: project.id == newDesignProjectId)
        }
        .sheet(item: $editing) { project in
            EditProjectDetailsSheet(project: project, onCoverAndPad: project.cowork.map { cowork in
                { detailProject = cowork; openLookProjectId = cowork.id }
            }) { title, description in
                try await library.updateDetails(project, title: title, description: description)
            }
        }
        .alert("Delete Project", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Cancel", role: .cancel) { deleting = nil }
            Button(holdTitle: "Delete", role: .destructive) { [pendingTarget = deleting] in
                if let project = pendingTarget { delete(project) }
                deleting = nil
            }
        } message: {
            Text(deleting.map { "Delete \"\($0.title)\"? Supported projects move to Recently deleted; other items can only be cancelled before deletion starts." } ?? "")
        }
        .task { await library.load() }
        .task { await loadOrg() }
        // An ACI home live preview is not a visit: it leaves the hub's "New" badge alone.
        .onAppear { if !isViewPreview { UserDefaults.standard.set(true, forKey: ModeHubSpec.projectsNewBadgeKey) } }
        .sheet(item: $sharedSummary) { shared in
            SharedProjectSheet(project: shared) { try await makeCopy(shared) }
        }
        #if DEBUG
        .onAppear {
            // `-open-project-detail` (DEBUG only): deep-links into the first
            // project so the detail view can be screenshot-verified.
            if launchArgumentEnabled("open-project-detail"), detailProject == nil {
                detailProject = projectStore.projects.first
            }
            // `-open-new-project` (DEBUG only): opens the create sheet.
            if launchArgumentEnabled("open-new-project") || launchArgumentEnabled("calm-new-project") {
                isCreateSheetPresented = true
            }
            // `-calm-projects-pill` (DEBUG only): opens the search + filter pill's popover state (search field shown).
            if launchArgumentEnabled("calm-projects-pill") { isSearching = true }
            // `-calm-projects-explainer` (DEBUG only): shows the explainer regardless of the once-key.
            if launchArgumentEnabled("calm-projects-explainer") { showExplainer = true }
        }
        #endif
    }

    private func openMenu() {
        if let onOpenSidebar {
            Haptics.medium()
            onOpenSidebar()
        } else {
            dismiss()
        }
    }

    // MARK: - Filter menu (Who · Kind · Sort · View · Show archived)

    /// The list is the stack's root (no project page pushed).
    private var onRoot: Bool { navigator.path.isEmpty && detailProject == nil && codeDetail == nil }

    /// The Filter menu's rows (single-select groups with checkmarks) and Show
    /// archived. List · Grid · Deck is the capsule's View button.
    @ViewBuilder
    private var filterMenuRows: some View {
        PhoneFilterGroupTitle(title: "Who")
        PhoneFilterRow(title: "All", icon: "tray.full", selected: !pinnedOnly) { pinnedOnly = false }
        PhoneFilterRow(title: "Pinned", icon: "pin", selected: pinnedOnly) { pinnedOnly = true }
        PhoneFilterGroupTitle(title: "Kind")
        ForEach(Category.allCases, id: \.self) { option in
            PhoneFilterRow(title: "\(option.label) · \(count(option))", icon: option.icon, selected: category == option) {
                category = option
            }
        }
        PhoneFilterGroupTitle(title: "Sort")
        ForEach(Sort.allCases, id: \.self) { option in
            PhoneFilterRow(title: option.label, selected: sortBy == option) { sortBy = option }
        }
        PhoneFilterGroupTitle(title: "Show")
        PhoneFilterRow(title: "Show archived · \(allProjects.filter(\.isArchived).count)", icon: "archivebox",
                       selected: showArchived) { showArchived.toggle() }
    }

    // MARK: - Content

    /// "2 working · 1 needs you" beside the "Your projects · N open" label
    /// (SessionOverview counts).
    private var countsDetail: String {
        let shown = filteredProjects
        let working = shown.filter { $0.working > 0 }.count
        let waiting = shown.filter { $0.waiting > 0 }.count
        return [working > 0 ? "\(working) working" : nil,
                waiting > 0 ? "\(waiting) need\(waiting == 1 ? "s" : "") you" : nil]
            .compactMap { $0 }.joined(separator: " · ")
    }

    /// No computer: the computer's lists are empty by design, not failing.
    private var noComputer: Bool {
        library.noComputer || ProjectsLibraryStore.isNoComputerMessage(projectStore.loadError)
    }

    /// Notices lead the list (a failed bot load must not blank the rest).
    /// No computer reads as one neutral line; a real failure is a calm line
    /// with Retry. Nothing here is red.
    @ViewBuilder
    private var errors: some View {
        let noComputer = self.noComputer
        if !auth.isSignedIn && !SampleWorkspace.isEnabled {
            // Signed out: the normal sign-in prompt, never the error card.
            FriendlyInlineStateView(
                style: .empty,
                icon: "person.crop.circle",
                title: "Sign in to see your projects",
                message: "Your projects live in your account.",
                actionTitle: "Sign in",
                action: { auth.isPresentingAuth = true }
            )
            .padding(.top, 8)
        } else {
        let botError = (category == .all || category == .bot) && !noComputer ? library.botProjectsError : nil
        let codeError = (category == .all || category == .code || category == .design) && !noComputer ? library.workspaceProjectsError : nil
        let loadError = projectStore.loadError.flatMap { message in
            noComputer || ProjectsLibraryStore.isNoComputerMessage(message) ? nil : "Couldn't load projects. \(FriendlyErrorMessage.from(message))"
        }
        let accountError = noComputer ? library.accountProjectsError : nil
        if noComputer {
            NeedsComputerLine(text: "Files and runs need a computer", style: .card)
        }
        let failures = [loadError, botError, codeError, accountError].compactMap { $0 }.uniqued()
        if !failures.isEmpty {
            FriendlyInlineStateView(
                style: .offline,
                icon: "wifi.exclamationmark",
                title: "Couldn't load everything",
                message: failures.joined(separator: " "),
                actionTitle: "Retry",
                action: { Task { await reload() } }
            )
            .padding(.top, 8)
        }
        if let createError {
            Text(createError)
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 12)
                .padding(.horizontal, 4)
        }
        }
    }

    @ViewBuilder
    private var pageContent: some View {
        let projects = filteredProjects
        if spacesEnabled {
            NativeSpacesShelf(projects: allProjects, selection: Binding(get: { workspaceContext.activeSelection }, set: { workspaceContext.select($0) }), teamProjectIds: $teamProjectIds)
                .padding(.bottom, 12)
        }
        if !spacesEnabled || spaceSelection == "private" {
        // A-H: the hero sits at the top; everything below stays as it was.
        if onRoot && searchText.isEmpty {
            MakeAProjectHero(busy: heroBusy) { title, templateId in
                createProject(mode: .chat, title: title, description: nil, fromHero: true, templateId: templateId)
            }
            .padding(.bottom, 8)
        }
        errors
        // The scope row pins under the docked title (A), like the Catalog tabs.
        ScrollViewReader { proxy in
        LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
            Color.clear.frame(height: 0).id(Self.scopeAnchor).pinnedRowRest()
            Section {
                VStack(alignment: .leading, spacing: 16) { scopeBody(projects) }
                    .frame(minHeight: pinnedPick ? PinnedRow.pickedMinHeight : 0, alignment: .top)
            } header: {
                scopePicker
                    .padding(.vertical, 6)
                    .background(Color("BgPrimary").padding(.horizontal, -14))
                    .pinnedRowHeader()
            }
        }
        .onPinnedRowChange($scopePinned)
        .onChange(of: scope) { _, _ in
            pinnedPick = scopePinned
            if scopePinned {
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(120))
                    proxy.scrollTo(Self.scopeAnchor, anchor: PinnedRow.jumpAnchor)
                }
            }
        }
        }
        }
    }

    private static let scopeAnchor = "projects-scope"

    @ViewBuilder
    private func scopeBody(_ projects: [LibraryProject]) -> some View {
        if scope == .org && orgList?.noOrg == false {
            orgContent
        } else if projectStore.isLoading && allProjects.isEmpty {
            ProgressView()
                .frame(maxWidth: .infinity)
                .padding(.vertical, 60)
        } else {
            SectionLabel("Your projects · \(projects.count) open") {
                if !countsDetail.isEmpty {
                    Text(countsDetail)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Color("TextSecondary"))
                        .lineLimit(1)
                }
            }
            if projects.isEmpty {
                if searchText.isEmpty && !pinnedOnly && category == .all {
                    EmptyBox(title: "No projects yet",
                             line: "Tap New project to start one. Its chats, tasks and files stay together.",
                             art: .sheets)
                } else {
                    Text(searchText.isEmpty ? "No matching projects. Try a different filter." : "No projects match your search.")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextTertiary"))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 40)
                }
            } else {
                switch layout {
                case .grid:
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                        ForEach(projects) { project in card(project, variant: .grid) }
                    }
                case .list:
                    LazyVStack(spacing: 8) {
                        ForEach(projects) { project in card(project, variant: .list) }
                    }
                case .deck:
                    // Whole cards that wrap and scroll down (Desktop 12-02),
                    // not a sideways strip with half a card cut off.
                    LazyVGrid(columns: OverviewDeck.wrapColumns, spacing: 12) {
                        ForEach(projects) { project in card(project, variant: .deck) }
                    }
                }
            }
        }
    }

    // MARK: - Sharing (G6)

    /// The org list carries the user's own shared projects too, so a row there with our id counts as shared.
    private func visibility(of project: LibraryProject) -> ProjectVisibility {
        if let v = visibilityOverride[project.id] { return v }
        if project.account?.visibility == "org" { return .org }
        let ids = Set([project.nativeId, project.canonicalProjectId, project.account?.id].compactMap { $0 })
        if orgList?.projects.contains(where: { ids.contains($0.id) && $0.visibility == "org" }) == true { return .org }
        return .private
    }

    private func setVisibility(_ project: LibraryProject, _ next: ProjectVisibility) {
        guard next != visibility(of: project) else { return }
        visibilityMessage[project.id] = nil
        Task {
            do {
                if let account = project.account {
                    _ = try await AccountProjectsClient.shared.setVisibility(id: account.id, visibility: next)
                } else {
                    _ = try await BotProjectClient.shared.setVisibility(projectId: project.canonicalProjectId, visibility: next)
                }
                visibilityOverride[project.id] = next
                orgList = try? await AccountProjectsClient.shared.listOrg()
            } catch {
                visibilityMessage[project.id] = ProjectsGapError.shareMessage(for: error)
            }
        }
    }

    private func loadOrg() async {
        orgList = try? await AccountProjectsClient.shared.listOrg()
        if orgList?.noOrg != false { scope = .mine }
        #if DEBUG
        // `-projects-scope-org` (DEBUG only): land on Organization when there is one.
        if launchArgumentEnabled("projects-scope-org"), orgList?.noOrg == false { scope = .org }
        #endif
    }

    private func makeCopy(_ shared: SharedProjectSummary) async throws {
        switch try await AccountProjectsClient.shared.copy(id: shared.id) {
        case .cloud:
            projectStore.fetchProjectsIfNeeded(force: true)
            await library.load()
        case .computer(let summary):
            // Same as the web copy: the create path has no instructions field,
            // so the instructions follow the description.
            let parts = [summary.description, summary.instructions].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            _ = try await projectStore.createProject(title: "\(summary.title) (copy)", description: parts.isEmpty ? nil : parts.joined(separator: "\n\n"))
        }
    }

    @ViewBuilder
    private var scopePicker: some View {
        if orgList?.noOrg == false {
            Picker("Projects", selection: $scope) {
                ForEach(Scope.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
        }
    }

    @ViewBuilder
    private var orgContent: some View {
        let rows = (orgList?.projects ?? []).filter { row in
            let q = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return q.isEmpty || row.title.lowercased().contains(q)
        }
        SectionLabel("Organization · \(rows.count) shared") { EmptyView() }
        if rows.isEmpty {
            // Same empty state as Your projects (B).
            if searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                EmptyBox(title: "Nothing shared yet",
                         line: "To share one, open a project and set its Visibility to Organization.",
                         art: .sheets)
            } else {
                Text("No shared projects match your search.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextTertiary"))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 40)
            }
        } else {
            let columns = layout == .list ? [GridItem(.flexible())]
                : [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)]
            LazyVGrid(columns: columns, spacing: 12) {
                ForEach(rows) { row in
                    OrgProjectCard(project: row, list: layout == .list) {
                        Haptics.light(); sharedSummary = row
                    }
                }
            }
        }
    }

    private func card(_ project: LibraryProject, variant: LibraryLayout) -> some View {
        ProjectOverviewCard(
            project: project,
            variant: variant,
            visibility: visibility(of: project),
            visibilityMessage: visibilityMessage[project.id],
            onVisibility: { setVisibility(project, $0) },
            menu: { menuItems(project) },
            onOpen: { open(project) }
        )
    }

    @ViewBuilder
    private func menuItems(_ project: LibraryProject) -> some View {
        Button { open(project) } label: { Label("Open", systemImage: "arrow.up.right.square") }
        Button { library.toggleFavorite(project) } label: {
            Label(project.isFavorite ? "Unpin" : "Pin", systemImage: project.isFavorite ? "pin.slash" : "pin")
        }
        Button { editing = project } label: { Label("Edit details", systemImage: "pencil") }
        Button { library.toggleArchive(project) } label: {
            Label(project.isArchived ? "Unarchive" : "Archive", systemImage: "archivebox")
        }
        Divider()
        Button(role: .destructive) { deleting = project } label: { Label("Delete", systemImage: "trash") }
    }

    // MARK: - Actions

    private func open(_ project: LibraryProject) {
        Haptics.light()
        if let cowork = project.cowork {
            detailProject = cowork
        } else if let row = project.workspace {
            if project.mode == .design { designCanvas = row } else { codeDetail = row }
        } else if let bot = project.bot {
            navigator.path = [.project(bot)]
        } else if project.account != nil {
            // Code, design and bot work runs on a computer: with none, the
            // gate explains; with one, the row is on its way there.
            if noComputer { ComputeStatusStore.shared.noteComputeRequired() } else { Task { await reload() } }
        }
    }

    private func reload() async {
        projectStore.fetchProjectsIfNeeded(force: true)
        await library.load()
    }

    /// First tap shows the explainer; OK opens create. Later taps open create.
    private func newProjectTapped() {
        if ProjectsExplainer.seen() {
            startNew(.chat)
        } else {
            withAnimation(reduced ? Motion.fade : .easeOut(duration: 0.2)) { showExplainer = true }
        }
    }

    private func startNew(_ mode: LibraryProject.Mode) {
        Haptics.light()
        newMode = mode
        isCreateSheetPresented = true
    }

    /// New projects open straight into their project page (Claude parity).
    private func createProject(mode: LibraryProject.Mode, title: String, description: String?, opensLook: Bool = false, fromHero: Bool = false, templateId: String? = nil) {
        // Bot with a computer: the bot form takes over once this sheet closes.
        if mode == .bot && !noComputer {
            opensBotForm = true
            return
        }
        Task {
            if fromHero { heroBusy = true }
            defer { if fromHero { heroBusy = false } }
            do {
                createError = nil
                let outcome = try await library.createProject(
                    kind: .regular, mode: mode, title: title, description: description, noComputer: noComputer
                )
                switch outcome {
                case .botForm, .botProject:
                    break
                case .account(let created):
                    if created.mode == .chat, let row = library.projects(from: projectStore.projects).first(where: { $0.account?.id == created.id }) {
                        if opensLook { openLookProjectId = created.id }
                        if let templateId, let cowork = row.cowork { ProjectPadStore.seedPad(templateId: templateId, projectId: cowork.id) }
                        detailProject = row.cowork
                    }
                case .code(let created):
                    newCodeProjectId = created.id
                    codeDetail = created
                case .design(let created):
                    newDesignProjectId = created.id
                    designCanvas = created
                case .chat(let created):
                    if opensLook { openLookProjectId = created.id }
                    if let templateId { ProjectPadStore.seedPad(templateId: templateId, projectId: created.id) }
                    detailProject = created
                }
            } catch {
                createError = "Couldn't create the project. \(FriendlyErrorMessage.from(error))"
            }
        }
    }

    private func delete(_ project: LibraryProject) {
        Task {
            do {
                try await library.delete(project)
            } catch {
                createError = "Couldn't delete \(project.title). \(FriendlyErrorMessage.from(error))"
            }
        }
    }
}

private extension Array where Element: Hashable {
    func uniqued() -> [Element] {
        var seen = Set<Element>()
        return filter { seen.insert($0).inserted }
    }
}

// MARK: - Folder look cache

/// In-memory folder looks for the cards, loaded lazily per visible card.
/// A missing record, a failed request or no paired computer all leave nil and
/// the card keeps the default palette cover; nothing here blocks the list.
@MainActor
final class ProjectLooksCache: ObservableObject {
    static let shared = ProjectLooksCache()

    private var looks: [String: Appearance] = [:]
    private var settled: Set<String> = []
    private var inFlight: [String: Task<Appearance?, Never>] = [:]
    private let client = AppearanceClient()

    /// The web's key for the same project: `["project", <mode>, <id>]`, where
    /// chat projects keep their pre-fold `cowork` mode (web
    /// `projectWorkspaceMode`) so iOS reads the look the web saved.
    static func key(for project: LibraryProject) -> [String] {
        let mode = project.mode == .chat ? "cowork" : project.mode.rawValue
        return AppearanceClient.projectKey(mode: mode, id: project.nativeId)
    }

    func cached(_ key: [String]) -> Appearance? { looks[AppearanceClient.keyString(key)] }

    func appearance(for key: [String]) async -> Appearance? {
        let id = AppearanceClient.keyString(key)
        if settled.contains(id) { return looks[id] }
        if let task = inFlight[id] { return await task.value }
        let client = self.client
        let task = Task { try? await client.appearance(key: key) }
        inFlight[id] = task
        let result = await task.value
        inFlight[id] = nil
        // A failed request is not cached, so the next visible pass retries it.
        if result != nil { looks[id] = result; settled.insert(id) }
        return result
    }
}

// MARK: - Card

/// One project on the overview (SessionOverview OverviewCard, phone sizes):
/// a 196pt grid card, a 60pt list row or a 226pt-wide deck card.
private struct ProjectOverviewCard<Menu: View>: View {
    let project: LibraryProject
    let variant: LibraryLayout
    let visibility: ProjectVisibility
    let visibilityMessage: String?
    let onVisibility: (ProjectVisibility) -> Void
    @ViewBuilder let menu: () -> Menu
    let onOpen: () -> Void

    @State private var appearance: Appearance?
    @ScaledMetric(relativeTo: .body) private var listCoverWidth: CGFloat = 30

    private var icon: String {
        switch project.mode {
        case .chat: return "bubble.left"
        case .code: return "chevron.left.forwardslash.chevron.right"
        case .design: return "paintpalette"
        case .bot: return "cpu"
        }
    }

    private var modeLabel: String {
        switch project.mode {
        case .chat: return "Chat"
        case .code: return "Code"
        case .design: return "Design"
        case .bot: return "Bot"
        }
    }

    private var status: WorkspaceLibraryProject.Status? { project.workspace?.status }

    /// The note line's chip (ProjectStateChip): Closed and Blocked show as the
    /// card's status instead, and On track says nothing.
    private var stateChip: (label: String, color: Color)? {
        guard let status, !status.closed else { return nil }
        switch status.state {
        case "at_risk": return ("At risk", Theme.statusWarning)
        case "needs_decision": return ("Needs decision", Theme.statusWarning)
        case "done": return ("Done", Color("TextTertiary"))
        default: return nil
        }
    }

    private var tone: (label: String, color: Color)? {
        if project.isArchived { return ("Archived", Color("TextTertiary")) }
        if status?.closed == true { return ("Closed", Color("TextTertiary")) }
        if status?.state == "blocked" { return ("Blocked", Theme.statusWarning) }
        if project.waiting > 0 { return ("\(project.waiting) waiting", Theme.statusWarning) }
        if project.working > 0 { return ("\(project.working) working", Theme.accentChat) }
        return nil
    }

    private var ring: Color {
        if project.waiting > 0 && !project.isArchived { return Theme.statusWarning }
        if project.working > 0 && !project.isArchived { return Theme.accentChat }
        return Color("BorderSubtle")
    }

    private var preview: String {
        if let next = status?.nextAction, !next.isEmpty { return next }
        if let description = project.description, !description.isEmpty { return description }
        return project.countLine.prefix(1).uppercased() + project.countLine.dropFirst()
    }

    var body: some View {
        Button(action: onOpen) {
            Group {
                if variant == .list { row } else { tile }
            }
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: variant == .list ? 12 : 14, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: variant == .list ? 12 : 14, style: .continuous)
                    .stroke(ring, lineWidth: 1)
            )
            .shadow(color: variant == .deck ? .black.opacity(0.10) : .clear, radius: 15, x: 0, y: 10)
            .opacity(project.isArchived || status?.closed == true ? 0.6 : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { menu() }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(project.title + ", \(modeLabel) project" + (tone.map { ", \($0.label)" } ?? ""))
        .task(id: project.id) {
            let key = ProjectLooksCache.key(for: project)
            if let hit = ProjectLooksCache.shared.cached(key) { appearance = hit; return }
            appearance = await ProjectLooksCache.shared.appearance(for: key)
        }
    }

    private var moreButton: some View {
        SwiftUI.Menu { menu() } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: variant == .deck ? 15 : 13, weight: .bold))
                .foregroundColor(Color("TextTertiary"))
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("More for \(project.title)")
    }

    /// G6 pick A: the visibility line under the title; tapping it opens a menu.
    private var visibilityLine: some View {
        VStack(alignment: .leading, spacing: 2) {
            SwiftUI.Menu {
                Button { onVisibility(.private) } label: {
                    Label("Only you", systemImage: visibility == .private ? "checkmark" : "lock")
                }
                Button { onVisibility(.org) } label: {
                    Label("Your organization", systemImage: visibility == .org ? "checkmark" : "building.2")
                }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: visibility == .org ? "building.2" : "lock").font(.system(size: 10))
                    Text(visibility == .org ? "Your organization" : "Only you").lineLimit(1)
                }
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
                .frame(minHeight: 28, alignment: .leading)
                .contentShape(Rectangle())
            }
            .accessibilityLabel("Sharing: \(visibility == .org ? "Your organization" : "Only you")")
            if let visibilityMessage {
                Text(visibilityMessage).font(.caption2).foregroundColor(Color("TextSecondary"))
            }
        }
    }

    private var note: some View {
        HStack(spacing: 4) {
            if project.isFavorite {
                Image(systemName: "star.fill")
                    .font(.system(size: 10))
                    .foregroundColor(Color(hex: "#EAB308"))
                    .accessibilityLabel("Pinned")
            }
            Text(modeLabel)
                .lineLimit(1)
            Text("·")
            Text(project.countLine)
                .lineLimit(1)
            if let stateChip {
                Text(stateChip.label)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundColor(stateChip.color)
                    .lineLimit(1)
            }
        }
        .font(.caption)
        .foregroundColor(Color("TextTertiary"))
    }

    @ViewBuilder
    private var pill: some View {
        if let tone {
            HStack(spacing: 4) {
                if project.waiting > 0 && !project.isArchived {
                    Image(systemName: "hand.raised").font(.system(size: 10))
                }
                Text(tone.label).lineLimit(1)
            }
            .font(.caption2.weight(.semibold))
            .foregroundColor(tone.color)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Capsule().fill(tone.color.opacity(0.12)))
        }
    }

    private var meta: some View {
        Text(libraryShortAgo(project.updatedAt))
            .font(.caption.monospacedDigit())
            .foregroundColor(Color("TextTertiary"))
    }

    private var row: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    FolderCoverView(title: project.title, mode: project.mode.rawValue,
                                    appearance: appearance, width: listCoverWidth, flat: true)
                        .accessibilityHidden(true)
                    Text(project.title)
                        .font(.subheadline.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                }
                visibilityLine
                note
                Text(preview)
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 4) {
                meta
                pill
            }
            .padding(.top, 2)
            moreButton
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(minHeight: 60)
    }

    /// Folder cover on top, then the title, note, preview line and status.
    private var tile: some View {
        let deck = variant == .deck
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 4) {
                Spacer(minLength: 0)
                FolderCoverView(title: project.title, mode: project.mode.rawValue,
                                appearance: appearance, width: deck ? 132 : 100)
                    .accessibilityHidden(true)
                Spacer(minLength: 0)
                moreButton
                    .padding(.trailing, -4)
            }
            Text(project.title)
                .font(deck ? .headline : .subheadline.weight(.semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 8)
            visibilityLine
            note.padding(.top, 2)
            Text(preview)
                .font(deck ? .subheadline : .footnote)
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(deck ? 6 : 2)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .padding(.top, 4)
            HStack(spacing: 6) {
                pill
                Spacer(minLength: 0)
                meta
            }
            .padding(.top, 4)
        }
        .padding(variant == .grid ? 12 : 16)
        .frame(width: deck ? OverviewDeck.sessionWidth : nil, height: deck ? OverviewDeck.sessionHeight : nil)
        .frame(minHeight: deck ? nil : 250, alignment: .top)
    }
}

// MARK: - Shared project summary (G6)

/// Read-only summary of a project shared by the organization, with "Make a copy".
/// An organization project, drawn like a project card (B): the folder cover
/// on the neutral band, then title, "Shared by", and the description.
private struct OrgProjectCard: View {
    let project: SharedProjectSummary
    var list = false
    let onOpen: () -> Void

    private var owner: String { project.ownerName ?? "a teammate" }

    var body: some View {
        Button(action: onOpen) {
            Group {
                if list {
                    HStack(spacing: 12) {
                        cover(width: 52)
                            .frame(width: 64, height: 64)
                            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                        copy
                    }
                    .padding(10)
                } else {
                    VStack(alignment: .leading, spacing: 10) {
                        cover(width: 84)
                            .frame(maxWidth: .infinity)
                            .frame(height: 112)
                            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("FillNeutral")))
                        copy
                    }
                    .padding(10)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(project.title), shared by \(owner)")
        .accessibilityHint("Opens the shared project")
        .accessibilityAddTraits(.isButton)
    }

    private func cover(width: CGFloat) -> some View {
        FolderCoverView(title: project.title, mode: "chat", appearance: nil, width: width, flat: true)
            .accessibilityHidden(true)
    }

    private var copy: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(project.title)
                .font(.subheadline.weight(.semibold))
                .foregroundColor(Color("TextPrimary"))
                .lineLimit(1)
            Text("Shared by \(owner)")
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
                .lineLimit(1)
            if let d = project.description, !d.isEmpty {
                Text(d)
                    .font(.caption)
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A shared project's read-only summary (B): the cover band, title, who
/// shared it, the description, the instructions block and Make a copy.
private struct SharedProjectSheet: View {
    let project: SharedProjectSummary
    let onCopy: () async throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var busy = false
    @State private var error: String? = nil

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    FolderCoverView(title: project.title, mode: "chat", appearance: nil, width: 96, flat: true)
                        .accessibilityHidden(true)
                        .frame(maxWidth: .infinity)
                        .frame(height: 140)
                        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Color("FillNeutral")))
                    Text("SHARED WITH YOUR ORGANIZATION")
                        .font(.system(size: 11, design: .monospaced))
                        .tracking(1.2)
                        .foregroundColor(Color("TextTertiary"))
                        .padding(.top, 18)
                    Text(project.title)
                        .font(.title2.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 4)
                    Text("Shared by \(project.ownerName ?? "a teammate")")
                        .font(.footnote)
                        .foregroundColor(Color("TextSecondary"))
                        .padding(.top, 4)
                    if let d = project.description, !d.isEmpty {
                        Text(d)
                            .font(.subheadline)
                            .foregroundColor(Color("TextPrimary"))
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 14)
                    }
                    if let i = project.instructions, !i.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("INSTRUCTIONS")
                                .font(.caption2.weight(.semibold))
                                .tracking(0.8)
                                .foregroundColor(Color("TextTertiary"))
                            Text(i)
                                .font(.subheadline)
                                .foregroundColor(Color("TextPrimary"))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
                        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        .padding(.top, 16)
                    }
                    Button {
                        Haptics.light()
                        busy = true; error = nil
                        Task {
                            do { try await onCopy(); dismiss() } catch { self.error = "Could not make a copy. Try again." }
                            busy = false
                        }
                    } label: {
                        HStack(spacing: 8) {
                            if busy { ProgressView().controlSize(.small).tint(Color("BgPrimary")) }
                            Text(busy ? "Copying\u{2026}" : "Make a copy")
                                .font(.system(size: 15, weight: .medium))
                        }
                        .foregroundColor(Color("BgPrimary"))
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(Capsule().fill(Color("TextPrimary")))
                    }
                    .buttonStyle(.plain)
                    .disabled(busy)
                    .padding(.top, 20)
                    Text("Your copy is a new project of your own. The original stays as it is.")
                        .font(.footnote)
                        .foregroundColor(Color("TextTertiary"))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 8)
                    if let error {
                        Text(error).font(.footnote).foregroundColor(Color("TextSecondary")).padding(.top, 8)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }
}

// MARK: - Edit details

/// EditProjectDetailsDialog: name and description.
private struct EditProjectDetailsSheet: View {
    let project: LibraryProject
    /// Nil for projects without a pad (code, design, bot).
    let onCoverAndPad: (() -> Void)?
    let onSave: (String, String) async throws -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var title: String
    @State private var details: String
    @State private var saving = false
    @State private var error: String? = nil

    init(project: LibraryProject, onCoverAndPad: (() -> Void)? = nil, onSave: @escaping (String, String) async throws -> Void) {
        self.project = project
        self.onCoverAndPad = onCoverAndPad
        self.onSave = onSave
        _title = State(initialValue: project.title)
        _details = State(initialValue: project.description ?? "")
    }

    var body: some View {
        NavigationStack {
            DockingTitleList(title: "Project settings", grouped: true) {
                Section {
                    HStack {
                        Spacer()
                        FolderCoverView(title: title.isEmpty ? project.title : title, mode: project.mode.rawValue,
                                        appearance: nil, width: 110, flat: true)
                            .accessibilityElement(children: .ignore)
                            .accessibilityLabel("Folder cover for \(title)")
                        Spacer()
                    }
                    .listRowBackground(Color.clear)
                }
                if let onCoverAndPad {
                    Section {
                        Button {
                            Haptics.light()
                            dismiss()
                            onCoverAndPad()
                        } label: {
                            HStack {
                                Text("Cover and pad")
                                Spacer()
                                Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold))
                            }
                            .frame(minHeight: 44)
                        }
                        .foregroundColor(Color("TextPrimary"))
                    }
                }
                Section("Name") {
                    TextField("Project name", text: $title)
                }
                Section("Description") {
                    TextField("What is this project about?", text: $details, axis: .vertical)
                        .lineLimit(3...6)
                }
                if let error {
                    Section { Text(error).foregroundColor(Theme.statusError).font(.footnote) }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color("BgPrimary"))
            .navigationTitle("Project settings")
            .navigationBarTitleDisplayMode(.inline)
            .dockSheetBar()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: { Image(systemName: "xmark") }
                        .accessibilityLabel("Close")
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button { save() } label: { Image(systemName: "checkmark") }
                        .accessibilityLabel("Save")
                        .disabled(saving || title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .onAppear { Haptics.light() }
        .presentationDetents([.large])
    }

    private func save() {
        saving = true
        Task {
            do {
                try await onSave(title.trimmingCharacters(in: .whitespacesAndNewlines), details)
                dismiss()
            } catch {
                self.error = "Couldn't save. \(FriendlyErrorMessage.from(error.localizedDescription))"
                saving = false
            }
        }
    }
}


// MARK: - Intro hero

/// First-visit intro hero (`introProjectsSeenAt`): the project list as it
/// looks, then the open project's Board with a card moving from Working to
/// Done. Reduce Motion keeps the list still.
private struct ProjectsIntroHero: View {
    private struct Row: Identifiable {
        let id: String
        let icon: String
        let note: String
        let pill: (String, Color)?
        let hand: Bool
        let ring: Color?
        let ago: String
    }

    private static let amber = Color(hex: "#B45309")
    private static let rows: [Row] = [
        Row(id: "Launch site", icon: "chevron.left.forwardslash.chevron.right", note: "Code · 2 sessions",
            pill: ("2 working", PolishTokens.coral), hand: false, ring: PolishTokens.coral.opacity(0.55), ago: "now"),
        Row(id: "Weekly report", icon: "cpu", note: "Bot · 3 bots · Al coordinates",
            pill: ("1 waiting", amber), hand: true, ring: Color(hex: "#FBBF24"), ago: "1h"),
        Row(id: "Q4 plan", icon: "bubble.left", note: "Chat · 4 threads", pill: nil, hand: false, ring: nil, ago: "2d")
    ]

    @State private var phase = 0
    @Namespace private var cards
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var moved: Bool { phase == 2 }

    private var columns: [(String, [String])] {
        [("Queued", ["Write the FAQ"]),
         ("Working", moved ? ["Hero copy"] : ["Hero copy", "Fix checkout"]),
         ("Done", moved ? ["Fix checkout", "Pick domain"] : ["Pick domain"])]
    }

    var body: some View {
        ZStack(alignment: .top) {
            Color(hex: "#F7F7F7")
            VStack(alignment: .leading, spacing: 0) {
                if phase == 0 { list } else { board }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(
                RoundedRectangle(cornerRadius: 18, style: .continuous).fill(Color.white)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 18, style: .continuous)
                    .strokeBorder(PolishTokens.glassBorder, lineWidth: 0.5)
            )
            .shadow(color: .black.opacity(0.06), radius: 12, x: 0, y: 6)
            .padding(.horizontal, 12)
            .padding(.top, 12)
        }
        .frame(height: 200)
        .clipped()
        .task { await run() }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                BlockText("PROJECTS", height: 8, color: PolishTokens.ink)
                Spacer()
                Text("3 open").font(.system(size: 10)).foregroundStyle(Color("TextSecondary"))
            }
            .padding(.bottom, 3)
            ForEach(Self.rows) { r in
                HStack(spacing: 8) {
                    Image(systemName: r.icon)
                        .font(.system(size: 12))
                        .foregroundStyle(Color("TextSecondary"))
                        .frame(width: 16)
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(spacing: 6) {
                            Text(r.id).font(.system(size: 12, weight: .semibold)).foregroundStyle(PolishTokens.ink)
                            if let pill = r.pill {
                                HStack(spacing: 3) {
                                    if r.hand { Image(systemName: "hand.raised").font(.system(size: 8)) }
                                    Text(pill.0).font(.system(size: 9.5, weight: .semibold))
                                }
                                .foregroundStyle(pill.1)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1)
                                .background(Capsule().fill(pill.1.opacity(0.12)))
                            }
                        }
                        Text(r.note)
                            .font(.system(size: 10))
                            .foregroundStyle(Color("TextTertiary"))
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    Text(r.ago).font(.system(size: 10)).foregroundStyle(Color("TextTertiary"))
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 7)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(r.ring ?? PolishTokens.glassBorder, lineWidth: r.ring == nil ? 0.5 : 1)
                )
            }
        }
        .transition(.opacity)
    }

    private var board: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 4) {
                Text("\u{2039} Projects").foregroundStyle(Color("TextSecondary"))
                Text("/").foregroundStyle(Color("TextTertiary"))
                Text("Launch site").fontWeight(.bold).foregroundStyle(PolishTokens.ink)
            }
            .font(.system(size: 10.5))
            HStack(spacing: 14) {
                ForEach(["Overview", "Delegate", "Board"], id: \.self) { t in
                    Text(t)
                        .font(.system(size: 11, weight: t == "Board" ? .semibold : .regular))
                        .foregroundStyle(t == "Board" ? PolishTokens.ink : Color("TextSecondary"))
                        .padding(.bottom, 5)
                        .overlay(alignment: .bottom) {
                            if t == "Board" { Capsule().fill(PolishTokens.ink).frame(height: 2) }
                        }
                }
                Spacer(minLength: 0)
            }
            .overlay(alignment: .bottom) { Rectangle().fill(PolishTokens.glassBorder).frame(height: 0.5) }
            HStack(alignment: .top, spacing: 6) {
                ForEach(columns, id: \.0) { col in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(col.0).font(.system(size: 9.5, weight: .semibold)).foregroundStyle(Color("TextSecondary"))
                            .padding(.bottom, 1)
                        ForEach(col.1, id: \.self) { name in
                            HStack(spacing: 3) {
                                if col.0 == "Done" {
                                    Image(systemName: "checkmark").font(.system(size: 8, weight: .bold)).foregroundStyle(Color(hex: "#16A34A"))
                                }
                                Text(name).font(.system(size: 9.5, weight: .medium)).foregroundStyle(PolishTokens.ink).lineLimit(1)
                            }
                            .padding(.horizontal, 6)
                            .padding(.vertical, 5)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.white))
                            .shadow(color: .black.opacity(0.06), radius: 1, x: 0, y: 1)
                            .matchedGeometryEffect(id: name, in: cards)
                        }
                    }
                    .padding(6)
                    .frame(maxWidth: .infinity, minHeight: 100, alignment: .topLeading)
                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(PolishTokens.neutralFill2))
                }
            }
        }
        .transition(.opacity)
    }

    /// List, then the Board, then the card moves; loops until the view goes.
    private func run() async {
        guard !reduceMotion else { return }
        let hold: [UInt64] = [2600, 1100, 2600]
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: hold[phase] * 1_000_000)
            if Task.isCancelled { return }
            withAnimation(.spring(response: 0.45, dampingFraction: 0.82)) { phase = (phase + 1) % 3 }
        }
    }
}
