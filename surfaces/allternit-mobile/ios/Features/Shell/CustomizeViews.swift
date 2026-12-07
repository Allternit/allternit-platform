import SwiftUI

/// "Show in rail" choices per mode (allternit-ai src/shell/rail/rail-tabs.ts):
/// which of the mode's rail tabs the drawer shows. Same keys and tab ids as
/// the web (there in localStorage, here in UserDefaults), so the contract
/// reads the same; choices are per device on both.
@MainActor
final class RailTabsStore: ObservableObject {
    static let shared = RailTabsStore()

    enum TabMode: String {
        case home, code, browser

        var storageKey: String {
            switch self {
            case .home: return "allternit-home-rail-tabs"
            case .code: return "allternit-code-rail-tabs"
            case .browser: return "allternit-browser-rail-tabs"
            }
        }
    }

    struct Tab: Identifiable, Hashable {
        let id: String
        let label: String
        let icon: String
    }

    /// The tabs the phone drawer can show per mode (PhoneDrawer PHONE_TABS,
    /// limited to the rows iOS has).
    static func tabs(for mode: TabMode) -> [Tab] {
        switch mode {
        case .home:
            return [
                Tab(id: "projects", label: "Projects", icon: "folder"),
                Tab(id: "artifacts-library", label: "Artifacts", icon: "doc.text"),
                Tab(id: "automation-tasks", label: "Automation Tasks", icon: "clock"),
                Tab(id: "customize", label: "Catalog", icon: "slider.horizontal.3"),
            ]
        case .code:
            return [
                Tab(id: "projects", label: "Projects", icon: "folder"),
                Tab(id: "artifacts-library", label: "Artifacts", icon: "doc.text"),
                Tab(id: "code-automations", label: "Automation Tasks", icon: "clock"),
            ]
        case .browser:
            return [
                Tab(id: "mini-apps", label: "MCP Apps", icon: "macwindow"),
                Tab(id: "computers", label: "Computers", icon: "desktopcomputer"),
                Tab(id: "site-apis", label: "Teach", icon: "record.circle"),
            ]
        }
    }

    @Published private var saved: [TabMode: [String: Bool]] = [:]
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        for mode in [TabMode.home, .code, .browser] {
            if let data = defaults.string(forKey: mode.storageKey)?.data(using: .utf8),
               let decoded = try? JSONDecoder().decode([String: Bool].self, from: data) {
                saved[mode] = decoded
            }
        }
    }

    /// Default: every tab shows (rail-tabs DEFAULTS for the phone's tabs).
    func isVisible(_ id: String, in mode: TabMode) -> Bool {
        saved[mode]?[id] ?? true
    }

    func toggle(_ id: String, in mode: TabMode) {
        var map = saved[mode] ?? [:]
        map[id] = !isVisible(id, in: mode)
        saved[mode] = map
        if let data = try? JSONEncoder().encode(map), let json = String(data: data, encoding: .utf8) {
            defaults.set(json, forKey: mode.storageKey)
        }
    }

    func anyHidden(in mode: TabMode) -> Bool {
        Self.tabs(for: mode).contains { !isVisible($0.id, in: mode) }
    }
}

/// Catalog (allternit-ai src/views/catalog/CatalogView.tsx): the one screen
/// behind Settings › Catalog and ACI's Catalog view. Title "Catalog", the
/// A://TERNIT CATALOG lockup panel ("Everything Gizzi can use"), the
/// All / Connectors / Skills / Plugins tabs, then the web's sections in the
/// web's order: Your connections, Most used, Popular, Trending, New,
/// Categories, and the "Build for the Catalog" card. Sections come from the
/// same server facts as the web (`buildCatalogSections`: popularity rank,
/// `trending`, `is_new`). A section with no data is absent. Rows open
/// `CatalogDetailView`. MCP servers and webhooks stay under Manage.
/// (The type keeps its old name: Settings and the history sidebar present it.)
/// `isSidebarOpen` set = pushed as an ACI view (☰ bar button, no Done).
struct CustomizeSheet: View {
    var isSidebarOpen: Binding<Bool>?
    @Environment(\.dismiss) private var dismiss
    @ObservedObject private var auth = AuthManager.shared

    private enum Kind: String, CaseIterable { case all = "All", connectors = "Connectors", skills = "Skills", plugins = "Plugins" }

    /// Web MOST_USED_COUNT.
    private static let mostUsedCount = 8

    @State private var kind: Kind = .all
    @State private var interactiveOnly = false
    @State private var search = ""
    @State private var category: String?
    @State private var base: [CatalogEntry] = []
    @State private var trendingList: [CatalogEntry] = []
    @State private var freshList: [CatalogEntry] = []
    @State private var results: [CatalogEntry] = []
    @State private var yours: [Connector] = []
    @State private var isLoading = false
    @State private var loadError: String?
    private let connectorsClient = ConnectorsClient()

    private var groups: [String] {
        switch kind {
        case .all: return ["apps", "skills"]
        case .connectors: return ["apps"]
        case .skills: return ["skills"]
        case .plugins: return []
        }
    }
    private var isBrowsing: Bool {
        search.trimmingCharacters(in: .whitespaces).isEmpty && category == nil
    }
    private var connectedIds: Set<String> { Set(yours.filter(\.isConnected).map(\.id)) }

    // buildCatalogSections (views/catalog/catalog-sections.ts)
    private var ranked: [CatalogEntry] {
        base.filter { $0.popularity > 0 }.sorted { $0.popularity != $1.popularity ? $0.popularity > $1.popularity : $0.name.localizedCompare($1.name) == .orderedAscending }
    }
    private var mostUsed: [CatalogEntry] { Array(ranked.prefix(Self.mostUsedCount)) }
    private var popular: [CatalogEntry] { Array(ranked.dropFirst(Self.mostUsedCount).prefix(12)) }
    private var trending: [CatalogEntry] { trendingList.filter(\.trending) }
    private var fresh: [CatalogEntry] { freshList.filter(\.isNew) }
    private var categories: [(name: String, count: Int)] {
        var counts: [String: Int] = [:]
        for e in base { if let c = e.categories.first { counts[c, default: 0] += 1 } }
        return counts.sorted { $0.key.localizedCompare($1.key) == .orderedAscending }.map { (name: $0.key, count: $0.value) }
    }

    var body: some View {
        NavigationStack {
            DockingTitleList(title: "Catalog") {
                if !auth.isSignedIn && !auth.isSkippingAuth {
                    FriendlyStateView(style: .empty, icon: "person.crop.circle", title: "Sign in to browse the Catalog",
                                      message: "Skills, connectors and plugins belong to your account.",
                                      actionTitle: "Sign in", action: {
                                          dismiss()
                                          auth.isPresentingAuth = true
                                      })
                        .listRowBackground(Color.clear)
                } else {
                    controls
                    if kind == .plugins {
                        Section {
                            NavigationLink { CapabilitiesSettingsView(kind: .plugin) } label: { Label("Your plugins", image: "ph-puzzle-piece") }
                        } footer: { Text("Plugins bring Gizzi into Word, Excel and more, right where you work.") }
                    } else {
                        if isBrowsing { hero; sections } else { resultsSection }
                    }
                    if isBrowsing && kind != .plugins { buildCard }
                    Section("Manage") {
                        NavigationLink { CapabilitiesSettingsView(kind: .skill) } label: { Label("Skills", image: "ph-book-open") }
                        NavigationLink { CapabilitiesSettingsView(kind: .plugin) } label: { Label("Plugins", image: "ph-puzzle-piece") }
                        NavigationLink { McpServersSettingsView() } label: { Label("MCP servers", image: "ph-cpu") }
                        NavigationLink { WebhooksSettingsView() } label: { Label("Webhooks", image: "ph-webhooks-logo") }
                    }
                }
            }
            .navigationTitle("Catalog")
            .navigationBarTitleDisplayMode(.inline)
            .modifier(CatalogChrome(isSidebarOpen: isSidebarOpen, done: { dismiss() }))
            .task(id: "\(kind.rawValue)|\(interactiveOnly)") { await loadSections() }
            .task(id: "\(kind.rawValue)|\(interactiveOnly)|\(search)|\(category ?? "")") { await loadResults() }
        }
    }

    // MARK: Controls

    private var controls: some View {
        Section {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").foregroundColor(Color("TextSecondary"))
                TextField("Search the Catalog", text: $search).textInputAutocapitalization(.never).autocorrectionDisabled()
                if !search.isEmpty {
                    Button { search = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain).foregroundColor(Color("TextSecondary")).accessibilityLabel("Clear search")
                }
            }
            Picker("Show", selection: $kind) {
                ForEach(Kind.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            Toggle("Interactive", isOn: $interactiveOnly)
            if let category {
                Button { self.category = nil } label: {
                    Label("\(category)  \u{2715}", systemImage: "line.3.horizontal.decrease")
                }
            }
        }
    }

    /// CatalogHero `all` copy (CatalogHero.tsx COPY): lockup, title, line.
    private var hero: some View {
        let copy: (lockup: String, title: String, line: String) = {
            switch kind {
            case .connectors: return ("A://TERNIT CONNECTORS", "Connect the apps you already use", "Once connected, Gizzi can read and act in them for you.")
            case .skills: return ("A://TERNIT SKILLS", "Teach Gizzi how you work", "A skill is a short instruction file. Add one and Gizzi follows it every time.")
            default: return ("A://TERNIT CATALOG", "Everything Gizzi can use", "Connect your apps, add skills and install plugins, all in one place.")
            }
        }()
        return Section {
            VStack(alignment: .leading, spacing: 6) {
                // The Desktop Catalog's hero loop (Reduce Motion: its poster).
                ACICardPreview(id: "catalog")
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color("BorderSubtle"), lineWidth: 1))
                    .padding(.bottom, 8)
                    .accessibilityHidden(true)
                // The real A://TERNIT pixel wordmark, not typed text.
                PixelWordmark(height: 11, suffix: String(copy.lockup.dropFirst("A://TERNIT ".count)), ink: Color("TextSecondary"))
                    .accessibilityLabel(copy.lockup)
                Text(copy.title).font(.title3.weight(.semibold)).foregroundColor(Color("TextPrimary"))
                Text(copy.line).font(.subheadline).foregroundColor(Color("TextSecondary"))
            }
            .padding(.vertical, 6)
            .accessibilityElement(children: .combine)
        }
    }

    // MARK: Sections

    @ViewBuilder private var sections: some View {
        let mine = yours.filter(\.isConnected)
        if !mine.isEmpty && kind != .skills {
            Section("Your connections") {
                ForEach(mine.prefix(3)) { c in
                    entryLink(CatalogEntry.stub(c), connected: true, subtitle: c.connection.account.map { "Connected \u{00B7} \($0)" } ?? "Connected")
                }
            }
        }
        listSection("Most used", mostUsed, shown: 4)
        listSection("Popular", popular, shown: 4)
        listSection("Trending", trending, shown: 3)
        listSection("New", fresh, shown: 3)
        if !categories.isEmpty {
            Section("Categories") {
                ForEach(categories, id: \.name) { c in
                    Button { category = c.name } label: {
                        HStack {
                            Text(c.name).foregroundColor(Color("TextPrimary"))
                            Spacer()
                            Text("\(c.count) listed").font(.caption).foregroundColor(Color("TextSecondary"))
                            Image(systemName: "chevron.right").font(.caption).foregroundColor(Color("TextSecondary"))
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        if isLoading && base.isEmpty {
            HStack { Spacer(); ProgressView(); Spacer() }.listRowBackground(Color.clear)
        } else if let loadError, base.isEmpty {
            FriendlyStateView(style: .error, icon: "wifi.exclamationmark", title: "The Catalog did not load",
                              message: loadError, actionTitle: "Try again", action: { Task { await loadSections() } })
                .listRowBackground(Color.clear)
        } else if base.isEmpty && !isLoading {
            FriendlyStateView(style: .empty, icon: "square.grid.2x2", title: "The Catalog is empty",
                              message: "Nothing is listed right now. Check back soon.")
                .listRowBackground(Color.clear)
        }
    }

    /// "Build for the Catalog" card + the trust line (CatalogView.tsx).
    @ViewBuilder private var buildCard: some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                Label("Build for the Catalog", systemImage: "square.grid.2x2").font(.subheadline.weight(.medium))
                    .foregroundColor(Color("TextPrimary"))
                Text("List your connector or plugin and reach everyone using Gizzi.")
                    .font(.footnote).foregroundColor(Color("TextSecondary"))
                if let docs = URL(string: "https://docs.allternit.com") {
                    Link("Developer docs", destination: docs).font(.footnote.weight(.medium))
                }
            }
            .padding(.vertical, 4)
        } footer: {
            Text("Only use connectors from developers you trust. Allternit does not control which tools developers make available.")
        }
    }

    @ViewBuilder private func listSection(_ title: String, _ entries: [CatalogEntry], shown: Int) -> some View {
        if !entries.isEmpty {
            Section(title) { ForEach(entries.prefix(shown)) { entryLink($0, connected: connectedIds.contains($0.connectId)) } }
        }
    }

    @ViewBuilder private var resultsSection: some View {
        Section(category ?? "Results") {
            if results.isEmpty {
                Text(isLoading ? "Searching\u{2026}" : "Nothing matches.").foregroundColor(Color("TextSecondary"))
            } else {
                ForEach(results) { entryLink($0, connected: connectedIds.contains($0.connectId)) }
            }
        }
    }

    private func entryLink(_ e: CatalogEntry, connected: Bool, subtitle: String? = nil) -> some View {
        NavigationLink {
            CatalogDetailView(entry: e, isConnected: connected, onChanged: { Task { await loadYours() } })
        } label: {
            HStack(spacing: 12) {
                CatalogLogo(name: e.name, url: e.iconURL, size: 32)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 5) {
                        Text(e.name).font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary")).lineLimit(1)
                        if e.isVerified { Image(systemName: "checkmark.seal").font(.caption).foregroundColor(Color("TextSecondary")).accessibilityLabel("Verified") }
                        if e.interactive {
                            Text("Interactive").font(.caption2.weight(.medium)).foregroundColor(Color("TextSecondary"))
                                .padding(.horizontal, 6).padding(.vertical, 1)
                                .overlay(Capsule().stroke(Color("BorderSubtle"), lineWidth: 1))
                        }
                    }
                    if !e.blurb.isEmpty {
                        Text(e.blurb).font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(1)
                    }
                    Text(subtitle ?? e.byline).font(.caption2).foregroundColor(Color("TextSecondary")).lineLimit(1)
                }
            }
        }
    }

    // MARK: Loading

    @MainActor private func loadYours() async {
        if let all = try? await connectorsClient.listConnectors() { yours = all }
    }

    @MainActor private func loadSections() async {
        guard auth.isSignedIn || auth.isSkippingAuth, !groups.isEmpty else { return }
        isLoading = true
        loadError = nil
        await loadYours()
        // The web loads Apps by popularity, then Trending and New (limit 24);
        // Skills ride along on the All and Skills tabs.
        func load(_ sort: CatalogSort, limit: Int) async throws -> [CatalogEntry] {
            var out: [CatalogEntry] = []
            for g in groups { out += try await CatalogClient.page(group: g, interactive: interactiveOnly, sort: sort, limit: limit).entries }
            return out
        }
        do {
            async let a = load(.popular, limit: 60), b = load(.trending, limit: 24), c = load(.new, limit: 24)
            (base, trendingList, freshList) = try await (a, b, c)
        } catch is CancellationError {
        } catch {
            loadError = ConnectionsClient.describe(error)
        }
        isLoading = false
    }

    @MainActor private func loadResults() async {
        guard !isBrowsing, auth.isSignedIn || auth.isSkippingAuth else { results = []; return }
        isLoading = true
        // Debounce typing: the task is cancelled when the text changes.
        try? await Task.sleep(nanoseconds: 250_000_000)
        guard !Task.isCancelled else { return }
        var out: [CatalogEntry] = []
        for g in groups {
            if let page = try? await CatalogClient.page(group: g, q: search, category: category, interactive: interactiveOnly, limit: 40) {
                out += page.entries
            }
        }
        guard !Task.isCancelled else { return }
        results = out
        isLoading = false
    }
}

private extension CatalogEntry {
    /// A connected connector the Catalog has not loaded yet: enough to show a row and open its page.
    static func stub(_ c: Connector) -> CatalogEntry {
        CatalogEntry(id: c.id, name: c.name, blurb: c.description ?? "")
    }
}

/// Bar for the shared Catalog screen: Done as a sheet, ☰ as an ACI view.
private struct CatalogChrome: ViewModifier {
    let isSidebarOpen: Binding<Bool>?
    let done: () -> Void

    func body(content: Content) -> some View {
        if let isSidebarOpen {
            content.toolbar {
                ToolbarItem(placement: .navigationBarLeading) {
                    Button { isSidebarOpen.wrappedValue = true } label: { Image(systemName: "line.3.horizontal") }
                        .accessibilityLabel("Menu")
                }
            }
        } else {
            content
                .dockSheetBar(trailingText: true)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done", action: done) } }
        }
    }
}
