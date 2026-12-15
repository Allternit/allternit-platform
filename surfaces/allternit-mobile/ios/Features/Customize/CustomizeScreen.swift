import SwiftUI
import UIKit

/// Customize as the phone opens it from the drawer (allternit-ai
/// src/views/customize/CustomizeView.tsx, `initialSection="skills"`): a
/// plain ☰ bar with search and Filter icons (G1: the shared top search field
/// and `PhoneFilterMenu` with Category and Sort), the serif title and its
/// line, the Skills · Connectors · Plugins · More tabs, Yours |
/// Discover, then either the installed rows (with switches) or the Discover
/// landing (featured item, "For you", "More …"). The section's add action
/// is the dark "+ …" pill bottom-right.
///
/// Data: skills and plugins on the user's computer (CapabilitiesClient),
/// connectors from `/api/v1/connectors` (ConnectorsClient), drawn with the
/// connector directory MCP Apps uses. More opens the native MCP servers and
/// Webhooks screens. Glyphs and logos are Desktop's own artwork.
struct CustomizeScreen: View {
    @Binding var isSidebarOpen: Bool

    @ObservedObject private var auth = AuthManager.shared
    @State private var section: CustomizeSection = .skills
    /// The Catalog tab on show (web CatalogView `scope`). Connectors, Skills
    /// and Plugins read `section`'s data; the rest have their own bodies.
    @State private var tab: CatalogTab = .all
    /// Commands and CLI tools found on the computer.
    @State private var computerEntries: [CatalogTab: [ComputerCatalogEntry]] = [:]
    @State private var computerLoading: Set<CatalogTab> = []
    @State private var computerFailures: [CatalogTab: SettingsLoadFailure] = [:]
    @State private var scope: Scope? = nil
    @State private var query = ""
    @State private var searching = false
    @State private var filterOpen = false
    /// View button: List or Grid for the installed items (stored per view).
    @AppStorage("allternit-overview-layout:phone:catalog") private var layoutRaw = OverviewLayout.list.rawValue
    /// A first-visit intro is up: the floating pill and Filter step aside.
    @State private var introShowing = false
    @State private var barHidden = false
    @State private var category: String? = nil
    @State private var sort: Sort = .recommended
    @State private var items: [CustomizeSection: [CustomizeItem]] = [:]
    @State private var loading: Set<CustomizeSection> = []
    @State private var failures: [CustomizeSection: SettingsLoadFailure] = [:]
    @State private var pending: Set<String> = []
    @State private var actionError: String? = nil
    @State private var path = NavigationPath()
    @State private var isAddingSource = false
    @EnvironmentObject private var modeStore: AppModeStore
    @State private var detail: InstalledCapability? = nil
    @State private var isCreatingSkill = false
    @State private var isConnectorsPresented = false
    /// Skill directory ids installed on the computer (id → folder name).
    @State private var installedCatalog: [String: String] = [:]
    @State private var showAll = false
    /// A built-in plugin's page (web ItemDetail).
    @State private var featureDetail: CustomizeItem? = nil
    @StateObject private var connect = DirectoryConnectModel()
    @Environment(\.isViewPreview) private var isViewPreview
    /// A connector's page.
    @State private var connectorDetail: DirectoryEntry? = nil
    /// A curated collection opened from the connectors hero.
    @State private var collection: String? = nil
    @Namespace private var tabNS
    /// The tab row is pinned under the docked title right now (A).
    @State private var tabsPinned = false
    /// A tab was picked while pinned: the page keeps room to stay pinned.
    @State private var pinnedPick = false
    /// Bumped to scroll back to the tab row's rest spot.
    @State private var pinJump = 0
    /// Connectors: All · Sign in · Runs on your computer (F).
    @State private var connectorChip: ConnectorChip = .all
    @State private var localServers: [McpServer]? = nil
    @State private var localFailure: SettingsLoadFailure? = nil
    private static let tabsAnchor = "catalog-tabs"
    private static let bottomAnchor = "catalog-bottom"
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    enum CustomizeSection: String, CaseIterable {
        case skills, connectors, plugins

        var label: String {
            switch self {
            case .skills: return "Skills"
            case .connectors: return "Connectors"
            case .plugins: return "Plugins"
            }
        }

        /// SECTIONS: BookOpen / PlugsConnected / PuzzlePiece.
        var icon: String {
            switch self {
            case .skills: return "book-open"
            case .connectors: return "plugs-connected"
            case .plugins: return "puzzle-piece"
            }
        }

        var singular: String { String(label.lowercased().dropLast()) }
    }

    /// Pages a Catalog tab opens full screen: MCP Apps and MCP servers (the
    /// MCP tab's two sections) and Webhooks.
    enum MoreSection: String, CaseIterable, Hashable {
        case mcpApps, mcps, webhooks

        var label: String {
            switch self {
            case .mcpApps: return "MCP Apps"
            case .mcps: return "MCP servers"
            case .webhooks: return "Webhooks"
            }
        }
        var icon: String { self == .webhooks ? "ph-webhooks-logo" : "ph-cpu" }
    }

    /// The "Build for the Allternit directory" pages (web Sources, Publish).
    enum DirectoryPage: Hashable { case sources, publish }

    enum Scope: Hashable { case yours, discover }
    enum Sort { case recommended, name }

    private var all: [CustomizeItem] { items[section] ?? [] }
    private var enabled: [CustomizeItem] { all.filter(\.enabled) }

    /// Discover = local items that are off, plus (Skills) the skill directory
    /// entries not on the computer yet (the web's useDiscoverExtras).
    private var discoverable: [CustomizeItem] {
        let local = all.filter { !$0.enabled }
        guard section == .skills else { return local }
        let localIds = Set(all.map(\.id))
        let extras = SkillCatalog.entries
            .filter { !localIds.contains($0.id) && installedCatalog[$0.id] == nil }
            .map(CustomizeItem.init(catalog:))
        return local + extras
    }

    /// Claude opens on what you have; with nothing on yet, Discover is the page.
    private var effectiveScope: Scope { scope ?? (enabled.isEmpty ? .discover : .yours) }

    private var pool: [CustomizeItem] { effectiveScope == .yours ? enabled : discoverable }

    private var categories: [String] {
        Array(Set(pool.compactMap(\.category))).sorted()
    }

    private var filtered: [CustomizeItem] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        var list = pool.filter { item in
            (category == nil || item.category == category)
                && (q.isEmpty || "\(item.name) \(item.description)".lowercased().contains(q))
        }
        if sort == .name { list.sort { $0.name.localizedCompare($1.name) == .orderedAscending } }
        return list
    }

    var body: some View {
        NavigationStack(path: $path) {
            ZStack(alignment: .bottom) {
                PolishedTabPage(
                    title: "Catalog",
                    description: "Skills, connectors, and plugins that shape what the agent can do.",
                    introKey: .customize,
                    hero: { CustomizeIntroHero() }
                ) {
                    if !signedIn {
                        FriendlyStateView(style: .empty, icon: "person.crop.circle", title: "Sign in to customize",
                                          message: "Skills, connectors and plugins belong to your account.",
                                          actionTitle: "Sign in", action: { auth.isPresentingAuth = true })
                    } else {
                        // The tab row pins under the docked title (A); picking
                        // a tab while pinned shows it from its start, still pinned.
                        ScrollViewReader { proxy in
                        LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                            Color.clear.frame(height: 0).id(Self.tabsAnchor).pinnedRowRest()
                            Section {
                            VStack(alignment: .leading, spacing: 0) {
                            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
                            if let note = connect.note {
                                HStack(spacing: 12) {
                                    Text(note)
                                        .font(.system(size: 13))
                                        .foregroundColor(Color("TextPrimary"))
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Button("Dismiss") { connect.note = nil }
                                        .font(.system(size: 13))
                                        .foregroundColor(Color("TextSecondary"))
                                        .underline()
                                }
                                .padding(.vertical, 8)
                            }
                            landing.padding(.top, 20)
                            }
                            .frame(minHeight: pinnedPick ? PinnedRow.pickedMinHeight : 0, alignment: .top)
                            .overlay(alignment: .bottom) { Color.clear.frame(height: 1).id(Self.bottomAnchor) }
                            } header: {
                                header
                                    .background(Color("BgPrimary").padding(.horizontal, -14))
                                    .pinnedRowHeader()
                            }
                        }
                        .onPinnedRowChange($tabsPinned)
                        .onChange(of: pinJump) { _, _ in
                            proxy.scrollTo(Self.tabsAnchor, anchor: PinnedRow.jumpAnchor)
                        }
                        #if DEBUG
                        // `-customize-pin-demo` (DEBUG only): scroll down so the
                        // tab row pins, then pick the next tab, for screenshots.
                        .task {
                            guard launchArgumentEnabled("customize-pin-demo") else { return }
                            try? await Task.sleep(for: .seconds(6))
                            withAnimation { proxy.scrollTo(Self.bottomAnchor, anchor: .bottom) }
                            try? await Task.sleep(for: .seconds(6))
                            selectTab(.plugins)
                        }
                        #endif
                        }
                    }
                }
                .scrollDismissesKeyboard(.interactively)
                .refreshable { await load(section, force: true) }
                .tracksScrollForHide($barHidden)
                .phoneTopSearch(active: $searching, query: $query, placeholder: tab == .all ? "Search the Catalog" : "Search \(tab.label.lowercased())")
                // The docked title sits between ☰ and the three-icon capsule.
                .phoneToolbarDock(icons: 3)
                if signedIn, let addTitle {
                    PhoneNewPill(title: addTitle, hidden: barHidden) { addTapped() }
                        .opacity(introShowing ? 0 : 1)
                        .allowsHitTesting(!introShowing)
                }
            }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    PhoneMenuButton(round: true, onOpen: { openLibraryDrawer($isSidebarOpen) })
                }
                if signedIn {
                    ToolbarItem(placement: .topBarTrailing) {
                        // Search, Filter (its menu is the overlay below), then View.
                        HStack(spacing: 8) {
                            Button {
                                Haptics.light()
                                filterOpen = false
                                searching = true
                            } label: {
                                Image(systemName: "magnifyingglass")
                                    .font(.system(size: 17))
                                    .foregroundColor(Color("TextPrimary"))
                                    .frame(width: 44, height: 44)
                                    .contentShape(Circle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Search \(section.label.lowercased())")
                            PhoneFilterSlotButton(open: $filterOpen, activeIcon: category == nil ? nil : "tag",
                                                  dot: sort != .recommended,
                                                  accessibilityLabelText: "Filter \(section.label.lowercased())")
                            PhoneViewButton(raw: $layoutRaw, fallback: .list, options: [.list, .grid, .deck])
                                .frame(width: 44, height: 44)
                        }
                        .blur(radius: introShowing ? PolishTokens.introScrimBlur : 0)
                        .allowsHitTesting(!introShowing)
                    }
                }
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationDestination(for: DirectoryPage.self) { page in
                switch page {
                case .sources:
                    CustomizeSourcesView()
                case .publish:
                    CustomizePublishView(
                        onStart: {
                            // The web opens the plugin manager on Plugins;
                            // here that is the Plugins tab.
                            path = NavigationPath()
                            select(.plugins)
                        },
                        onPublished: { modeStore.selectBarItem(.artifacts) }
                    )
                }
            }
            .navigationDestination(for: MoreSection.self) { more in
                switch more {
                case .mcpApps: ACIMcpAppsView()
                case .mcps: McpServersSettingsView()
                case .webhooks: WebhooksSettingsView()
                }
            }
            .navigationDestination(isPresented: Binding(get: { detail != nil }, set: { if !$0 { detail = nil } })) {
                if let item = detail {
                    capabilityDetail(item)
                }
            }
        }
        .glassCategoryOverlay()
        .onPreferenceChange(IntroShowingKey.self) { introShowing = $0 }
        .overlay {
            // Only on the Catalog itself: hidden on a pushed page and while searching.
            if signedIn && !introShowing && path.isEmpty && detail == nil && !(searching || !query.isEmpty) {
                PhoneFilterMenu(open: $filterOpen, activeIcon: category == nil ? nil : "tag",
                                dot: sort != .recommended,
                                accessibilityLabelText: "Filter \(section.label.lowercased())", inHeader: true) { filterMenuRows }
            }
        }
        .sheet(isPresented: $isCreatingSkill) {
            CreateSkillSheet { created in
                var list = items[.skills] ?? []
                list.removeAll { $0.id == created.id }
                list.append(CustomizeItem(capability: created))
                items[.skills] = list.sorted { $0.name.localizedCompare($1.name) == .orderedAscending }
            }
        }
        .sheet(isPresented: $isConnectorsPresented, onDismiss: { Task { await load(.connectors, force: true) } }) {
            ConnectorsListView()
        }
        .sheet(isPresented: $isAddingSource) {
            AddSourceSheet()
        }
        .sheet(item: $featureDetail) { item in
            FeaturePluginDetailView(item: item, enabled: Binding(
                get: { items[.plugins]?.first { $0.id == item.id }?.enabled ?? item.enabled },
                set: { value in Task { await setEnabled(item, value) } }
            ))
            .presentationDetents([.medium, .large])
        }
        .modifier(DirectoryFlow(selected: $connectorDetail, model: connect))
        .task(id: section) { await load(section, force: false) }
        .task(id: tab) {
            switch tab {
            case .all:
                await load(.connectors, force: false)
                await load(.skills, force: false)
                await load(.plugins, force: false)
            case .commands, .cliTools:
                await loadComputer(tab, force: false)
            default:
                break
            }
        }
        // ACI's MCP Apps entry (and any other link) lands on a Catalog tab.
        // An ACI home live preview never takes the pending tab (the real screen does).
        .onAppear { if !isViewPreview { takeTabRequest() } }
        .onReceive(NotificationCenter.default.publisher(for: CatalogTabRequest.notification)) { _ in
            if !isViewPreview { takeTabRequest() }
        }
        .task { connect.onChanged = { await load(.connectors, force: true) } }
        #if DEBUG
        // `-customize-section <skills|connectors|plugins>` (DEBUG only): land on a section.
        .onAppear {
            if let raw = UserDefaults.standard.string(forKey: "customize-section"), let pick = CustomizeSection(rawValue: raw) {
                section = pick
            }
            if launchArgumentEnabled("customize-discover") { scope = .discover }
            // `-customize-tab <all|connectors|mcp|commands|cliTools|webhooks|…>` (DEBUG only).
            if let raw = UserDefaults.standard.string(forKey: "customize-tab"), let pick = CatalogTab(rawValue: raw) {
                selectTab(pick)
            }
            // `-customize-chip <All|Sign in|Runs on your computer>` (DEBUG only).
            if let raw = UserDefaults.standard.string(forKey: "customize-chip"), let pick = ConnectorChip(rawValue: raw) {
                connectorChip = pick
            }
        }
        #endif
    }

    private func capabilityDetail(_ item: InstalledCapability) -> some View {
        CapabilityDetailView(item: item, onChanged: { updated in
            var list = items[section] ?? []
            if let updated {
                if let index = list.firstIndex(where: { $0.id == updated.id }) {
                    list[index] = CustomizeItem(capability: updated)
                }
            } else {
                list.removeAll { $0.id == item.id }
            }
            items[section] = list
        })
    }

    // MARK: - Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            GlassCategoryPicker(title: "Catalog categories", categories: CatalogTab.allCases.map {
                GlassCategory(id: $0.rawValue, label: $0.label, symbol: $0.pickerSymbol)
            }, selection: Binding(get: { tab.rawValue }, set: {
                if let next = CatalogTab(rawValue: $0) { selectTab(next) }
            }))
            .padding(.vertical, 6)
            if tab.section != nil {
                scopeToggle.padding(.bottom, 8)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var signedIn: Bool { auth.isSignedIn || auth.isSkippingAuth }

    @ViewBuilder
    private var filterMenuRows: some View {
        PhoneFilterGroupTitle(title: "Category")
        PhoneFilterRow(title: "All categories", icon: "square.grid.2x2", selected: category == nil) { category = nil }
        ForEach(categories, id: \.self) { c in
            PhoneFilterRow(title: c.capitalized, icon: "tag", selected: category == c) { category = c }
        }
        PhoneFilterGroupTitle(title: "Sort")
        PhoneFilterRow(title: "Recommended", selected: sort == .recommended) { sort = .recommended }
        PhoneFilterRow(title: "Name", selected: sort == .name) { sort = .name }
    }

    /// ADD_ACTIONS, the ones iOS can do: one per section, on the New pill.
    /// Tabs whose adds happen on the computer have none.
    private var addTitle: String? {
        guard tab.section != nil else { return nil }
        switch section {
        case .skills: return "Create skill"
        case .connectors: return "Browse connectors"
        case .plugins: return "Add marketplace"
        }
    }

    private func addTapped() {
        switch section {
        case .skills: isCreatingSkill = true
        case .connectors: isConnectorsPresented = true
        case .plugins: isAddingSource = true
        }
    }

    private func tabButton(_ title: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 14, weight: active ? .medium : .regular))
                .foregroundColor(active ? Color("TextPrimary") : Color("TextSecondary"))
                .padding(.horizontal, 12)
                .padding(.top, 4)
                .padding(.bottom, 10)
                .overlay(alignment: .bottom) {
                    if active {
                        Rectangle()
                            .fill(PolishTokens.ink)
                            .frame(height: 2)
                            .matchedGeometryEffect(id: "customizeTabUnderline", in: tabNS)
                    }
                }
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(active ? [.isButton, .isSelected] : .isButton)
    }

    private var scopeToggle: some View {
        SlidingSegmented(
            items: [.init(id: Scope.yours, title: "Yours"), .init(id: Scope.discover, title: "Discover")],
            selection: Binding(
                get: { effectiveScope },
                set: { scope = $0; showAll = false; collection = nil; keepPinned() }
            )
        )
    }

    /// A Catalog tab: Connectors, Skills and Plugins also pick their data.
    private func selectTab(_ next: CatalogTab) {
        guard next != tab else { return }
        Haptics.selection()
        withAnimation(reduceMotion ? nil : PolishTokens.base) { tab = next }
        if let s = next.section { select(s) }
        keepPinned()
        scope = nil
        showAll = false
        collection = nil
        query = ""
        category = nil
    }

    /// Picked while pinned: jump to the new tab's start, row still pinned.
    private func keepPinned() {
        pinnedPick = tabsPinned
        guard tabsPinned else { return }
        // After the new tab's first layout (its room included), or the
        // scroll lands before the page is tall enough to keep the row pinned.
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(120))
            pinJump += 1
        }
    }

    private func select(_ next: CustomizeSection) {
        if tab.section != next { tab = CatalogTab(section: next) }
        guard next != section else { return }
        Haptics.selection()
        withAnimation(reduceMotion ? nil : PolishTokens.base) { section = next }
        scope = nil
        showAll = false
        collection = nil
        query = ""
        category = nil
    }

    // MARK: - Landing

    private var layout: OverviewLayout { OverviewLayout(stored: layoutRaw) ?? .list }

    /// The hero shows on a tab's landing, not over results or a sub-page.
    private var showsHero: Bool {
        tab.hero != nil && query.trimmingCharacters(in: .whitespaces).isEmpty && category == nil && !showAll && collection == nil
    }

    @ViewBuilder
    private var landing: some View {
        if showsHero, let hero = tab.hero {
            CatalogVideoHero(suffix: hero.suffix, title: hero.title, line: hero.line)
                .padding(.bottom, 28)
        }
        switch tab {
        case .connectors:
            connectorChips.padding(.bottom, 16)
            if connectorChip == .local {
                localServersList(limit: nil)
            } else {
                sectionLanding
                if connectorChip == .all, !(localServers ?? []).isEmpty {
                    localServersList(limit: 3).padding(.top, 28)
                }
            }
        case .skills, .plugins:
            sectionLanding
        case .all:
            if query.isEmpty {
                DisclosureGroup("Browse categories") {
                    ForEach(catalogBrowse.indices, id: \.self) { i in
                        DisclosureGroup(catalogBrowse[i].name) {
                            ForEach(catalogBrowse[i].entries.indices, id: \.self) { j in
                                let entry = catalogBrowse[i].entries[j]
                                Button {
                                    query = entry.term
                                    searching = true
                                } label: {
                                    Text(entry.label)
                                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.vertical, 8)
                    }
                }
                .tint(Color("TextPrimary"))
                .padding(.bottom, 16)
            }
            allLanding
        case .mcp:
            doors([
                Door(title: "MCP Apps", detail: "Servers that bring an app with its own screen.", icon: "cpu") { path.append(MoreSection.mcpApps) },
                Door(title: "MCP servers", detail: "Tools-only servers now live in Connectors › Runs on your computer.", icon: "cpu") {
                    selectTab(.connectors)
                    connectorChip = .local
                },
            ])
        case .commands, .cliTools:
            computerList(tab)
        case .webhooks:
            doors([
                Door(title: "Your webhooks", detail: "Private addresses that start a bot when an app fires them.", icon: "webhooks-logo") { path.append(MoreSection.webhooks) },
            ])
        case .sources:
            doors([
                Door(title: "Sources", detail: "Where your skills and plugins come from.", icon: "globe") { path.append(DirectoryPage.sources) },
            ])
        case .publish:
            doors([
                Door(title: "Publish", detail: "Package, check and submit what you built for the directory.", icon: "puzzle-piece") { path.append(DirectoryPage.publish) },
            ])
        }
    }

    /// All: a few of each kind, each with Show all to its own tab.
    @ViewBuilder
    private var allLanding: some View {
        let kinds: [CustomizeSection] = [.connectors, .skills, .plugins]
        if kinds.allSatisfy({ items[$0] == nil }) && !loading.isEmpty {
            PolishCardSkeletons(count: 4)
        }
        let connected = (items[.connectors] ?? []).filter { $0.connector?.isConnected == true }
        if !connected.isEmpty && query.isEmpty {
            landingSection("Your connections", onShowAll: { selectTab(.connectors); scope = .yours }) {
                itemCollection(Array(connected.prefix(4)), in: .connectors)
            }
        }
        ForEach(kinds, id: \.self) { kind in
            let pool = items[kind] ?? []
            let q = query.trimmingCharacters(in: .whitespaces).lowercased()
            let shown = pool.filter {
                (!q.isEmpty || kind != .connectors || $0.connector?.isConnected != true) &&
                (q.isEmpty || "\($0.name) \($0.description)".lowercased().contains(q))
            }
            if !shown.isEmpty {
                landingSection(kind.label, onShowAll: { selectTab(CatalogTab(section: kind)) }) {
                    itemCollection(Array(shown.sorted { $0.enabled && !$1.enabled }.prefix(4)), in: kind)
                }
            }
        }
        CatalogDiscoverySections(query: query).padding(.top, 28)
    }

    // MARK: - Hero spotlight (E)

    /// The featured items for a tab, from the catalogs already on the phone.
    private func spots(for which: CatalogTab) -> [CatalogSpot] {
        switch which {
        case .connectors:
            return (items[.connectors] ?? []).sorted { $0.enabled && !$1.enabled }.prefix(6).map { item in
                let logo = CatalogSpot.Icon.app(id: item.id, name: item.name, url: item.connector.map { DirectoryEntry(connector: $0).site } ?? nil)
                return CatalogSpot(id: "c-\(item.id)", kind: "Connector", name: item.name,
                                   line: item.description.isEmpty ? "Gizzi can read and act in it for you." : item.description,
                                   icon: logo, scene: .connector(logo: logo), action: { open(item) })
            }
        case .mcp:
            let picks = ["canva", "asana", "box", "calendly", "clickup", "airtable"]
            return picks.compactMap { id in McpOfficialServers.servers.first { $0.id == id } }.map { server in
                let logo = CatalogSpot.Icon.app(id: server.id, name: server.name, url: server.url)
                return CatalogSpot(id: "m-\(server.id)", kind: "MCP server", name: server.name,
                                   line: "\(server.category). Opens in the chat once you add it.",
                                   icon: logo, scene: .mcpApp(logo: logo, category: server.category),
                                   action: { path.append(MoreSection.mcpApps) })
            }
        case .skills:
            return SkillCatalog.entries.prefix(6).map { entry in
                CatalogSpot(id: "s-\(entry.id)", kind: "Skill", name: entry.name, line: entry.description,
                            icon: .text("MD"), scene: .skill(slug: entry.id, description: entry.description),
                            action: { open(CustomizeItem(catalog: entry)) })
            }
        case .plugins:
            let kinds: [String: ArtifactStudioKind] = ["allternit-office-word": .docs, "allternit-office-excel": .sheets,
                                                       "allternit-office-powerpoint": .slides]
            return FeaturePlugins.all.filter { FeaturePluginMark.has($0.id) }.map { plugin in
                let item = items[.plugins]?.first { $0.id == plugin.id }
                return CatalogSpot(id: "p-\(plugin.id)", kind: "Plugin", name: plugin.name, line: plugin.description,
                                   icon: .plugin(plugin.id), scene: kinds[plugin.id].map { .office($0) } ?? .chrome,
                                   action: item.map { found -> () -> Void in { open(found) } })
            }
        case .commands:
            let mine = (computerEntries[.commands] ?? []).map { ($0.name.trimmingCharacters(in: CharacterSet(charactersIn: "/")), $0.description) }
            var list = OfficialCommands.all.map { c in
                CatalogSpot(id: "o-\(c.trigger)", kind: "Command", name: "/\(c.trigger)", line: c.description,
                            icon: .text("/"), scene: .cover(file: c.cover, word: c.word, kind: "Command"))
            }
            if let first = mine.first {
                list.append(CatalogSpot(id: "y-\(first.0)", kind: "Your command", name: "/\(first.0)", line: first.1,
                                        icon: .text("/"), scene: .slash(triggers: mine, picked: first.0)))
            }
            return list
        case .cliTools:
            return (computerEntries[.cliTools] ?? []).prefix(6).map { entry in
                CatalogSpot(id: "t-\(entry.id)", kind: "CLI tool", name: entry.name, line: entry.description,
                            icon: .ph("terminal"), scene: .cli(name: entry.name))
            }
        case .all:
            return [CatalogTab.connectors, .mcp, .skills, .plugins, .commands].compactMap { spots(for: $0).first }
        case .webhooks, .sources, .publish:
            return []
        }
    }

    /// The scene a tab shows before it has a featured item.
    private func fallbackScene(for which: CatalogTab) -> CatalogSpot.Scene? {
        switch which {
        case .webhooks: return .webhook
        case .connectors, .all: return .connector(logo: .ph("plugs-connected"))
        case .cliTools: return .cli(name: nil)
        case .commands: return .slash(triggers: OfficialCommands.all.map { ($0.trigger, $0.description) }, picked: "review")
        default: return nil
        }
    }

    // MARK: - Connectors chips (F)

    /// All · Sign in · Runs on your computer. Sign in is the connectors you
    /// sign in to; Runs on your computer is the tools-only MCP servers (the
    /// list that was More › MCP servers, which still opens their full page).
    enum ConnectorChip: String, CaseIterable, Hashable {
        case all = "All", signIn = "Sign in", local = "Runs on your computer"
    }

    private var connectorChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(ConnectorChip.allCases, id: \.self) { chip in
                    let on = chip == connectorChip
                    Button {
                        Haptics.selection()
                        connectorChip = chip
                    } label: {
                        Text(chip.rawValue)
                            .font(.system(size: 13, weight: on ? .medium : .regular))
                            .foregroundColor(on ? Color("TextPrimary") : Color("TextSecondary"))
                            .padding(.horizontal, 12)
                            .frame(minHeight: 30)
                            .background(Capsule().fill(on ? Color("BgPanel") : .clear))
                            .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: on ? 0 : 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
                }
            }
        }
        .task(id: tab) {
            guard tab == .connectors, localServers == nil else { return }
            await loadLocalServers()
        }
    }

    private func loadLocalServers() async {
        localFailure = nil
        do {
            localServers = try await McpServersClient.shared.scan()
        } catch is CancellationError {
        } catch {
            localServers = []
            localFailure = SettingsLoadFailure.from(error)
        }
    }

    /// The tools-only MCP servers on the computer; tapping one (or Manage)
    /// opens the full MCP servers page with its switches and Add.
    @ViewBuilder
    private func localServersList(limit: Int?) -> some View {
        let all = localServers ?? []
        let shown = limit.map { Array(all.prefix($0)) } ?? all
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Runs on your computer")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                Spacer()
                Button(limit != nil && all.count > (limit ?? 0) ? "Show all" : "Manage") {
                    if limit != nil && all.count > (limit ?? 0) { connectorChip = .local } else { path.append(MoreSection.mcps) }
                }
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
            }
            Text("MCP servers that give Gizzi new tools, like docs search, repos or a browser. They run on your computer, so there is no sign-in.")
                .font(.system(size: 12.5))
                .foregroundColor(Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            if localServers == nil {
                PolishCardSkeletons(count: 2)
            } else if let failure = localFailure, all.isEmpty {
                SettingsFailureView(failure: failure, subject: "your MCP servers") {
                    Task { await loadLocalServers() }
                }
            } else if all.isEmpty {
                Text("No MCP servers on this computer yet. Add one from Manage.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 28)
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { index, server in
                        if index > 0 { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                        Button { path.append(MoreSection.mcps) } label: {
                            HStack(spacing: 12) {
                                PhIcon("cpu", size: 16)
                                    .foregroundColor(Color("TextSecondary"))
                                    .frame(width: 36, height: 36)
                                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(server.name)
                                        .font(.system(size: 14))
                                        .foregroundColor(Color("TextPrimary"))
                                        .lineLimit(1)
                                    Text(server.userDescription ?? server.url ?? server.command ?? "Local server")
                                        .font(.system(size: 12))
                                        .foregroundColor(Color("TextTertiary"))
                                        .lineLimit(1)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundColor(Color("TextTertiary"))
                            }
                            .padding(.vertical, 10)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint("Opens your MCP servers")
                    }
                }
            }
        }
    }

    /// A row that opens a full page (MCP Apps, MCP servers, Webhooks, Sources, Publish).
    private struct Door: Identifiable {
        let title: String
        let detail: String
        let icon: String
        let action: () -> Void
        var id: String { title }
    }

    private func doors(_ list: [Door]) -> some View {
        VStack(spacing: 10) {
            ForEach(list) { door in
                Button(action: door.action) {
                    HStack(spacing: 12) {
                        PhIcon(door.icon, size: 17)
                            .foregroundColor(Color("TextSecondary"))
                            .frame(width: 36, height: 36)
                            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        VStack(alignment: .leading, spacing: 2) {
                            Text(door.title)
                                .font(.system(size: 14, weight: .medium))
                                .foregroundColor(Color("TextPrimary"))
                            Text(door.detail)
                                .font(.system(size: 12.5))
                                .foregroundColor(Color("TextSecondary"))
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundColor(Color("TextTertiary"))
                    }
                    .padding(12)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    /// Commands or CLI tools on the computer, in the page's layout.
    @ViewBuilder
    private func computerList(_ which: CatalogTab) -> some View {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let all = computerEntries[which] ?? []
        let shown = all.filter { q.isEmpty || "\($0.name) \($0.description)".lowercased().contains(q) }
        let noun = which == .commands ? "commands" : "CLI tools"
        if computerLoading.contains(which) && all.isEmpty {
            PolishCardSkeletons(count: 4)
        } else if let failure = computerFailures[which], all.isEmpty {
            SettingsFailureView(failure: failure, subject: "your \(noun)") {
                Task { await loadComputer(which, force: true) }
            }
        } else if shown.isEmpty {
            Text(!q.isEmpty ? "No \(noun) match \"\(query)\"."
                 : which == .commands ? "No slash commands on this computer yet. Add one in Allternit Desktop, then type / in any chat."
                 : "No CLI tools added yet. Add one in Allternit Desktop to pick it as a brain.")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, 24)
                .padding(.vertical, 40)
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
        } else {
            VStack(alignment: .leading, spacing: 8) {
                Text(which == .commands ? "Your commands" : "Your CLI tools")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                let icon = "terminal"
                switch layout {
                case .list:
                    VStack(spacing: 0) {
                        ForEach(Array(shown.enumerated()), id: \.element.id) { index, entry in
                            if index > 0 { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                            HStack(spacing: 12) {
                                PhIcon(icon, size: 16)
                                    .foregroundColor(Color("TextSecondary"))
                                    .frame(width: 36, height: 36)
                                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(entry.name).font(.system(size: 14)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                                    Text("from \(entry.author) · \(entry.description)")
                                        .font(.system(size: 12)).foregroundColor(Color("TextTertiary")).lineLimit(2)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.vertical, 12)
                        }
                    }
                case .grid, .deck:
                    let cards = ForEach(shown) { entry in
                        PolishCard(name: entry.name, description: entry.description, footer: "by \(entry.author)",
                                   tileHeight: layout == .deck ? 150 : 88, radius: layout == .deck ? 20 : 18, onOpen: {},
                                   logo: { PhIcon(icon, size: layout == .deck ? 56 : 36).foregroundColor(Color("TextSecondary")) },
                                   action: { EmptyView() })
                    }
                    if layout == .grid {
                        PolishCardGrid { cards }
                    } else {
                        LazyVStack(spacing: 12) { cards }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var sectionLanding: some View {
        if let actionError {
            Text(actionError)
                .font(.system(size: 13))
                .foregroundColor(Theme.statusError)
                .padding(.bottom, 12)
        }
        if section == .skills, effectiveScope == .yours {
            ServerSkillsSection()
        }
        if loading.contains(section) && all.isEmpty {
            PolishCardSkeletons(count: 6)
        } else if let failure = failures[section], all.isEmpty, effectiveScope == .yours || discoverable.isEmpty {
            SettingsFailureView(failure: failure, subject: "your \(section.label.lowercased())") {
                Task { await load(section, force: true) }
            }
        } else if section == .connectors && effectiveScope == .discover && collection != nil {
            collectionPage
        } else if section == .connectors && effectiveScope == .discover && query.isEmpty && category == nil && !showAll {
            connectorsLanding
        } else if filtered.isEmpty {
            emptyState
        } else if effectiveScope == .yours && layout != .list {
            VStack(alignment: .leading, spacing: 8) {
                Text(section == .connectors ? "Connected" : "Installed")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                cardGrid(filtered)
            }
        } else if effectiveScope == .yours {
            VStack(alignment: .leading, spacing: 0) {
                Text(section == .connectors ? "Connected" : "Installed")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.bottom, 4)
                ForEach(Array(filtered.enumerated()), id: \.element.id) { index, item in
                    if index > 0 { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                    if section == .connectors, item.connector != nil {
                        connectedRow(item)
                    } else {
                        installedRow(item)
                    }
                }
            }
        } else if section == .connectors {
            VStack(alignment: .leading, spacing: 12) {
                if showAll || category != nil {
                    DirectoryBackLink(label: "Catalog") { showAll = false; category = nil }
                }
                if layout == .grid {
                    DirectoryGrid(list: Array(AppDirectory.ranked(entries(filtered)).prefix(120)), busy: connect.busy,
                                  onOpen: { connectorDetail = $0 }, onAdd: { entry in Task { await connect.connect(entry) } })
                } else {
                    cardGrid(Array(filtered.prefix(120)))
                }
            }
        } else if query.isEmpty && category == nil && !showAll {
            discoverLanding(filtered)
        } else {
            cardGrid(filtered)
        }
    }

    // MARK: - Connectors

    private func entries(_ list: [CustomizeItem]) -> [DirectoryEntry] {
        list.compactMap { $0.connector.map(DirectoryEntry.init(connector:)) }
    }

    /// ConnectorsLanding, the directory MCP Apps › Discover shows too.
    private var connectorsLanding: some View {
        let pool = entries(all)
        return DirectoryLanding(
            list: pool.filter { !$0.connected }, pool: pool, total: pool.count, noun: "connectors", busy: connect.busy,
            onOpen: { connectorDetail = $0 },
            onAdd: { entry in Task { await connect.connect(entry) } },
            onCategory: { category = $0 },
            onShowAll: { showAll = true },
            onCollection: { collection = $0 }
        )
    }

    /// ConnectorListPage for a curated collection.
    private var collectionPage: some View {
        let picked = AppDirectory.collections.first { $0.id == collection }
        let byKey = Dictionary(entries(all).filter { !$0.connected }.map { (AppDirectory.rankKey($0.id), $0) },
                               uniquingKeysWith: { first, _ in first })
        return VStack(alignment: .leading, spacing: 12) {
            DirectoryBackLink(label: "Catalog") { collection = nil }
            Text(picked?.title ?? "Connectors")
                .font(.system(size: 24, weight: .medium, design: .serif))
                .foregroundColor(Color("TextPrimary"))
            DirectoryGrid(list: (picked?.ids ?? []).compactMap { byKey[$0] }, busy: connect.busy,
                          onOpen: { connectorDetail = $0 }, onAdd: { entry in Task { await connect.connect(entry) } })
        }
    }

    /// ConnectedRow: the real logo, name, "Connected as …", ⋯.
    private func connectedRow(_ item: CustomizeItem) -> some View {
        let entry = item.connector.map(DirectoryEntry.init(connector:))
        return HStack(spacing: 12) {
            AppLogoView(id: item.id, name: item.name, url: entry?.site, size: 36)
            Button { if let entry { connectorDetail = entry } } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name)
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(entry?.account.map { "Connected as \($0)" } ?? item.description)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            ConnectionHardware(state: .connected, compact: true)
            Menu {
                Button { UIPasteboard.general.string = item.id } label: { Label("Copy ID", image: "ph-copy") }
                Button { Task { await setEnabled(item, false) } } label: { Label("Disconnect", image: "ph-prohibit") }
            } label: {
                PhIcon("dots-three-vertical", size: 17)
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("More actions for \(item.name)")
        }
        .padding(.vertical, 12)
    }

    private var emptyState: some View {
        let label = section.label.lowercased()
        let q = query.trimmingCharacters(in: .whitespaces)
        return VStack(spacing: 6) {
            Text(!q.isEmpty
                 ? "No \(label) match \"\(q)\"."
                 : effectiveScope == .yours ? "No \(label) turned on yet." : "Everything available in \(label) is already on.")
            if effectiveScope == .yours && q.isEmpty {
                Button("Discover \(label)") { scope = .discover }
                    .foregroundColor(Color("TextPrimary"))
                    .underline()
            }
        }
        .font(.system(size: 13))
        .foregroundColor(Color("TextSecondary"))
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
        .padding(.vertical, 40)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
        )
    }

    @ViewBuilder
    private func discoverLanding(_ list: [CustomizeItem]) -> some View {
        // Official Allternit items lead the hero (added or not); otherwise the
        // featured item: an Allternit-authored one when there is one, else the first.
        // The tab's light hero sits above (CatalogTabHero); Allternit's own
        // items lead "For you".
        let isOfficial: (CustomizeItem) -> Bool = { $0.author?.localizedCaseInsensitiveContains("allternit") == true }
        let rest = list.filter(isOfficial) + list.filter { !isOfficial($0) }
        if !rest.isEmpty {
            landingSection("For you") { cardGrid(Array(rest.prefix(6)), radius: 20) }
        }
        if rest.count > 6 {
            landingSection("More \(section.label.lowercased())", onShowAll: { showAll = true }) {
                cardGrid(Array(rest.dropFirst(6).prefix(6)))
            }
        }
        let counts = Dictionary(grouping: list.compactMap(\.category), by: { $0 }).mapValues { $0.count }
        let keys = counts.keys.sorted { counts[$0]! != counts[$1]! ? counts[$0]! > counts[$1]! : $0 < $1 }
        if !keys.isEmpty {
            landingSection("Categories") {
                VStack(spacing: 10) {
                    ForEach(keys, id: \.self) { key in
                        Button { category = key } label: {
                            HStack(spacing: 12) {
                                PhIcon(section.icon, size: 17)
                                    .foregroundColor(Color("TextSecondary"))
                                    .frame(width: 36, height: 36)
                                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                                Text(Self.titleCase(key))
                                    .font(.system(size: 13))
                                    .foregroundColor(Color("TextPrimary"))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                Text("\(counts[key] ?? 0)")
                                    .font(.system(size: 12))
                                    .foregroundColor(Color("TextTertiary"))
                            }
                            .padding(12)
                            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
                            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        directoryCard
    }

    /// Discover's last card: Sources and Publish (web CustomizeView).
    private var directoryCard: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Build for the Allternit directory")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                Text("List your connector, skill, or plugin and reach everyone using Allternit.")
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextSecondary"))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            VStack(spacing: 6) {
                Button { path.append(DirectoryPage.sources) } label: {
                    Text("Sources")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextPrimary"))
                        .padding(.horizontal, 12)
                        .frame(height: 32)
                        .background(RoundedRectangle(cornerRadius: 8).fill(Color("BgPanel")))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color("BorderSubtle"), lineWidth: 1))
                }
                Button { path.append(DirectoryPage.publish) } label: {
                    Text("Publish")
                        .font(.system(size: 13))
                        .foregroundColor(Color("BgPrimary"))
                        .padding(.horizontal, 12)
                        .frame(height: 32)
                        .background(RoundedRectangle(cornerRadius: 8).fill(Color("TextPrimary")))
                }
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 16)
        .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        .padding(.top, 32)
    }

    static func titleCase(_ value: String) -> String {
        value.replacingOccurrences(of: "-", with: " ").replacingOccurrences(of: "_", with: " ").capitalized
    }

    private func landingSection<Content: View>(_ title: String, onShowAll: (() -> Void)? = nil, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(title)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                Spacer()
                if let onShowAll {
                    Button(action: onShowAll) {
                        HStack(spacing: 4) {
                            Text("Show all")
                            PhIcon("arrow-right", size: 13)
                        }
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextPrimary"))
                    }
                    .buttonStyle(.plain)
                }
            }
            content()
        }
        .padding(.bottom, 36)
    }

    /// The hero's Add (or Added) and View buttons.
    @ViewBuilder
    private func heroActions(_ item: CustomizeItem, palette: HeroPalette) -> some View {
        let busy = pending.contains(item.id)
        Button(action: { add(item) }) {
            HeroButtonLabel(title: busy ? "Adding…" : item.enabled ? "Added" : "Add",
                            icon: item.enabled ? "check-bold" : "plus-bold", busy: busy, palette: palette)
        }
        .buttonStyle(.plain)
        .disabled(item.enabled || busy)
        if item.capability != nil {
            Button { open(item) } label: {
                HeroButtonLabel(title: "View \(section.singular)", solid: false, palette: palette)
            }
            .buttonStyle(.plain)
        }
    }

    /// Items in the page's layout: List rows, a two-column Grid, or Deck
    /// (whole cards, one per row, scrolling down).
    @ViewBuilder
    private func cardGrid(_ list: [CustomizeItem], radius: CGFloat = 18) -> some View {
        itemCollection(list, in: section, radius: radius)
    }

    @ViewBuilder
    private func itemCollection(_ list: [CustomizeItem], in kind: CustomizeSection, radius: CGFloat = 18) -> some View {
        switch layout {
        case .list:
            VStack(spacing: 0) {
                ForEach(Array(list.enumerated()), id: \.element.id) { index, item in
                    if index > 0 { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                    itemRow(item, kind: kind)
                }
            }
        case .grid:
            PolishCardGrid {
                ForEach(list) { itemCard($0, kind: kind, radius: radius) }
            }
        case .deck:
            LazyVStack(spacing: 12) {
                ForEach(list) { itemCard($0, kind: kind, radius: 20, tileHeight: 150) }
            }
        }
    }

    /// A List row for any item: its mark, name, one line, and Add (or ✓).
    private func itemRow(_ item: CustomizeItem, kind: CustomizeSection) -> some View {
        let isPending = pending.contains(item.id)
        return HStack(spacing: 12) {
            itemLogo(item, kind: kind, size: 36)
            Button { open(item) } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name)
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text(item.description.isEmpty ? "No description." : item.description)
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if item.connector != nil { ConnectionHardware(state: isPending ? .connecting : item.enabled ? .connected : .available, compact: true) }
            CustomizeGlassAddButton(added: item.enabled, pending: isPending,
                                    label: item.enabled ? "\(item.name) added" : isPending ? "Adding \(item.name)" : "Add \(item.name)",
                                    action: { add(item) })
        }
        .padding(.vertical, 10)
    }

    /// A connector's real logo; the kind's glyph for everything else.
    @ViewBuilder
    private func itemLogo(_ item: CustomizeItem, kind: CustomizeSection, size: CGFloat) -> some View {
        if let connector = item.connector {
            AppLogoView(id: item.id, name: item.name, url: DirectoryEntry(connector: connector).site, size: size)
        } else if FeaturePluginMark.has(item.id) {
            FeaturePluginMark(id: item.id, size: size)
        } else {
            PhIcon(kind.icon, size: 16)
                .foregroundColor(Color("TextSecondary"))
                .frame(width: size, height: size)
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
    }

    /// ItemCard (PreviewCard): glyph tile with a round + / ✓, status dot,
    /// name, description, "by author · Category".
    private func itemCard(_ item: CustomizeItem, kind: CustomizeSection? = nil, radius: CGFloat = 18, tileHeight: CGFloat = 88) -> some View {
        let isPending = pending.contains(item.id)
        let meta = [item.author.map { "by \($0)" }, item.category.map(Self.titleCase)].compactMap { $0 }.joined(separator: " · ")
        return PolishCard(
            name: item.name,
            description: item.description.isEmpty ? "No description." : item.description,
            status: isPending ? .attention : item.enabled ? .ok : .idle,
            statusLabel: isPending ? "Adding" : item.enabled ? "Added" : "Not added",
            footer: meta.isEmpty ? nil : meta,
            tileHeight: tileHeight,
            radius: radius,
            onOpen: { open(item) },
            logo: {
                if let connector = item.connector {
                    AppLogoView(id: item.id, name: item.name, url: DirectoryEntry(connector: connector).site, size: tileHeight > 100 ? 56 : 36)
                } else if FeaturePluginMark.has(item.id) {
                    FeaturePluginMark(id: item.id, size: tileHeight > 100 ? 56 : 40)
                } else {
                    PhIcon((kind ?? section).icon, size: tileHeight > 100 ? 56 : 36).foregroundColor(Color("TextSecondary"))
                }
            },
            action: {
                CustomizeGlassAddButton(added: item.enabled, pending: isPending,
                                    label: item.enabled ? "\(item.name) added" : isPending ? "Adding \(item.name)" : "Add \(item.name)",
                                    action: { add(item) })
            },
            extras: { EmptyView() },
            controls: {
                if item.connector != nil { ConnectionHardware(state: isPending ? .connecting : item.enabled ? .connected : .available).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 10) }
            }
        )
    }

    /// InstalledRow: glyph, name, "from author · description", ⋯, switch.
    private func installedRow(_ item: CustomizeItem) -> some View {
        HStack(spacing: 12) {
            if FeaturePluginMark.has(item.id) {
                FeaturePluginMark(id: item.id, size: 36)
            } else {
                PhIcon(section.icon, size: 16)
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 36, height: 36)
                    .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
            }
            Button(action: { open(item) }) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(item.name)
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text([item.author.map { "from \($0)" }, item.description.isEmpty ? nil : item.description]
                        .compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            Menu {
                if item.capability != nil {
                    Button { open(item) } label: { Label("Edit in manager", image: "ph-arrow-square-out") }
                }
                Button { UIPasteboard.general.string = item.id } label: { Label("Copy ID", image: "ph-copy") }
                Button { Task { await setEnabled(item, false) } } label: { Label("Turn off", image: "ph-prohibit") }
            } label: {
                PhIcon("dots-three-vertical", size: 17)
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("More actions for \(item.name)")
            Toggle("", isOn: Binding(get: { item.enabled }, set: { value in Task { await setEnabled(item, value) } }))
                .labelsHidden()
                .tint(Color(hex: "#3B82F6"))
                .disabled(pending.contains(item.id))
                .accessibilityLabel(item.enabled ? "Turn off \(item.name)" : "Turn on \(item.name)")
        }
        .padding(.vertical, 12)
    }

    // MARK: - Actions

    private func open(_ item: CustomizeItem) {
        if item.feature != nil {
            featureDetail = item
        } else if let capability = item.capability {
            detail = capability
        } else if item.catalog != nil {
            add(item)
        } else if let connector = item.connector {
            connectorDetail = DirectoryEntry(connector: connector)
        } else {
            isConnectorsPresented = true
        }
    }

    private func add(_ item: CustomizeItem) {
        if item.catalog != nil {
            Task { await installCatalog(item) }
        } else if let connector = item.connector {
            Task { await connect.connect(DirectoryEntry(connector: connector)) }
        } else {
            Task { await setEnabled(item, true) }
        }
    }

    @MainActor
    private func setEnabled(_ item: CustomizeItem, _ value: Bool) async {
        actionError = nil
        pending.insert(item.id)
        defer { pending.remove(item.id) }
        do {
            if item.feature != nil {
                FeaturePlugins.setEnabled(item.id, value)
            } else if let capability = item.capability {
                try await CapabilitiesClient.shared.setEnabled(capability, enabled: value)
            } else if item.connector != nil {
                guard !value else {
                    if let connector = item.connector { await connect.connect(DirectoryEntry(connector: connector)) }
                    return
                }
                try await ConnectorsClient().disconnect(id: item.id)
            }
            // The item's own kind (the All tab shows every kind at once).
            for kind in CustomizeSection.allCases {
                guard var list = items[kind], let index = list.firstIndex(where: { $0.id == item.id }) else { continue }
                list[index].enabled = value
                list[index].capability?.enabled = value
                items[kind] = list
            }
        } catch {
            actionError = "Couldn't turn \(item.name) \(value ? "on" : "off"). \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    /// One-click install from the skill directory (installCatalogSkill), then
    /// a rescan so the new folder lists under Yours.
    @MainActor
    private func installCatalog(_ item: CustomizeItem) async {
        guard !pending.contains(item.id) else { return }
        actionError = nil
        pending.insert(item.id)
        defer { pending.remove(item.id) }
        do {
            let folder = try await CapabilitiesClient.shared.installCatalogSkill(id: item.id)
            installedCatalog[item.id] = folder
            await load(.skills, force: true)
        } catch {
            actionError = "Couldn't add \(item.name). \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    @MainActor
    private func loadComputer(_ which: CatalogTab, force: Bool) async {
        guard force || computerEntries[which] == nil else { return }
        computerLoading.insert(which)
        defer { computerLoading.remove(which) }
        do {
            computerEntries[which] = which == .commands
                ? try await CapabilitiesClient.shared.scanCommands()
                : try await CapabilitiesClient.shared.scanCliTools()
            computerFailures[which] = nil
        } catch is CancellationError {
        } catch {
            computerFailures[which] = SettingsLoadFailure.from(error)
        }
    }

    private func takeTabRequest() {
        guard let next = CatalogTabRequest.take() else { return }
        path = NavigationPath()
        selectTab(next)
        if let more = CatalogTabRequest.takePage() { path.append(more) }
    }

    @MainActor
    private func load(_ which: CustomizeSection, force: Bool) async {
        guard force || items[which] == nil else { return }
        loading.insert(which)
        defer { loading.remove(which) }
        do {
            switch which {
            case .skills:
                if let installed = try? await CapabilitiesClient.shared.installedCatalogSkills() {
                    installedCatalog = installed
                }
                items[which] = try await CapabilitiesClient.shared.scanSkills().map(CustomizeItem.init(capability:))
            case .plugins:
                // The built-in plugins first, then plugin folders on the
                // computer (web useSectionItems('plugins')). The built-ins
                // list even when the computer can't be scanned.
                let on = FeaturePlugins.enabledIds()
                let builtIns = FeaturePlugins.all.map { CustomizeItem(feature: $0, enabled: on.contains($0.id)) }
                items[which] = builtIns
                let ids = Set(builtIns.map(\.id))
                let folders = try await CapabilitiesClient.shared.scanPlugins()
                    .filter { !ids.contains($0.id) }
                    .map(CustomizeItem.init(capability:))
                items[which] = builtIns + folders
            case .connectors:
                items[which] = try await ConnectorsClient().listConnectors().map(CustomizeItem.init(connector:))
            }
            failures[which] = nil
        } catch is CancellationError {
        } catch {
            failures[which] = SettingsLoadFailure.from(error)
        }
    }
}

/// A skill, plugin or connector as Customize shows it (the web's ItemView).
/// The Catalog's tabs (web catalog-scope.ts CATALOG_TABS, with Sources and
/// Publish inline as on the phone's sideways row).
enum CatalogTab: String, CaseIterable, Hashable {
    case all, connectors, skills, plugins, mcp, commands, cliTools, webhooks, sources, publish

    init(section: CustomizeScreen.CustomizeSection) {
        switch section {
        case .connectors: self = .connectors
        case .skills: self = .skills
        case .plugins: self = .plugins
        }
    }

    var label: String {
        switch self {
        case .all: return "All"
        case .connectors: return "Connectors"
        case .skills: return "Skills"
        case .plugins: return "Plugins"
        case .mcp: return "MCP Apps"
        case .commands: return "Commands"
        case .cliTools: return "CLI tools"
        case .webhooks: return "Webhooks"
        case .sources: return "Sources"
        case .publish: return "Publish"
        }
    }

    var pickerSymbol: String {
        switch self {
        case .all: return "square.grid.2x2"
        case .connectors: return "link"
        case .skills: return "book"
        case .plugins: return "puzzlepiece.extension"
        case .mcp: return "macwindow"
        case .commands: return "command"
        case .cliTools: return "terminal"
        case .webhooks: return "bolt"
        case .sources: return "books.vertical"
        case .publish: return "square.and.arrow.up"
        }
    }

    /// The Customize data a tab reads (Connectors, Skills, Plugins).
    var section: CustomizeScreen.CustomizeSection? {
        switch self {
        case .connectors: return .connectors
        case .skills: return .skills
        case .plugins: return .plugins
        default: return nil
        }
    }

    /// web CatalogHero COPY; Sources and Publish have no hero.
    var hero: (suffix: String, title: String, line: String, tiles: [String])? {
        switch self {
        case .all: return ("CATALOG", "Everything Gizzi can use", "Connect your apps, add skills and install plugins, all in one place.",
                           ["bolt.horizontal", "book", "puzzlepiece", "cpu", "command"])
        case .connectors: return ("CONNECTORS", "Connect the apps you already use", "Once connected, Gizzi can read and act in them for you.",
                                  ["envelope", "calendar", "doc.text", "folder", "bubble.left"])
        case .skills: return ("SKILLS", "Teach Gizzi how you work", "A skill is a short instruction file. Add one and Gizzi follows it every time.",
                              ["book", "doc.text", "list.bullet", "checkmark.seal", "pencil"])
        case .plugins: return ("PLUGINS", "Take Allternit into your other tools", "Plugins bring Gizzi into Word, Excel and more, right where you work.",
                               ["puzzlepiece", "doc.richtext", "tablecells", "rectangle.on.rectangle", "globe"])
        case .mcp: return ("MCP", "Apps and tools from MCP servers", "Some MCP servers bring an app with its own screen; others give Gizzi a new set of tools, like docs search, repos or a browser.",
                           ["cpu", "macwindow", "magnifyingglass", "chevron.left.forwardslash.chevron.right", "globe"])
        case .commands: return ("COMMANDS", "Save a prompt as a slash command", "Type / in any chat to run one. Each command is a short file that Gizzi fills in for you.",
                                ["command", "text.cursor", "list.bullet", "sparkles", "doc.text"])
        case .cliTools: return ("CLI TOOLS", "Run coding agents as brains", "Install a coding CLI, sign in with your own plan, then pick it as the brain for any chat.",
                                ["terminal", "chevron.left.forwardslash.chevron.right", "key", "cpu", "arrow.down.circle"])
        case .webhooks: return ("WEBHOOKS", "Start a bot when something happens", "A webhook gives an app a private address. When it fires, your bot starts, and asks you before it acts.",
                                ["bolt", "bell", "envelope", "cart", "link"])
        case .sources, .publish: return nil
        }
    }
}

/// A request to open the Catalog on a tab (and a page in it), for screens
/// outside the Catalog: ACI's MCP Apps entry opens Catalog › MCP.
@MainActor
enum CatalogTabRequest {
    static let notification = Notification.Name("allternit.catalog.tab-request")
    private static var pendingTab: CatalogTab?
    private static var pendingPage: CustomizeScreen.MoreSection?

    static func open(_ tab: CatalogTab, page: CustomizeScreen.MoreSection? = nil) {
        pendingTab = tab
        pendingPage = page
        NotificationCenter.default.post(name: notification, object: nil)
    }

    static func take() -> CatalogTab? {
        defer { pendingTab = nil }
        return pendingTab
    }

    static func takePage() -> CustomizeScreen.MoreSection? {
        defer { pendingPage = nil }
        return pendingPage
    }
}

struct CustomizeItem: Identifiable {
    let id: String
    let name: String
    let description: String
    let author: String?
    let category: String?
    var enabled: Bool
    var capability: InstalledCapability?
    let connector: Connector?
    /// A skill directory entry not on the computer yet.
    var catalog: SkillCatalogEntry? = nil
    /// A built-in plugin (on/off kept on this device).
    var feature: FeaturePlugin? = nil

    init(feature plugin: FeaturePlugin, enabled: Bool) {
        id = plugin.id
        name = plugin.name
        description = plugin.description
        author = plugin.author
        category = plugin.category
        self.enabled = enabled
        capability = nil
        connector = nil
        feature = plugin
    }

    init(capability: InstalledCapability) {
        id = capability.id
        name = capability.name
        description = capability.description
        author = capability.author.isEmpty ? nil : capability.author
        category = nil
        enabled = capability.enabled
        self.capability = capability
        connector = nil
    }

    init(catalog entry: SkillCatalogEntry) {
        id = entry.id
        name = entry.name
        description = entry.description
        author = entry.author
        category = entry.category
        enabled = false
        capability = nil
        connector = nil
        catalog = entry
    }

    init(connector: Connector) {
        id = connector.id
        name = connector.name
        description = connector.description ?? ""
        author = nil
        category = connector.category
        enabled = connector.isConnected
        capability = nil
        self.connector = connector
    }
}

// MARK: - Card add button and intro hero

/// The card's small glass circle: + to add, a spinner while adding, a check once added.
private struct CustomizeGlassAddButton: View {
    let added: Bool
    var pending: Bool = false
    let label: String
    let action: () -> Void

    var body: some View {
        Button {
            guard !added && !pending else { return }
            Haptics.light()
            action()
        } label: {
            Group {
                if pending {
                    ProgressView().controlSize(.mini)
                } else {
                    PhIcon(added ? "check" : "plus", size: 14)
                }
            }
            .foregroundStyle(PolishTokens.ink)
            .frame(width: 28, height: 28)
            .polishGlass(cornerRadius: 14)
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(-8)
        .accessibilityLabel(label)
    }
}

/// First-visit intro hero: the real Skills, Connectors and Plugins tabs with
/// real names, the underline sliding between them, and the first card in each
/// turning to added.
private struct CustomizeIntroHero: View {
    private struct Tab: Identifiable {
        let id: String
        let names: [String]
        let icon: String
        var title: String { id }
    }

    private var tabs: [Tab] {
        let plugins = FeaturePlugins.all.map(\.name).filter { $0.hasPrefix("Allternit for") }
        return [
            Tab(id: "Skills", names: Array(SkillCatalog.entries.map(\.name).prefix(3)), icon: "book-open"),
            Tab(id: "Connectors", names: ["GitHub", "Gmail", "Slack"], icon: "plugs-connected"),
            Tab(id: "Plugins", names: Array((plugins.isEmpty ? FeaturePlugins.all.map(\.name) : plugins).prefix(3)), icon: "puzzle-piece"),
        ]
    }

    @State private var index = 0
    @State private var added = false
    @Namespace private var ns
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let tabs = tabs
        let tab = tabs[min(index, tabs.count - 1)]
        VStack(alignment: .leading, spacing: 0) {
            BlockText("CUSTOMIZE", height: 8)
                .padding(.bottom, 10)
            HStack(spacing: 14) {
                ForEach(Array(tabs.enumerated()), id: \.element.id) { i, t in
                    Text(t.title)
                        .font(.system(size: 11, weight: i == index ? .semibold : .regular))
                        .foregroundStyle(i == index ? PolishTokens.ink : Color("TextSecondary"))
                        .padding(.bottom, 5)
                        .overlay(alignment: .bottom) {
                            if i == index {
                                Rectangle().fill(PolishTokens.ink).frame(height: 2)
                                    .matchedGeometryEffect(id: "heroTab", in: ns)
                            }
                        }
                }
                Spacer(minLength: 0)
            }
            .overlay(alignment: .bottom) { Rectangle().fill(PolishTokens.glassBorder).frame(height: 1) }
            Text("For you")
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(Color("TextSecondary"))
                .padding(.top, 8)
                .padding(.bottom, 5)
            HStack(spacing: 7) {
                ForEach(Array(tab.names.enumerated()), id: \.offset) { j, name in
                    VStack(alignment: .leading, spacing: 4) {
                        PhIcon(tab.icon, size: 15)
                            .foregroundStyle(Color("TextSecondary"))
                            .frame(maxWidth: .infinity)
                            .frame(height: 42)
                            .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(Color("BgPanel")))
                            .overlay(alignment: .topTrailing) {
                                let on = j == 0 && added
                                ZStack {
                                    Circle().fill(on ? PolishTokens.ink : Color.white)
                                    Circle().strokeBorder(PolishTokens.glassBorder, lineWidth: 1)
                                    Image(systemName: on ? "checkmark" : "plus")
                                        .font(.system(size: 7, weight: .bold))
                                        .foregroundStyle(on ? Color.white : PolishTokens.ink)
                                }
                                .frame(width: 15, height: 15)
                                .padding(3)
                            }
                        Text(name)
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(PolishTokens.ink)
                            .lineLimit(2)
                            .padding(.horizontal, 2)
                    }
                    .padding(4)
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(PolishTokens.neutralFill))
                }
            }
            .id(tab.id)
            .transition(.opacity)
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("BgPrimary"))
        .task {
            if reduceMotion { added = true; return }
            while !Task.isCancelled {
                added = false
                try? await Task.sleep(for: .milliseconds(700))
                if Task.isCancelled { break }
                withAnimation(.easeOut(duration: 0.4)) { added = true }
                try? await Task.sleep(for: .milliseconds(1200))
                if Task.isCancelled { break }
                withAnimation(PolishTokens.base) { index = (index + 1) % 3 }
            }
        }
    }
}

// Generated by scripts/sync_catalog_browse.py
private let catalogBrowse: [(name: String, entries: [(label: String, term: String)])] = [
    ("Topic", [
        ("AI models & agents", "agent"),
        ("APIs", "api"),
        ("Automation & workflows", "workflow"),
        ("Books", "book"),
        ("Business & management", "business"),
        ("Claude history", "claude"),
        ("Claude settings", "claude"),
        ("Code", "code"),
        ("Computing (as a hobby)", "computer"),
        ("Contacts & leads", "contact"),
        ("Courses & lessons", "course"),
        ("Databases", "database"),
        ("Dependencies & packages", "package"),
        ("Designs & media", "design"),
        ("Economics", "economic"),
        ("Education (as a field)", "education"),
        ("Email & messages", "email"),
        ("Engineering", "engineering"),
        ("Events & tickets", "event"),
        ("Files & documents", "file"),
        ("Finances", "finance"),
        ("Geography", "map"),
        ("Health & exercise data", "health"),
        ("History", "history"),
        ("Languages", "language"),
        ("Law", "legal"),
        ("Logs & errors", "log"),
        ("Maths", "math"),
        ("Medicine", "medical"),
        ("Music & podcasts", "music"),
        ("Notes & memory", "note"),
        ("Papers & articles", "paper"),
        ("Philosophy & religion", "philosophy"),
        ("Politics & government", "government"),
        ("Problems & puzzles", "puzzle"),
        ("Psychology", "psychology"),
        ("Pull requests", "pull request"),
        ("Recipes & meals", "recipe"),
        ("Reference docs", "docs"),
        ("Science", "science"),
        ("Servers & cloud", "cloud"),
        ("Sociology & anthropology", "sociology"),
        ("The arts", "art"),
        ("Tickets & tasks", "task"),
        ("Trips", "travel"),
        ("Websites", "website"),
    ]),
    ("Department", [
        ("Customer support", "support"),
        ("Data", "data"),
        ("Design", "design"),
        ("Engineering", "engineering"),
        ("Finance", "finance"),
        ("HR", "recruit"),
        ("IT & security", "security"),
        ("Legal", "legal"),
        ("Marketing", "marketing"),
        ("Operations", "operations"),
        ("Product", "product"),
        ("Sales", "sales"),
    ]),
    ("Industry", [
        ("Agencies & staffing", "staffing"),
        ("Agriculture", "agriculture"),
        ("Construction", "construction"),
        ("Education", "education"),
        ("Energy", "energy"),
        ("Events", "event"),
        ("Financial services", "financial"),
        ("Fitness & wellness", "fitness"),
        ("Government", "government"),
        ("Health & life sciences", "health"),
        ("Insurance", "insurance"),
        ("Legal", "legal"),
        ("Manufacturing", "manufacturing"),
        ("Media & entertainment", "media"),
        ("Mining", "mining"),
        ("Nonprofit", "nonprofit"),
        ("Real estate", "real estate"),
        ("Research & academia", "research"),
        ("Retail & e-commerce", "commerce"),
        ("Software & SaaS", "software"),
        ("Telecommunications", "telecom"),
        ("Transportation & logistics", "logistics"),
        ("Travel & hospitality", "travel"),
        ("Utilities", "utilities"),
    ]),
    ("Everyday life", [
        ("Arts & crafts", "craft"),
        ("Beauty & grooming", "beauty"),
        ("Books & reading", "book"),
        ("Cars", "car"),
        ("Events & going out", "event"),
        ("Faith", "faith"),
        ("Family & relationships", "family"),
        ("Film & TV", "video"),
        ("Fitness", "fitness"),
        ("Food", "food"),
        ("Games", "game"),
        ("Health", "health"),
        ("Home", "home"),
        ("Learning", "learn"),
        ("Maps & transit", "map"),
        ("Money & personal finance", "finance"),
        ("Music", "music"),
        ("News", "news"),
        ("Photos & videos (my own)", "photo"),
        ("Research", "research"),
        ("Shopping", "shop"),
        ("Social media", "social"),
        ("Sports", "sport"),
        ("Travel", "travel"),
        ("Volunteering & giving", "volunteer"),
        ("Work & career (my own)", "career"),
        ("Writing", "writing"),
    ]),
]
