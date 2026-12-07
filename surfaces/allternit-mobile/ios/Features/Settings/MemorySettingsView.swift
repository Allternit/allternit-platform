import SwiftUI

/// Settings › Memory (Shell IA M7, 2I1-5; web MemorySettingsPanel.tsx).
/// Pushed from SettingsView (Assistant › Memory) and from a chat's "Memory
/// used" sheet. No new tab: this is the existing memory screen, laid out as
/// the memory hub:
/// - Top right: the capsule, Search · Summary | Saved · Ask/Add.
/// - Status strip on top: Sleep, Memory Drive, Behavior, Reflect. Sleep and
///   Drive open their full cards in a sheet, Behavior opens Gizzi's Behavior
///   (sliders + instructions), Reflect pushes Memory › Reflect.
/// - Summary: SUMMARY.md with the pinned "Ask or update" box (Changed N · Undo).
/// - Saved: GET /memory/saved (edit and forget per entry), what memory learned
///   from chats (read only), the chat memory switch, About you, knowledge
///   review, the memory map and indexed documents; the pinned box tells
///   Allternit something to remember.
struct MemorySettingsView: View {
    @ObservedObject private var settings = SettingsStore.shared
    @EnvironmentObject private var authManager: AuthManager

    private enum Sheet: String, Identifiable {
        case sleep, drive, behavior
        var id: String { rawValue }
    }

    @StateObject private var upkeep = MemoryUpkeepModel()
    @StateObject private var summary = MemorySummaryModel()
    @StateObject private var saved = SavedMemoriesModel()
    @StateObject private var behavior = UserBehaviorModel()

    @State private var tab: MemoryHubTab = .summary
    @State private var query = ""
    @State private var searching = false
    @State private var sheet: Sheet? = nil
    @State private var reflectOpen = false
    @State private var refreshToken = 0
    @State private var addDraft = ""
    @State private var adding = false
    @State private var addNotice: String? = nil
    @FocusState private var askFocused: Bool
    @FocusState private var addFocused: Bool

    var body: some View {
        // Dot docking title like every other page (A4/A6).
        DockingTitleScrollView(title: "Memory", chrome: .navigationBar) {
            VStack(alignment: .leading, spacing: 0) {
                if !authManager.canCallAccountAPIs {
                    SettingsSignedOutView(message: "Sign in to see and change your memory.")
                        .padding(.horizontal, 20)
                        .padding(.top, 12)
                }
                MemoryStatusStrip(lines: statusLines)
                    .padding(.horizontal, 20)
                    .padding(.top, 12)
                switch tab {
                case .summary:
                    MemorySummaryBody(model: summary, query: query)
                        .padding(.horizontal, 20)
                        .padding(.top, 20)
                case .saved:
                    savedTab
                }
            }
            .padding(.bottom, 20)
        }
        .refreshable { await reloadAll() }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if authManager.canCallAccountAPIs { pinnedBar }
        }
        .background(Color("BgPrimary"))
        .navigationTitle("Memory")
        .navigationBarTitleDisplayMode(.inline)
        // The docked title stops before the capsule.
        .dockLeadingReserve(PhoneHeaderMetrics.toolbarLeadEnd)
        .dockTrailingReserve(MemoryCapsuleBar.reserve)
        .phoneTopSearch(active: $searching, query: $query,
                        placeholder: tab == .summary ? "Search the summary" : "Search saved memories")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                MemoryCapsuleBar(tab: $tab, busy: summary.regenerating, onSearch: { searching = true }) {
                    if tab == .summary { askFocused = true } else { addFocused = true }
                }
            }
        }
        .navigationDestination(isPresented: $reflectOpen) { MemoryReflectView() }
        .sheet(item: $sheet, onDismiss: {
            upkeep.paused = false
            Task { await upkeep.load() }
        }) { which in
            switch which {
            case .sleep: MemorySleepSheet()
            case .drive: MemoryDriveSheet()
            case .behavior: MemoryBehaviorSheet(model: behavior)
            }
        }
        .task {
            summary.onChanged = { Task { await saved.reload() } }
            saved.onChanged = {
                refreshToken += 1
                Task { await summary.reload() }
            }
            await reloadAll()
        }
        .task { await upkeep.pollWhileSleeping() }
        .onChange(of: authManager.isSignedIn) { _, _ in Task { await reloadAll() } }
    }

    private var statusLines: [MemoryStatusLine] {
        [
            MemoryStatusLine(id: "sleep", name: "Sleep", icon: "moon.zzz", text: upkeep.sleep,
                             attention: upkeep.sleepAttention, live: upkeep.sleeping) {
                upkeep.paused = true
                sheet = .sleep
            },
            MemoryStatusLine(id: "drive", name: "Memory Drive", icon: "externaldrive", text: upkeep.drive,
                             attention: upkeep.driveAttention) { sheet = .drive },
            MemoryStatusLine(id: "behavior", name: "Behavior", icon: "slider.horizontal.3", text: behavior.line) { sheet = .behavior },
            MemoryStatusLine(id: "reflect", name: "Reflect", icon: "sparkles", text: "A look back") { reflectOpen = true },
        ]
    }

    @ViewBuilder private var savedTab: some View {
        SavedMemoriesList(model: saved, query: query)
            .padding(.horizontal, 20)
            .padding(.top, 16)
        MemoryLearnedSection(query: query, refreshToken: refreshToken)
        Toggle(isOn: $settings.generateMemoryFromHistory) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Generate memory from chat history")
                    .font(.subheadline)
                    .foregroundColor(Color("TextPrimary"))
                Text("Let Allternit learn from your chats to personalize replies.")
                    .font(.caption)
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        .tint(Color("AccentPrimary"))
        .padding(.horizontal, 20)
        .padding(.top, 20)
        MemoryAboutYouSection(refreshToken: refreshToken)
        // Knowledge review (KnowledgeReviewView.swift): flags and proposals.
        MemoryKnowledgeRow(refreshToken: refreshToken)
        // The account memory map (every bot plus your own memory).
        ImpactMapView(botId: nil)
            .padding(.horizontal, 20)
            .padding(.top, 20)
        MemoryDocumentsSection(query: query, refreshToken: refreshToken)
    }

    @ViewBuilder private var pinnedBar: some View {
        switch tab {
        case .summary:
            MemoryPinnedBar { MemoryAskBar(model: summary, focused: $askFocused) }
        case .saved:
            MemoryPinnedBar(notice: addNotice) {
                MemoryInputRow(text: $addDraft, placeholder: "Tell Allternit something to remember",
                               label: "Tell Allternit something to remember", sendLabel: "Add to memory",
                               busy: adding, focused: $addFocused) {
                    Task { await remember() }
                }
            }
        }
    }

    @MainActor
    private func reloadAll() async {
        refreshToken += 1
        guard authManager.canCallAccountAPIs else { return }
        // Models are main-actor classes: hand them to the child tasks, not the view.
        let (u, m, v, b) = (upkeep, summary, saved, behavior)
        async let one: Void = u.load()
        async let two: Void = m.reload()
        async let three: Void = v.reload()
        async let four: Void = b.reload()
        _ = await (one, two, three, four)
    }

    @MainActor
    private func remember() async {
        let text = addDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        adding = true
        addNotice = nil
        defer { adding = false }
        do {
            let facts = try await MemoryHubClient.remember(text)
            addDraft = ""
            addNotice = facts == 0 ? "Already in memory." : "Added to memory."
            await saved.reload()
            await summary.reload()
        } catch {
            addNotice = memoryNeedsComputer(error)
                ? "Memory is kept on your computer. Add a computer to save memories."
                : "Couldn't reach memory. Try again when Allternit is connected."
        }
    }
}

/// People, projects and other things memory learned from chats (memory v2
/// entities), grouped by type. Read only; hidden when there are none.
private struct MemoryLearnedSection: View {
    let query: String
    let refreshToken: Int
    @State private var entities: [LearnedEntity] = []

    private struct EntityGroup: Identifiable {
        let type: String
        let items: [LearnedEntity]
        var id: String { type }
    }

    private var groups: [EntityGroup] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let shown = q.isEmpty ? entities : entities.filter { "\($0.name) \($0.summary ?? "")".lowercased().contains(q) }
        let byType = Dictionary(grouping: shown) { ($0.type ?? "").isEmpty ? "Other" : $0.type! }
        return byType.keys.sorted().map { EntityGroup(type: $0, items: byType[$0] ?? []) }
    }

    var body: some View {
        Group {
            if !groups.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Learned from your chats").font(.headline).foregroundColor(Color("TextPrimary"))
                        Text("People, projects and other things Allternit picked up. Read only.")
                            .font(.footnote).foregroundColor(Color("TextSecondary"))
                    }
                    ForEach(groups) { group in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(group.type.capitalized).font(.caption.weight(.semibold)).foregroundColor(Color("TextTertiary"))
                            ForEach(group.items) { e in
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(e.name).font(.subheadline).foregroundColor(Color("TextPrimary"))
                                    if let s = e.summary, !s.isEmpty {
                                        Text(s).font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(3)
                                    }
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, 20)
                .padding(.top, 24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .task(id: refreshToken) { entities = await MemoryHubClient.learnedEntities() }
    }
}

/// Indexed documents (`GET /memory/documents`), filtered by the capsule's
/// search. Kept from the old Drive section; each opens a read-only detail.
private struct MemoryDocumentsSection: View {
    let query: String
    let refreshToken: Int

    @State private var documents: [MemoryDocument] = []
    @State private var isLoading = false
    @State private var loadError: String? = nil
    @State private var needsComputer = false
    @State private var selectedDocument: MemoryDocument? = nil

    private let client = MemoryClient()

    private var filtered: [MemoryDocument] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return documents }
        return documents.filter {
            $0.title.localizedCaseInsensitiveContains(q) || $0.sourceType.localizedCaseInsensitiveContains(q)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Documents")
                .font(.headline)
                .foregroundColor(Color("TextPrimary"))
                .padding(.horizontal, 20)
            content
        }
        .padding(.top, 24)
        .task(id: refreshToken) { await load() }
        .sheet(item: $selectedDocument) { document in
            MemoryDocumentDetailView(document: document)
        }
    }

    @ViewBuilder
    private var content: some View {
        if isLoading && documents.isEmpty && loadError == nil {
            MemoryShimmer(widths: [0.7, 0.5], label: "Loading documents").padding(.horizontal, 20)
        } else if needsComputer, documents.isEmpty {
            Text("Your memory files are kept on your computer. Add a computer to see and edit them.")
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 20)
                .accessibilityIdentifier("memoryNeedsComputer")
        } else if let loadError, documents.isEmpty {
            FriendlyInlineStateView(
                style: .error, icon: "exclamationmark.triangle",
                title: "Couldn't load documents", message: FriendlyErrorMessage.from(loadError),
                actionTitle: "Retry", action: { Task { await load() } }
            )
            .padding(.horizontal, 20)
            .accessibilityIdentifier("memoryLoadError")
        } else if filtered.isEmpty {
            FriendlyInlineStateView(title: query.isEmpty ? "No indexed documents yet." : "No documents match your search.",
                                    art: query.isEmpty ? .sheets : .search)
                .padding(.horizontal, 20)
        } else {
            LazyVStack(spacing: 0) {
                ForEach(filtered) { document in
                    documentRow(document)
                    Divider().background(Color("BorderSubtle")).padding(.leading, 68)
                }
            }
        }
    }

    private func documentRow(_ document: MemoryDocument) -> some View {
        Button(action: {
            Haptics.light()
            selectedDocument = document
        }) {
            HStack(spacing: 12) {
                ZStack {
                    Circle().fill(Color("FillNeutral"))
                    Image(systemName: "doc.text")
                        .font(.subheadline)
                        .foregroundColor(Color("TextPrimary"))
                }
                .frame(width: 40, height: 40)

                VStack(alignment: .leading, spacing: 2) {
                    Text(document.title)
                        .font(.subheadline)
                        .fontWeight(.semibold)
                        .foregroundColor(Color("TextPrimary"))
                        .lineLimit(1)
                    Text("\(document.sourceType) · \(document.chunkCount) chunk\(document.chunkCount == 1 ? "" : "s")")
                        .font(.caption)
                        .foregroundColor(Color("TextSecondary"))
                }

                Spacer(minLength: 8)

                Image(systemName: "chevron.right")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundColor(Color("TextSecondary"))
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @MainActor
    private func load() async {
        if documents.isEmpty { isLoading = true }
        loadError = nil
        needsComputer = false
        defer { isLoading = false }
        do {
            documents = try await client.listDocuments()
        } catch is CancellationError {
        } catch {
            if memoryNeedsComputer(error) { needsComputer = true } else { loadError = error.localizedDescription }
        }
    }
}

/// Read-only detail sheet for a memory document. The document list API
/// returns metadata only (no content field), so this shows every stored
/// field verbatim.
private struct MemoryDocumentDetailView: View {
    let document: MemoryDocument
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    detailRow("Title", value: document.title)
                    detailRow("Source type", value: document.sourceType)
                    if let sourceURL = document.sourceUrl, !sourceURL.isEmpty {
                        detailRow("Source URL", value: sourceURL)
                    }
                    detailRow("Chunks", value: String(document.chunkCount))
                    detailRow("Indexed", value: document.isIndexed ? "Yes" : "No")
                    if let agentId = document.agentId, !agentId.isEmpty {
                        detailRow("Agent", value: agentId)
                    }
                    detailRow("Created", value: document.createdAt)
                    detailRow("Updated", value: document.updatedAt)
                }
                .padding(20)
            }
            .background(Color("BgPrimary"))
            .navigationTitle("Memory")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Close") { dismiss() }
                }
            }
        }
    }

    private func detailRow(_ label: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label)
                .font(.caption)
                .foregroundColor(Color("TextSecondary"))
            Text(value)
                .font(.subheadline)
                .foregroundColor(Color("TextPrimary"))
                .textSelection(.enabled)
        }
    }
}

// MARK: - About you

/// Section 1: the twin profile bots speak from, plus what bots are told
/// about you right now. The full voice and bot-scope controls stay in
/// "Your twin".
private struct MemoryAboutYouSection: View {
    let refreshToken: Int
    @EnvironmentObject private var authManager: AuthManager

    private enum Phase: Equatable { case loading, unavailable, noComputer, failed(String), ready }

    @State private var phase: Phase = .loading
    @State private var profile = TwinProfile(displayName: "", speakingStyle: "", signature: "", ownerDisclosure: "", updatedAt: nil)
    @State private var saved: TwinProfile? = nil
    @State private var context: TwinContext? = nil
    @State private var saving = false
    @State private var note: String? = nil
    @State private var saveError: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("About you")
                .font(.headline)
                .foregroundColor(Color("TextPrimary"))
            if !authManager.canCallAccountAPIs {
                SettingsSignedOutView(message: "Sign in to see what Allternit knows about you.")
            } else {
                switch phase {
                case .loading:
                    HStack(spacing: 10) {
                        ProgressView()
                        Text("Loading…").font(.subheadline).foregroundColor(Color("TextSecondary"))
                    }
                case .unavailable:
                    Text("Your twin isn't available on this computer yet. Update Allternit Desktop, then pull to refresh.")
                        .font(.footnote).foregroundColor(Color("TextSecondary"))
                case .noComputer:
                    Text("Your profile is kept on your computer. Add a computer to see and edit it.")
                        .font(.footnote).foregroundColor(Color("TextSecondary"))
                case .failed(let message):
                    FriendlyInlineStateView(
                        style: .error, icon: "exclamationmark.triangle",
                        title: "Couldn't load your profile", message: message,
                        actionTitle: "Retry", action: { Task { await load() } }
                    )
                case .ready:
                    field("Name your bots speak for", text: $profile.displayName, prompt: "Your name", axis: false, limit: 200)
                    field("How it speaks", text: $profile.speakingStyle, prompt: "Plain and direct. Short sentences.", axis: true, limit: 2000)
                    field("Signature", text: $profile.signature, prompt: "Your name, via Allternit", axis: false, limit: 2000)
                    field("What bots may say about you", text: $profile.ownerDisclosure, prompt: "Share my availability. Never my address or finances.", axis: true, limit: 2000)
                    HStack {
                        Button {
                            Task { await save() }
                        } label: {
                            HStack(spacing: 6) {
                                if saving { ProgressView() }
                                Text(saving ? "Saving…" : "Save")
                            }
                        }
                        .disabled(saving || profile == saved)
                        Spacer()
                        NavigationLink {
                            TwinSettingsView()
                        } label: {
                            Text("Open Your twin")
                        }
                    }
                    .font(.subheadline.weight(.medium))
                    if let saveError {
                        Text(saveError).font(.caption).foregroundColor(Theme.statusError)
                    } else if let note {
                        Text(note).font(.caption).foregroundColor(Color("TextSecondary"))
                    }
                    contextBlock
                }
            }
        }
        .padding(.horizontal, 20)
        .padding(.top, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: refreshToken) { await load() }
        .onChange(of: authManager.isSignedIn) { _, _ in Task { await load() } }
    }

    @ViewBuilder
    private var contextBlock: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("What bots are told about you")
                .font(.caption.weight(.medium))
                .foregroundColor(Color("TextSecondary"))
            if let context, context.configured, !context.context.isEmpty {
                Text(context.context)
                    .font(.footnote)
                    .foregroundColor(Color("TextPrimary"))
                    .textSelection(.enabled)
            } else {
                Text("Nothing yet. Fill in the fields above and bots will use them from their next turn.")
                    .font(.footnote)
                    .foregroundColor(Color("TextSecondary"))
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color("BgSecondary"))
        .cornerRadius(10)
    }

    private func field(_ label: String, text: Binding<String>, prompt: String, axis: Bool, limit: Int) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption.weight(.medium)).foregroundColor(Color("TextSecondary"))
            Group {
                if axis {
                    TextField(prompt, text: text, axis: .vertical).lineLimit(2...6)
                } else {
                    TextField(prompt, text: text)
                }
            }
            .font(.subheadline)
            .foregroundColor(Color("TextPrimary"))
            .padding(10)
            .background(Color("BgSecondary"))
            .cornerRadius(10)
            .onChange(of: text.wrappedValue) { _, new in
                if new.count > limit { text.wrappedValue = String(new.prefix(limit)) }
                note = nil
            }
        }
    }

    @MainActor
    private func load() async {
        guard authManager.canCallAccountAPIs else { return }
        if phase != .ready { phase = .loading }
        do {
            guard let p = try await TwinClient.shared.profile() else {
                phase = .unavailable
                return
            }
            if saved == nil || profile == saved { profile = p }
            saved = p
            context = try? await TwinClient.shared.context()
            phase = .ready
        } catch is CancellationError {
        } catch {
            if phase != .ready { phase = memoryNeedsComputer(error) ? .noComputer : .failed(SettingsLoadFailure.from(error).message) }
        }
    }

    @MainActor
    private func save() async {
        saving = true
        saveError = nil
        note = nil
        defer { saving = false }
        do {
            let result = try await TwinClient.shared.saveProfile(profile)
            profile = result
            saved = result
            context = try? await TwinClient.shared.context()
            note = "Saved. Every bot uses this from its next turn."
        } catch {
            saveError = "Couldn't save. \(TwinSettingsView.errorText(error))"
        }
    }
}

/// True when a memory call failed because no computer is paired (428 from the
/// cloud, or the 503 the app raises itself with no runtime). Memory lives on
/// the computer, so this is a calm state, not an error.
func memoryNeedsComputer(_ error: Error) -> Bool {
    if let relay = error as? RuntimeRelayError, case .noComputer = relay { return true }
    guard let api = error as? APIError else { return false }
    if case .httpError(let status, _) = api, status == 428 || status == 503 { return true }
    return api.isComputeGateRefusal
}
