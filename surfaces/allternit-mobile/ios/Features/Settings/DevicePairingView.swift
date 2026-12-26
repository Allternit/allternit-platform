import SwiftUI

/// `GET /api/v1/runtime-pairings/code/:code` (cloud-api runtime_pairing.rs).
struct DevicePairingRequest: Decodable, Equatable, Sendable {
    let pairingId: String
    let userCode: String
    let name: String
    let runtimeType: String
    let hostname: String?
    let platform: String?
    let publicKeyFingerprint: String
    let capabilities: [String]
    let status: String
    let expiresAt: String
}

/// One row of `GET /api/v1/runtime-devices` → `{ runtimes: [...] }`.
struct RuntimeDeviceSummary: Decodable, Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let runtimeType: String
    let hostname: String?
    let platform: String?
    let version: String?
    let versionReportedAt: String?
    let status: String
    let lastSeenAt: String?
    let createdAt: String
}

private struct RuntimeDevicesEnvelope: Decodable, Sendable {
    let runtimes: [RuntimeDeviceSummary]?
}

/// `GET /api/v1/runtime-presence` (runtime heartbeats every 60 s).
struct RuntimePresenceRow: Decodable, Sendable {
    let runtimeId: String
    let online: Bool
    let lastSeen: String?
}

private struct EmptyBody: Encodable {}

/// Settings → Computers → Devices (the PWA's DevicePairingPanel): approve a
/// machine that ran `gizzi pair` by typing its code, and review or remove the
/// paired devices. Talks to cloud-api with the signed-in session.
struct DevicePairingView: View {
    @State private var code = ""
    @State private var pairing: DevicePairingRequest? = nil
    @State private var isLookingUp = false
    @State private var acting: String? = nil
    @State private var pairingError: String? = nil
    @State private var approvedName: String? = nil

    @Environment(\.scenePhase) private var scenePhase
    @State private var refreshID = UUID()
    @State private var devices: [RuntimeDeviceSummary] = []
    @State private var presence: [String: RuntimePresenceRow] = [:]
    @State private var isLoadingDevices = false
    @State private var devicesError: String? = nil

    var body: some View {
        DockingTitleList(title: "Devices") {
            approveSection
            devicesSection
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Color("BgPrimary"))
        .navigationTitle("Devices")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            while !Task.isCancelled {
                await loadDevices()
                do { try await Task.sleep(nanoseconds: 30_000_000_000) }
                catch { return }
            }
        }
        .refreshable { await loadDevices() }
    }

    // MARK: - Approve

    @ViewBuilder
    private var approveSection: some View {
        Section {
            if let approvedName {
                Label("\(approvedName) is now connected to your account.", systemImage: "checkmark.circle.fill")
                    .font(.subheadline)
                    .foregroundColor(Theme.statusSuccess)
            }
            HStack {
                TextField("XXXX-XXXX", text: $code)
                    .font(.system(.body, design: .monospaced))
                    .textInputAutocapitalization(.characters)
                    .autocorrectionDisabled()
                    .onChange(of: code) { _, newValue in
                        let normalized = Self.normalize(newValue)
                        if normalized != newValue { code = normalized }
                        if normalized.count == 9 { Task { await lookup(normalized) } }
                    }
                    .accessibilityLabel("Pairing code")
                if isLookingUp { ProgressView() }
            }
            if let pairing {
                VStack(alignment: .leading, spacing: 4) {
                    Text(pairing.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text([pairing.runtimeType, pairing.hostname, pairing.platform].compactMap { $0 }.joined(separator: " · "))
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                    Text("Key \(pairing.publicKeyFingerprint)")
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundColor(Color("TextSecondary"))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                HStack {
                    Button(action: { Task { await approve(pairing) } }) {
                        Text(acting == "approve" ? "Approving…" : "Approve")
                            .font(.subheadline.weight(.semibold))
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Color("AccentPrimary"))
                    Button(action: { Task { await deny(pairing) } }) {
                        Text(acting == "deny" ? "Denying…" : "Deny")
                            .font(.subheadline)
                    }
                    .buttonStyle(.bordered)
                }
                .disabled(acting != nil)
            }
            if let pairingError {
                Text(pairingError)
                    .font(.caption)
                    .foregroundColor(Theme.statusError)
            }
        } header: {
            Text("Approve a device")
        } footer: {
            Text("Run `gizzi pair` on the machine and type the code it shows.")
        }
    }

    // MARK: - Devices

    @ViewBuilder
    private var devicesSection: some View {
        Section {
            if isLoadingDevices && devices.isEmpty {
                ProgressView().frame(maxWidth: .infinity)
            } else if let devicesError, devices.isEmpty {
                FriendlyInlineStateView(
                    style: .error,
                    icon: "exclamationmark.triangle",
                    title: "Couldn't load devices",
                    message: FriendlyErrorMessage.from(devicesError),
                    actionTitle: "Try again",
                    action: { Task { await loadDevices() } }
                )
            } else if devices.isEmpty {
                FriendlyInlineStateView(
                    style: .empty,
                    icon: "laptopcomputer",
                    title: "No paired devices",
                    message: "Install Allternit Desktop or run `gizzi pair` on a computer to connect it.",
                    art: .connectScene
                )
            } else {
                if devicesError != nil {
                    Button("Couldn’t refresh devices. Retry") { Task { await loadDevices() } }
                }
                ForEach(deviceGroups, id: \.latest.id) { group in
                    deviceRow(group.latest, pairedCount: group.all.count, all: group.all)
                }
            }
        } header: {
            Text("Paired devices")
        }
    }

    /// One row per physical device: pairings with the same platform and name
    /// fold into one row (newest first), "paired N times".
    private var deviceGroups: [(latest: RuntimeDeviceSummary, all: [RuntimeDeviceSummary])] {
        var order: [String] = []
        var byKey: [String: [RuntimeDeviceSummary]] = [:]
        for device in devices.sorted(by: { $0.createdAt > $1.createdAt }) {
            let key = "\(device.platform ?? "")|\(device.name.lowercased())"
            if byKey[key] == nil { order.append(key) }
            byKey[key, default: []].append(device)
        }
        return order.compactMap { key in byKey[key].map { (latest: $0[0], all: $0) } }
    }

    private func deviceRow(_ device: RuntimeDeviceSummary, pairedCount: Int, all: [RuntimeDeviceSummary]) -> some View {
        let state = presenceLabel(for: device)
        return VStack(alignment: .leading, spacing: 8) {
        HStack(spacing: 12) {
            Image(systemName: device.runtimeType.contains("ios") ? "iphone" : "laptopcomputer")
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(device.name)
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                Text([device.platform, versionLabel(for: device), pairedCount > 1 ? "paired \(pairedCount) times" : nil].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
            Spacer()
            HStack(spacing: 4) {
                Circle().fill(state.color).frame(width: 7, height: 7)
                Text(state.text)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        // Remove is hold-to-confirm (never a dialog); it removes every pairing of this device.
        ACIHoldButton(title: "Hold to remove", danger: true) {
            Task { for d in all { await revoke(d) } }
        }
        }
    }

    private func versionLabel(for device: RuntimeDeviceSummary) -> String? {
        guard let version = device.version, !version.isEmpty else { return nil }
        let isOnline = scenePhase == .active && devicesError == nil && presence[device.id]?.online == true
        return Self.versionText(version, reportedAt: device.versionReportedAt, online: isOnline)
    }

    nonisolated static func versionText(_ version: String, reportedAt: String?, online: Bool, now: Date = Date()) -> String {
        guard online, let raw = reportedAt, let date = parseDate(raw),
              (0.0...120.0).contains(now.timeIntervalSince(date)) else {
            return "Last known v\(version)"
        }
        return "v\(version)"
    }

    private func presenceLabel(for device: RuntimeDeviceSummary) -> (text: String, color: Color) {
        if device.status == "revoked" { return ("Removed", Color("TextSecondary")) }
        guard let row = presence[device.id] else { return ("Unknown", Color("TextSecondary")) }
        if row.online { return ("Online", Theme.statusSuccess) }
        if let raw = row.lastSeen, let seen = Self.parseDate(raw), Date().timeIntervalSince(seen) < 86_400 {
            return ("Asleep", Theme.statusWarning)
        }
        return ("Offline", Color("TextSecondary"))
    }

    // MARK: - Calls

    @MainActor
    private func loadDevices() async {
        // A manual reload or a successful pairing supersedes an older poll.
        let request = UUID()
        refreshID = request
        isLoadingDevices = true
        defer { if refreshID == request { isLoadingDevices = false } }
        do {
            let envelope: RuntimeDevicesEnvelope = try await APIClient.shared.get(path: "runtime-devices")
            guard !Task.isCancelled, refreshID == request else { return }
            devices = (envelope.runtimes ?? []).filter { $0.status != "revoked" }
            devicesError = nil
        } catch {
            guard !Task.isCancelled, refreshID == request else { return }
            devicesError = error.localizedDescription
            presence = [:]
            return
        }
        let rows: [RuntimePresenceRow]? = try? await APIClient.shared.get(path: "runtime-presence")
        guard !Task.isCancelled, refreshID == request else { return }
        presence = Dictionary((rows ?? []).map { ($0.runtimeId, $0) }, uniquingKeysWith: { a, _ in a })
    }

    @MainActor
    private func lookup(_ normalized: String) async {
        isLookingUp = true
        pairingError = nil
        approvedName = nil
        defer { isLookingUp = false }
        do {
            pairing = try await APIClient.shared.get(path: "runtime-pairings/code/\(Self.escape(normalized))")
        } catch {
            pairing = nil
            pairingError = "This pairing code is invalid or expired."
        }
    }

    @MainActor
    private func approve(_ info: DevicePairingRequest) async {
        acting = "approve"
        pairingError = nil
        defer { acting = nil }
        do {
            try await APIClient.shared.post(path: "runtime-pairings/code/\(Self.escape(info.userCode))/approve", body: EmptyBody())
            approvedName = info.name
            pairing = nil
            code = ""
            Haptics.success()
            await loadDevices()
        } catch {
            pairingError = "Couldn't approve this device. \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    @MainActor
    private func deny(_ info: DevicePairingRequest) async {
        acting = "deny"
        pairingError = nil
        defer { acting = nil }
        do {
            try await APIClient.shared.post(path: "runtime-pairings/code/\(Self.escape(info.userCode))/deny")
            pairing = nil
            code = ""
        } catch {
            pairingError = "Couldn't deny this device. \(FriendlyErrorMessage.from(error.localizedDescription))"
        }
    }

    @MainActor
    private func revoke(_ device: RuntimeDeviceSummary) async {
        do {
            try await APIClient.shared.delete(path: "runtime-devices/\(Self.escape(device.id))")
            refreshID = UUID()
            isLoadingDevices = false
            devices.removeAll { $0.id == device.id }
        } catch {
            devicesError = error.localizedDescription
        }
    }

    // MARK: - Helpers

    /// Same normalization as the web: XXXX-XXXX, A–Z and 2–9.
    static func normalize(_ value: String) -> String {
        let allowed = Set("ABCDEFGHIJKLMNOPQRSTUVWXYZ23456789")
        let compact = String(value.uppercased().filter { allowed.contains($0) }.prefix(8))
        guard compact.count > 4 else { return compact }
        return "\(compact.prefix(4))-\(compact.dropFirst(4))"
    }

    private static func escape(_ value: String) -> String {
        value.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? value
    }

    nonisolated static func parseDate(_ raw: String) -> Date? {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = formatter.date(from: raw) { return date }
        formatter.formatOptions = [.withInternetDateTime]
        return formatter.date(from: raw)
    }
}
