import SwiftUI

/// Phase-1 Enterprise BYOC panel for iOS.
///
/// Mirrors the web's EnterpriseByocPanel: org-gated overview, cloud-credential
/// list/add/revoke, and metered usage summary. Credential live-testing and
/// CSV export are deferred.
struct EnterpriseBYOCPanelView: View {
    @StateObject private var store = BYOCStore.shared
    @Environment(\.dismiss) private var dismiss
    @State private var selectedTab: Tab = .overview
    @State private var isCreateSheetPresented = false
    @State private var credentialToRevoke: CloudCredential? = nil
    @State private var actionError: String? = nil

    private enum Tab: String, CaseIterable, Identifiable {
        case overview
        case accounts
        case usage

        var id: String { rawValue }

        var label: String {
            switch self {
            case .overview: return "Overview"
            case .accounts: return "Cloud accounts"
            case .usage: return "Usage"
            }
        }

        var icon: String {
            switch self {
            case .overview: return "shield.checkerboard"
            case .accounts: return "cloud"
            case .usage: return "doc.text"
            }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider().background(Color("BorderSubtle"))
            content
        }
        .background(Color("BgPrimary").edgesIgnoringSafeArea(.all))
        .task {
            store.fetchIfNeeded()
        }
        .sheet(isPresented: $isCreateSheetPresented) {
            BYOCCredentialCreateSheet()
        }
        .confirmationDialog(
            "Revoke credential?",
            isPresented: Binding(
                get: { credentialToRevoke != nil },
                set: { if !$0 { credentialToRevoke = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button(holdTitle: "Revoke", role: .destructive, irreversible: true) { [pendingTarget = credentialToRevoke] in
                if let credential = pendingTarget {
                    revoke(credential)
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            if let credential = credentialToRevoke {
                Text("Revoke \(credential.provider.rawValue.uppercased()) credential '\(credential.label)'? Future BYOC provisioning will be blocked.")
            }
        }
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Enterprise BYOC")
                    .font(.system(.title3, design: .serif))
                    .fontWeight(.medium)
                    .foregroundColor(Color("TextPrimary"))
                Text("Bring your own cloud accounts")
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }

            Spacer()

            tabMenu

            Button(action: { dismiss() }) {
                Image(systemName: "xmark")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .frame(width: 32, height: 32)
                    .background(Color("BgPanel"))
                    .clipShape(Circle())
            }
            .accessibilityLabel("Close")
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    private var tabMenu: some View {
        Menu {
            ForEach(Tab.allCases) { tab in
                Button(action: { selectedTab = tab }) {
                    HStack {
                        if selectedTab == tab { Image(systemName: "checkmark") }
                        Image(systemName: tab.icon)
                        Text(tab.label)
                    }
                }
            }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: selectedTab.icon)
                    .font(.system(size: 11))
                Text(selectedTab.label)
                    .font(.system(size: 12, weight: .semibold))
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .bold))
            }
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(Color("BgPanel"))
            .clipShape(Capsule())
            .overlay(
                Capsule()
                    .stroke(Theme.borderWarmDefault, lineWidth: 1)
            )
        }
        .accessibilityLabel("Switch view")
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        if store.isLoadingProfile && store.profile == nil {
            Spacer()
            ProgressView()
            Spacer()
        } else if let loadError = store.loadError, store.profile == nil {
            Spacer()
            let offline = isConnectionFailure(loadError)
            FriendlyStateView(
                style: offline ? .offline : .error,
                icon: offline ? "wifi.slash" : "exclamationmark.triangle",
                title: "Failed to load BYOC profile",
                message: FriendlyErrorMessage.from(loadError),
                actionTitle: "Retry",
                action: { store.fetchIfNeeded(force: true) }
            )
            Spacer()
        } else if store.profile == nil {
            Spacer()
            FriendlyStateView(
                style: .empty,
                icon: "person.crop.circle.badge.exclamationmark",
                title: "Sign in required",
                message: "Sign in to manage Enterprise BYOC."
            )
            Spacer()
        } else if !store.canManageBilling {
            Spacer()
            FriendlyStateView(
                style: .empty,
                icon: "lock.shield",
                title: "Owner or admin access required",
                message: "Only organization owners and admins can manage cloud credentials or view metered billing."
            )
            Spacer()
        } else {
            ScrollView {
                VStack(spacing: 16) {
                    if let actionError {
                        errorBanner(actionError)
                    }
                    switch selectedTab {
                    case .overview:
                        overviewTab
                    case .accounts:
                        accountsTab
                    case .usage:
                        usageTab
                    }
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 20)
            }
        }
    }

    // MARK: - Overview

    private var overviewTab: some View {
        VStack(spacing: 12) {
            requirementRow(
                ready: store.profile?.organizationId != nil,
                title: "Organization selected",
                detail: "Your organization is the active security and billing boundary."
            )
            requirementRow(
                ready: store.canManageBilling,
                title: "Admin billing permission",
                detail: "Your organization role can manage credentials and metered usage."
            )
            requirementRow(
                ready: store.isRuntimeAvailable,
                title: "Runtime connected",
                detail: store.isRuntimeAvailable
                    ? "Credential encryption and provisioning services are reachable."
                    : "Register a gizzi serve instance before connecting a cloud account."
            )
            requirementRow(
                ready: store.activeCredentialCount > 0,
                title: "Cloud account",
                detail: store.activeCredentialCount > 0
                    ? "\(store.activeCredentialCount) active provider connection\(store.activeCredentialCount == 1 ? "" : "s") ready for enterprise environments."
                    : "Connect a scoped provider identity, then use it for enterprise environments."
            )

            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Image(systemName: "hard.drive")
                        .font(.system(size: 18))
                        .foregroundColor(Color("AccentPrimary"))
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Customer-cloud deployment boundary")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                        Text("The runtime encrypts the provider credential before storage, resolves it only for this organization, and reports measured environment runtime when the workload stops.")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                HStack {
                    Spacer()
                    Button(action: { selectedTab = .accounts }) {
                        HStack(spacing: 6) {
                            Image(systemName: "cloud")
                                .font(.system(size: 12))
                            Text("Connect cloud account")
                                .font(.system(size: 13, weight: .semibold))
                        }
                        .foregroundColor(Color("AccentPrimary"))
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(Color("AccentPrimary").opacity(0.12))
                        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                    }
                    .buttonStyle(.plain)
                    .disabled(!store.isRuntimeAvailable)
                }
            }
            .padding(14)
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
            .overlay(
                RoundedRectangle(cornerRadius: Theme.radiusLG)
                    .stroke(Theme.borderWarmDefault, lineWidth: 1)
            )
        }
    }

    private func requirementRow(ready: Bool, title: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: ready ? "checkmark.circle.fill" : "exclamationmark.circle")
                .font(.system(size: 17))
                .foregroundColor(ready ? Theme.statusSuccess : Theme.statusWarning)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color("TextPrimary"))
                Text(detail)
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
        }
        .padding(12)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusLG)
                .stroke(Theme.borderWarmDefault, lineWidth: 1)
        )
    }

    // MARK: - Accounts

    private var accountsTab: some View {
        VStack(spacing: 12) {
            HStack {
                Spacer()
                Button(action: { isCreateSheetPresented = true }) {
                    HStack(spacing: 6) {
                        Image(systemName: "plus")
                            .font(.system(size: 12, weight: .semibold))
                        Text("Add account")
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundColor(Color("AccentPrimary"))
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(Color("AccentPrimary").opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                }
                .buttonStyle(.plain)
            }

            if store.credentials.isEmpty {
                FriendlyStateView(
                    style: .empty,
                    icon: "cloud",
                    title: "No cloud accounts",
                    message: "Connect a scoped AWS, GCP, or Azure identity for enterprise BYOC environments.",
                    actionTitle: "Add account",
                    action: { isCreateSheetPresented = true }
                )
                .padding(.vertical, 24)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusLG)
                        .stroke(Theme.borderWarmDefault, lineWidth: 1)
                )
            } else {
                VStack(spacing: 12) {
                    ForEach(store.credentials) { credential in
                        credentialRow(credential)
                    }
                }
            }
        }
    }

    private func credentialRow(_ credential: CloudCredential) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(credential.label)
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(Color("TextPrimary"))
                    Text("\(credential.provider.rawValue.uppercased())\(credential.region.map { " · \($0)" } ?? "")")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                }
                Spacer(minLength: 8)
                credentialStatusBadge(credential.status)
            }

            if let externalId = credential.externalId {
                Text("External ID: \(externalId)")
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }

            HStack {
                Spacer()
                Button(action: { credentialToRevoke = credential }) {
                    HStack(spacing: 4) {
                        Image(systemName: "xmark")
                            .font(.system(size: 11, weight: .semibold))
                        Text("Revoke")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .foregroundColor(Theme.statusError)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(Theme.statusError.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                }
                .buttonStyle(.plain)
                .disabled(store.isRevokingId == credential.id)
            }
        }
        .padding(14)
        .background(Color("BgPanel"))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusLG)
                .stroke(Theme.borderWarmDefault, lineWidth: 1)
        )
    }

    private func credentialStatusBadge(_ status: String) -> some View {
        let color: Color = status == "active" ? Theme.statusSuccess : (status == "error" ? Theme.statusError : Color("TextSecondary"))
        return Text(status.capitalized)
            .font(.system(size: 10, weight: .bold))
            .tracking(0.8)
            .foregroundColor(color)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(color.opacity(0.12))
            .clipShape(Capsule())
    }

    // MARK: - Usage

    private var usageTab: some View {
        VStack(spacing: 12) {
            HStack {
                Spacer()
                Button(action: { Task { await store.refreshUsage() } }) {
                    HStack(spacing: 6) {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 12, weight: .semibold))
                        Text("Refresh")
                            .font(.system(size: 13, weight: .semibold))
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(Color("BgPanel"))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                    .overlay(
                        RoundedRectangle(cornerRadius: Theme.radiusMD)
                            .stroke(Theme.borderWarmDefault, lineWidth: 1)
                    )
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Refresh")
                .disabled(store.isLoadingUsage)
            }

            if store.isLoadingUsage {
                ProgressView()
                    .padding(.vertical, 40)
            } else if let summary = store.usageSummary {
                if summary.lineItems.isEmpty {
                    FriendlyInlineStateView(
                        style: .empty,
                        icon: "doc.text",
                        title: "No metered usage this month",
                        message: "Usage will appear here once BYOC resources are consumed."
                    )
                    .padding(.vertical, 12)
                } else {
                    VStack(spacing: 8) {
                        ForEach(summary.lineItems, id: \.description) { item in
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(item.description)
                                        .font(.system(size: 13, weight: .medium))
                                        .foregroundColor(Color("TextPrimary"))
                                    Text("\(item.resourceType) · \(Int(item.quantity)) \(item.unit)")
                                        .font(.caption)
                                        .foregroundColor(Color("TextSecondary"))
                                }
                                Spacer()
                                Text("$\(String(format: "%.2f", Double(item.subtotalCents) / 100))")
                                    .font(.system(size: 14, weight: .semibold, design: .monospaced))
                                    .foregroundColor(Color("TextPrimary"))
                            }
                            .padding(12)
                            .background(Color("BgPanel"))
                            .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                        }
                    }

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Draft total · \(summary.paymentTerms)")
                                .font(.caption)
                                .foregroundColor(Color("TextSecondary"))
                            Text(summary.sellerLegalName)
                                .font(.system(size: 10))
                                .foregroundColor(Color("TextSecondary"))
                        }
                        Spacer()
                        Text("$\(String(format: "%.2f", Double(summary.totalCents) / 100))")
                            .font(.system(size: 18, weight: .heavy, design: .monospaced))
                            .foregroundColor(Color("TextPrimary"))
                    }
                    .padding(12)
                    .background(Color("BgPanel"))
                    .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
                    .overlay(
                        RoundedRectangle(cornerRadius: Theme.radiusLG)
                            .stroke(Theme.borderWarmDefault, lineWidth: 1)
                    )
                }
            } else {
                FriendlyInlineStateView(
                    style: .empty,
                    icon: "doc.text",
                    title: "Usage not loaded",
                    message: "Load this billing period to see metered usage.",
                    actionTitle: "Load usage",
                    action: { Task { await store.refreshUsage() } }
                )
                .padding(.vertical, 24)
            }
        }
    }

    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 14))
                .foregroundColor(Theme.statusError)
            Text(message)
                .font(.caption)
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
            Spacer()
            Button(action: { actionError = nil }) {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundColor(Color("TextSecondary"))
            }
            .buttonStyle(.plain)
        }
        .padding(12)
        .background(Theme.statusError.opacity(0.08))
        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusLG))
        .overlay(
            RoundedRectangle(cornerRadius: Theme.radiusLG)
                .stroke(Theme.statusError.opacity(0.3), lineWidth: 1)
        )
    }

    // MARK: - Actions

    private func isConnectionFailure(_ error: String) -> Bool {
        let lowered = error.lowercased()
        return lowered.contains("could not connect")
            || lowered.contains("failed to connect")
            || lowered.contains("offline")
            || lowered.contains("no network")
            || lowered.contains("network connection was lost")
    }

    private func revoke(_ credential: CloudCredential) {
        actionError = nil
        Task {
            do {
                try await store.revokeCredential(credential.id)
            } catch {
                actionError = error.localizedDescription
            }
        }
    }
}

// MARK: - Create credential sheet

struct BYOCCredentialCreateSheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject private var store = BYOCStore.shared

    @State private var provider: CloudProvider = .aws
    @State private var label = ""
    @State private var region = ""
    @State private var externalId = ""
    @State private var secretJson = ""
    @State private var sheetError: String? = nil

    private var isValid: Bool {
        !label.trimmingCharacters(in: .whitespaces).isEmpty
            && !secretJson.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    Text("Paste a scoped provider identity. The secret is sealed server-side and never persisted on the device.")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)

                    VStack(alignment: .leading, spacing: 8) {
                        Text("Provider")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(Color("TextPrimary"))
                        Picker("Provider", selection: $provider) {
                            ForEach(CloudProvider.allCases) { provider in
                                Text(provider.rawValue.uppercased()).tag(provider)
                            }
                        }
                        .pickerStyle(.menu)
                    }

                    formField("Label", text: $label, placeholder: "Production AWS")
                    formField("Region (optional)", text: $region, placeholder: "us-east-1")
                    formField("External ID (optional)", text: $externalId, placeholder: "allternit-byoc")
                    textArea("Secret JSON", text: $secretJson)

                    if let result = store.testResult {
                        HStack(spacing: 8) {
                            Image(systemName: result.success ? "checkmark.circle" : "exclamationmark.triangle")
                                .foregroundColor(result.success ? Theme.statusSuccess : Theme.statusError)
                            Text(result.message)
                                .font(.caption)
                                .foregroundColor(Color("TextPrimary"))
                            Spacer()
                        }
                        .padding(12)
                        .background((result.success ? Theme.statusSuccess : Theme.statusError).opacity(0.08))
                        .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                    }

                    if let error = sheetError ?? store.createError {
                        Text(error)
                            .font(.caption)
                            .foregroundColor(Theme.statusError)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(20)
            }
            .background(Color("BgPrimary").edgesIgnoringSafeArea(.all))
            .navigationTitle("Add Cloud Account")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 12) {
                        Button("Test") { test() }
                            .disabled(!isValid || store.isTesting)
                        Button("Save") { save() }
                            .disabled(!isValid || store.isCreating)
                    }
                }
            }
            .onDisappear {
                store.clearTestResult()
                store.setCreateError(nil)
            }
        }
    }

    private func formField(_ label: String, text: Binding<String>, placeholder: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            TextField(placeholder, text: text)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 12)
                .frame(height: 44)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusMD)
                        .stroke(Color("BorderSubtle"), lineWidth: 1)
                )
        }
    }

    private func textArea(_ label: String, text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(label)
                .font(.system(size: 13, weight: .semibold))
                .foregroundColor(Color("TextPrimary"))
            TextEditor(text: text)
                .font(.system(.body, design: .monospaced))
                .foregroundColor(Color("TextPrimary"))
                .frame(minHeight: 120)
                .padding(8)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))
                .overlay(
                    RoundedRectangle(cornerRadius: Theme.radiusMD)
                        .stroke(Color("BorderSubtle"), lineWidth: 1)
                )
        }
    }

    private func parseSecret() -> [String: String]? {
        let data = Data(secretJson.trimmingCharacters(in: .whitespacesAndNewlines).utf8)
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: String] else {
            return nil
        }
        return object
    }

    private func buildCreateRequest() -> CloudCredentialCreateRequest? {
        guard let secret = parseSecret() else { return nil }
        return CloudCredentialCreateRequest(
            provider: provider,
            label: label.trimmingCharacters(in: .whitespaces),
            region: region.trimmingCharacters(in: .whitespaces).presence,
            externalId: externalId.trimmingCharacters(in: .whitespaces).presence,
            secret: secret
        )
    }

    private func buildTestRequest() -> CloudCredentialTestRequest? {
        guard let secret = parseSecret() else { return nil }
        return CloudCredentialTestRequest(
            provider: provider,
            region: region.trimmingCharacters(in: .whitespaces).presence,
            externalId: externalId.trimmingCharacters(in: .whitespaces).presence,
            secret: secret
        )
    }

    private func test() {
        sheetError = nil
        guard let request = buildTestRequest() else {
            sheetError = "Secret must be a valid JSON object with string values."
            return
        }
        Task {
            do {
                _ = try await store.testCredential(request)
            } catch {
                sheetError = error.localizedDescription
            }
        }
    }

    private func save() {
        sheetError = nil
        guard let request = buildCreateRequest() else {
            sheetError = "Secret must be a valid JSON object with string values."
            return
        }
        Task {
            do {
                try await store.createCredential(request)
                await MainActor.run {
                    dismiss()
                }
            } catch {
                sheetError = error.localizedDescription
            }
        }
    }
}

private extension String {
    var presence: String? {
        let trimmed = trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}
