import SwiftUI

/// The bot card (account card, 2026-12-27): name and brain, the plan usage of
/// the account this thread runs on, and the accounts it can change to. A tap
/// on the bot's avatar in its thread opens it.
struct BotAccountSheet: View {
    let bot: AgentRecord
    let sessionId: String?
    /// This phone is reading a reply in the thread.
    let isStreaming: Bool

    @StateObject private var store = ThreadAccountsStore()
    @ObservedObject private var registry = RuntimeRegistryStore.shared
    @ObservedObject private var modelStore = ModelStore.shared
    @ObservedObject private var cloudUsage = UsageStore.shared
    @Environment(\.dismiss) private var dismiss
    @ReducedMotion private var reduceMotion
    @State private var listOpen = true
    @State private var adding: AddTarget?
    /// An older server can't sign an account in again: the row says
    /// "Needs sign-in" with no button.
    @State private var signInUnsupported = false
    /// The configured account's usage when the server refuses the thread's
    /// accounts (403): read by provider, not by thread.
    @State private var configured: ProviderAccount?

    private struct AddTarget: Identifiable {
        let provider: String
        let toolName: String
        /// Set to sign a signed-out account in again.
        var existing: ProviderAccount? = nil
        var id: String { existing?.id ?? provider }
    }

    // MARK: Brain

    private var brain: [String: JSONValue] {
        var b = bot.config?["botBrain"]?.jObject ?? [:]
        if b["modelRef"] == nil, !bot.model.isEmpty, !bot.provider.isEmpty {
            b["modelRef"] = .object(["providerID": .string(bot.provider), "modelID": .string(bot.model)])
        }
        return RuntimeRegistry.resolveRuntime(b, in: registry.runtimes)
    }
    private var runtime: RuntimeEntry? { registry.runtime(brain["runtime"]?.jString) }
    private var brainProvider: String? { brain["modelRef"]?.jObject?["providerID"]?.jString }

    /// "Claude Code · Opus".
    private var brainText: String {
        if let vendor = BotBrainPickerSheet.connectedVendor(bot) { return "Run by \(vendor)" }
        let runtimeName = runtime?.name ?? brain["runtime"]?.jString.map { $0 == "custom" ? "Custom harness" : $0 } ?? "Allternit"
        guard let provider = brainProvider, let model = brain["modelRef"]?.jObject?["modelID"]?.jString else {
            return "\(runtimeName) · Default model"
        }
        return "\(runtimeName) · \(modelStore.models.first { $0.id == "\(provider)/\(model)" }?.name ?? model)"
    }

    /// The subscription tool the bot is set to, known without the server.
    private var configuredTool: String? {
        if let tool = runtime?.tool, !tool.isEmpty { return tool }
        return registry.runtimes.first { $0.tool != nil && $0.tool == brainProvider }?.tool
    }

    private func toolName(_ id: String?) -> String {
        guard let id, !id.isEmpty else { return runtime?.name ?? "this bot" }
        return registry.runtimes.first { $0.tool == id || $0.id == id }?.name ?? ModelProviderNames.name(id)
    }

    /// The server names the tool; the older route sends its command instead.
    private func toolName(_ view: ThreadAccounts) -> String {
        view.isLegacy || view.tool.isEmpty ? toolName(view.provider) : view.tool
    }

    /// Allternit Cloud: one monthly window and no accounts.
    private var isCloud: Bool {
        if let view = store.view {
            if view.kind != "none" { return false }
            if !view.provider.isEmpty { return view.provider == "allternit" }
        }
        return brainProvider == "allternit"
    }

    // MARK: Body

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    header
                    section
                }
                .padding(EdgeInsets(top: 8, leading: 16, bottom: 24, trailing: 16))
            }
            .background(Color("BgPrimary").ignoresSafeArea())
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("bot-account-sheet")
        .task {
            registry.refreshIfNeeded()
            modelStore.fetchModelsIfNeeded()
            cloudUsage.fetchUsageIfNeeded()
        }
        .task(id: "\(sessionId ?? "")|\(isStreaming)") {
            await store.load(sessionId)
            // Busy with a reply this phone isn't reading: look again until it ends.
            while !Task.isCancelled, !isStreaming, store.view?.blocked == "busy" {
                try? await Task.sleep(for: .seconds(5))
                if !Task.isCancelled { await store.load(sessionId) }
            }
        }
        .task(id: "\(store.phase)|\(configuredTool ?? "")") { await loadConfigured() }
        .sheet(item: $adding) { target in
            AddCLIAccountSheet(provider: target.provider, toolName: target.toolName, existing: target.existing,
                               onChanged: { Task { await store.load(sessionId) } },
                               onUnsupported: { signInUnsupported = true })
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            BotAvatarView(bot: bot, size: 44)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                BotNameText(bot.botDisplayName, size: 17)
                    .font(.headline)
                    .foregroundColor(Color("TextPrimary"))
                    .accessibilityAddTraits(.isHeader)
                Text(brainText)
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            BotCallButton(botId: bot.id, style: .capsule)
        }
    }

    @ViewBuilder
    private var section: some View {
        if isCloud {
            cloud
        } else {
            switch store.phase {
            case .loading:
                if sessionId != nil { loading }
            case .failed(let message):
                failed(message)
            case .notPersonal:
                if let tool = configuredTool {
                    if let configured { usage(configured) } else { loading }
                    note("Change accounts on the computer that runs \(toolName(tool)).")
                }
            case .ready:
                // An API key or a local brain has no accounts: no section.
                if let view = store.view, view.kind != "none", !view.accounts.isEmpty { accounts(view) }
            }
        }
    }

    // MARK: Usage

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.footnote.weight(.semibold))
            .foregroundColor(Color("TextTertiary"))
            .accessibilityAddTraits(.isHeader)
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func bars(_ windows: [ProviderLimitWindow]) -> some View {
        ForEach(windows) { w in
            UsageWindowBar(label: usageWindowTitle(w), fraction: w.usedRatio, reset: usageResetsText(w.resetDate))
        }
    }

    private func usage(_ account: ProviderAccount) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            caption(account.plan.map { "Plan usage · \($0)" } ?? "Plan usage")
            if !account.authenticated {
                note("Needs sign-in")
            } else if account.usage.shownWindows.isEmpty {
                note("Usage not available")
                if account.usage.state == "error" { retry }
            } else {
                bars(account.usage.shownWindows)
                if let asOf = account.usage.asOfText() { note("Usage \(asOf)") }
            }
        }
        // A new account's bars grow from zero instead of sliding from the old ones.
        .id(account.id)
    }

    private var cloud: some View {
        VStack(alignment: .leading, spacing: 4) {
            caption(cloudUsage.planLabel.map { "Plan usage · \($0)" } ?? "Plan usage")
            let windows = cloudUsageWindows(cloudUsage.snapshot)
            if !windows.isEmpty {
                bars(windows)
            } else if cloudUsage.isLoading {
                loading
            } else {
                note("Usage not available")
            }
        }
    }

    private var loading: some View {
        VStack(alignment: .leading, spacing: 4) {
            UsageWindowBar(label: "This 5-hour window", fraction: 0.4)
            UsageWindowBar(label: "This week", fraction: 0.4)
        }
        .redacted(reason: .placeholder)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Loading plan usage")
    }

    private var retry: some View {
        Button("Retry") {
            Haptics.light()
            Task { await store.load(sessionId) }
        }
        .buttonStyle(ConnQuietButtonStyle())
        .frame(minHeight: 44)
    }

    private func failed(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            caption("Plan usage")
            note(message)
            retry
        }
    }

    // MARK: Accounts

    private func isBusy(_ view: ThreadAccounts) -> Bool { isStreaming || view.blocked == "busy" }

    private func blockedNote(_ view: ThreadAccounts) -> String? {
        if view.blocked == "remote_runtime" { return "Change accounts on the computer that runs \(toolName(view))." }
        if view.blocked == "child_thread" { return "This thread uses its main thread's account." }
        if isBusy(view), view.accounts.count > 1 { return "Wait for the reply to finish" }
        return nil
    }

    @ViewBuilder
    private func accounts(_ view: ThreadAccounts) -> some View {
        if let current = view.currentAccount { usage(current) }
        VStack(alignment: .leading, spacing: 8) {
            caption("Account")
            // A remote computer's own accounts are changed there, not listed here.
            if view.blocked != "remote_runtime" {
                currentButton(view)
                if listOpen { list(view) }
            }
            if let error = store.error {
                Text(error)
                    .font(.footnote)
                    .foregroundColor(Theme.statusError)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let label = store.continuingOn {
                note("Continuing on \(label). Only this thread changed.")
            } else if let blocked = blockedNote(view) {
                note(blocked)
            } else if !view.alternatives.isEmpty {
                note("Changes this thread only. Shares recent messages with that account.")
            }
        }
    }

    private func currentButton(_ view: ThreadAccounts) -> some View {
        let title = view.currentAccount?.title ?? "Choose an account"
        return Button {
            Haptics.selection()
            withAnimation(reduceMotion ? nil : .easeOut(duration: 0.2)) { listOpen.toggle() }
        } label: {
            HStack(spacing: 8) {
                Text(title)
                    .font(.subheadline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.down")
                    .font(.footnote.weight(.semibold))
                    .foregroundColor(Color("TextSecondary"))
                    .rotationEffect(.degrees(listOpen ? 180 : 0))
            }
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .background(Color("FillNeutral"), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Account, \(title)")
        .accessibilityValue(listOpen ? "Expanded" : "Collapsed")
    }

    private func list(_ view: ThreadAccounts) -> some View {
        VStack(spacing: 0) {
            ForEach(view.accounts) { account in
                HStack(spacing: 0) {
                    row(account, in: view)
                    if !account.authenticated, view.kind == "cli", !signInUnsupported { signIn(account, in: view) }
                }
            }
            // Browser accounts are added on the computer that holds the browser.
            if view.canAdd, view.kind == "cli" {
                Rectangle().fill(Color("BorderSubtle")).frame(height: 1).padding(.horizontal, 12).padding(.vertical, 4)
                Button {
                    Haptics.light()
                    adding = AddTarget(provider: view.provider, toolName: toolName(view))
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "plus").font(.subheadline).frame(width: 20)
                        Text("Add account").font(.subheadline).frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .foregroundColor(Color("TextPrimary"))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityHint("Signs in to another \(toolName(view)) account")
            }
        }
        .padding(.vertical, 4)
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(Color("BorderSubtle")))
    }

    private func signIn(_ account: ProviderAccount, in view: ThreadAccounts) -> some View {
        Button("Sign in") {
            Haptics.light()
            adding = AddTarget(provider: view.provider, toolName: toolName(view), existing: account)
        }
        .buttonStyle(ConnQuietButtonStyle())
        .frame(minHeight: 44)
        .padding(.trailing, 12)
        .accessibilityLabel("Sign in to \(account.title)")
    }

    private func row(_ account: ProviderAccount, in view: ThreadAccounts) -> some View {
        let isCurrent = account.id == view.current
        let canPick = !isBusy(view) && !store.saving && view.alternatives.contains(account)
        return Button { store.choose(account) } label: {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                ZStack {
                    if store.savingId == account.id {
                        ProgressView().controlSize(.small)
                    } else if isCurrent {
                        Image(systemName: "checkmark").font(.subheadline.weight(.semibold))
                    }
                }
                .frame(width: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(account.title)
                        .font(.subheadline)
                        .foregroundColor(Color(canPick || isCurrent ? "TextPrimary" : "TextSecondary"))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(account.summary)
                        .font(.footnote)
                        .foregroundColor(account.authenticated ? Color("TextSecondary") : Theme.statusWarning)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .multilineTextAlignment(.leading)
            .foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // Not `.disabled`: that fades the current account's own row.
        .allowsHitTesting(canPick)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(account.title), \(account.summary)")
        .accessibilityValue(store.savingId == account.id ? "Switching" : "")
        .accessibilityHint(canPick ? "Runs this thread on this account and shares recent messages with it" : "")
        .accessibilityAddTraits(isCurrent ? .isSelected : [])
        .accessibilityRemoveTraits(canPick ? [] : .isButton)
        .accessibilityAction { if canPick { store.choose(account) } }
    }

    // MARK: 403

    private func loadConfigured() async {
        guard case .notPersonal(let olderServer) = store.phase, let tool = configuredTool else {
            configured = nil
            return
        }
        let account = bot.config?["cli_account_id"]?.jString.flatMap { $0.isEmpty || $0 == "default" ? nil : $0 }
        var row = ProviderAccount(id: account ?? "default", label: toolName(tool))
        // An older server only reads the default login: don't show its numbers
        // for another account.
        if account == nil || !olderServer, let reading = try? await ThreadAccountsClient.quota(tool, account: account) {
            row.plan = reading.plan
            row.usage = .init(state: "ok", windows: reading.windows, observedAt: nil, source: "live")
        }
        guard !Task.isCancelled else { return }
        configured = row
    }
}
