import ClerkKit
import ClerkKitUI
import SwiftUI

/// Models & providers: what each model costs and who pays for it, one tab per
/// provider, mirroring the web's `BrainsPanel.tsx` cost table.
///
/// Thin chrome wrapper around `ModelManagementListContent` for the
/// push-navigation entry point (Settings → Model Management). The rail-tab
/// entry point (`ModelsTabView`) wraps the same content with its own
/// hamburger-menu header instead — factored out so neither duplicates the
/// stores or list sections.
struct ModelManagementView: View {
    @ObservedObject private var modelStore = ModelStore.shared
    @StateObject private var store = ProviderManagementStore()

    var body: some View {
        ModelManagementListContent(modelStore: modelStore, store: store)
            .navigationTitle("Models & providers")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    GlassCircleButton(systemImage: "arrow.clockwise", label: "Refresh", size: 36) {
                        Task { await store.load() }
                    }
                    .disabled(store.isLoading)
                }
            }
    }
}

/// The actual list content (default model/effort pickers + provider tabs),
/// with no navigation chrome of its own — shared by `ModelManagementView`
/// (pushed from Settings) and `ModelsTabView` (rail tab root).
struct ModelManagementListContent: View {
    @ObservedObject var modelStore: ModelStore
    @ObservedObject var store: ProviderManagementStore
    @StateObject private var freeweights = FreeweightsBrowseStore()
    @ObservedObject private var auth = AuthManager.shared
    @ObservedObject private var plan = AccountPlanStore.shared
    @ObservedObject private var quotas = ProviderQuotaStore.shared
    @ObservedObject private var storefront = StorefrontGate.shared
    /// Filters the tabs, and searches the rest of the ~300-row catalog.
    @State private var providerQuery = ""
    /// The tab the person tapped; nil = the current pick's provider, else Cloud.
    @State private var pickedTab: String? = nil
    /// The tab whose long model list is open in full.
    @State private var expandedTab: String? = nil
    @State private var creditsRequest: CloudCreditsRequest? = nil
    @State private var isPresentingAuth = false
    @State private var isConnectPresented = false
    @State private var isCatalogPresented = false

    var body: some View {
        // The block title font has no "&" and would drop it.
        DockingTitleList(title: "Models and providers", description: "What each model costs you, and who pays for it.") {
            selectedModelSection
            costSection
            providerExtras
            Section {
                FreeweightsSection(store: freeweights)
                    .listRowInsets(EdgeInsets(top: 8, leading: 14, bottom: 8, trailing: 14))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
            } header: {
                Text("Freeweights")
            } footer: {
                Text("Open-weights models with checked licenses. Download one to this iPhone, or send a pull to your computer.")
            }
            StudioJobsSection()
            Section {
                NavigationLink("Benchmark") {
                    BenchmarkView()
                }
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Color("BgPrimary"))
        .freeweightsDetailSheet(freeweights)
        .firstVisitIntro(key: .freeweights, hero: { FreeweightsIntroHero() })
        .task {
            modelStore.fetchModelsIfNeeded()
            loadAccount()
            await store.load()
        }
        // Signing in or out changes the credits and which computer answers.
        .onChange(of: auth.isSignedIn) { _, _ in
            loadAccount()
            Task { await store.load() }
        }
        .onChange(of: selectedTab.id, initial: true) { _, _ in loadQuota() }
        .sheet(item: $creditsRequest, onDismiss: loadAccount) { CloudCreditsSheet(request: $0) }
        // Settings is itself a sheet, so the app-level sign-in sheet can't
        // present over it (same as `SettingsSignedOutView`).
        .sheet(isPresented: $isPresentingAuth, onDismiss: { auth.refreshAuthState() }) {
            if auth.isClerkConfigured {
                AuthView(mode: .signIn)
                    .environment(Clerk.shared)
            }
        }
        .sheet(isPresented: $isConnectPresented, onDismiss: { Task { await store.load() } }) { ConnectComputerSheet() }
        .navigationDestination(isPresented: $isCatalogPresented) {
            OtherProvidersList(engines: store.engines.filter { !$0.inUse }, connected: store.engines.filter(\.inUse))
        }
        .refreshable {
            modelStore.fetchModelsIfNeeded(force: true)
            loadAccount()
            loadQuota(force: true)
            async let engines: Void = store.load()
            async let catalog: Void = freeweights.reload()
            _ = await (engines, catalog)
        }
    }

    // MARK: - Selected model

    @ViewBuilder
    private var selectedModelSection: some View {
        Section {
            if modelStore.isLoading {
                ProgressView()
            } else if let error = modelStore.loadError {
                FriendlyInlineStateView(
                    style: .offline,
                    icon: "wifi.slash",
                    title: "Couldn't load default model",
                    message: FriendlyErrorMessage.from(error, doing: "load the default model"),
                    actionTitle: "Retry",
                    action: { modelStore.fetchModelsIfNeeded(force: true) }
                )
            } else {
                Picker("Default model", selection: Binding(
                    get: { modelStore.selectedModelId },
                    set: { modelStore.userSelectedModel($0) }
                )) {
                    Text("Backend default").tag(String?.none)
                    ForEach(modelStore.models) { model in
                        Text(model.name).tag(model.id as String?)
                    }
                }
                .font(.subheadline)

                if let thinking = modelStore.selectedModel?.effectiveThinking {
                    Picker(thinking.term, selection: Binding(
                        get: { thinking.level(modelStore.selectedEffort) },
                        set: { modelStore.selectedEffort = $0 }
                    )) {
                        ForEach(thinking.levels, id: \.id) { level in
                            Text(level.label).tag(level.id)
                        }
                    }
                    .font(.subheadline)
                }
            }
        } header: {
            Text("Default Model")
        }
    }

    // MARK: - Provider tabs and cost table

    private var trimmedQuery: String { providerQuery.trimmingCharacters(in: .whitespaces) }

    private var allTabs: [ProviderTab] { ModelCost.tabs(store.engines, pick: modelStore.selectedModelId) }

    /// The tabs left after the search box.
    private var visibleTabs: [ProviderTab] {
        let q = trimmedQuery.lowercased()
        return q.isEmpty ? allTabs : allTabs.filter { $0.name.lowercased().contains(q) || $0.id.lowercased().contains(q) }
    }

    private var selectedTab: ProviderTab {
        ModelCost.selected(allTabs, visible: visibleTabs, tapped: pickedTab, pick: modelStore.selectedModelId)
    }

    private var signedIn: Bool { auth.canCallAccountAPIs }

    private func loadAccount() {
        if signedIn { plan.load(force: true) }
    }

    /// Plan limits are read only for the subscription on screen.
    private func loadQuota(force: Bool = false) {
        if selectedTab.kind == .cli { quotas.load([selectedTab.id], force: force) }
    }

    @ViewBuilder
    private var costSection: some View {
        let tabs = visibleTabs
        let tab = selectedTab
        Section {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .foregroundColor(Color("TextSecondary"))
                    .accessibilityHidden(true)
                TextField("Search your providers or find one", text: $providerQuery)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(.subheadline)
            }
            if !tabs.isEmpty {
                ProviderTabStrip(tabs: tabs, selectedId: tab.id) { pickedTab = $0 }
                    .listRowInsets(EdgeInsets())
                    .listRowSeparator(.hidden)
                VStack(alignment: .leading, spacing: 12) {
                    CostFacts(facts: facts(tab))
                    Text(caption(tab))
                        .font(.footnote)
                        .foregroundColor(Color("TextSecondary"))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.vertical, 6)
                .listRowSeparator(.hidden, edges: .top)
                modelRows(tab)
                actions(tab)
            }
        }
    }

    @ViewBuilder
    private func modelRows(_ tab: ProviderTab) -> some View {
        let rows = rows(tab)
        if !rows.isEmpty {
            let shown = expandedTab == tab.id ? rows : ModelCost.preview(rows)
            ForEach(shown) { CostRowView(row: $0) }
            if shown.count < rows.count {
                quietButton("Show all \(rows.count) models") { expandedTab = tab.id }
                    .listRowSeparator(.hidden, edges: .bottom)
            }
        } else if tab.kind == nil && !store.isLoadingCloud {
            Text("Couldn't load Cloud prices.")
                .font(.subheadline)
                .foregroundColor(Color("TextSecondary"))
            quietButton("Try again") { Task { await store.loadCloud() } }
                .listRowSeparator(.hidden, edges: .bottom)
        } else if tab.kind == nil {
            HStack(spacing: 10) {
                ProgressView()
                Text("Loading models…")
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
            }
            .accessibilityElement(children: .combine)
        } else {
            Text("No models here yet.")
                .font(.subheadline)
                .foregroundColor(Color("TextSecondary"))
        }
    }

    /// Phones stay read-only for sign-ins and keys: those are set up on the
    /// computer. Credits go through the app's own credits sheet, which decides
    /// between the App Store and the US web link (StorefrontGate).
    @ViewBuilder
    private func actions(_ tab: ProviderTab) -> some View {
        let signIn = tab.kind == nil && !signedIn && auth.isClerkConfigured
        let addCredits = tab.kind == nil && signedIn && storefront.canBuy(.pack)
        let checkAgain = tab.engine.map { $0.group == .local && !$0.isReady } ?? false
        let addProvider = store.engines.contains { !$0.inUse }
        if signIn || addCredits || checkAgain || addProvider {
            let buttons = Group {
                if signIn { quietButton("Sign in") { isPresentingAuth = true } }
                if addCredits {
                    quietButton("Add credits") {
                        creditsRequest = CloudCreditsRequest(reason: plan.cloudModels?.reason, focus: .packs)
                    }
                }
                if checkAgain { quietButton("Check again") { Task { await store.load() } } }
                if addProvider { quietButton("Add a provider", systemImage: "plus") { isCatalogPresented = true } }
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { buttons }
                VStack(alignment: .leading, spacing: 8) { buttons }
            }
            .padding(.vertical, 4)
            .listRowSeparator(.hidden, edges: .bottom)
        }
    }

    private func quietButton(_ title: String, systemImage: String? = nil, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.light()
            action()
        } label: {
            HStack(spacing: 6) {
                if let systemImage { Image(systemName: systemImage).accessibilityHidden(true) }
                Text(title)
            }
            .font(.subheadline.weight(.medium))
            .frame(minHeight: 44)
        }
        .buttonStyle(SettingsQuietButtonStyle())
    }

    /// Under the table: what is missing (no computer, or it didn't answer),
    /// at most 3 "Needs you" rows, and search hits in the rest of the catalog.
    @ViewBuilder
    private var providerExtras: some View {
        let inUse = store.engines.filter(\.inUse)
        let query = trimmedQuery
        if signedIn && store.needsComputer {
            Section {
                Text("Connect a computer to see your subscriptions, API keys and local engines.")
                    .font(.subheadline)
                    .foregroundColor(Color("TextSecondary"))
                quietButton("Connect") { isConnectPresented = true }
            }
        } else if let error = store.error {
            Section {
                FriendlyInlineStateView(
                    style: .offline,
                    icon: "wifi.slash",
                    title: "Couldn't load your providers",
                    message: FriendlyErrorMessage.from(error, doing: "load your providers"),
                    actionTitle: "Retry",
                    action: { Task { await store.load() } }
                )
            }
        } else if store.isLoading && store.engines.isEmpty && signedIn {
            Section {
                ProgressView()
                    .frame(maxWidth: .infinity, alignment: .center)
                    .accessibilityLabel("Loading your providers")
            }
        }
        if query.isEmpty {
            let needsYou = inUse.filter(\.needsYou)
            if !needsYou.isEmpty {
                Section {
                    ForEach(needsYou.prefix(ProviderSearch.needsYouLimit)) { engine in
                        EngineRow(engine: engine)
                    }
                    if needsYou.count > ProviderSearch.needsYouLimit {
                        Text("\(needsYou.count - ProviderSearch.needsYouLimit) more in the tabs above")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    }
                } header: {
                    Text("Needs you · \(needsYou.count)")
                }
            }
        } else {
            let hits = ProviderSearch.matches(store.engines.filter { !$0.inUse }, query: query)
            if !hits.isEmpty || visibleTabs.isEmpty {
                Section {
                    if hits.isEmpty {
                        EmptyArt(kind: .search, size: EmptyArtSize.inline.points)
                        Text("No provider matches “\(query)”.")
                            .font(.caption)
                            .foregroundColor(Color("TextSecondary"))
                    }
                    ForEach(hits) { EngineRow(engine: $0) }
                } header: {
                    Text("Other providers")
                }
            }
        }
    }

    // MARK: Table content

    private func facts(_ tab: ProviderTab) -> [CostFact] {
        guard let engine = tab.engine else {
            return [
                CostFact("Billing", "Credits, per token"),
                CostFact("Credits", ModelCost.credits(signedIn: signedIn, balance: plan.credits?.balanceUsd)),
                CostFact("Default", cloudDefaultName),
            ]
        }
        switch engine.group {
        case .cli:
            return [CostFact("Billing", "Included in plan"), CostFact("Runs in", engine.name),
                    CostFact("Sign-in", ModelCost.signIn(engine))]
        case .api:
            return [CostFact("Billing", "Your API key"), CostFact("Key", engine.isReady ? "Saved" : "Needed")]
        case .local:
            return [CostFact("Billing", "Free"), CostFact("Runs on", "Your computer")]
        }
    }

    /// The person's pick when it is a Cloud model, else the catalog's default.
    private var cloudDefaultName: String {
        if let alias = ModelStore.cloudAlias(modelStore.selectedModelId) {
            let row = store.cloudRows.first { $0.id == alias } ?? modelStore.cloudRow(for: modelStore.selectedModelId)
            return row.map { ModelCost.defaultName($0.name) } ?? alias
        }
        return store.cloudRows.first(where: \.isDefault).map { ModelCost.defaultName($0.name) } ?? ModelCost.unknown
    }

    private func caption(_ tab: ProviderTab) -> String {
        guard let engine = tab.engine else { return "US dollars per 1 million tokens." }
        return ModelCost.caption(engine, window: engine.group == .cli ? quotas.worst(engine.id) : nil)
    }

    private func rows(_ tab: ProviderTab) -> [CostRow] {
        let pick = modelStore.selectedModelId
        guard let engine = tab.engine else {
            return store.cloudRows.map { row in
                let id = ModelStore.cloudPrefix + row.id
                return CostRow(
                    id: id, name: ModelCost.modelName(row.name), logoId: ModelCost.cloudLogoId(row.id),
                    metrics: [CostFact("Context", ModelCost.context(row.contextLength)),
                              CostFact("Input", ModelCost.price(row.inputPer1mUsd)),
                              CostFact("Output", ModelCost.price(row.outputPer1mUsd))],
                    status: ModelCost.cloudStatus(
                        signedIn: signedIn, creditsLoaded: plan.credits != nil,
                        locked: CloudModelsEntitlement.isLocked(plan.cloudModels, provider: row.provider),
                        isPick: pick == id),
                    isPick: pick == id
                )
            }
        }
        return ModelCost.rows(engine, pick: pick)
    }
}

// MARK: - Cost table views

/// One tab per provider, scrolling sideways, the picked one underlined.
private struct ProviderTabStrip: View {
    let tabs: [ProviderTab]
    let selectedId: String
    let onSelect: (String) -> Void

    @ScaledMetric(relativeTo: .subheadline) private var logoSize: CGFloat = 24

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 0) {
                    ForEach(Array(tabs.enumerated()), id: \.element.id) { index, tab in
                        let selected = tab.id == selectedId
                        Button {
                            Haptics.light()
                            onSelect(tab.id)
                        } label: {
                            HStack(spacing: 10) {
                                ModelProviderMark(providerId: tab.id, size: logoSize)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(tab.name)
                                        .font(.subheadline.weight(.semibold))
                                        .foregroundColor(Color(selected ? "TextPrimary" : "TextSecondary"))
                                    Text(tab.subLabel)
                                        .font(.caption)
                                        .foregroundColor(Color("TextTertiary"))
                                }
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 12)
                            .overlay(alignment: .bottom) {
                                Rectangle()
                                    .fill(selected ? Color("TextPrimary") : .clear)
                                    .frame(height: 2)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .id(tab.id)
                        .accessibilityLabel("\(tab.name), \(tab.subLabel)")
                        .accessibilityValue("Tab \(index + 1) of \(tabs.count)")
                        .accessibilityHint("Shows its models and costs")
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("provider-tab-\(tab.id)")
                    }
                }
            }
            .background(alignment: .bottom) {
                Rectangle().fill(Color("BorderSubtle")).frame(height: 1)
            }
            .onChange(of: selectedId, initial: true) { _, id in proxy.scrollTo(id) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Providers")
    }
}

/// The two or three facts under the tabs: side by side, wrapped when they
/// don't fit, stacked at the accessibility text sizes.
private struct CostFacts: View {
    let facts: [CostFact]
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        if typeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(facts) { cell($0) }
            }
        } else {
            // One line each when they fit (a long one takes more width).
            ViewThatFits(in: .horizontal) {
                columns(oneLine: true)
                columns(oneLine: false)
            }
        }
    }

    private func columns(oneLine: Bool) -> some View {
        HStack(alignment: .top, spacing: 10) {
            ForEach(facts) { fact in
                if fact != facts.first {
                    Rectangle().fill(Color("BorderSubtle")).frame(width: 1)
                }
                cell(fact)
                    .fixedSize(horizontal: oneLine, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func cell(_ fact: CostFact) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(fact.label)
                .font(.caption)
                .foregroundColor(Color("TextTertiary"))
            Text(fact.value)
                .font(.footnote.weight(.semibold))
                .foregroundColor(Color("TextPrimary"))
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(fact.label): \(fact.spokenValue)")
    }
}

/// One model: logo, name and id, status on the right, its numbers below.
private struct CostRowView: View {
    let row: CostRow
    @Environment(\.dynamicTypeSize) private var typeSize
    @ScaledMetric(relativeTo: .subheadline) private var logoSize: CGFloat = 28

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ModelProviderMark(providerId: row.logoId, size: logoSize)
            VStack(alignment: .leading, spacing: 10) {
                if typeSize.isAccessibilitySize {
                    title
                    status
                    ForEach(row.metrics) { metric($0) }
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        title.frame(maxWidth: .infinity, alignment: .leading)
                        status.fixedSize()
                    }
                    HStack(alignment: .top, spacing: 8) {
                        ForEach(row.metrics) { metric($0).frame(maxWidth: .infinity, alignment: .leading) }
                        // "Included" and "Free" sit in the same thirds as the prices.
                        if row.metrics.count == 2, row.metrics[1].value.count < 10 {
                            Color.clear.frame(maxWidth: .infinity, maxHeight: 0)
                        }
                    }
                }
            }
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.spoken)
    }

    private var title: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.name)
                .font(.subheadline.weight(.semibold))
                .foregroundColor(Color("TextPrimary"))
            Text(row.id)
                .font(.caption.monospaced())
                .foregroundColor(Color("TextTertiary"))
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var status: some View {
        Text(row.status)
            .font(.footnote)
            .foregroundColor(Color("TextSecondary"))
    }

    private func metric(_ fact: CostFact) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(fact.label)
                .font(.caption)
                .foregroundColor(Color("TextTertiary"))
            Text(fact.value)
                .font(.subheadline)
                .monospacedDigit()
                .foregroundColor(Color("TextPrimary"))
        }
    }
}

// MARK: - Other providers

/// The rest of the runtime catalog: search only, first 8 matches.
private struct OtherProvidersList: View {
    let engines: [ProviderEngine]
    let connected: [ProviderEngine]
    @State private var query = ""

    var body: some View {
        let q = query.trimmingCharacters(in: .whitespaces)
        let hits = ProviderSearch.matches(engines, query: q)
        let already = q.isEmpty ? [] : ProviderSearch.matches(connected, query: q, limit: .max)
        List {
            Section {
                ForEach(hits) { EngineRow(engine: $0) }
                if !already.isEmpty {
                    Text("Already connected: " + already.map(\.name).joined(separator: ", "))
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                }
                if hits.isEmpty {
                    EmptyArt(kind: .search, size: EmptyArtSize.inline.points)
                    Text(q.isEmpty ? "Type a provider name." : "No other provider matches.")
                        .font(.subheadline)
                        .foregroundColor(Color("TextSecondary"))
                }
            } footer: {
                Text("\(engines.count) providers. Connect one on your computer in Settings → Account → Models & providers.")
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Color("BgPrimary"))
        .searchable(text: $query, prompt: "Search \(engines.count) providers")
        .navigationTitle("Other providers")
        .navigationBarTitleDisplayMode(.inline)
    }
}

// MARK: - Engine row

private struct EngineRow: View {
    let engine: ProviderEngine

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: iconName)
                .font(.system(size: 18, weight: .medium))
                .foregroundColor(Color("TextSecondary"))
                .frame(width: 40, height: 40)
                .background(Color("BgPanel"))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusMD))

            VStack(alignment: .leading, spacing: 2) {
                Text(engine.name)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundColor(Color("TextPrimary"))

                HStack(spacing: 6) {
                    Text(engine.kind)
                        .font(.caption)
                    if engine.modelCount > 0 {
                        Text("·")
                            .font(.caption)
                        Text(engine.modelCount == 1 ? "1 model" : "\(engine.modelCount) models")
                            .font(.caption)
                    }
                }
                .foregroundColor(Color("TextSecondary"))
            }

            Spacer()

            Text(engine.status.uppercased())
                .font(.system(size: 10, weight: .bold))
                .foregroundColor(engine.isReady ? Theme.statusSuccess : Theme.statusError)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(engine.isReady ? Theme.statusSuccess.opacity(0.1) : Theme.statusError.opacity(0.1))
                .clipShape(RoundedRectangle(cornerRadius: Theme.radiusSM))
        }
        .padding(.vertical, 4)
    }

    private var iconName: String {
        switch engine.id {
        case "openai", "azure-openai": return "circle.hexagongrid"
        case "anthropic": return "a.circle"
        case "ollama": return "cpu"
        default: return "terminal"
        }
    }
}

// MARK: - Store

@MainActor
final class ProviderManagementStore: ObservableObject {
    /// Every provider the computer knows, Allternit Cloud left out (its own tab).
    @Published private(set) var engines: [ProviderEngine] = []
    @Published private(set) var isLoading = false
    @Published var error: String? = nil
    /// The account has no computer to answer: only the Cloud tab shows.
    @Published private(set) var needsComputer = false
    /// Allternit Cloud's listed models with retail prices. Public, so it
    /// loads signed out, with no computer, and when the computer fails.
    @Published private(set) var cloudRows: [SetupModelRow] = []
    @Published private(set) var isLoadingCloud = true

    private let client = ProviderManagementClient.shared

    func load() async {
        async let cloud: Void = loadCloud()
        async let computer: Void = loadComputer()
        _ = await (cloud, computer)
    }

    /// A failed refresh keeps the prices already on screen.
    func loadCloud() async {
        isLoadingCloud = true
        defer { isLoadingCloud = false }
        let rows = ModelCost.listedCloudRows(await SetupAPI.cloudModelCatalog())
        if !rows.isEmpty { cloudRows = rows }
    }

    private func loadComputer() async {
        guard AuthManager.shared.canCallAccountAPIs else {
            engines = []
            error = nil
            needsComputer = false
            return
        }
        isLoading = true
        error = nil
        defer { isLoading = false }

        async let providersTask = attempt { try await self.client.listProviders() }
        async let authTask = attempt { try await self.client.listAuthStatus() }
        // The local engines answer for themselves; each may fail or time out alone.
        async let ollamaTask = attempt { try await setupWithTimeout(8) { try await ProviderManagementClient.shared.ollamaLiveStatus() } }
        async let ollamaModelsTask = attempt { try await setupWithTimeout(8) { try await ProviderManagementClient.shared.ollamaModels() } }
        async let sidecarModelsTask = attempt { try await setupWithTimeout(8) { try await ProviderManagementClient.shared.sidecarModels() } }
        let (providers, auth) = await (providersTask, authTask)
        if Task.isCancelled { return }

        let statuses = try? auth.get()
        let listed: [ProviderEngine]
        do {
            listed = Self.engines(try providers.get(), statuses: statuses)
        } catch is CancellationError {
            return
        } catch let failure {
            // With no paired runtime the app talks to cloud-api, whose own
            // `/api/v1/providers` lists hosting companies, not model providers.
            // The sign-in list still comes from the computer: build from it.
            if case .decoding? = failure as? APIError, let statuses {
                let models = (try? await AgentChatClient().listModels()) ?? []
                listed = Self.engines(statuses, models: models)
            } else {
                engines = []
                needsComputer = Self.isNoComputer(failure) || Self.isNoComputer(auth)
                if !needsComputer { error = failure.localizedDescription }
                return
            }
        }
        needsComputer = false
        // First load: don't hold the other tabs back for a slow local engine.
        if engines.isEmpty { engines = listed.filter { $0.group != .local } }
        let (ollama, ollamaModels, sidecarModels) = await (ollamaTask, ollamaModelsTask, sidecarModelsTask)
        if Task.isCancelled { return }
        engines = listed.map {
            switch $0.id {
            case "ollama": return $0.withLocalModels(try? ollamaModels.get()).withOllama(try? ollama.get())
            case "allternit-sidecar": return $0.withLocalModels(try? sidecarModels.get())
            default: return $0
            }
        }
    }

    private func attempt<T: Sendable>(_ call: @MainActor () async throws -> T) async -> Result<T, Error> {
        do { return .success(try await call()) } catch { return .failure(error) }
    }

    private static func isNoComputer<T>(_ result: Result<T, Error>) -> Bool {
        if case .failure(let error) = result { return isNoComputer(error) }
        return false
    }

    private static func isNoComputer(_ error: Error) -> Bool {
        if case .unavailable = EnvironmentStore.shared.apiRoute() { return true }
        return isComputeGateRefusal(error)
    }

    private static func engines(_ providers: [ProviderInfo], statuses: [ProviderAuthStatus]?) -> [ProviderEngine] {
        let byId = Dictionary((statuses ?? []).map { ($0.providerId, $0) }, uniquingKeysWith: { first, _ in first })
        let listedIds = Set(providers.map(\.id))
        // The sign-in check also knows engines the provider list leaves out (Ollama, the sidecar).
        let unlisted = engines((statuses ?? []).filter { !listedIds.contains($0.providerId) }, models: [])
        return providers.filter { $0.id != ModelCost.cloudId }.map { provider in
            let auth = byId[provider.id]
            return ProviderEngine(
                id: provider.id,
                name: provider.name,
                group: provider.isSubprocess ? .cli : (provider.isLocal ? .local : .api),
                // No sign-in row: a CLI is "not checked"; for the rest the
                // provider list's own check counts.
                authStatus: auth?.status ?? (provider.isSubprocess ? "unknown" : (provider.isReady ? "ok" : "missing")),
                authenticated: auth?.authenticated ?? (!provider.isSubprocess && provider.isReady),
                models: provider.modelRows
            )
        } + unlisted
    }

    private static func engines(_ statuses: [ProviderAuthStatus], models: [RuntimeModel]) -> [ProviderEngine] {
        let byProvider = Dictionary(grouping: models.filter { !$0.isHidden }, by: \.provider)
        return statuses.filter { $0.providerId != ModelCost.cloudId }.map { auth in
            let prefix = auth.providerId + "/"
            return ProviderEngine(
                id: auth.providerId,
                name: ModelCost.toolNames[auth.providerId] ?? ModelProviderNames.name(auth.providerId),
                group: auth.providerType == "subprocess" ? .cli : (auth.providerType == "local" ? .local : .api),
                authStatus: auth.status,
                authenticated: auth.authenticated,
                models: (byProvider[auth.providerId] ?? []).map {
                    ProviderModel(id: $0.id.hasPrefix(prefix) ? String($0.id.dropFirst(prefix.count)) : $0.id, name: $0.name,
                                  inputPer1mUsd: $0.inputPer1mUsd, outputPer1mUsd: $0.outputPer1mUsd)
                }
            )
        }
    }
}

/// Name/id search over providers: names that start with the query first, at most `limit`.
enum ProviderSearch {
    static let limit = 8
    static let needsYouLimit = 3

    static func matches(_ engines: [ProviderEngine], query: String, limit: Int = ProviderSearch.limit) -> [ProviderEngine] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return [] }
        let hits = engines.filter { $0.name.lowercased().contains(q) || $0.id.lowercased().contains(q) }
        func starts(_ e: ProviderEngine) -> Bool { e.name.lowercased().hasPrefix(q) || e.id.lowercased().hasPrefix(q) }
        return Array(hits.sorted {
            starts($0) != starts($1) ? starts($0) : $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }.prefix(limit))
    }
}

enum ProviderGroup: Int, Sendable {
    // In tab order.
    case cli, api, local

    var kindLabel: String {
        switch self {
        case .cli: return "CLI"
        case .api: return "Cloud"
        case .local: return "Local"
        }
    }

    /// The small line under a tab's name.
    var subLabel: String {
        switch self {
        case .cli: return "Subscription"
        case .api: return "API key"
        case .local: return "Your computer"
        }
    }
}

struct ProviderEngine: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let group: ProviderGroup
    /// `status` of `providers/auth/status`: ok, not_required, missing,
    /// unknown, not_installed.
    var authStatus: String
    var authenticated: Bool
    var models: [ProviderModel]

    var kind: String { group.kindLabel }
    var modelCount: Int { models.count }
    /// The computer reports its local engines as signed in without checking,
    /// so a local engine counts only once it lists a model.
    private var hasNothingToRun: Bool { group == .local && models.isEmpty }
    var isReady: Bool { ModelCost.blocked(self) == nil && !hasNothingToRun }
    /// The word on an `EngineRow`, the same one its tab shows.
    var status: String { ModelCost.blocked(self) ?? (hasNothingToRun ? "No models" : "Ready") }
    /// Signed in, or an installed CLI waiting for sign-in. Everything else is catalog.
    var inUse: Bool {
        if hasNothingToRun { return false }
        return authenticated || (group == .cli && authStatus != "not_installed")
    }
    var needsYou: Bool { inUse && !isReady }

    /// The engine's own model list, for when the provider list has none.
    func withLocalModels(_ names: [String]?) -> ProviderEngine {
        guard models.isEmpty, let names else { return self }
        var copy = self
        copy.models = names.map { ProviderModel(id: $0, name: $0) }
        return copy
    }

    /// Ollama's live answer (running, pulled models) beats the catalog's.
    func withOllama(_ live: OllamaLiveStatus?) -> ProviderEngine {
        guard let live else { return self }
        var copy = self
        copy.authenticated = live.running
        copy.authStatus = live.running ? "ok" : "unknown"
        if live.running, !live.models.isEmpty {
            copy.models = live.models.map { name in models.first { $0.id == name } ?? ProviderModel(id: name, name: name) }
        }
        return copy
    }
}

// MARK: - Cost table rules

/// One tab: Allternit Cloud (no engine) or a provider on the computer.
struct ProviderTab: Identifiable, Equatable {
    let id: String
    let name: String
    let engine: ProviderEngine?

    static let cloud = ProviderTab(id: ModelCost.cloudId, name: "Allternit Cloud", engine: nil)

    /// nil = Allternit Cloud.
    var kind: ProviderGroup? { engine?.group }
    var subLabel: String { engine?.group.subLabel ?? "Credits" }
}

/// A label and its value: a fact under the tabs, or a cell of a model row.
struct CostFact: Identifiable, Equatable {
    let label: String
    let value: String
    var id: String { label }

    init(_ label: String, _ value: String) {
        self.label = label
        self.value = value
    }

    var spokenValue: String { value == ModelCost.unknown ? "not known" : value }
}

struct CostRow: Identifiable, Equatable {
    /// `provider/model`, as the model picker saves it.
    let id: String
    let name: String
    let logoId: String
    let metrics: [CostFact]
    let status: String
    let isPick: Bool

    /// VoiceOver: "Claude Sonnet 5.5, Needs credits. Context 1,000,000, Input $3.00, Output $15.00".
    var spoken: String {
        "\(name), \(status). " + metrics.map { "\($0.label) \($0.spokenValue)" }.joined(separator: ", ")
    }
}

/// The rules every surface shares for the cost table (contract C1-C4; web
/// `src/lib/model-cost.ts`). Pure, so tests cover them.
enum ModelCost {
    static let cloudId = "allternit"
    static let unknown = "–"
    static let subscriptionOrder = ["claude-cli", "codex-cli", "kimi-cli", "qwen-cli", "grok", "antigravity", "opencode"]
    /// Names for when only the sign-in list answers (it carries ids only).
    static let toolNames = [
        "claude-cli": "Claude Code", "codex-cli": "Codex", "kimi-cli": "Kimi Code", "qwen-cli": "Qwen Code",
        "grok": "Grok Build", "antigravity": "Antigravity", "opencode": "OpenCode",
    ]
    /// What pays for a subscription: "Covered by your <plan>".
    private static let plans = [
        "claude-cli": "Claude plan", "codex-cli": "ChatGPT plan", "kimi-cli": "Kimi plan", "qwen-cli": "Qwen account",
        "grok": "Grok plan", "antigravity": "Google plan", "opencode": "OpenCode account",
    ]

    // MARK: C1 tabs

    static func providerId(ofModel id: String?) -> String? {
        guard let id, let slash = id.firstIndex(of: "/"), slash != id.startIndex else { return nil }
        return String(id[..<slash])
    }

    /// Cloud first, then what is in use and the current pick's provider.
    static func tabs(_ engines: [ProviderEngine], pick: String?) -> [ProviderTab] {
        let pickProvider = providerId(ofModel: pick)
        func rank(_ e: ProviderEngine) -> (Int, Int) {
            (e.group.rawValue, e.group == .cli ? subscriptionOrder.firstIndex(of: e.id) ?? subscriptionOrder.count : 0)
        }
        let shown = engines
            .filter { $0.id != cloudId && ($0.inUse || $0.id == pickProvider) }
            .sorted { a, b in
                rank(a) != rank(b) ? rank(a) < rank(b) : a.name.localizedCaseInsensitiveCompare(b.name) == .orderedAscending
            }
        return [.cloud] + shown.map { ProviderTab(id: $0.id, name: $0.name, engine: $0) }
    }

    /// The tapped tab, else the pick's provider, else Cloud. When the search
    /// hides that tab, the first one it left.
    static func selected(_ all: [ProviderTab], visible: [ProviderTab], tapped: String?, pick: String?) -> ProviderTab {
        let pickProvider = providerId(ofModel: pick)
        let current = all.first { $0.id == tapped } ?? all.first { $0.id == pickProvider } ?? .cloud
        return visible.contains { $0.id == current.id } ? current : visible.first ?? current
    }

    // MARK: C2 formats

    static func price(_ usd: Double?) -> String {
        guard let usd, usd.isFinite, usd >= 0 else { return unknown }
        if usd == 0 { return "$0.00" }
        if usd < 0.00005 { return "<$0.0001" }
        if usd >= 1 { return String(format: "$%.2f", usd) }
        var text = String(format: "$%.4f", usd)
        while text.hasSuffix("0"), text.count > "$0.00".count { text.removeLast() }
        return text
    }

    static func context(_ tokens: Int?) -> String {
        guard let tokens, tokens > 0 else { return unknown }
        return tokens.formatted(.number.locale(Locale(identifier: "en_US")))
    }

    /// "Anthropic: Claude Sonnet 5.5" → "Claude Sonnet 5.5": the logo names the maker.
    static func modelName(_ name: String) -> String {
        guard let colon = name.range(of: ": "), colon.lowerBound != name.startIndex else { return name }
        return String(name[colon.upperBound...])
    }

    /// The Default fact is short: "Sonnet 5.5".
    static func defaultName(_ name: String) -> String {
        let model = modelName(name)
        return model.hasPrefix("Claude ") ? String(model.dropFirst("Claude ".count)) : model
    }

    static func cloudLogoId(_ alias: String) -> String {
        if alias.hasPrefix("claude") { return "anthropic" }
        return RuntimeLogo.asset(for: alias) == nil ? cloudId : alias
    }

    static func listedCloudRows(_ rows: [SetupModelRow]) -> [SetupModelRow] {
        rows.filter { !$0.isHidden && $0.lane != "open" }
    }

    // MARK: C3 facts, columns, caption

    /// `balance` is nil until the account answers: never "None left" then.
    static func credits(signedIn: Bool, balance: Double?) -> String {
        guard signedIn else { return "Sign in to see" }
        guard let balance else { return unknown }
        if balance <= 0 { return "None left" }
        return balance < 0.01 ? "<$0.01" : String(format: "$%.2f", balance)
    }

    static func signIn(_ engine: ProviderEngine) -> String {
        if engine.authStatus == "unknown" { return "Not checked" }
        return engine.authenticated ? "Signed in" : "Not signed in"
    }

    static func isPriced(_ model: ProviderModel) -> Bool {
        guard let input = model.inputPer1mUsd, let output = model.outputPer1mUsd else { return false }
        return !(input == 0 && output == 0)
    }

    static func caption(_ engine: ProviderEngine, window: ProviderLimitWindow?, now: Date = Date()) -> String {
        switch engine.group {
        case .local:
            return "Runs on your computer. Nothing to pay."
        case .api:
            let bills = "\(engine.name) bills your key."
            return engine.models.contains(where: isPriced)
                ? "\(engine.name)'s list prices, US dollars per 1 million tokens. \(bills)" : bills
        case .cli:
            let covered = "Covered by your \(plans[engine.id] ?? "\(engine.name) plan"), up to its limits."
            guard let window else { return covered }
            let left = max(0, Int(((1 - window.usedRatio) * 100).rounded()))
            let resets = window.resetDate.map { ", resets \(usageResetLabel($0, now: now))" } ?? ""
            return "\(covered) \(window.displayLabel): \(left)% left\(resets)."
        }
    }

    static func rows(_ engine: ProviderEngine, pick: String?) -> [CostRow] {
        let priced = engine.group == .api && engine.models.contains(where: isPriced)
        let blocked = blocked(engine)
        return engine.models.map { model in
            let prefix = engine.id + "/"
            let id = model.id.hasPrefix(prefix) ? model.id : prefix + model.id
            var metrics = [CostFact("Context", context(model.contextWindow))]
            if priced {
                let known = isPriced(model)
                metrics += [CostFact("Input", known ? price(model.inputPer1mUsd) : unknown),
                            CostFact("Output", known ? price(model.outputPer1mUsd) : unknown)]
            } else {
                switch engine.group {
                case .cli: metrics.append(CostFact("Cost", "Included"))
                case .api: metrics.append(CostFact("Cost", "Billed by \(engine.name)"))
                case .local: metrics.append(CostFact("Cost", "Free"))
                }
            }
            let logo = engine.group == .api && RuntimeLogo.asset(for: model.id) != nil ? model.id : engine.id
            let isPick = pick == id || pick == prefix + model.id
            return CostRow(id: id, name: modelName(model.name), logoId: logo, metrics: metrics,
                           status: blocked ?? (isPick ? "In use" : "Ready"), isPick: isPick)
        }
    }

    /// A long list starts with 12 models, plus the one in use.
    static func preview(_ rows: [CostRow], limit: Int = 12) -> [CostRow] {
        rows.count <= limit ? rows : rows.prefix(limit) + rows.dropFirst(limit).filter(\.isPick)
    }

    // MARK: C4 status

    static func cloudStatus(signedIn: Bool, creditsLoaded: Bool, locked: Bool, isPick: Bool) -> String {
        if !signedIn { return "Not signed in" }
        if !creditsLoaded { return "Not checked" }
        if locked { return "Needs credits" }
        return isPick ? "In use" : "Ready"
    }

    /// Why nothing in this provider can run now; nil = ready.
    static func blocked(_ engine: ProviderEngine) -> String? {
        switch engine.group {
        case .cli:
            if engine.authStatus == "not_installed" { return "Not installed" }
            if engine.authStatus == "unknown" { return "Not checked" }
            return engine.authenticated ? nil : "Not signed in"
        case .api: return engine.authenticated ? nil : "Needs key"
        case .local: return engine.authenticated ? nil : "Stopped"
        }
    }
}
