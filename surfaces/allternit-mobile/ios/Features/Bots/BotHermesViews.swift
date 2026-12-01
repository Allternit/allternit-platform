import SwiftUI

// Hermes parity, bot page (SPEC-hermes-parity-2026-10-31.md sections 3 and 4):
// the four tiles above the rows (Soul, Memory, Skills, Usage) and the pages
// they open. Data comes from `GET /bot-hub/:id/summary`; a value with no real
// source is hidden, a loading tile shows a quiet placeholder, an errored tile
// shows no value.

// MARK: - Summary loading

@MainActor
final class BotSummaryModel: ObservableObject {
    enum Phase { case loading, loaded(BotSummary), failed }
    @Published private(set) var phase: Phase = .loading

    var summary: BotSummary? {
        if case .loaded(let s) = phase { return s }
        return nil
    }

    func load(botId: String) async {
        if summary == nil { phase = .loading }
        do {
            phase = .loaded(try await HermesClient.shared.summary(botId: botId))
        } catch is CancellationError {
        } catch {
            if summary == nil { phase = .failed }
        }
    }
}

// MARK: - Tiles

struct BotSummaryTiles: View {
    let bot: AgentRecord
    @ObservedObject var model: BotSummaryModel
    @EnvironmentObject private var navigator: BotNavigator

    var body: some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
            tile("Soul", icon: "heart.text.square", value: soulValue, route: .soul(bot.id))
            tile("Memory", icon: "brain", value: memoryValue, route: .memory(bot.id))
            tile("Skills", icon: "puzzlepiece.extension", value: skillsValue, route: .skills(bot.id))
            tile("Usage", icon: "chart.bar", value: usageValue, route: .usage(bot.id))
        }
        .padding(.horizontal, 14)
    }

    private var soulValue: String? {
        guard let at = model.summary?.soul?.updatedAt, !at.isEmpty else { return nil }
        let rel = BotTime.relative(at)
        return rel.isEmpty ? nil : "Edited \(rel)"
    }

    private var memoryValue: String? {
        model.summary?.memory?.count.map { "\($0) saved" }
    }

    private var skillsValue: String? {
        model.summary?.skills?.on.map { "\($0) on" }
    }

    private var usageValue: String? {
        guard let usage = model.summary?.usage else { return nil }
        if let spend = usage.spendUsd30d {
            return spend.formatted(.currency(code: "USD")) + " · 30 days"
        }
        return usage.sessions30d.map { "\($0) \($0 == 1 ? "session" : "sessions") · 30 days" }
    }

    private func tile(_ title: String, icon: String, value: String?, route: BotRoute) -> some View {
        Button { navigator.open(route) } label: {
            VStack(alignment: .leading, spacing: 6) {
                BotGlyphTile(systemImage: icon, size: 30)
                Text(title)
                    .font(.body.weight(.semibold))
                    .foregroundColor(Color("TextPrimary"))
                Group {
                    if let value {
                        Text(value).foregroundColor(Color("TextTertiary"))
                    } else if case .loading = model.phase {
                        RoundedRectangle(cornerRadius: 4).fill(Color("FillNeutral")).frame(width: 64, height: 10)
                    } else {
                        Text(" ")
                    }
                }
                .font(.footnote)
                .lineLimit(2)
                .frame(minHeight: 14, alignment: .leading)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(value.map { "\(title), \($0)" } ?? title)
    }
}

// MARK: - Soul

/// Description and the SOUL.md editor on one screen, plus Edit with chat
/// (the existing editor). Saves when you leave and with Save.
struct BotSoulPage: View {
    let bot: AgentRecord

    var body: some View {
        WorkspaceFileEditorView(
            agentId: bot.id,
            agentName: bot.botDisplayName,
            file: WorkspaceFileInfo(path: "SOUL.md", sizeBytes: 0, modifiedAt: nil),
            initialDescription: bot.description ?? ""
        )
        .navigationTitle("Soul")
    }
}

// MARK: - Skills

struct BotSkillsPage: View {
    let bot: AgentRecord
    var body: some View {
        CapabilitiesSettingsView(kind: .skill)
    }
}

// MARK: - Usage

struct BotUsagePage: View {
    let bot: AgentRecord
    @StateObject private var model = BotSummaryModel()

    var body: some View {
        BotDockList(title: "Usage") {
            switch model.phase {
            case .loading:
                HStack(spacing: 10) {
                    ProgressView()
                    Text("Loading usage").font(.subheadline).foregroundColor(Color("TextSecondary"))
                }
            case .failed:
                FriendlyInlineStateView(
                    style: .error, icon: "exclamationmark.triangle",
                    title: "Couldn't load usage", message: "Check your connection and try again.",
                    actionTitle: "Retry", action: { Task { await model.load(botId: bot.id) } }
                )
            case .loaded(let summary):
                let rows = usageRows(summary)
                if rows.isEmpty {
                    FriendlyInlineStateView(
                        style: .empty,
                        title: "No usage yet",
                        message: "\(bot.botDisplayName) has not been used in the last 30 days.",
                        art: .coins
                    )
                } else {
                    Section {
                        ForEach(rows, id: \.0) { row in
                            LabeledContent(row.0) {
                                Text(row.1).monospacedDigit().foregroundColor(Color("TextPrimary"))
                            }
                        }
                    } header: {
                        Text("Last 30 days")
                    }
                }
                if let model = summary.model, !model.isEmpty {
                    Section {
                        LabeledContent("Model") { Text(model).foregroundColor(Color("TextPrimary")) }
                    }
                }
            }
        }
        .refreshable { await model.load(botId: bot.id) }
        .task { await model.load(botId: bot.id) }
    }

    private func usageRows(_ summary: BotSummary) -> [(String, String)] {
        var rows: [(String, String)] = []
        if let n = summary.usage?.sessions30d { rows.append(("Sessions", "\(n)")) }
        if let n = summary.usage?.apiCalls30d { rows.append(("API calls", "\(n)")) }
        if let spend = summary.usage?.spendUsd30d { rows.append(("Spend", spend.formatted(.currency(code: "USD")))) }
        return rows
    }
}

// MARK: - Opening a map item

enum BotMapOpen {
    /// What Open does for a map item inside a bot, or nil when there is nothing to open.
    @MainActor
    static func action(bot: AgentRecord, navigator: BotNavigator, item: MemoryMapItem) -> (() -> Void)? {
        switch item.kind {
        case "thread":
            guard let ref = item.ref, !ref.isEmpty else { return nil }
            return { navigator.open(.chat(botId: bot.id, sessionId: ref)) }
        case "routine": return { navigator.open(.routines(bot.id)) }
        case "skill": return { navigator.open(.skills(bot.id)) }
        case "artifact": return { navigator.open(.botHome(bot.id, .artifacts)) }
        case "soul": return { navigator.open(.soul(bot.id)) }
        default: return nil
        }
    }
}

// MARK: - Stored memory sizes

struct StoredMemorySizes: View {
    let summary: BotSummary?

    var body: some View {
        let rows = sizes
        if !rows.isEmpty {
            ForEach(rows, id: \.0) { row in
                LabeledContent(row.0) { Text(row.1).monospacedDigit().foregroundColor(Color("TextPrimary")) }
            }
        }
    }

    private var sizes: [(String, String)] {
        var rows: [(String, String)] = []
        if let n = summary?.memory?.count { rows.append(("Saved memories", "\(n)")) }
        if let b = summary?.soul?.bytes {
            rows.append(("Soul", ByteCountFormatter.string(fromByteCount: Int64(b), countStyle: .file)))
        }
        if let s = summary?.skills, let on = s.on, let total = s.total { rows.append(("Skills", "\(on) of \(total) on")) }
        return rows
    }
}

// MARK: - Runtime · brain row (FEEDBACK 94)

/// The bot's runtime · brain, as the composer chip shows it (runtime logo, name,
/// brain). Tapping opens the same RuntimeSheetView the composer chip opens,
/// scoped to this bot, so the old plain "Model" row is gone from the bot page
/// and the bot's settings.
struct BotRuntimeBrainRow: View {
    let bot: AgentRecord
    /// The bot page's rows draw their own hairline and padding; a List row does not.
    var inCard = false
    var last = false

    @ObservedObject private var registry = RuntimeRegistryStore.shared
    @ObservedObject private var hubStore = AgentHubStore.shared
    @State private var isPresented = false
    @State private var isSetUpPresented = false

    private var agent: AgentRecord { hubStore.agent(withId: bot.id) ?? bot }
    private var vendor: String? { BotBrainPickerSheet.connectedVendor(agent) }

    private var brain: [String: JSONValue] {
        var initial = agent.config?["botBrain"]?.jObject ?? [:]
        if initial["modelRef"] == nil, !agent.model.isEmpty, !agent.provider.isEmpty {
            initial["modelRef"] = .object(["providerID": .string(agent.provider), "modelID": .string(agent.model)])
        }
        return RuntimeRegistry.resolveRuntime(initial, in: registry.runtimes)
    }

    private var runtimeId: String { brain["runtime"]?.jString ?? "allternit" }
    private var runtimeName: String { RuntimeRegistry.get(runtimeId, in: registry.runtimes)?.name ?? "Allternit" }
    private var brainName: String {
        if let vendor { return "Run by \(vendor)" }
        let id = brain["modelRef"]?.jObject?["modelID"]?.jString ?? agent.model
        let short = id.split(separator: "/").last.map(String.init) ?? id
        return short.isEmpty ? "Default" : short
    }

    var body: some View {
        Button { Haptics.selection(); isPresented = true } label: {
            HStack(spacing: 12) {
                ModelProviderMark(providerId: runtimeId, size: 24)
                Text(runtimeName)
                    .font(.system(size: 16))
                    .foregroundColor(Color("TextPrimary"))
                    .lineLimit(1)
                Rectangle().fill(Color("BorderSubtle")).frame(width: 1, height: 14)
                Text(brainName)
                    .font(.system(size: 14))
                    .foregroundColor(Color("TextTertiary"))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 8)
                Image(systemName: "chevron.right")
                    .font(.system(size: 13))
                    .foregroundColor(Color("TextTertiary"))
            }
            .padding(.horizontal, inCard ? 14 : 0)
            .frame(minHeight: inCard ? 50 : 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay(alignment: .bottom) {
            if inCard && !last { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        }
        .accessibilityLabel("Runtime and brain: \(runtimeName), \(brainName)")
        .accessibilityHint("Opens runtime, brain and bot")
        .task { registry.refreshIfNeeded() }
        .sheet(isPresented: $isPresented) {
            RuntimeSheetView(target: .agent(agent), botName: agent.botDisplayName,
                             lockedVendor: vendor, onSetUp: { isSetUpPresented = true })
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.hidden)
                .presentationBackground(Color("BgPrimary"))
        }
        .sheet(isPresented: $isSetUpPresented) {
            NavigationStack { ConnectionsSettingsView() }
        }
    }
}

// MARK: - Bot page docking titles (FEEDBACK 95)

/// A bot screen's tab picker (and main-chat card), handed down by BotHomeTabsView
/// so each tab's own docking list can show it as its first row. nil outside the tabs.
private struct BotTabHeaderKey: EnvironmentKey {
    static let defaultValue: AnyView? = nil
}

extension EnvironmentValues {
    var botTabHeader: AnyView? {
        get { self[BotTabHeaderKey.self] }
        set { self[BotTabHeaderKey.self] = newValue }
    }
}

/// A bot sub-page's list with the shared dot-word title (letter-scroll + shimmer dock).
struct BotDockList<Content: View>: View {
    let title: String
    var grouped = true
    @ViewBuilder var content: () -> Content
    @Environment(\.botTabHeader) private var header

    var body: some View {
        DockingTitleList(title: title, grouped: grouped) {
            if let header {
                Section { header }
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
            }
            content()
        }
    }
}

/// The animated Settings icon tile (FEEDBACK 96) for bot rows and tiles.
struct BotGlyphTile: View {
    let systemImage: String
    var size: CGFloat = 30
    var body: some View { SettingsIconTile(systemImage: systemImage, size: size) }
}
