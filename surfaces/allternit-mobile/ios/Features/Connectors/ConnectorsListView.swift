import SwiftUI
import SafariServices

/// The composer "+" button's destination — a real connector browser/manager
/// backed entirely by `GET/POST/DELETE /api/v1/connectors*`
/// (`ConnectorsClient`). No attachments, no tool-access toggles: those have
/// no real backend behind them (see the iOS UI polish plan) and aren't built
/// here. Every affordance in this screen calls a real endpoint and renders
/// exactly what it says back — including the honest "not mapped yet" states
/// the backend already returns for most of the 181-entry catalog.
struct ConnectorsListView: View {
    @Environment(\.dismiss) private var dismiss

    /// A connector to start connecting as soon as the list loads (Settings ›
    /// Connections › More). nil = the plain browser, no change in behaviour.
    var initialConnectorId: String? = nil
    @State private var didStartInitial = false

    @State private var connectors: [Connector] = []
    @State private var isLoading = false
    @State private var loadError: String? = nil
    @State private var searchText = ""
    @State private var isConnectPresented = false
    /// "Who can use this" for a connected connector (team map flag on).
    @State private var whoCanUse: TeamAppRef? = nil

    /// Set while a connect/disconnect call for that id is in flight, so its
    /// row shows a spinner instead of the action button.
    @State private var pendingConnectorId: String? = nil

    /// `authorization_required` responses open here (SFSafariViewController);
    /// wrapped because `URL` isn't `Identifiable`.
    @State private var authorizationURL: IdentifiableURL? = nil
    /// Any other status/message the backend returned, shown verbatim.
    @State private var statusAlert: StatusAlert? = nil
    /// `api_key_required` responses prompt here instead of failing silently.
    @State private var apiKeyPrompt: Connector? = nil
    @State private var apiKeyInput = ""

    private let client = ConnectorsClient()

    private struct IdentifiableURL: Identifiable {
        let url: URL
        var id: String { url.absoluteString }
    }

    private struct StatusAlert: Identifiable {
        let title: String
        let message: String
        var id: String { title + message }
    }

    private var filtered: [Connector] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return connectors }
        return connectors.filter {
            $0.name.localizedCaseInsensitiveContains(query)
                || ($0.category ?? "").localizedCaseInsensitiveContains(query)
                || ($0.description ?? "").localizedCaseInsensitiveContains(query)
        }
    }

    /// "N connected" (connected ones only); nil while loading, errored or none.
    private var barSubtitle: String? {
        guard !isLoading, loadError == nil else { return nil }
        let n = connectors.filter(\.isConnected).count
        return n > 0 ? "\(n) connected" : nil
    }

    var body: some View {
        NavigationStack {
            // Dot title that docks into the bar on scroll (UI feedback I16).
            DockingTitleScrollView(title: "Connectors", barSubtitle: barSubtitle, chrome: .navigationBar) {
                searchBar
                Divider().background(Color("BorderSubtle"))
                // Meetings: the calendar step, until a calendar is connected.
                MeetingsConnectorsPrompt()
                content
            }
            .refreshable { await loadConnectors() }
            .background(Color("BgPrimary"))
            .navigationTitle("Connectors")
            .navigationBarTitleDisplayMode(.inline)
            .sheet(isPresented: $isConnectPresented) { ConnectComputerSheet() }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Close") { dismiss() }
                }
            }
            .task { await loadConnectors() }
            .sheet(item: $whoCanUse) { app in TeamWhoCanUseHost(app: app) }
            .sheet(item: $authorizationURL) { item in
                SafariView(url: item.url)
                    .onDisappear { Task { await loadConnectors() } }
            }
            .alert(item: $statusAlert) { alert in
                Alert(title: Text(alert.title), message: Text(alert.message), dismissButton: .default(Text("OK")))
            }
            .alert("API Key", isPresented: apiKeyPromptBinding, presenting: apiKeyPrompt) { connector in
                TextField("API key", text: $apiKeyInput)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                Button("Connect") {
                    let key = apiKeyInput
                    apiKeyInput = ""
                    Task { await performConnect(connector, apiKey: key) }
                }
                Button("Cancel", role: .cancel) { apiKeyInput = "" }
            } message: { connector in
                Text("Enter an API key for \(connector.name).")
            }
        }
    }

    private var apiKeyPromptBinding: Binding<Bool> {
        Binding(get: { apiKeyPrompt != nil }, set: { if !$0 { apiKeyPrompt = nil } })
    }

    // MARK: - Search

    private var searchBar: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .font(.subheadline)
                .foregroundColor(Color("TextSecondary"))
            TextField("Search connectors", text: $searchText)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            if !searchText.isEmpty {
                Button(action: { searchText = "" }) {
                    Image(systemName: "xmark.circle.fill")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(Color("BgSecondary"))
        .cornerRadius(10)
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if isLoading && connectors.isEmpty {
            HStack {
                Spacer()
                ProgressView().padding(.top, 40)
                Spacer()
            }
        } else if let loadError, connectors.isEmpty {
            FriendlyStateView(
                style: .offline,
                icon: "wifi.slash",
                title: "Couldn't load connectors",
                message: FriendlyErrorMessage.from(loadError),
                actionTitle: "Retry",
                action: { Task { await loadConnectors() } }
            )
            .frame(maxWidth: .infinity)
        } else if filtered.isEmpty {
            if searchText.isEmpty {
                FriendlyStateView(
                    style: .empty,
                    icon: "puzzlepiece.extension",
                    title: "No connectors available",
                    message: "Add a connector to link external accounts and services.",
                    actionTitle: "Connect",
                    action: { isConnectPresented = true },
                    art: .connectScene,
                    size: .panel
                )
                .frame(maxWidth: .infinity)
            } else {
                FriendlyStateView(
                    style: .empty,
                    icon: "magnifyingglass",
                    title: "No matches",
                    message: "No connectors match your search.",
                    art: .search
                )
                .frame(maxWidth: .infinity)
            }
        } else {
            LazyVStack(spacing: 0) {
                ForEach(filtered) { connector in
                    connectorRow(connector)
                    Divider().background(Color("BorderSubtle")).padding(.leading, 68)
                }
            }
        }
    }

    private func connectorRow(_ connector: Connector) -> some View {
        HStack(spacing: 12) {
            AppLogoView(id: connector.id, name: connector.name, url: connector.baseURL, size: 40)

            VStack(alignment: .leading, spacing: 2) {
                Text(connector.name)
                    .font(.subheadline)
                    .fontWeight(.semibold)
                    .foregroundColor(Color("TextPrimary"))
                if let category = connector.category {
                    Text(category)
                        .font(.caption2)
                        .foregroundColor(Color("TextSecondary"))
                }
                if let description = connector.description {
                    Text(description)
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(2)
                }
            }

            Spacer(minLength: 8)

            ConnectionHardware(state: pendingConnectorId == connector.id ? .connecting : connector.isConnected ? .connected : .available, compact: true)
            VStack(alignment: .trailing, spacing: 4) {
                actionButton(connector)
                if connector.isConnected && TeamMapFlag.isOn {
                    Button("Who can use this") {
                        whoCanUse = TeamAppRef(kind: "connector", ref: connector.id, name: connector.name)
                    }
                    .font(.caption)
                    .frame(minHeight: 44)
                    .buttonStyle(.borderless)
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
    }

    @ViewBuilder
    private func actionButton(_ connector: Connector) -> some View {
        if pendingConnectorId == connector.id {
            ProgressView().frame(width: 72, height: 30)
        } else if connector.isConnected {
            Button(holdRole: .destructive, irreversible: true, action: { Task { await performDisconnect(connector) } }) {
                Text("Connected")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Theme.statusSuccess)
                    .padding(.horizontal, 12)
                    .frame(height: 30)
                    .background(Theme.statusSuccess.opacity(0.12))
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
        } else if connector.connectable {
            Button(action: { Task { await performConnect(connector, apiKey: nil) } }) {
                Text("Connect")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(.black)
                    .padding(.horizontal, 14)
                    .frame(height: 30)
                    .background(Color("AccentPrimary"))
                    .clipShape(Capsule())
            }
            .buttonStyle(.plain)
        } else {
            Text("Unavailable")
                .font(.system(size: 12, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 12)
        }
    }

    // MARK: - Actions

    @MainActor
    private func loadConnectors() async {
        if connectors.isEmpty { isLoading = true }
        loadError = nil
        do {
            connectors = try await client.listConnectors()
            await startInitialConnectIfNeeded()
        } catch is CancellationError {
            // View disappeared mid-flight — keep current state.
        } catch {
            loadError = error.localizedDescription
        }
        isLoading = false
    }

    /// Starts the connect flow once for the preselected connector. A connector
    /// that is already connected or can't connect is only searched for.
    @MainActor
    private func startInitialConnectIfNeeded() async {
        guard let id = initialConnectorId, !didStartInitial else { return }
        didStartInitial = true
        guard let connector = connectors.first(where: { $0.id == id }) else { return }
        if connector.isConnected || !connector.connectable {
            searchText = connector.name
        } else {
            await performConnect(connector, apiKey: nil)
        }
    }

    @MainActor
    private func performConnect(_ connector: Connector, apiKey: String?) async {
        pendingConnectorId = connector.id
        defer { pendingConnectorId = nil }

        do {
            let response = try await client.connect(id: connector.id, apiKey: apiKey)
            if let urlString = response.authorizeURL, let url = URL(string: urlString) {
                authorizationURL = IdentifiableURL(url: url)
            } else if response.error == "api_key_required" {
                apiKeyPrompt = connector
            } else {
                await loadConnectors()
                if let alert = Self.alert(for: response.status, message: response.message, name: connector.name) {
                    statusAlert = alert
                }
            }
        } catch {
            statusAlert = StatusAlert(title: "Couldn't connect \(connector.name)", message: error.localizedDescription)
        }
    }

    /// Plain words for the connect statuses (never the raw code or the
    /// server's setup instructions, which name environment variables).
    private static func alert(for status: String?, message: String?, name: String) -> StatusAlert? {
        switch status {
        case "connected", "ok":
            return nil
        case "oauth_app_registration_required", "owned_oauth_endpoint_mapping_needed", "device_provider_reached":
            return StatusAlert(title: "Couldn't connect \(name)",
                               message: "Sign-in for \(name) isn't set up on Allternit yet, so it can't be connected right now.")
        case "device_authorization_required", "authorization_required":
            return message.map { StatusAlert(title: "Finish signing in to \(name)", message: $0) }
        default:
            guard let message else { return nil }
            return StatusAlert(title: "Couldn't connect \(name)", message: message)
        }
    }

    @MainActor
    private func performDisconnect(_ connector: Connector) async {
        pendingConnectorId = connector.id
        defer { pendingConnectorId = nil }
        do {
            try await client.disconnect(id: connector.id)
            await loadConnectors()
        } catch {
            statusAlert = StatusAlert(title: "Couldn't disconnect \(connector.name)", message: error.localizedDescription)
        }
    }
}

// The OAuth authorization-code flows (github/notion/slack today; more as
// `connectors.meta.json` maps them) open in the shared `SafariView` wrapper
// (Features/Settings/SafariView.swift). The backend's own loopback callback
// finishes the exchange server-side; dismissing the view just triggers a
// connector-list refresh to pick up the new status.
