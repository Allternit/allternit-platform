import SwiftUI
import UIKit

/// ACI › MCP Apps, the web's `McpAppsView compact` (views/mini-apps/
/// McpAppsView.tsx): "MCP Apps" header with plain search and (on Discover)
/// Filter icons (G1: the shared top search field and `PhoneFilterMenu` with
/// Source and Category), one compact bar (Installed · Discover · Build), the
/// tab's body, and the dark "+ Add by URL" pill.
///
/// Discover is the directory Desktop shows (`McpAppsDirectory`): the connector
/// catalog plus vendor-published official servers, with their real logos.
///
/// Routes (allternit-api, through the app's API route):
/// - `GET  mcp-app-installs` / `PUT mcp-app-installs` / `PATCH` and `DELETE mcp-app-installs/:appId`
/// - `GET  mcp/connectors` / `POST mcp/connectors` / `DELETE mcp/connectors/:id`
/// - `POST mcp/connectors/:id/oauth/start` → `{ authorize_url }`
/// - `GET  connectors` (the catalog), `POST connectors/:id/connect`
/// - `POST /api/mcp/apps` `tools/list` (on the person's computer)
/// - `GET  miniapps/submissions` (Build › Your apps)
///
/// It is a page pushed on the Catalog's NavigationStack (Catalog › MCP › MCP
/// Apps), so it must not open a NavigationStack of its own: a stack inside a
/// pushed destination makes SwiftUI drop the push, and the Catalog stays put.
struct ACIMcpAppsView: View {
    /// The "Make an MCP app" maker sheet (F).
    @State private var isMakerOpen = false
    enum Tab: String, CaseIterable {
        case installed, discover, build, shelf

        var label: String {
            switch self {
            case .installed: return "Installed"
            case .discover: return "Discover"
            case .build: return "Build"
            case .shelf: return "Apps"
            }
        }
    }

    /// McpAppsDirectory's routes.
    enum Route: Equatable {
        case landing, all, official
        case category(String)
        case collection(String)
    }

    /// DISCOVER_FILTERS that have anything behind them on the phone.
    enum SourceFilter: String, CaseIterable {
        case all, official, styled

        var label: String {
            switch self {
            case .all: return "All sources"
            case .official: return "Official servers"
            case .styled: return "Styled by Allternit"
            }
        }
    }

    /// Installed tab's Filter: connection status.
    enum InstalledFilter: String, CaseIterable {
        case all, connected, needsSignIn

        var label: String {
            switch self {
            case .all: return "All apps"
            case .connected: return "Connected"
            case .needsSignIn: return "Needs sign-in"
            }
        }
    }

    private var layout: OverviewLayout { OverviewLayout(stored: layoutRaw) ?? .grid }

    /// The Filter button's dot: something on the current tab is filtered.
    private var filterActive: Bool {
        switch tab {
        case .installed: return installedFilter != .all
        case .discover: return filter != .all
        case .build: return buildFilter != nil
        case .shelf: return shelfShow != .all
        }
    }

    private static let pageSize = 48

    @StateObject private var model = ACIMcpAppsModel()
    @StateObject private var connect = DirectoryConnectModel()
    @ObservedObject private var runtimeRegistry = RuntimeRegistryStore.shared
    @ObservedObject private var chatRuntime = ChatRuntimeStore.shared
    @ObservedObject private var hubStore = AgentHubStore.shared
    @Environment(\.openURL) private var openURL
    @State private var tab: Tab = .installed
    /// Holds the chat being created for a runtime's card until it opens.
    @State private var runtimeCardThread: ChatViewModel?
    @State private var query = ""
    @State private var searching = false
    @State private var filterOpen = false
    @State private var barHidden = false
    @State private var isAddOpen = false
    @State private var selected: ACIMcpAppsModel.InstalledApp? = nil
    @State private var route: Route = .landing
    @State private var category: String? = nil
    @State private var filter: SourceFilter = .all
    @State private var limit = ACIMcpAppsView.pageSize
    @State private var detail: DirectoryEntry? = nil
    @State private var isConnectorsOpen = false
    @State private var installedFilter: InstalledFilter = .all
    @State private var buildFilter: String? = nil
    @State private var shelfShow: AppsShelfView.Show = .all
    /// View button (Installed tab): Grid (today's look) or List, stored per view.
    @AppStorage("allternit-overview-layout:phone:mcp-apps") private var layoutRaw = OverviewLayout.grid.rawValue

    var body: some View {
        Group {
            // One header for all four tabs (N6): block title MCP APPS, back +
            // Search · Filter · View, and the standard sliding pill row. The
            // Catalog's stack gives it the back button.
            Group {
                DockingTitleScrollView(title: "MCP Apps", description: Self.subtitle) {
                    // The pinned bar pins at the scroll view's top edge, below the docked title.
                    LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                        Section {
                            switch tab {
                            case .installed: installed
                            case .build: ACIMcpBuildTab(model: model, embedded: true, query: q, stateFilter: buildFilter,
                                                         grid: layout == .grid)
                            case .shelf: AppsShelfView(embedded: true, query: q, show: shelfShow, grid: layout == .grid)
                            case .discover: discover
                            }
                        } header: {
                            VStack(spacing: 0) {
                                bar
                                noticeRow
                            }
                            .padding(.horizontal, -14)
                            .background(Color("BgPrimary"))
                        }
                    }
                }
                .refreshable { await model.refresh() }
                .tracksScrollForHide($barHidden)
                .phoneTopSearch(active: $searching, query: $query, placeholder: "Search apps")
                // The docked title stops left of the capsule.
                .phoneToolbarDock(icons: 3)
                .toolbar {
                    ToolbarItem(placement: .topBarTrailing) {
                        // The capsule: Search, Filter (a flat icon; its menu is the
                        // overlay below), then View.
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
                            .accessibilityLabel("Search MCP Apps")
                            PhoneFilterSlotButton(open: $filterOpen, activeIcon: tab == .discover && category != nil ? "tag" : nil,
                                                  dot: filterActive, accessibilityLabelText: "Filter apps")
                            PhoneViewButton(raw: $layoutRaw, fallback: .grid, options: [.list, .grid])
                                .frame(width: 44, height: 44)
                        }
                    }
                }
            }
            .overlay(alignment: .bottom) {
                PhoneNewPill(title: "Add by URL", hidden: barHidden) { isAddOpen = true }
            }
            .overlay {
                if !(searching || !query.isEmpty) {
                    PhoneFilterMenu(open: $filterOpen, activeIcon: tab == .discover && category != nil ? "tag" : nil,
                                    dot: filterActive,
                                    accessibilityLabelText: "Filter apps", inHeader: true) { filterMenuRows }
                }
            }
        }
        .background(Color("BgPrimary"))
        .task {
            connect.connectServer = { [model] entry in
                try await model.installServer(appId: entry.id, name: entry.name, serverURL: entry.serverURL ?? "").authorizeURL
            }
            connect.onChanged = { [model] in await model.refresh() }
            await model.refresh()
            #if DEBUG
            // `-open-mcp-app <id>` (DEBUG only): Discover with that app's page open, for screenshots.
            // `-open-mcp-maker` (DEBUG only): the Make an MCP app sheet.
            if launchArgumentEnabled("open-mcp-maker") { isMakerOpen = true }
            if let id = UserDefaults.standard.string(forKey: "open-mcp-app"), detail == nil {
                tab = .discover
                detail = directory.first { $0.id == id || $0.id == "mcp:\(id)" }
            }
            #endif
        }
        .sheet(isPresented: $isMakerOpen) {
            McpAppMakerSheet()
        }
        .sheet(isPresented: $isAddOpen) {
            ACIAddByURLSheet { url in
                let result = try await model.addByURL(url)
                if let authorize = result.authorizeURL { connect.signIn = .init(url: authorize) }
                model.notice = result.note
            }
        }
        .sheet(item: $selected) { app in
            ACIInstalledAppSheet(app: app, model: model, connect: connect) { isConnectorsOpen = true }
        }
        .sheet(isPresented: $isConnectorsOpen, onDismiss: { Task { await model.refresh() } }) {
            ConnectorsListView()
        }
        .modifier(DirectoryFlow(selected: $detail, model: connect, onAddByURL: { isAddOpen = true }, installFor: { entry in
            // McpAppsDirectory's currentInstall: the connected install whose app id is this entry's.
            let id = entry.id.hasPrefix("mcp:") ? String(entry.id.dropFirst(4)) : entry.id
            return model.apps.first { app in
                guard app.connected, !app.readOnly else { return false }
                let bare = app.appId.replacingOccurrences(of: "^(connector:|mcp:)", with: "", options: .regularExpression)
                return [app.appId, bare].contains(entry.id) || [app.appId, bare].contains(id)
            }?.connectorId
        }))
    }

    private static let subtitle = "Connect apps and services the agent can use."

    private var bar: some View {
        FilterPills(
            items: Tab.allCases.filter { $0 != .shelf || AppsShelfFlag.isOn }.map { FilterPills<Tab>.Item(id: $0, title: $0.label) },
            selection: Binding(get: { tab }, set: { go($0) })
        )
        .padding(.vertical, 8)
        .onChange(of: query) { _, next in
            limit = Self.pageSize
            if !next.isEmpty { route = .landing }
        }
    }

    private static func isNoComputerNote(_ note: String) -> Bool {
        let lowered = note.lowercased()
        return lowered.contains("connect a computer") || lowered.contains("agents need a computer") || lowered.contains("no computer")
    }

    @ViewBuilder
    private var noticeRow: some View {
        if let notice = model.notice ?? connect.note, Self.isNoComputerNote(notice) {
            // Install needs a computer: the one-line row, never an error.
            NeedsComputerLine(text: "Needs a computer")
                .padding(.horizontal, 16)
                .padding(.vertical, 4)
                .background(Color("FillNeutral"))
        } else if let notice = model.notice ?? connect.note {
            HStack(spacing: 12) {
                Text(notice)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextPrimary"))
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button("Dismiss") { model.notice = nil; connect.note = nil }
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .underline()
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(Color("FillNeutral"))
            .overlay(alignment: .bottom) { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        }
    }

    /// The Filter menu's rows on Discover: Source and Category (the old
    /// category pills and source menu, so nothing is lost).
    @ViewBuilder
    private var filterMenuRows: some View {
        switch tab {
        case .installed:
            PhoneFilterGroupTitle(title: "Status")
            ForEach(InstalledFilter.allCases, id: \.self) { option in
                PhoneFilterRow(title: option.label, icon: option == .connected ? "checkmark.circle" : option == .needsSignIn ? "person.crop.circle.badge.exclamationmark" : "tray.full",
                               selected: installedFilter == option) { installedFilter = option }
            }
        case .build:
            PhoneFilterGroupTitle(title: "Status")
            PhoneFilterRow(title: "All", icon: "tray.full", selected: buildFilter == nil) { buildFilter = nil }
            ForEach(["draft", "in_review", "approved", "published", "rejected"], id: \.self) { state in
                PhoneFilterRow(title: ACIMcpBuildTab.stateLabel(state), icon: "doc.text", selected: buildFilter == state) { buildFilter = state }
            }
        case .shelf:
            PhoneFilterGroupTitle(title: "Show")
            ForEach(AppsShelfView.Show.allCases, id: \.self) { option in
                PhoneFilterRow(title: option.label, icon: "square.grid.2x2", selected: shelfShow == option) { shelfShow = option }
            }
        case .discover:
            discoverFilterRows
        }
    }

    @ViewBuilder
    private var discoverFilterRows: some View {
        PhoneFilterGroupTitle(title: "Source")
        ForEach(SourceFilter.allCases, id: \.self) { option in
            PhoneFilterRow(title: option.label, icon: option == .official ? "checkmark.seal" : option == .styled ? "paintbrush" : "tray.full",
                           selected: filter == option) {
                filter = option
                route = .landing
                limit = Self.pageSize
            }
        }
        PhoneFilterGroupTitle(title: "Category")
        PhoneFilterRow(title: "All categories", icon: "square.grid.2x2", selected: category == nil) { pickCategory(nil) }
        ForEach(AppDirectory.categoryCounts(directory), id: \.name) { item in
            PhoneFilterRow(title: "\(item.name) · \(item.count)", icon: "tag", selected: category == item.name) {
                pickCategory(item.name)
            }
        }
    }

    private func pickCategory(_ name: String?) {
        category = name
        route = .landing
        limit = Self.pageSize
    }

    private func go(_ next: Tab) {
        filterOpen = false
        tab = next
        model.notice = nil
        connect.note = nil
    }

    // MARK: Installed

    private var q: String { query.trimmingCharacters(in: .whitespaces).lowercased() }

    @ViewBuilder
    private var installed: some View {
        if !model.loaded {
            PolishCardSkeletons(count: 6).padding(.horizontal, 2).padding(.top, 20)
        } else if let failure = model.failure, model.apps.isEmpty {
            SettingsFailureView(failure: failure, subject: "your apps") { Task { await model.refresh() } }
                .padding(2)
                .padding(.vertical, 14)
        } else {
            let byStatus = model.apps.filter { app in
                switch installedFilter {
                case .all: return true
                case .connected: return app.connected
                case .needsSignIn: return !app.connected
                }
            }
            let shown = q.isEmpty ? byStatus : byStatus.filter { $0.name.lowercased().contains(q) }
            VStack(alignment: .leading, spacing: 16) {
                // F: the first card makes a new MCP app in a chat.
                if q.isEmpty { MakeMcpAppCard { isMakerOpen = true } }
                if let failure = model.failure {
                    HStack(spacing: 8) {
                        Text(failure.message).foregroundColor(Color("TextSecondary"))
                        Button("Retry") { Task { await model.refresh() } }
                            .fontWeight(.medium)
                            .foregroundColor(Color("TextPrimary"))
                            .underline()
                    }
                    .font(.system(size: 14))
                }
                if shown.isEmpty {
                    VStack(spacing: 12) {
                        if q.isEmpty {
                            EmptyBox(title: "No apps connected yet",
                                     line: "Add one and it shows up here.",
                                     art: .apps)
                        } else {
                            EmptyBox(title: "No matches",
                                     line: "No installed apps match “\(query.trimmingCharacters(in: .whitespaces))”.",
                                     art: .search)
                        }
                        if q.isEmpty {
                            GlassPill(title: "Browse apps") { go(.discover) }
                        }
                    }
                    .padding(.top, 16)
                } else {
                    if (OverviewLayout(stored: layoutRaw) ?? .grid) == .list {
                        VStack(spacing: 12) {
                            ForEach(shown) { app in installedCard(app) }
                        }
                    } else {
                        PolishCardGrid {
                            ForEach(shown) { app in installedCard(app) }
                        }
                    }
                }
                if installedFilter == .all { runtimeScreensRow(all: false) }
            }
            .padding(.horizontal, 2)
            .padding(.top, 20)
            .padding(.bottom, 40)
        }
    }

    // MARK: Runtime screens (contract A)

    /// The "Runtimes" row (each one an MCP App): Discover lists every runtime that has a look,
    /// Installed only the ones on this computer or used by a bot.
    @ViewBuilder
    private func runtimeScreensRow(all: Bool) -> some View {
        let botRuntimes = RuntimeScreens.botRuntimeIds(hubStore.agents, in: runtimeRegistry.runtimes)
        let entries = RuntimeScreens.entries(runtimeRegistry.runtimes, installed: runtimeRegistry.installed, botRuntimeIds: botRuntimes)
            .filter { entry in
                (all || entry.state == .installed)
                    && (q.isEmpty || "\(entry.name) \(entry.vendor) runtime".lowercased().contains(q))
            }
        if !entries.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text("Runtimes")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("TextPrimary"))
                        .accessibilityAddTraits(.isHeader)
                    Text(entries.count.formatted())
                        .font(.system(size: 12))
                        .foregroundColor(Color("TextTertiary"))
                }
                PolishCardGrid {
                    ForEach(entries) { entry in
                        PolishCard(
                            name: entry.name,
                            description: "Runtime · MCP App · \(entry.looksLabel)",
                            status: entry.state == .installed ? .ok : .idle,
                            statusLabel: entry.state == .installed ? "Installed" : "Not installed",
                            footer: "Screen by Allternit",
                            radius: 20,
                            onOpen: { openRuntimeScreen(entry) },
                            logo: { ModelProviderMark(providerId: entry.runtimeId, size: 52) },
                            action: { GlassPill(title: "Open") { openRuntimeScreen(entry) } }
                        )
                        .accessibilityIdentifier("runtimeScreen-\(entry.runtimeId)")
                    }
                }
            }
        }
    }

    /// Open = start a new chat that shows that runtime's card right away (a connect state shows the connect card)
    /// (the Runtimes page's "New chat on …" path). A refusal shows its text as is.
    private func openRuntimeScreen(_ entry: RuntimeScreens.Entry) {
        model.notice = nil
        guard runtimeRegistry.runtime(entry.runtimeId) != nil else {
            model.notice = "This runtime isn't in the list anymore."
            return
        }
        guard runtimeCardThread == nil else { return }
        Haptics.selection()
        let thread = ChatViewModel()
        runtimeCardThread = thread
        thread.startRuntimeCard(
            runtimeId: entry.runtimeId,
            onStarted: { session in
                runtimeCardThread = nil
                if let session {
                    NotificationCenter.default.post(name: .openChatSession, object: nil, userInfo: ["sessionId": session.id])
                }
            },
            onFailed: { message in
                runtimeCardThread = nil
                model.notice = FriendlyErrorMessage.from(message)
            }
        )
    }

    /// AppCard in its grid: logo, status, the one fact, the permission mode.
    private func installedCard(_ app: ACIMcpAppsModel.InstalledApp) -> some View {
        PolishCard(
            name: app.name,
            description: app.description,
            status: app.connected ? .ok : .attention,
            statusLabel: app.connected ? "Connected" : "Needs sign-in",
            footer: app.connected ? "Connected" : "Needs sign-in",
            tileHeight: 132,
            radius: 20,
            onOpen: { selected = app },
            // Desktop shows each app's own screen from bundled screen packs
            // (src/lib/app-screens); those are not served to iOS, so the card
            // shows the app's icon large on a tinted tile instead.
            logo: {
                ZStack {
                    McpAppTint.color(for: app.name)
                        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                    AppLogoView(id: app.logoKey ?? app.appId, name: app.name, url: app.url, size: 76)
                        .shadow(color: .black.opacity(0.10), radius: 8, y: 3)
                }
            },
            action: {
                if !app.connected && !app.readOnly {
                    GlassPill(title: "Reconnect") { Task { await reconnect(app) } }
                }
            },
            extras: {
                if app.official { VerifiedMark(size: 14) }
            },
            controls: {
                Group {
                    if app.readOnly {
                        Text("Managed in Connectors")
                            .font(.system(size: 12))
                            .foregroundColor(Color("TextTertiary"))
                            .padding(.vertical, 6)
                    } else {
                        ACIPermissionMenu(app: app, model: model)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 6)
            }
        )
    }

    private func reconnect(_ app: ACIMcpAppsModel.InstalledApp) async {
        model.notice = nil
        do {
            connect.signIn = .init(url: try await model.startOAuth(connectorId: app.connectorId))
        } catch {
            model.notice = ACIMcpAppsModel.friendly(error, "Couldn’t start sign-in for \(app.name). Try again.")
        }
    }

    // MARK: Discover

    private var directory: [DirectoryEntry] {
        AppDirectory.merged(catalog: model.catalog, installedIds: model.installedIds)
    }

    private func source(_ entry: DirectoryEntry) -> SourceFilter { entry.official ? .official : .styled }

    @ViewBuilder
    private var discover: some View {
        let all = directory
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 16) {
                // Browsing needs no computer: a no-computer refusal from the
                // catalog is not an error (N12). The requirement shows on install.
                if model.catalogState == .failed, !model.catalogNeedsComputer {
                    HStack(spacing: 8) {
                        Text(model.catalogMessage ?? "Couldn’t load apps.").foregroundColor(Color("TextSecondary"))
                        Button("Retry") { Task { await model.loadCatalog() } }
                            .fontWeight(.medium)
                            .foregroundColor(Color("TextPrimary"))
                            .underline()
                    }
                    .font(.system(size: 14))
                }
                if model.catalogState == .loading && model.catalog.isEmpty {
                    PolishCardSkeletons(count: 8)
                } else {
                    if route == .landing, q.isEmpty, category == nil, filter == .all {
                        runtimeScreensRow(all: true)
                    }
                    discoverBody(all)
                }
            }
            .padding(.horizontal, 2)
            .padding(.top, 16)
            .padding(.bottom, 40)
        }
    }

    @ViewBuilder
    private func discoverBody(_ all: [DirectoryEntry]) -> some View {
        let available = all.filter { !$0.connected }
        let browsing = q.isEmpty && category == nil && filter == .all
        switch route {
        case .landing where browsing:
            DirectoryLanding(
                list: available, pool: all, total: all.count, noun: "apps", busy: connect.busy,
                onOpen: { detail = $0 }, onAdd: add,
                onCategory: { category = $0 },
                onShowAll: { route = .all },
                onCollection: { route = .collection($0) },
                onShowOfficial: { route = .official },
                showCategoryCloud: false,
                lockup: "APPS"
            )
        case .landing:
            results(all)
        case .all:
            page("All apps", list: AppDirectory.ranked(available))
        case .official:
            page("Official servers", list: AppDirectory.ranked(available.filter(\.official)))
        case .category(let name):
            page(name, list: AppDirectory.ranked(available.filter { $0.category == name }))
        case .collection(let id):
            let collection = AppDirectory.collections.first { $0.id == id }
            let byKey = Dictionary(available.map { (AppDirectory.rankKey($0.id), $0) }, uniquingKeysWith: { first, _ in first })
            page(collection?.title ?? "Apps", list: (collection?.ids ?? []).compactMap { byKey[$0] })
        }
    }

    /// ConnectorListPage.
    private func page(_ title: String, list: [DirectoryEntry]) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            DirectoryBackLink(label: "MCP Apps") { route = .landing; limit = Self.pageSize }
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(title)
                    .font(.system(size: 24, weight: .medium, design: .serif))
                    .foregroundColor(Color("TextPrimary"))
                Text(list.count.formatted())
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
            }
            paged(list, emptyText: "Nothing here yet.")
        }
    }

    private func results(_ all: [DirectoryEntry]) -> some View {
        let list = AppDirectory.ranked(all).filter { entry in
            (filter == .all || source(entry) == filter)
                && (category == nil || entry.category == category)
                && (q.isEmpty || "\(entry.id)\n\(entry.name)\n\(entry.description)\n\(entry.category)".lowercased().contains(q))
        }
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(category ?? (q.isEmpty ? "All apps" : "Results"))
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))
                Text(list.count.formatted())
                    .font(.system(size: 12))
                    .foregroundColor(Color("TextTertiary"))
            }
            paged(list, emptyText: q.isEmpty ? "Nothing here yet." : "Nothing matches “\(query.trimmingCharacters(in: .whitespaces))”.")
        }
    }

    @ViewBuilder
    private func paged(_ list: [DirectoryEntry], emptyText: String) -> some View {
        if list.isEmpty {
            EmptyBox(title: emptyText, line: "Try another category or search.", art: .sheets)
        } else {
            DirectoryGrid(list: Array(list.prefix(limit)), busy: connect.busy, onOpen: { detail = $0 }, onAdd: add)
            if list.count > limit {
                Button("Show more") { limit += Self.pageSize }
                    .buttonStyle(DirectoryQuietButton())
                    .frame(maxWidth: .infinity)
                    .padding(.top, 8)
            }
        }
    }

    private func add(_ entry: DirectoryEntry) {
        if entry.connectable {
            Task { await connect.connect(entry) }
        } else {
            detail = entry
        }
    }
}

// MARK: - Model

@MainActor
final class ACIMcpAppsModel: ObservableObject {
    struct InstallRecord: Decodable, Sendable {
        let appId: String
        let connectorId: String
        let permissionMode: String?
    }

    struct Connector: Decodable, Sendable {
        let id: String
        let name: String
        let name_id: String?
        let url: String?
        let enabled: Bool?
        let oauth_status: String?
        let needs_reauth: Bool?
    }

    struct InstalledApp: Identifiable, Sendable {
        let appId: String
        let connectorId: String
        let name: String
        let url: String?
        let connected: Bool
        var permissionMode: String = ACIMcpAppsModel.defaultMode
        /// Catalog id or `name_id`, for the logo.
        var logoKey: String? = nil
        var description: String? = nil
        /// A connected catalog service: shown here, managed in Connectors.
        var readOnly: Bool = false
        /// The vendor's own server (the blue mark).
        var official: Bool = false

        var id: String { appId }
        var host: String? { url.flatMap { URL(string: $0)?.host } }
    }

    /// One tool of an installed app (`tools/list`), read for "What it can do".
    struct Tool: Identifiable, Sendable {
        /// reads | changes | important
        let effect: String
        let name: String
        let description: String?
        var id: String { name }
    }

    enum CatalogState: Sendable { case loading, ready, failed }

    /// APP_PERMISSION_MODE_LABELS, in order.
    nonisolated static let defaultMode = "ask_before_changes"
    nonisolated static let permissionModes: [(id: String, label: String)] = [
        ("always_ask", "Always ask"),
        ("ask_before_changes", "Ask before changes"),
        ("ask_before_important_changes", "Ask before important changes"),
    ]

    static func modeLabel(_ id: String) -> String {
        permissionModes.first { $0.id == id }?.label ?? "Ask before changes"
    }

    struct Submission: Decodable, Identifiable, Sendable {
        struct Body: Decodable, Sendable { let name: String }
        let id: String
        let state: String
        let submission: Body
        let rejectionReason: String?
    }

    @Published private(set) var apps: [InstalledApp] = []
    @Published private(set) var loaded = false
    @Published private(set) var failure: SettingsLoadFailure? = nil
    @Published var notice: String? = nil
    @Published private(set) var catalog: [DirectoryEntry] = []
    @Published private(set) var catalogState: CatalogState = .loading
    @Published private(set) var catalogMessage: String? = nil
    /// The catalog refused because the account has no computer (not an outage).
    @Published private(set) var catalogNeedsComputer = false
    /// Directory ids whose install has finished signing in.
    @Published private(set) var installedIds: Set<String> = []

    private struct InstallsEnvelope: Decodable { let items: [InstallRecord]? }
    private struct ConnectorsEnvelope: Decodable { let connectors: [Connector]? }
    private struct SubmissionsEnvelope: Decodable { let items: [Submission]? }
    private struct Created: Decodable { let id: String }
    private struct OAuthStart: Decodable { let authorize_url: String? }
    private struct EmptyBody: Encodable {}
    private struct CreateConnector: Encodable { let name: String; let name_id: String; let url: String; let type: String }
    private struct PutInstall: Encodable { let appId: String; let connectorId: String }
    private struct PatchMode: Encodable { let permissionMode: String }

    /// mini-apps-model.ts `REAUTH_STATES`-style statuses that need a new sign-in.
    private static let reauthStates: Set<String> = ["expired", "error", "revoked", "pending", "needs_reauth"]

    func refresh() async {
        async let installsResult: InstallsEnvelope = APIClient.shared.get(path: "mcp-app-installs")
        async let connectorsResult: ConnectorsEnvelope = APIClient.shared.get(path: "mcp/connectors")
        async let catalogLoad: Void = loadCatalog()
        var firstError: Error? = nil
        var installs: InstallsEnvelope? = nil
        var connectors: ConnectorsEnvelope? = nil
        do { installs = try await installsResult } catch { firstError = error }
        do { connectors = try await connectorsResult } catch { firstError = firstError ?? error }
        _ = await catalogLoad
        if Self.isCancelled(firstError) { return }
        failure = firstError.map(SettingsLoadFailure.from)

        // A connector added outside this tab has no install record yet: adopt
        // it so it shows here and its permission mode applies (connectorsToAdopt).
        if let known = installs?.items, let rows = connectors?.connectors {
            let installed = Set(known.map(\.connectorId))
            let orphans = rows.filter { !installed.contains($0.id) }
            if !orphans.isEmpty {
                for orphan in orphans {
                    try? await APIClient.shared.put(path: "mcp-app-installs",
                                                    body: PutInstall(appId: "mcp:\(orphan.name_id ?? orphan.id)", connectorId: orphan.id))
                }
                if let again: InstallsEnvelope = try? await APIClient.shared.get(path: "mcp-app-installs") { installs = again }
            }
        }

        let byId = Dictionary((connectors?.connectors ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let officialIds = Set(McpOfficialServers.servers.map { "mcp:\($0.id)" })
        var joined: [InstalledApp] = (installs?.items ?? []).map { record in
            let connector = byId[record.connectorId]
            return InstalledApp(
                appId: record.appId,
                connectorId: record.connectorId,
                name: connector?.name ?? record.appId.replacingOccurrences(of: #"^(mcp:|url:)"#, with: "", options: .regularExpression),
                url: connector?.url,
                connected: Self.isConnected(connector),
                permissionMode: record.permissionMode ?? Self.defaultMode,
                logoKey: connector?.name_id,
                official: officialIds.contains(record.appId)
            )
        }
        // Connected catalog services are MCP Apps too (joinInstalled).
        let names = Set(joined.map { $0.name.lowercased() })
        joined += catalog
            .filter { $0.connected && !names.contains($0.name.lowercased()) }
            .map { service in
                InstalledApp(appId: "connector:\(service.id)", connectorId: "", name: service.name, url: service.baseURL,
                             connected: true, logoKey: service.id, description: service.description, readOnly: true)
            }
        apps = joined
        var ids = Set<String>()
        for app in joined where app.connected {
            ids.insert(app.appId)
            ids.insert(app.appId.replacingOccurrences(of: #"^(connector:|mcp:)"#, with: "", options: .regularExpression))
        }
        installedIds = ids
        loaded = true
        #if DEBUG
        // `-mcp-sample-apps` (DEBUG only): sample installed apps for screenshots.
        if launchArgumentEnabled("mcp-sample-apps") {
            failure = nil
            apps = [("Linear", "linear"), ("Notion", "notion"), ("Asana", "asana"), ("Figma", "figma")].map {
                InstalledApp(appId: "mcp:\($0.1)", connectorId: $0.1, name: $0.0, url: nil, connected: true, logoKey: $0.1,
                             description: "Sample app for screenshots.")
            }
        }
        #endif
    }

    private static func isCancelled(_ error: Error?) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        return false
    }

    /// `GET connectors`: the catalog behind Discover. Failing leaves the
    /// official servers listed, as on Desktop.
    func loadCatalog() async {
        if catalog.isEmpty { catalogState = .loading }
        do {
            let rows = try await ConnectorsClient().listConnectors()
            catalog = rows.map(DirectoryEntry.init(connector:))
            catalogState = .ready
            catalogMessage = nil
            catalogNeedsComputer = false
        } catch is CancellationError {
        } catch {
            let failure = SettingsLoadFailure.from(error)
            if case .computerOffline = failure { catalogNeedsComputer = true } else { catalogNeedsComputer = false }
            catalogState = .failed
            catalogMessage = failure.message
        }
    }

    /// `PATCH mcp-app-installs/:appId`, shown at once and put back if it fails.
    func setPermissionMode(_ app: InstalledApp, mode: String) async {
        guard let index = apps.firstIndex(where: { $0.appId == app.appId }) else { return }
        let previous = apps[index].permissionMode
        apps[index].permissionMode = mode
        do {
            try await APIClient.shared.patch(path: "mcp-app-installs/\(Self.escape(app.appId))", body: PatchMode(permissionMode: mode))
        } catch {
            if let again = apps.firstIndex(where: { $0.appId == app.appId }) { apps[again].permissionMode = previous }
            notice = Self.friendly(error, "Couldn’t save that change. Try again.")
        }
    }

    /// `POST /api/mcp/apps` `tools/list`, on the person's computer.
    func tools(connectorId: String) async throws -> [Tool] {
        struct Request: Encodable { let action: String; let connectorId: String }
        struct Response: Decodable {
            struct Row: Decodable {
                struct Hints: Decodable { let readOnlyHint: Bool?; let destructiveHint: Bool? }
                let name: String
                let title: String?
                let description: String?
                let annotations: Hints?
            }
            let tools: [Row]?
        }
        let client = APIClient.shared
        let base = client.baseURL.lastPathComponent == "v1" ? client.baseURL.deletingLastPathComponent() : client.baseURL
        var request = try await client.authorizedRequest(url: base.appendingPathComponent("mcp/apps"), method: "POST")
        request.httpBody = try JSONEncoder().encode(Request(action: "tools/list", connectorId: connectorId))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        let rows = try JSONDecoder().decode(Response.self, from: data).tools ?? []
        return rows.map { row in
            let effect = row.annotations?.readOnlyHint == true ? "reads" : row.annotations?.destructiveHint == true ? "important" : "changes"
            return Tool(effect: effect, name: row.title ?? row.name, description: row.description)
        }
    }

    private static func isConnected(_ connector: Connector?) -> Bool {
        guard let connector else { return false }
        if connector.enabled == false || connector.needs_reauth == true { return false }
        if let status = connector.oauth_status, reauthStates.contains(status) { return false }
        return true
    }

    func startOAuth(connectorId: String) async throws -> URL {
        let body: OAuthStart = try await APIClient.shared.post(path: "mcp/connectors/\(Self.escape(connectorId))/oauth/start", body: EmptyBody())
        guard let raw = body.authorize_url, let url = URL(string: raw) else {
            throw ACIComputersClient.Failure.server("Connector OAuth start returned no authorize URL.")
        }
        return url
    }

    /// install-server.ts: create the connector (or reuse one from an earlier
    /// try), record the install, start OAuth.
    func installServer(appId: String, name: String, serverURL: String) async throws -> (note: String, authorizeURL: URL?) {
        let nameId = name.lowercased()
            .replacingOccurrences(of: "[^a-z0-9]+", with: "-", options: .regularExpression)
            .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
        var connectorId: String
        do {
            let created: Created = try await APIClient.shared.post(
                path: "mcp/connectors",
                body: CreateConnector(name: name, name_id: nameId, url: serverURL, type: "streamable-http")
            )
            connectorId = created.id
        } catch {
            let existing: ConnectorsEnvelope? = try? await APIClient.shared.get(path: "mcp/connectors")
            guard let again = existing?.connectors?.first(where: { $0.url == serverURL })?.id else { throw error }
            connectorId = again
        }
        try await APIClient.shared.put(path: "mcp-app-installs", body: PutInstall(appId: appId, connectorId: connectorId))
        let authorize = try await startOAuth(connectorId: connectorId)
        await refresh()
        return ("Added \(name). Finish sign-in in the new window.", authorize)
    }

    func addByURL(_ raw: String) async throws -> (note: String, authorizeURL: URL?) {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let host = URL(string: trimmed)?.host, !host.isEmpty else {
            throw ACIComputersClient.Failure.server("Enter a full server address, like https://example.com/mcp.")
        }
        return try await installServer(appId: "url:\(host)", name: host, serverURL: trimmed)
    }

    func remove(_ app: InstalledApp) async {
        do {
            // The connector first: it ends the app's subscriptions and its stored sign-in.
            if !app.connectorId.isEmpty {
                try await APIClient.shared.delete(path: "mcp/connectors/\(Self.escape(app.connectorId))")
            }
            try await APIClient.shared.delete(path: "mcp-app-installs/\(Self.escape(app.appId))")
            await refresh()
        } catch {
            notice = Self.friendly(error, "Couldn’t remove \(app.name). Try again.")
        }
    }

    func submissions() async throws -> [Submission] {
        let envelope: SubmissionsEnvelope = try await APIClient.shared.get(path: "miniapps/submissions")
        return envelope.items ?? []
    }

    static func friendly(_ error: Error, _ fallback: String) -> String {
        let message = error.localizedDescription
        return message.isEmpty ? fallback : FriendlyErrorMessage.from(message)
    }

    private static func escape(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-_.~"))) ?? value
    }
}

// MARK: - Pieces

/// The permission select on an installed card.
private struct ACIPermissionMenu: View {
    let app: ACIMcpAppsModel.InstalledApp
    @ObservedObject var model: ACIMcpAppsModel

    var body: some View {
        Menu {
            ForEach(ACIMcpAppsModel.permissionModes, id: \.id) { mode in
                Button {
                    Task { await model.setPermissionMode(app, mode: mode.id) }
                } label: {
                    if app.permissionMode == mode.id { Label(mode.label, systemImage: "checkmark") } else { Text(mode.label) }
                }
            }
        } label: {
            HStack(spacing: 4) {
                Text(ACIMcpAppsModel.modeLabel(app.permissionMode))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                PhIcon("caret-down", size: 12)
            }
            .font(.system(size: 12))
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 8)
            .frame(height: 32)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
        }
        .accessibilityLabel("Permission for \(app.name)")
    }
}

/// AppLogo in the Build tab: the real logo when the name has one.
struct ACIAppLogo: View {
    let name: String

    var body: some View {
        AppLogoView(name: name, size: 40)
    }
}

/// AddByUrlDialog: paste an MCP server address; sign-in follows.
private struct ACIAddByURLSheet: View {
    let onAdd: (String) async throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var url = ""
    @State private var busy = false
    @State private var error: String? = nil
    @FocusState private var focused: Bool

    init(onAdd: @escaping (String) async throws -> Void) {
        self.onAdd = onAdd
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Add by URL")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text("Paste the address of an MCP server. You’ll sign in to it next.")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            }
            TextField("https://example.com/mcp", text: $url)
                .font(.system(size: 15))
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focused)
                .padding(.horizontal, 12)
                .frame(height: 40)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(focused ? Color("TextPrimary") : Color("BorderStrong"), lineWidth: 1))
                .accessibilityLabel("MCP server URL")
            if let error {
                Text(error)
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            }
            HStack(spacing: 8) {
                Spacer()
                Button("Cancel") { dismiss() }
                    .font(.system(size: 14, weight: .medium))
                    .foregroundColor(Color("TextSecondary"))
                    .padding(.horizontal, 14)
                    .frame(height: 36)
                Button { submit() } label: {
                    Text(busy ? "Adding…" : "Add")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundColor(Color("OnAccent"))
                        .padding(.horizontal, 16)
                        .frame(height: 36)
                        .background(Color("AccentPrimary"))
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .disabled(url.trimmingCharacters(in: .whitespaces).isEmpty || busy)
                .opacity(url.trimmingCharacters(in: .whitespaces).isEmpty || busy ? 0.5 : 1)
            }
            Spacer(minLength: 0)
        }
        .padding(20)
        .background(Color("BgPanel").ignoresSafeArea())
        .presentationDetents([.height(260)])
        .presentationDragIndicator(.visible)
        .onAppear { focused = true }
    }

    private func submit() {
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                try await onAdd(url)
                dismiss()
            } catch {
                self.error = ACIMcpAppsModel.friendly(error, "Couldn’t add that server. Check the address and try again.")
            }
        }
    }
}

/// The installed app's detail (DetailModal + AppDrawerBody): logo and source,
/// status, permission, the tools it brings, Use in chat and Remove.
private struct ACIInstalledAppSheet: View {
    let app: ACIMcpAppsModel.InstalledApp
    @ObservedObject var model: ACIMcpAppsModel
    @ObservedObject var connect: DirectoryConnectModel
    let onManageConnectors: () -> Void

    @Environment(\.dismiss) private var dismiss
    @EnvironmentObject private var modeStore: AppModeStore
    /// nil = still loading.
    @State private var tools: [ACIMcpAppsModel.Tool]? = nil
    @State private var toolsFailed = false
    @State private var showAllTools = false

    /// The live row, so a permission change shows straight away.
    private var current: ACIMcpAppsModel.InstalledApp {
        model.apps.first { $0.appId == app.appId } ?? app
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    header
                    status
                    if let description = current.description, !description.isEmpty {
                        Text(description)
                            .font(.system(size: 14))
                            .lineSpacing(4)
                            .foregroundColor(Color("TextSecondary"))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if current.readOnly {
                        Text("This service is connected through Connectors. Manage or disconnect it there.")
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextSecondary"))
                    } else {
                        permission
                        toolList
                    }
                    // The same screen Desktop and the web show, plus the vendor's own views (AppScreenWebView).
                    AppScreenSection(target: AppScreenTarget(
                        app: (current.logoKey ?? current.appId).replacingOccurrences(of: "^(connector:|mcp:)", with: "", options: .regularExpression),
                        name: current.name,
                        connected: current.connected,
                        install: current.readOnly ? nil : current.connectorId
                    ))
                }
                .padding(20)
            }
            Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            HStack(spacing: 8) {
                if current.readOnly {
                    Button("Open Connectors") { dismiss(); onManageConnectors() }
                        .buttonStyle(DirectoryQuietButton())
                } else {
                    Button(holdTitle: "Remove app · can't undo") {
                        Task {
                            await model.remove(current)
                            dismiss()
                        }
                    }
                    .buttonStyle(DirectoryQuietButton())
                }
                Spacer()
                Button("Use in chat") {
                    dismiss()
                    modeStore.selectBarItem(.chats)
                }
                .buttonStyle(DirectoryPrimaryButton())
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
        }
        .background(Color("BgPanel").ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .task {
            guard !current.readOnly else { return }
            do {
                tools = try await model.tools(connectorId: current.connectorId)
            } catch is CancellationError {
            } catch {
                toolsFailed = true
                tools = []
            }
        }
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 16) {
            AppLogoView(id: current.logoKey ?? current.appId, name: current.name, url: current.url, size: 64)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(current.name)
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(2)
                    if current.official { VerifiedMark(size: 15) }
                }
                Text(current.official ? "Official server" : current.readOnly ? "Styled by Allternit" : (current.host ?? "Added by you"))
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
            }
        }
    }

    private var status: some View {
        HStack(spacing: 8) {
            Circle()
                .fill((current.connected ? PolishStatus.ok : .attention).color)
                .frame(width: 8, height: 8)
            Text(current.connected ? "Connected" : "Sign-in expired")
                .font(.system(size: 13))
                .foregroundColor(Color("TextSecondary"))
            Spacer()
            if !current.connected && !current.readOnly {
                Button("Reconnect") {
                    Task {
                        do {
                            let url = try await model.startOAuth(connectorId: current.connectorId)
                            dismiss()
                            connect.signIn = .init(url: url)
                        } catch {
                            model.notice = ACIMcpAppsModel.friendly(error, "Couldn’t start sign-in for \(current.name). Try again.")
                            dismiss()
                        }
                    }
                }
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 10)
                .frame(height: 32)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color("FillNeutral")))
                .buttonStyle(.plain)
            }
        }
    }

    private var permission: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("When the app wants to act")
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
                .padding(.bottom, 4)
            ForEach(ACIMcpAppsModel.permissionModes, id: \.id) { mode in
                Button {
                    Task { await model.setPermissionMode(current, mode: mode.id) }
                } label: {
                    HStack(spacing: 10) {
                        ZStack {
                            Circle().stroke(Color("BorderStrong"), lineWidth: 1).frame(width: 16, height: 16)
                            if current.permissionMode == mode.id {
                                Circle().fill(Color("TextPrimary")).frame(width: 9, height: 9)
                            }
                        }
                        Text(mode.label)
                            .font(.system(size: 13))
                            .foregroundColor(Color("TextPrimary"))
                        Spacer()
                    }
                    .frame(minHeight: 36)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(current.permissionMode == mode.id ? .isSelected : [])
            }
        }
    }

    private var toolList: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 4) {
                Text("What it can do")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                if let tools, !tools.isEmpty {
                    Text("· \(tools.count)")
                        .font(.system(size: 13))
                        .foregroundColor(Color("TextTertiary"))
                }
            }
            if let tools {
                if toolsFailed {
                    note("Couldn’t load the list of tools.")
                } else if tools.isEmpty {
                    note("The list of tools appears after you connect.")
                } else {
                    let shown = showAllTools ? tools : Array(tools.prefix(30))
                    VStack(spacing: 0) {
                        ForEach(Array(shown.enumerated()), id: \.element.id) { index, tool in
                            if index > 0 { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
                            HStack(alignment: .top, spacing: 12) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(tool.name)
                                        .font(.system(size: 13, weight: .medium))
                                        .foregroundColor(Color("TextPrimary"))
                                        .lineLimit(1)
                                    if let description = tool.description, !description.isEmpty {
                                        Text(description)
                                            .font(.system(size: 12))
                                            .foregroundColor(Color("TextSecondary"))
                                            .lineLimit(2)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                effectTag(tool.effect)
                            }
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                        }
                    }
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    if tools.count > 30 && !showAllTools {
                        Button("Show all \(tools.count)") { showAllTools = true }
                            .font(.system(size: 13, weight: .medium))
                            .foregroundColor(Color("TextPrimary"))
                            .underline()
                            .frame(minHeight: 36)
                    }
                }
            } else {
                note("Loading…")
            }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 13))
            .foregroundColor(Color("TextTertiary"))
    }

    /// EffectTag.
    private func effectTag(_ effect: String) -> some View {
        let important = effect == "important"
        return Text(effect == "reads" ? "Reads" : important ? "Important" : "Changes")
            .font(.system(size: 11, weight: .medium))
            .foregroundColor(important ? Color("BgPanel") : Color("TextSecondary"))
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .background(Capsule().fill(important ? Color("TextPrimary") : Color("FillNeutral")))
    }
}

/// Build: the apps you've submitted to the directory, and the docs link.
private struct ACIMcpBuildTab: View {
    @ObservedObject var model: ACIMcpAppsModel
    @State private var mine: [ACIMcpAppsModel.Submission]? = nil
    @State private var loadFailed = false
    /// No computer answered: the one-line computer row, not an error card.
    @State private var needsComputer = false
    @State private var failureLine = "Check your connection and try again."
    /// Inside the docking page (no scroll view of its own).
    var embedded = false
    /// Search text (lowercased), the Filter's status and the View layout.
    var query = ""
    var stateFilter: String? = nil
    var grid = false

    var body: some View {
        if embedded {
            content.task { await load() }
        } else {
            ScrollView { content }.task { await load() }
        }
    }

    private var content: some View {
            VStack(alignment: .leading, spacing: 32) {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Your apps")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    if needsComputer {
                        NeedsComputerLine(text: "Needs a computer")
                    } else if loadFailed {
                        EmptyBox(title: "Couldn’t load your apps",
                                 line: failureLine,
                                 art: .apps,
                                 actionTitle: "Retry",
                                 action: { Task { await load() } })
                    }
                    if let mine {
                        let shown = mine.filter { record in
                            (stateFilter == nil || record.state == stateFilter)
                                && (query.isEmpty || record.submission.name.lowercased().contains(query))
                        }
                        if shown.isEmpty {
                            if !loadFailed && !needsComputer {
                                if mine.isEmpty {
                                    EmptyRowCard(art: .apps, title: "No apps submitted yet",
                                                 hint: "Package one below and it shows up here.")
                                } else {
                                    EmptyRowCard(art: .search, title: "No matches",
                                                 hint: "No submitted apps match this search or filter.")
                                }
                            }
                        } else {
                            LazyVGrid(columns: grid ? [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)] : [GridItem(.flexible())],
                                      spacing: 12) {
                            ForEach(shown) { record in
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack(spacing: 12) {
                                        ACIAppLogo(name: record.submission.name)
                                        Text(record.submission.name)
                                            .font(.system(size: 15, weight: .semibold))
                                            .foregroundColor(Color("TextPrimary"))
                                            .lineLimit(1)
                                        Spacer()
                                        Text(Self.stateLabel(record.state))
                                            .font(.system(size: 12))
                                            .foregroundColor(Color("TextSecondary"))
                                    }
                                    if let reason = record.rejectionReason, !reason.isEmpty {
                                        Text(reason)
                                            .font(.system(size: 12))
                                            .foregroundColor(Color("TextSecondary"))
                                    }
                                }
                                .padding(16)
                                .background(Color("BgPanel"))
                                .clipShape(RoundedRectangle(cornerRadius: 12))
                                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color("BorderSubtle"), lineWidth: 1))
                            }
                            }
                        }
                    } else {
                        RoundedRectangle(cornerRadius: 12)
                            .fill(Color("FillNeutral"))
                            .frame(height: 112)
                            .accessibilityHidden(true)
                    }
                }
                (Text("New to building one? Read the ")
                 + Text("[MCP Apps docs](https://docs.allternit.com/mini-apps)").underline()
                 + Text("."))
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextSecondary"))
                    .tint(Color("TextSecondary"))
            }
            .padding(.horizontal, embedded ? 14 : 24)
            .padding(.vertical, 20)
    }

    private func load() async {
        loadFailed = false
        needsComputer = false
        do {
            mine = try await model.submissions()
        } catch is CancellationError {
        } catch {
            mine = []
            let failure = SettingsLoadFailure.from(error)
            switch failure {
            case .computerOffline:
                // Nothing to show until a computer answers: the one-line row.
                needsComputer = true
            case .offline:
                loadFailed = true
                failureLine = "Check your connection and try again."
            default:
                loadFailed = true
                failureLine = failure.message
            }
        }
    }

    /// mini-apps-model.ts `pipelineProgress` labels.
    static func stateLabel(_ state: String) -> String {
        switch state {
        case "draft": return "Draft"
        case "in_review": return "In review"
        case "rejected": return "Rejected"
        case "approved": return "Approved"
        case "published": return "Published"
        default: return state.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }
}

// MARK: - Runtime screens (contract A)

/// A runtime that has its own screen (`look`), as an entry in MCP Apps. Derived
/// on the phone from `GET /api/v1/runtimes`; no new route.
enum RuntimeScreens {
    enum State { case installed, discover }

    struct Entry: Identifiable, Equatable {
        var id: String { "runtime:\(runtimeId)" }
        let runtimeId: String
        let name: String
        let vendor: String
        let looks: [String]
        let defaultLook: String
        let liveApp: Bool
        let state: State

        var looksLabel: String {
            looks.map { $0 == "desktop" ? "Desktop" : "Terminal" }.joined(separator: " · ")
        }
    }

    /// Runtime ids the user's bots run on.
    static func botRuntimeIds(_ agents: [AgentRecord], in runtimes: [RuntimeEntry]) -> Set<String> {
        var out = Set<String>()
        for agent in agents {
            let brain = RuntimeRegistry.resolveRuntime(agent.config?["botBrain"]?.jObject ?? [:], in: runtimes)
            if let id = brain["runtime"]?.jString { out.insert(id) }
        }
        return out
    }

    /// The contract rule: skip a runtime with no look; `looks` terminal then
    /// desktop; installed when the host reports it or a bot uses it.
    static func entries(_ runtimes: [RuntimeEntry], installed: [String: RuntimeInstallState]?, botRuntimeIds: Set<String>) -> [Entry] {
        runtimes.compactMap { r in
            var looks = RuntimeLookTokens.looks(r)
            if looks.isEmpty, case .object(let o)? = r.look, o["pack"] != nil {
                looks = [r.defaultLook]
            }
            guard !looks.isEmpty else { return nil }
            let isInstalled = installed?[r.id]?.installed == true || botRuntimeIds.contains(r.id)
            return Entry(runtimeId: r.id, name: r.name, vendor: r.vendor, looks: looks,
                         defaultLook: looks.contains(r.defaultLook) ? r.defaultLook : looks[0],
                         liveApp: r.hasLiveApp, state: isInstalled ? .installed : .discover)
        }
    }

    /// Starts a chat on the runtime through the existing path (the picked
    /// runtime, then `.shellNewChatOnRuntime`). Returns the refusal text, or nil.
    @MainActor
    static func open(runtimeId: String, registry: RuntimeRegistryStore, chat: ChatRuntimeStore) -> String? {
        guard let r = registry.runtime(runtimeId) else { return "This runtime isn't in the list anymore." }
        if let message = chat.availability(r, installed: registry.installed).message(r.name) { return message }
        Haptics.selection()
        chat.runtimeId = r.id
        NotificationCenter.default.post(name: .shellNewChatOnRuntime, object: nil)
        return nil
    }
}

// MARK: - Make an MCP app (F)

/// The first card on MCP Apps: describe an app and Gizzi builds its MCP
/// server and screen in a new chat.
struct MakeMcpAppCard: View {
    let onOpen: () -> Void

    var body: some View {
        Button(action: { Haptics.light(); onOpen() }) {
            HStack(spacing: 14) {
                Image(systemName: "plus")
                    .font(.system(size: 18, weight: .medium))
                    .foregroundColor(Color("BgPrimary"))
                    .frame(width: 52, height: 52)
                    .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("TextPrimary")))
                VStack(alignment: .leading, spacing: 3) {
                    Text("Make an MCP app")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text("Describe it. Gizzi builds the server and its screen in a chat.")
                        .font(.system(size: 12.5))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color("TextTertiary"))
            }
            .padding(14)
            .background(RoundedRectangle(cornerRadius: 20, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(Color("BorderSubtle"), style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Make an MCP app")
        .accessibilityHint("Describe an app and Gizzi builds it in a new chat")
        .accessibilityAddTraits(.isButton)
    }
}

/// The maker: a description, three starting points, and Build it, which
/// starts a new chat with the prompt in the composer (the shell's New chat
/// path plus OnboardingStore.pendingPrompt).
struct McpAppMakerSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @FocusState private var focused: Bool

    private static let starts: [(title: String, line: String)] = [
        ("Issue board", "An issue board with To do, Doing and Done columns I can drag cards between"),
        ("Sales chart", "A sales chart that shows revenue by month and lets me switch between regions"),
        ("Order tracker", "An order tracker that lists orders with their status and lets me mark one shipped"),
    ]

    static func prompt(_ description: String) -> String {
        let d = description.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return "Make an MCP app: \(d). Build the MCP server and its screen (MCP Apps UI) so it opens in this chat."
    }

    private var ready: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Text("Make an MCP app")
                        .font(.system(size: 22, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text("Say what the app should show and do. Gizzi writes the MCP server and the screen that opens in the chat.")
                        .font(.system(size: 14))
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                    TextField("An app that…", text: $text, axis: .vertical)
                        .lineLimit(3...6)
                        .font(.system(size: 15))
                        .focused($focused)
                        .padding(12)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color("BgPanel")))
                        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                        .accessibilityLabel("Describe the app")
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(Self.starts, id: \.title) { start in
                                Button {
                                    Haptics.selection()
                                    text = start.line
                                } label: {
                                    Text(start.title)
                                        .font(.system(size: 13))
                                        .foregroundColor(Color("TextPrimary"))
                                        .padding(.horizontal, 12)
                                        .frame(minHeight: 32)
                                        .background(Capsule().fill(Color("FillNeutral")))
                                }
                                .buttonStyle(.plain)
                                .accessibilityHint("Fills in a starting description")
                            }
                        }
                    }
                    Button(action: build) {
                        Text("Build it")
                            .font(.system(size: 15, weight: .medium))
                            .foregroundColor(Color("BgPrimary"))
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(Capsule().fill(Color("TextPrimary")))
                            .opacity(ready ? 1 : 0.4)
                    }
                    .buttonStyle(.plain)
                    .disabled(!ready)
                    Text("Starts a new chat. Nothing runs until you send it.")
                        .font(.footnote)
                        .foregroundColor(Color("TextTertiary"))
                }
                .padding(20)
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Cancel") { dismiss() } } }
            .onAppear { focused = true }
        }
        .presentationDetents([.medium, .large])
    }

    private func build() {
        guard ready else { return }
        Haptics.medium()
        let prompt = Self.prompt(text)
        dismiss()
        // The shell opens a fresh chat, then the composer takes the prompt.
        NotificationCenter.default.post(name: .composerNewItem, object: nil)
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(350))
            OnboardingStore.shared.pendingPrompt = prompt
        }
    }
}


/// A soft, stable tint per app name for the large-icon card tile.
enum McpAppTint {
    static func color(for name: String) -> Color {
        var h: UInt32 = 5381
        for u in name.lowercased().unicodeScalars { h = (h &* 33) &+ u.value }
        return Color(hue: Double(h % 360) / 360, saturation: 0.22, brightness: 0.97)
    }
}
