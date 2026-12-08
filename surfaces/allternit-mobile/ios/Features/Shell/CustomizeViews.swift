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

/// Every Catalog entry point uses the same full native screen. The former
/// four-kind sheet hid Commands, CLI tools, MCP Apps, Webhooks, Sources and Publish.
struct CustomizeSheet: View {
    var isSidebarOpen: Binding<Bool>?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        CustomizeScreen(isSidebarOpen: isSidebarOpen ?? .constant(false))
            .toolbar {
                if isSidebarOpen == nil {
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Done") { dismiss() }
                    }
                }
            }
    }
}

/// The ranked sections from the previous Catalog route, retained in the
/// full native screen. Only server ranking facts decide membership.
struct CatalogDiscoverySections: View {
    var groups: [String] = ["apps", "skills"]
    var query: String = ""
    @State private var entries: [CatalogEntry] = []
    @State private var trending: [CatalogEntry] = []
    @State private var fresh: [CatalogEntry] = []
    @State private var loading = true
    @State private var failure: String?
    @State private var retry = 0
    @State private var connectedIDs: Set<String> = []

    private var ranked: [CatalogEntry] {
        entries.filter { $0.popularity > 0 }.sorted {
            $0.popularity != $1.popularity ? $0.popularity > $1.popularity : $0.name.localizedCompare($1.name) == .orderedAscending
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            if query.trimmingCharacters(in: .whitespaces).isEmpty {
                shelf("Most used", Array(ranked.prefix(8)))
                shelf("Popular", Array(ranked.dropFirst(8).prefix(12)))
                shelf("Trending", trending.filter(\.trending))
                shelf("New", fresh.filter(\.isNew))
            } else {
                shelf("Catalog results", entries)
                if !loading && failure == nil && entries.isEmpty {
                    Text("No Catalog entries match your search.").foregroundStyle(Color("TextSecondary"))
                }
            }
            if loading && entries.isEmpty {
                ProgressView("Loading the Catalog").frame(maxWidth: .infinity)
            } else if let failure, entries.isEmpty {
                FriendlyInlineStateView(style: .error, icon: "wifi.exclamationmark", title: "The Catalog did not load", message: failure)
                Button("Try again") { retry += 1 }
            }
            VStack(alignment: .leading, spacing: 8) {
                Text("Build for the Catalog").font(.headline)
                Text("List your connector or plugin and reach everyone using Gizzi.")
                    .font(.subheadline).foregroundStyle(Color("TextSecondary"))
                Link("Developer docs", destination: URL(string: "https://docs.allternit.com")!)
                    .font(.subheadline.weight(.medium))
            }
        }
        .task(id: "\(groups.joined(separator: ","))|\(query)|\(retry)") { await load() }
    }

    @ViewBuilder private func shelf(_ title: String, _ list: [CatalogEntry]) -> some View {
        if !list.isEmpty {
            VStack(alignment: .leading, spacing: 12) {
                Text(title).font(.system(size: 15, weight: .semibold)).accessibilityAddTraits(.isHeader)
                ForEach(query.isEmpty ? Array(list.prefix(4)) : list) { entry in
                    NavigationLink {
                        CatalogDetailView(entry: entry, isConnected: connectedIDs.contains(entry.connectId), onChanged: { retry += 1 })
                    } label: {
                        HStack(spacing: 12) {
                            CatalogLogo(name: entry.name, url: entry.iconURL, size: 36)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(entry.name).font(.subheadline.weight(.medium)).foregroundStyle(Color("TextPrimary"))
                                Text(entry.blurb.isEmpty ? entry.byline : entry.blurb)
                                    .font(.caption).foregroundStyle(Color("TextSecondary")).lineLimit(2)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right").font(.caption).foregroundStyle(Color("TextSecondary"))
                        }
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    @MainActor private func load() async {
        loading = true
        failure = nil
        func page(_ sort: CatalogSort, limit: Int) async throws -> [CatalogEntry] {
            var result: [CatalogEntry] = []
            for group in groups {
                try Task.checkCancellation()
                result += try await CatalogClient.page(group: group, q: query, sort: sort, limit: limit).entries
            }
            return result
        }
        do {
            if !query.isEmpty { try await Task.sleep(for: .milliseconds(250)) }
            if let yours = try? await ConnectorsClient().listConnectors() {
                connectedIDs = Set(yours.filter(\.isConnected).map(\.id))
            }
            async let a = page(.popular, limit: 60), b = page(.trending, limit: 24), c = page(.new, limit: 24)
            let values = try await (a, b, c)
            try Task.checkCancellation()
            (entries, trending, fresh) = values
        } catch is CancellationError {
            return
        } catch {
            failure = ConnectionsClient.describe(error)
        }
        loading = false
    }
}
