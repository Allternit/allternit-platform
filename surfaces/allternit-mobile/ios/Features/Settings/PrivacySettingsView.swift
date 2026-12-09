import SwiftUI

/// Settings → Account → Privacy: the model-training preference, bulk
/// archive / delete of chats, and data export. (Moved out of the old flat
/// Settings list; same backend calls.)
struct PrivacySettingsView: View {
    @ObservedObject private var settings = SettingsStore.shared
    @ObservedObject private var appLock = AppLockStore.shared
    @ObservedObject private var usagePrefs = UsagePrefsStore.shared
    @State private var prefsFailed = false
    @Environment(\.openURL) private var openURL
    @State private var isArchiveConfirmPresented = false
    @State private var isDeleteConfirmPresented = false
    @State private var isBulkOperationRunning = false
    @State private var bulkAlert: BulkAlert? = nil

    private struct BulkAlert: Identifiable {
        let title: String
        let message: String
        var id: String { title + message }
    }

    /// `PATCH /api/v1/agent-sessions/:id` body (`{ active: false }` archives).
    private struct UpdateSessionBody: Encodable {
        let active: Bool
    }

    var body: some View {
        // Dot title that docks into the bar on scroll (UI feedback I13).
        DockingTitleList(title: "Privacy") {
            // D2-13f app lock (Android twin D2-13g "Lock Allternit"): on by
            // default; turning it on or off asks for Face ID / passcode first.
            Section {
                Toggle(isOn: Binding(
                    get: { appLock.isEnabled },
                    set: { on in Task { await appLock.setEnabled(on) } }
                )) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Lock Allternit")
                            .font(.subheadline)
                            .foregroundColor(Color("TextPrimary"))
                        Text(appLock.deviceSecure
                             ? "Ask for \(appLock.unlockMethods) when you open Allternit or come back after \(Int(AppLockStore.grace.components.seconds)) seconds away."
                             : AppLockStore.noPasscodeReason)
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                .tint(Color("AccentPrimary"))
                .disabled(!appLock.deviceSecure || appLock.authenticating)
                .accessibilityIdentifier("privacyAppLock")

                if !appLock.deviceSecure {
                    Button {
                        if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                    } label: {
                        SettingsRowLabel(title: "Open Settings", systemImage: "gear", chevron: true)
                    }
                    .accessibilityIdentifier("privacyAppLockSettings")
                }
            } footer: {
                if let message = appLock.message {
                    Text(message).foregroundColor(Theme.statusError)
                }
            }
            .onAppear { appLock.refreshDeviceSecure() }

            AutonomySection()
            TrustedHostsSection()

            Section {
                Toggle(isOn: $settings.improveModel) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Improve the model for everyone")
                            .font(.subheadline)
                            .foregroundColor(Color("TextPrimary"))
                        Text("Allow your chats to be used to improve Allternit's models.")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    }
                }
                .tint(Color("AccentPrimary"))
            } footer: {
                Text("Saved on this device.")
            }

            Section {
                usageToggle(.shareUsage, "Share usage to improve Allternit",
                            "Sends which features you use, never what you write.", id: "privacyShareUsage")
                usageToggle(.tipsEmail, "Tips by email",
                            "Occasional emails with bots and guides for how you use Allternit.", id: "privacyTipsEmail")
                usageToggle(.newsletter, "Monthly product update",
                            "One short email a month on what's new. Off until you turn it on.", id: "privacyNewsletter")
            } header: {
                Text("Usage and email")
            } footer: {
                if prefsFailed {
                    Text("Couldn't save that. Your choice was put back.").foregroundColor(Theme.statusError)
                }
            }

            Section {
                NavigationLink {
                    ConnectedAppsView()
                } label: {
                    SettingsRowLabel(title: "Connected apps", systemImage: "app.connected.to.app.below.fill")
                }
                .accessibilityIdentifier("privacyConnectedApps")
            } footer: {
                Text("Outside apps you approved to use your Allternit credits.")
            }

            Section("Data") {
                NavigationLink("Recently deleted") { NativeRecentlyDeletedView() }
                NavigationLink("Labs") { NativeProjectsLabsView() }
            }

            Section {
                Button(action: { isArchiveConfirmPresented = true }) {
                    SettingsRowLabel(title: "Archive all chats", systemImage: "archivebox")
                }
                .disabled(isBulkOperationRunning)

                Button(action: { isDeleteConfirmPresented = true }) {
                    SettingsRowLabel(title: "Delete all chats", systemImage: "trash", destructive: true)
                }
                .disabled(isBulkOperationRunning)

                Button(action: {
                    openURL(URL(string: "https://ai.allternit.com/settings/privacy")!)
                }) {
                    SettingsRowLabel(title: "Export data", systemImage: "square.and.arrow.up")
                }

                Button(action: {
                    openURL(URL(string: "https://allternit.com/privacy")!)
                }) {
                    SettingsRowLabel(title: "Privacy policy", systemImage: "hand.raised")
                }
            } header: {
                Text("Your data")
            } footer: {
                if isBulkOperationRunning {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Working…")
                    }
                }
            }
        }
        .navigationTitle("Privacy")
        .navigationBarTitleDisplayMode(.inline)
        .task { await usagePrefs.refresh(force: true) }
        .confirmationDialog("Archive all chats?", isPresented: $isArchiveConfirmPresented, titleVisibility: .visible) {
            Button("Archive All Chats") { Task { await archiveAllChats() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Archived chats are hidden from your history but kept on the server.")
        }
        .confirmationDialog("Delete all chats?", isPresented: $isDeleteConfirmPresented, titleVisibility: .visible) {
            Button(holdTitle: "Delete All Chats", role: .destructive) { Task { await deleteAllChats() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Supported conversations move to Recently deleted. Unsupported deletes cannot be undone.")
        }
        .alert(item: $bulkAlert) { alert in
            Alert(title: Text(alert.title), message: Text(alert.message), dismissButton: .default(Text("OK")))
        }
    }

    private func usageToggle(_ key: UsagePrefsStore.Key, _ title: String, _ detail: String, id: String) -> some View {
        Toggle(isOn: Binding(
            get: { usagePrefs.value(key) },
            set: { on in
                prefsFailed = false
                Task { prefsFailed = !(await usagePrefs.update(key, to: on)) }
            }
        )) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.subheadline).foregroundColor(Color("TextPrimary"))
                Text(detail).font(.caption).foregroundColor(Color("TextSecondary"))
            }
        }
        .tint(Color("AccentPrimary"))
        .accessibilityIdentifier(id)
    }

    // MARK: - Bulk chat operations

    @MainActor
    private func archiveAllChats() async {
        await runBulkOperation(verb: "archive") { session in
            guard session.active else { return false }
            try await APIClient.shared.patch(
                path: "agent-sessions/\(Self.escape(session.id))",
                body: UpdateSessionBody(active: false)
            )
            return true
        }
    }

    @MainActor
    private func deleteAllChats() async {
        await runBulkOperation(verb: "delete") { session in
            try await APIClient.shared.delete(path: "agent-sessions/\(Self.escape(session.id))")
            return true
        }
    }

    @MainActor
    private func runBulkOperation(verb: String, operation: (AgentSession) async throws -> Bool) async {
        isBulkOperationRunning = true
        defer { isBulkOperationRunning = false }

        let sessions: [AgentSession]
        do {
            let envelope: AgentSessionListResponse = try await APIClient.shared.get(path: "agent-sessions")
            sessions = envelope.sessions
        } catch {
            bulkAlert = BulkAlert(
                title: "Couldn't \(verb) chats",
                message: "Listing conversations failed: \(FriendlyErrorMessage.from(error.localizedDescription))"
            )
            return
        }

        guard !sessions.isEmpty else {
            bulkAlert = BulkAlert(title: "Nothing to \(verb)", message: "There are no chats to \(verb).")
            return
        }

        var succeeded = 0
        var firstError: String? = nil
        for session in sessions {
            do {
                if try await operation(session) { succeeded += 1 }
            } catch {
                firstError = firstError ?? error.localizedDescription
            }
        }

        if let firstError {
            bulkAlert = BulkAlert(
                title: "Couldn't \(verb) all chats",
                message: "\(succeeded) of \(sessions.count) succeeded. First error: \(firstError)"
            )
        } else {
            bulkAlert = BulkAlert(
                title: "Done",
                message: "\(succeeded) chat\(succeeded == 1 ? "" : "s") \(verb == "archive" ? "archived" : "deleted")."
            )
        }

        if succeeded > 0 {
            NotificationCenter.default.post(name: .historyMutated, object: nil)
        }
    }

    private static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? id
    }
}

/// Icon + title row label shared by the Settings pages.
struct SettingsRowLabel: View {
    let title: String
    let systemImage: String
    var destructive: Bool = false
    var value: String? = nil
    var chevron: Bool = false

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .font(.subheadline)
                .frame(width: 22)
                .foregroundColor(destructive ? Theme.statusError : Color("TextSecondary"))
            Text(title)
                .font(.subheadline)
                .foregroundColor(destructive ? Theme.statusError : Color("TextPrimary"))
            Spacer(minLength: 8)
            if let value {
                Text(value)
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                    .lineLimit(1)
            }
            if chevron {
                Image(systemName: "chevron.right")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        .contentShape(Rectangle())
    }
}


// MARK: - How much agents do on their own (Shell IA D2-15j)

/// One level the person can pick: the API value and the words they see.
struct AutonomyLevel: Equatable {
    let api: String
    let label: String
    let detail: String
}

/// Wording, parsing and error lines for the autonomy row. Android twin: D2-15k
/// (`AutonomyRow.kt`); keep the words identical.
enum Autonomy {
    static let levels: [AutonomyLevel] = [
        AutonomyLevel(api: "ask_first", label: "Ask first", detail: "Agents check with you before they act."),
        AutonomyLevel(api: "ask_risky", label: "Balanced", detail: "Meant for routine work inside the folder an agent is working in."),
        AutonomyLevel(api: "full", label: "Hands-off", detail: "Meant for agents you trust to work on their own."),
    ]
    static let today = "On your computer, Balanced and Hands-off let agents change files in their run's project folder and call hosts you trust without asking. Other file changes and new hosts still ask."
    static let alwaysAsk = "Deploys, payments, client messages, secrets for a new host and irreversible actions always ask, at every level."
    static let needsPasscode = "Needs a passcode on this iPhone. Set one in Settings first, then you can change this."
    static let readFailed = "Couldn't read this setting. Check your connection and try again."
    static let path = "kernel/autonomy"

    static func label(_ api: String?) -> String? { levels.first { $0.api == api }?.label }

    /// `level` from the flat `{ok, level, set_at, consent_receipt_id}` reply, only when it is one of the three.
    static func parseLevel(_ data: Data) -> String? {
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let level = object["level"] as? String,
              levels.contains(where: { $0.api == level }) else { return nil }
        return level
    }

    /// Plain words for a failed change (nothing changed).
    static func failure(status: Int, code: String?) -> String {
        if code == "person_required" { return "Only you can change this, signed in on this phone." }
        if code == "presence_invalid" || code == "presence_not_confirmed" { return "Allternit couldn't confirm it's you. Try again." }
        if status == 401 { return "Your sign-in ran out. Sign in again, then try again." }
        if status == 403 { return "Only you can change this, signed in on this phone." }
        return "That didn't go through. Nothing changed."
    }
}

/// Reads and writes the two stored levels: the cloud's (signed-in session,
/// `GET/PUT /api/v1/kernel/autonomy`) and the paired computer's (same path over
/// the relay). One control; a change writes the cloud first, then the computer.
struct AutonomyClient {
    enum Outcome { case ok(String?), http(Int, String?), noComputer, unreachable }

    private func call(_ method: String, level: String?, computer: Bool) async -> Outcome {
        do {
            var request = try await APIClient.shared.authorizedRequest(path: Autonomy.path, method: method)
            if let level { request.httpBody = try JSONSerialization.data(withJSONObject: ["level": level]) }
            let (data, response): (Data, URLResponse)
            if computer {
                (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: APIClient.shared.session)
            } else {
                (data, response) = try await APIClient.shared.session.data(for: request)
            }
            guard let http = response as? HTTPURLResponse else { return .unreachable }
            if (200...299).contains(http.statusCode) { return .ok(Autonomy.parseLevel(data)) }
            return .http(http.statusCode, APIErrorBody.parse(data).code)
        } catch RuntimeRelayError.noComputer {
            return .noComputer
        } catch {
            return .unreachable
        }
    }

    func cloud(_ method: String, level: String? = nil) async -> Outcome { await call(method, level: level, computer: false) }
    func computer(_ method: String, level: String? = nil) async -> Outcome { await call(method, level: level, computer: true) }
}

private struct AutonomySection: View {
    @ObservedObject private var appLock = AppLockStore.shared
    @State private var cloud: String?
    @State private var computer: String?
    @State private var computerPaired = false
    @State private var loaded = false
    @State private var busy = false
    @State private var message: String?
    private let client = AutonomyClient()

    var body: some View {
        Section {
            ForEach(Autonomy.levels, id: \.api) { level in
                Button { Task { await change(to: level) } } label: {
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(level.label)
                                .font(.subheadline)
                                .foregroundColor(Color("TextPrimary"))
                            Text(level.detail)
                                .font(.caption)
                                .foregroundColor(Color("TextSecondary"))
                        }
                        Spacer()
                        if cloud == level.api {
                            Image(systemName: "checkmark")
                                .foregroundColor(Color("AccentPrimary"))
                                .accessibilityLabel("On")
                        }
                    }
                }
                .disabled(!appLock.deviceSecure || !loaded || busy || cloud == level.api)
                .accessibilityIdentifier("privacyAutonomy_\(level.api)")
            }
        } header: {
            Text("How much agents do on their own")
        } footer: {
            VStack(alignment: .leading, spacing: 4) {
                Text(Autonomy.today)
                Text(Autonomy.alwaysAsk)
                if !appLock.deviceSecure { Text(Autonomy.needsPasscode) }
                if loaded, computerPaired, let computer, computer != cloud {
                    Text("Cloud: \(Autonomy.label(cloud) ?? "unknown"). Your computer: \(Autonomy.label(computer) ?? "unknown").")
                }
                if let message { Text(message).foregroundColor(Theme.statusError) }
            }
        }
        .task { await load() }
    }

    @MainActor private func load() async {
        switch await client.cloud("GET") {
        case .ok(let level): cloud = level
        default: message = Autonomy.readFailed
        }
        switch await client.computer("GET") {
        case .ok(let level): computerPaired = true; computer = level
        case .http, .unreachable: computerPaired = true
        case .noComputer: computerPaired = false
        }
        loaded = true
    }

    @MainActor private func change(to level: AutonomyLevel) async {
        message = nil
        busy = true
        defer { busy = false }
        // Face ID / passcode first. Cancelled or unavailable = no change.
        switch await AppLockStore.shared.confirmOwner(reason: "Change how much agents do on their own to \(level.label)") {
        case .success: break
        case .unavailable: message = Autonomy.needsPasscode; return
        case .cancelled, .failed: return
        }
        // Cloud first. If it fails nothing changed, so the computer is left alone.
        switch await client.cloud("PUT", level: level.api) {
        case .ok(let saved): cloud = saved ?? level.api
        case .http(let status, let code): message = Autonomy.failure(status: status, code: code); return
        case .noComputer, .unreachable: message = "You're offline or Allternit couldn't be reached. Nothing changed."; return
        }
        guard computerPaired else {
            message = "Saved for your Allternit Cloud. No computer is paired, so only the cloud level changed."
            return
        }
        let old = Autonomy.label(computer) ?? "its old level"
        switch await client.computer("PUT", level: level.api) {
        case .ok(let saved): computer = saved ?? level.api
        case .noComputer: message = "Saved for your Allternit Cloud. Your computer isn't connected, so it still says \(old)."
        case .http(let status, let code): message = "Saved for your Allternit Cloud. Your computer didn't take it: \(Autonomy.failure(status: status, code: code))"
        case .unreachable: message = "Saved for your Allternit Cloud. Your computer couldn't be reached, so it still says \(old)."
        }
    }
}


// Kept in Privacy: no new navigation destination or rail tab.
private struct TrustedHostsSection: View {
    @ObservedObject private var auth = AuthManager.shared
    @ObservedObject private var environment = EnvironmentStore.shared
    @ObservedObject private var relay = RuntimeRelayStore.shared
    @ObservedObject private var appLock = AppLockStore.shared
    @State private var hosts: [TrustedHost] = []
    @State private var target: TrustedHostsClient.Target?
    @State private var loading = false
    @State private var removing: String?
    @State private var message: String?
    @State private var loaded = false
    @State private var generation = UUID()
    private let client = TrustedHostsClient()

    private var scopeKey: String {
        "\(auth.isSignedIn):\(auth.currentUserId ?? ""):\(environment.environment.rawValue):\(environment.pairedRuntimeId ?? ""):\(relay.activeRuntimeId ?? "")"
    }

    var body: some View {
        Section {
            if !auth.isSignedIn {
                Text(TrustedHostsClient.signedOut)
            } else if loading {
                HStack { ProgressView(); Text("Loading trusted hosts…") }
            } else if loaded, hosts.isEmpty, target != nil, message == nil {
                Text("No trusted hosts yet. Approve a network call and choose Trust this host.")
                    .foregroundColor(Color("TextSecondary"))
            }
            if auth.isSignedIn {
                ForEach(hosts) { host in
                    HStack(spacing: 12) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(host.host).font(.subheadline).textSelection(.enabled)
                            Text(host.addedLabel).font(.caption).foregroundColor(Color("TextSecondary"))
                        }
                        Spacer(minLength: 8)
                        Button(removing == host.host ? "Removing…" : "Remove", role: .destructive) {
                            Task { await remove(host) }
                        }
                        .disabled(loading || removing != nil || !appLock.deviceSecure)
                        .accessibilityLabel("Remove trust for \(host.host)")
                    }
                }
                if let message { Text(message).font(.footnote).foregroundColor(Theme.statusError) }
                Button("Refresh trusted hosts") { Task { await load() } }
                    .disabled(loading || removing != nil)
            }
        } header: {
            Text("Trusted hosts")
        } footer: {
            Text("Stored on your active computer. Removing a host makes its network calls ask again. \(TrustedHostsClient.askFirstNote)")
            if !appLock.deviceSecure { Text("Set a passcode on this iPhone to remove trusted hosts.") }
        }
        .task(id: scopeKey) { await load() }
    }

    @MainActor private func load() async {
        let revision = UUID()
        generation = revision
        hosts = []
        target = nil
        message = nil
        loading = true
        loaded = false
        defer { if generation == revision { loading = false; loaded = true } }
        do {
            let picked = try await client.target()
            let rows = try await client.list(on: picked)
            try Task.checkCancellation()
            guard generation == revision, try await client.target() == picked else { return }
            hosts = rows
            target = picked
        } catch is CancellationError {
        } catch {
            guard generation == revision else { return }
            message = error.localizedDescription
        }
    }

    @MainActor private func remove(_ host: TrustedHost) async {
        guard removing == nil, let picked = target else { return }
        let revision = generation
        removing = host.host
        message = nil
        defer { removing = nil }
        switch await appLock.confirmOwner(reason: "Remove trust for \(host.host)") {
        case .success: break
        case .unavailable: message = "Set a passcode on this iPhone to remove trusted hosts."; return
        case .cancelled, .failed: return
        }
        do {
            try await client.remove(host.host, on: picked)
            guard generation == revision else { return }
            hosts.removeAll { $0.host == host.host }
        } catch {
            guard generation == revision else { return }
            message = "Couldn't remove \(host.host): \(error.localizedDescription)"
        }
    }
}
