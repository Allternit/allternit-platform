import SwiftUI

// Bot settings hub (Shell IA 1I1-4; web allternit-ai src/views/bots/settings/*,
// Android BotSettingsHub.kt). iOS adds no rail tab: the eight hub rows sit on the
// bot page under the Soul/Memory/Skills/Usage tiles, and each opens a pushed page
// (Behavior, Abilities, Triggers, Limits, Runs on) or an existing screen (Memory,
// Knowledge and files = the workspace editor, Look = the Look sheet).

enum BotSettingsPage: String, Hashable, CaseIterable {
    case behavior, abilities, canUse = "can-use", triggers, limits, runsOn = "runs-on"

    var title: String {
        switch self {
        case .behavior: return "Behavior"
        case .abilities: return "Abilities"
        case .canUse: return "Can use"
        case .triggers: return "Triggers"
        case .limits: return "Limits"
        case .runsOn: return "Runs on"
        }
    }
}

// MARK: - Shared parts

/// Plain words for signed out, an older runtime and a failure, over the app's
/// animated empty art (web LoadState). Loading shows skeleton rows.
struct BotSettingsLoadState<T>: View {
    let load: BotLoad<T>
    let what: String
    var art: EmptyArtKind = .key
    var retry: (() -> Void)? = nil

    var body: some View {
        switch load {
        case .loading:
            VStack(spacing: 0) {
                ForEach(0..<3, id: \.self) { _ in
                    HStack(spacing: 12) {
                        RoundedRectangle(cornerRadius: 5).fill(Color("FillNeutral")).frame(width: 22, height: 22)
                        VStack(alignment: .leading, spacing: 6) {
                            RoundedRectangle(cornerRadius: 3).fill(Color("FillNeutral")).frame(width: 128, height: 12)
                            RoundedRectangle(cornerRadius: 3).fill(Color("FillNeutral")).frame(width: 190, height: 10)
                        }
                        Spacer()
                    }
                    .frame(minHeight: 52)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Loading")
        case .signedOut:
            block(.key, "Sign in to see this", "Sign in to your Allternit account to see and change \(what).")
        case .unavailable:
            block(art, "Not on this computer yet", "The computer this bot runs on has an older Allternit runtime without \(what). Update it, then come back.")
        case .failed(let message):
            block(art, "Couldn't load \(what)", message, action: retry)
        case .ready:
            EmptyView()
        }
    }

    private func block(_ kind: EmptyArtKind, _ title: String, _ message: String, action: (() -> Void)? = nil) -> some View {
        VStack(spacing: 10) {
            EmptyArt(kind: kind, size: .panel, paper: Color("BgPanel"))
            Text(title).font(.body.weight(.semibold)).foregroundColor(Color("TextPrimary"))
            Text(message)
                .font(.footnote)
                .foregroundColor(Color("TextSecondary"))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let action {
                Button("Try again", action: action)
                    .font(.subheadline.weight(.medium))
                    .frame(minHeight: 44)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 16)
    }
}

private struct BotSettingsRowLabel: View {
    let title: String
    var icon: String? = nil
    var sub: String? = nil
    /// Like `sub`, with room for a whole rule note (three lines).
    var longSub: String? = nil
    var value: String? = nil
    var chevron = true

    var body: some View {
        HStack(spacing: 12) {
            if let icon { BotGlyphTile(systemImage: icon, size: 28) }
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 16)).foregroundColor(Color("TextPrimary"))
                if let sub, !sub.isEmpty {
                    Text(sub).font(.footnote).foregroundColor(Color("TextSecondary")).lineLimit(2)
                }
                if let longSub, !longSub.isEmpty {
                    Text(longSub).font(.footnote).foregroundColor(Color("TextSecondary")).lineLimit(3)
                }
            }
            Spacer(minLength: 8)
            if let value {
                Text(value).font(.system(size: 14)).foregroundColor(Color("TextTertiary")).lineLimit(1)
            }
            if chevron {
                Image(systemName: "chevron.right").font(.system(size: 13)).foregroundColor(Color("TextTertiary"))
            }
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// A small inline empty: the app's animated art and one line (web EmptyInline).
private struct BotSettingsInlineEmpty: View {
    let kind: EmptyArtKind
    let text: String
    var body: some View {
        HStack(spacing: 12) {
            EmptyArt(kind: kind, size: .inline, paper: Color("BgPanel"))
            Text(text).font(.footnote).foregroundColor(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
    }
}

// MARK: - Hub card (on the bot page)

struct BotSettingsHubCard: View {
    let bot: AgentRecord
    /// The Memory tile's count ("n saved"), from the bot summary.
    let memoryValue: String?
    let onLook: () -> Void

    @EnvironmentObject private var navigator: BotNavigator
    @ObservedObject private var desktop = BotDesktopStore.shared
    @State private var abilities: BotLoad<BotAbilities> = .loading
    @State private var triggers: BotLoad<[BotTrigger]> = .loading

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Settings")
                .font(.footnote.weight(.semibold))
                .foregroundColor(Color("TextSecondary"))
                .padding(.horizontal, 28)
            VStack(spacing: 0) {
                row("Behavior", icon: "text.bubble", value: nil) { navigator.open(.botSettings(bot.id, .behavior)) }
                row("Memory", icon: "brain", value: memoryValue) { navigator.open(.memory(bot.id)) }
                row("Abilities", icon: "puzzlepiece.extension", value: abilitiesValue) { navigator.open(.botSettings(bot.id, .abilities)) }
                row("Can use", icon: "key", value: nil) { navigator.open(.botSettings(bot.id, .canUse)) }
                row("Triggers", icon: "bolt", value: triggersValue) { navigator.open(.botSettings(bot.id, .triggers)) }
                row("Knowledge and files", icon: "folder", value: nil) { navigator.open(.settings(bot.id)) }
                row("Limits", icon: "checkmark.shield", value: abilities.value?.permissionLevel.label) { navigator.open(.botSettings(bot.id, .limits)) }
                row("Runs on", icon: "cpu", value: runsOnValue) { navigator.open(.botSettings(bot.id, .runsOn)) }
                row("Look", icon: "paintpalette", value: nil, last: true, action: onLook)
            }
            .background(Color("BgPanel"))
            .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderSubtle")))
            .padding(.horizontal, 14)
        }
        .task(id: bot.id) {
            async let a = BotSettingsLoader.abilities(bot.id)
            async let t = BotSettingsLoader.triggers(bot.id)
            (abilities, triggers) = await (a, t)
        }
    }

    private var abilitiesValue: String? {
        abilities.value.map { $0.addedCount == 0 ? "No limits" : "\($0.addedCount) added" }
    }

    private var triggersValue: String? {
        triggers.value.map { "\($0.filter { $0.status == "active" }.count) on" }
    }

    private var runsOnValue: String {
        desktop.entry(for: bot.id)?.status?.status == .running ? "Running" : "Idle"
    }

    private func row(_ title: String, icon: String, value: String?, last: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            BotSettingsRowLabel(title: title, icon: icon, value: value)
                .padding(.horizontal, 14)
                .frame(minHeight: 50)
        }
        .buttonStyle(.plain)
        .overlay(alignment: .bottom) {
            if !last { Rectangle().fill(Color("BorderSubtle")).frame(height: 1) }
        }
        .accessibilityIdentifier("bot-settings-row-\(title)")
    }
}

enum BotSettingsLoader {
    static func abilities(_ botId: String) async -> BotLoad<BotAbilities> {
        do { return .ready(try await BotSettingsClient.abilities(botId: botId)) } catch { return .failure(error) }
    }
    static func triggers(_ botId: String) async -> BotLoad<[BotTrigger]> {
        do { return .ready(try await BotSettingsClient.triggers(botId: botId)) } catch { return .failure(error) }
    }
    static func behavior(_ botId: String) async -> BotLoad<BotBehavior> {
        do { return .ready(try await BotSettingsClient.behavior(botId: botId)) } catch { return .failure(error) }
    }

    /// Plain words for a failed save (web PermissionLevelRow / BotBehaviorPanel).
    static func saveError(_ error: Error, what: String) -> String {
        switch BotLoad<Void>.failure(error) {
        case .signedOut: return "Sign in to change \(what)."
        case .unavailable: return "This computer's runtime can't save \(what) yet."
        case .failed(let m): return "Couldn't save: \(m)"
        default: return "Couldn't save."
        }
    }
}

/// The pushed page for a hub row.
struct BotSettingsPageView: View {
    let bot: AgentRecord
    let page: BotSettingsPage

    var body: some View {
        switch page {
        case .behavior: BotBehaviorPage(bot: bot)
        case .abilities: BotAbilitiesPage(bot: bot)
        case .canUse: BotCanUsePage(bot: bot)
        case .triggers: BotTriggersPage(bot: bot)
        case .limits: BotLimitsPage(bot: bot)
        case .runsOn: BotRunsOnPage(bot: bot)
        }
    }
}

// MARK: - Behavior

/// Four three-stop sliders and instructions, saved in the bot's SOUL.md front
/// matter (`PUT /agents/:id/behavior`). No top selector (M8).
struct BotBehaviorPage: View {
    let bot: AgentRecord
    @State private var load: BotLoad<BotBehavior> = .loading
    @State private var draft: String? = nil
    @State private var error: String? = nil
    @State private var saved = false
    @FocusState private var editing: Bool

    var body: some View {
        BotDockList(title: "Behavior") {
            if case .ready(let b) = load {
                Section {
                    ForEach(BehaviorField.allCases) { field in slider(field, b) }
                } footer: {
                    Text("Anything left at Default follows your own Behavior.")
                }
                Section {
                    TextField("Anything \(bot.botDisplayName) should always do or avoid when it answers",
                              text: Binding(get: { draft ?? b.instructions }, set: { draft = String($0.prefix(4000)) }),
                              axis: .vertical)
                        .lineLimit(4...10)
                        .focused($editing)
                        .accessibilityLabel("Instructions for \(bot.botDisplayName)")
                } header: {
                    Text("Instructions")
                } footer: {
                    if let error {
                        Text(error).foregroundColor(Theme.statusError)
                    } else if saved {
                        Label("Saved", systemImage: "bolt").foregroundColor(Color("TextSecondary"))
                    } else {
                        Text("Saved in \(bot.botDisplayName)'s SOUL.md.")
                    }
                }
            } else {
                Section { BotSettingsLoadState(load: load, what: "\(bot.botDisplayName)'s Behavior", art: .model) { Task { await reload() } } }
            }
        }
        .task { await reload() }
        .onChange(of: editing) { _, now in if !now { commitInstructions() } }
        .onDisappear { commitInstructions() }
        #if DEBUG
        .accessibilityIdentifier("bot-settings-behavior")
        #endif
    }

    private func slider(_ field: BehaviorField, _ b: BotBehavior) -> some View {
        let stop = b.stop(field)
        let index = Double(BehaviorStop.allCases.firstIndex(of: stop) ?? 1)
        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(field.label).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                Spacer()
                Text(field.word(stop)).font(.footnote).foregroundColor(Color("TextSecondary"))
            }
            Slider(value: Binding(get: { index }, set: { v in
                let next = BehaviorStop.allCases[Int(v.rounded())]
                if next != stop { Task { await save([field.rawValue: next.rawValue]) } }
            }), in: 0...2, step: 1)
            .tint(Color("TextPrimary"))
            .accessibilityLabel(field.label)
            .accessibilityValue(field.word(stop))
            HStack {
                Text(field.less); Spacer(); Text("Default"); Spacer(); Text(field.more)
            }
            .font(.caption2)
            .foregroundColor(Color("TextTertiary"))
        }
        .padding(.vertical, 4)
    }

    private func reload() async {
        load = await BotSettingsLoader.behavior(bot.id)
    }

    private func commitInstructions() {
        guard let draft, case .ready(let b) = load, draft != b.instructions else { self.draft = nil; return }
        Task { await save(["instructions": draft]); self.draft = nil }
    }

    private func save(_ style: [String: String]) async {
        guard case .ready(let before) = load else { return }
        error = nil
        saved = false
        var optimistic = before
        for (k, v) in style {
            if let f = BehaviorField(rawValue: k), let s = BehaviorStop(rawValue: v) { optimistic.stops[f] = s }
            if k == "instructions" { optimistic.instructions = v }
        }
        load = .ready(optimistic)
        do {
            load = .ready(try await BotSettingsClient.saveBehavior(botId: bot.id, style: style))
            saved = true
        } catch {
            load = .ready(before)
            self.error = BotSettingsLoader.saveError(error, what: "Behavior")
        }
    }
}

// MARK: - Abilities

private enum AbilityKind: String, CaseIterable, Identifiable {
    case connectors, mcp, skills, plugins, tools
    var id: String { rawValue }
    var label: String {
        switch self {
        case .connectors: return "Connectors"
        case .mcp: return "MCP servers"
        case .skills: return "Skills"
        case .plugins: return "Plugins"
        case .tools: return "Tools"
        }
    }
    var one: String {
        switch self {
        case .connectors: return "connector"
        case .mcp: return "MCP server"
        case .skills: return "skill"
        case .plugins: return "plugin"
        case .tools: return "tool"
        }
    }
    /// An empty allow list means every one is on.
    var allOnWhenEmpty: Bool { self == .skills || self == .tools }
}

struct BotAbilitiesPage: View {
    let bot: AgentRecord
    @State private var load: BotLoad<BotAbilities> = .loading
    @State private var isCatalogPresented = false
    @State private var error: String? = nil

    var body: some View {
        BotDockList(title: "Abilities") {
            if case .ready(let a) = load {
                ForEach(AbilityKind.allCases) { kind in
                    Section(kind.label) {
                        let items = self.items(kind, a)
                        if items.isEmpty {
                            BotSettingsInlineEmpty(kind: .apps, text: kind.allOnWhenEmpty
                                ? "No limit set: \(bot.botDisplayName) may use every \(kind.one) you have."
                                : "No \(kind.label.lowercased()) added yet.")
                        } else {
                            ForEach(items, id: \.id) { item in
                                HStack {
                                    Text(item.name).foregroundColor(Color("TextPrimary"))
                                    Spacer()
                                    if kind != .mcp && kind != .tools {
                                        Button { Task { await remove(kind, item.id, a) } } label: {
                                            Image(systemName: "minus.circle").foregroundColor(Color("TextSecondary"))
                                        }
                                        .buttonStyle(.plain)
                                        .frame(minWidth: 44, minHeight: 44)
                                        .accessibilityLabel("Remove \(item.name)")
                                    }
                                }
                            }
                        }
                    }
                }
                Section {
                    Button { isCatalogPresented = true } label: {
                        Label("Add from Catalog", systemImage: "plus")
                    }
                    .frame(minHeight: 44)
                } footer: {
                    if let error { Text(error).foregroundColor(Theme.statusError) }
                }
            } else {
                Section { BotSettingsLoadState(load: load, what: "this bot's abilities", art: .apps) { Task { await reload() } } }
            }
        }
        .task { await reload() }
        .sheet(isPresented: $isCatalogPresented, onDismiss: { Task { await reload() } }) {
            BotAddFromCatalogSheet(bot: bot, abilities: load.value) { load = .ready($0) }
        }
    }

    private func items(_ kind: AbilityKind, _ a: BotAbilities) -> [(id: String, name: String)] {
        switch kind {
        case .connectors: return a.connectors.map { ($0.id, $0.name ?? $0.id) }
        case .mcp: return a.mcpServers.filter { $0.bound ?? true }.map { ($0.id, $0.name ?? $0.id) }
        case .skills: return a.skills.map { ($0, $0) }
        case .plugins: return a.plugins.map { ($0, $0) }
        case .tools: return a.tools.map { ($0, $0) }
        }
    }

    private func reload() async {
        load = await BotSettingsLoader.abilities(bot.id)
    }

    private func remove(_ kind: AbilityKind, _ id: String, _ a: BotAbilities) async {
        var patch = BotAbilitiesPatch()
        switch kind {
        case .connectors: patch.connectors = a.connectors.map(\.id).filter { $0 != id }
        case .skills: patch.skills = a.skills.filter { $0 != id }
        case .plugins: patch.plugins = a.plugins.filter { $0 != id }
        default: return
        }
        error = nil
        do { load = .ready(try await BotSettingsClient.saveAbilities(botId: bot.id, patch)) } catch {
            self.error = BotSettingsLoader.saveError(error, what: "abilities")
        }
    }
}

/// "Add from Catalog": the Catalog's apps (Connectors) and skills, searchable.
/// A row opens the Catalog's own detail page (where a new app connects); the
/// trailing button adds it to or removes it from this bot.
struct BotAddFromCatalogSheet: View {
    let bot: AgentRecord
    let abilities: BotAbilities?
    let onChange: (BotAbilities) -> Void

    private enum Kind: String, CaseIterable { case apps, skills
        var label: String { self == .apps ? "Connectors" : "Skills" }
    }

    @Environment(\.dismiss) private var dismiss
    @State private var kind: Kind = .apps
    @State private var query = ""
    @State private var load: BotLoad<[CatalogEntry]> = .loading
    @State private var current: BotAbilities?
    @State private var busy: String? = nil
    @State private var error: String? = nil

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack(spacing: 8) {
                        ForEach(Kind.allCases, id: \.self) { k in
                            Button { kind = k } label: {
                                Text(k.label)
                                    .font(.subheadline.weight(kind == k ? .semibold : .regular))
                                    .foregroundColor(Color(kind == k ? "TextPrimary" : "TextSecondary"))
                                    .padding(.horizontal, 14)
                                    .frame(minHeight: 36)
                                    .background(Capsule().fill(Color(kind == k ? "FillNeutral" : "BgPanel")))
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(kind == k ? .isSelected : [])
                        }
                        Spacer()
                    }
                }
                .listRowBackground(Color.clear)
                if case .ready(let entries) = load {
                    if entries.isEmpty {
                        BotSettingsInlineEmpty(kind: .search, text: query.isEmpty ? "No \(kind.label.lowercased()) to add yet." : "Nothing matches. Clear the search.")
                    } else {
                        ForEach(entries) { entry in
                            HStack(spacing: 12) {
                                NavigationLink {
                                    CatalogDetailView(entry: entry)
                                } label: {
                                    HStack(spacing: 12) {
                                        CatalogLogo(name: entry.name, url: entry.iconURL)
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(entry.name).foregroundColor(Color("TextPrimary"))
                                            if !entry.blurb.isEmpty {
                                                Text(entry.blurb).font(.footnote).foregroundColor(Color("TextSecondary")).lineLimit(1)
                                            }
                                        }
                                    }
                                }
                                toggle(entry)
                            }
                        }
                    }
                } else {
                    BotSettingsLoadState(load: load, what: "the Catalog", art: .apps) { Task { await reload() } }
                }
                if let error {
                    Text(error).font(.footnote).foregroundColor(Theme.statusError)
                }
            }
            .searchable(text: $query, prompt: "Search the Catalog")
            .navigationTitle("Add from Catalog")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .task(id: "\(kind.rawValue)|\(query)") {
                try? await Task.sleep(nanoseconds: query.isEmpty ? 0 : 250_000_000)
                await reload()
            }
            .onAppear { if current == nil { current = abilities } }
        }
        .presentationDetents([.large])
    }

    private func addId(_ entry: CatalogEntry) -> String {
        kind == .apps ? (entry.connectorId ?? entry.appId ?? entry.id) : entry.name
    }

    private func has(_ entry: CatalogEntry) -> Bool {
        guard let current else { return false }
        let id = addId(entry)
        return kind == .apps ? current.connectors.contains { $0.id == id } : current.skills.contains(id)
    }

    @ViewBuilder private func toggle(_ entry: CatalogEntry) -> some View {
        let on = has(entry)
        Button { Task { await set(entry, on: !on) } } label: {
            if busy == entry.id {
                ProgressView()
            } else {
                Image(systemName: on ? "checkmark.circle.fill" : "plus.circle")
                    .font(.system(size: 20))
                    .foregroundColor(Color(on ? "TextPrimary" : "TextSecondary"))
            }
        }
        .buttonStyle(.plain)
        .frame(minWidth: 44, minHeight: 44)
        .disabled(current == nil || busy != nil)
        .accessibilityLabel(on ? "Remove \(entry.name) from \(bot.botDisplayName)" : "Add \(entry.name) to \(bot.botDisplayName)")
    }

    private func set(_ entry: CatalogEntry, on: Bool) async {
        guard let current else { return }
        let id = addId(entry)
        var patch = BotAbilitiesPatch()
        if kind == .apps {
            let ids = current.connectors.map(\.id)
            patch.connectors = on ? Array(Set(ids + [id])) : ids.filter { $0 != id }
        } else {
            patch.skills = on ? Array(Set(current.skills + [id])) : current.skills.filter { $0 != id }
        }
        busy = entry.id
        error = nil
        defer { busy = nil }
        do {
            let next = try await BotSettingsClient.saveAbilities(botId: bot.id, patch)
            self.current = next
            onChange(next)
        } catch {
            self.error = BotSettingsLoader.saveError(error, what: "abilities")
        }
    }

    private func reload() async {
        if load.value == nil { load = .loading }
        do {
            load = .ready(try await CatalogClient.page(group: kind.rawValue, q: query, limit: 60).entries)
        } catch is CancellationError {
        } catch {
            load = .failure(error)
        }
    }
}

// MARK: - Triggers

struct BotTriggersPage: View {
    let bot: AgentRecord
    @EnvironmentObject private var navigator: BotNavigator
    @State private var load: BotLoad<[BotTrigger]> = .loading
    @State private var isWebhooksPresented = false
    @State private var isCatalogPresented = false

    private struct KindInfo { let kind: BotTrigger.Kind; let label: String; let icon: String; let empty: String; let art: EmptyArtKind; let add: String }
    private static let kinds: [KindInfo] = [
        KindInfo(kind: .schedule, label: "Schedule", icon: "calendar", empty: "No schedule yet. A routine wakes this bot at set times.", art: .calendar, add: "Add a schedule"),
        KindInfo(kind: .webhook, label: "Webhook", icon: "link", empty: "No webhook yet. Another service can wake this bot by posting to a link.", art: .network, add: "Add a webhook"),
        KindInfo(kind: .connectorEvent, label: "Connector event", icon: "powerplug", empty: "No connector event yet. A connected app that offers events can wake this bot.", art: .apps, add: "Watch an app event"),
    ]

    var body: some View {
        BotDockList(title: "Triggers") {
            if case .ready(let list) = load {
                ForEach(Self.kinds, id: \.label) { info in
                    Section(info.label) {
                        let rows = list.filter { $0.kind == info.kind.rawValue }
                        if rows.isEmpty {
                            BotSettingsInlineEmpty(kind: info.art, text: info.empty)
                        } else {
                            ForEach(rows, id: \.key) { t in
                                BotSettingsRowLabel(title: t.name.isEmpty ? info.label : t.name,
                                                 icon: t.status == "error" ? "exclamationmark.triangle" : info.icon,
                                                 sub: line(t), value: statusLabel(t.status), chevron: false)
                            }
                        }
                        Button { add(info.kind) } label: { Label(info.add, systemImage: "plus") }
                            .frame(minHeight: 44)
                    }
                }
            } else {
                Section { BotSettingsLoadState(load: load, what: "this bot's triggers", art: .flow) { Task { await reload() } } }
            }
        }
        .task { await reload() }
        .sheet(isPresented: $isWebhooksPresented, onDismiss: { Task { await reload() } }) { BotWebhooksSheet() }
        .sheet(isPresented: $isCatalogPresented, onDismiss: { Task { await reload() } }) {
            BotAddFromCatalogSheet(bot: bot, abilities: nil) { _ in }
        }
    }

    private func add(_ kind: BotTrigger.Kind) {
        switch kind {
        case .schedule: navigator.open(.routines(bot.id))
        case .webhook: isWebhooksPresented = true
        case .connectorEvent: isCatalogPresented = true
        }
    }

    private func statusLabel(_ status: String) -> String {
        switch status {
        case "active": return "On"
        case "paused": return "Paused"
        case "error": return "Needs a look"
        default: return status
        }
    }

    private func line(_ t: BotTrigger) -> String {
        var parts: [String] = []
        switch t.kind {
        case BotTrigger.Kind.schedule.rawValue:
            parts.append(t.nextRunAt.map { "Next \(BotTime.relative($0))" } ?? t.cron ?? "Schedule")
        case BotTrigger.Kind.webhook.rawValue:
            let s = [t.source, t.event].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
            parts.append(s.isEmpty ? "Webhook" : s)
        default:
            parts.append(t.event ?? "Event")
        }
        if t.status == "error", let r = t.errorReason { parts.append(r) } else if let f = t.lastFiredAt { parts.append("fired \(BotTime.relative(f))") }
        return parts.joined(separator: " · ")
    }

    private func reload() async {
        load = await BotSettingsLoader.triggers(bot.id)
    }
}

// MARK: - Limits

/// Permission level (row + picker sheet, M2) and Quiet hours, which stays one
/// account-wide setting (Eoj 12-06): the row shows it and opens Notifications.
/// The logins, keys and apps this bot can use, with its own rule for each
/// (Vault). Adding and replacing happens in Settings › Vault.
struct BotCanUsePage: View {
    let bot: AgentRecord
    @State private var load: BotLoad<[VaultItem]> = .loading
    @State private var error: String? = nil
    @State private var isVaultPresented = false
    @State private var isConnectionsPresented = false

    var body: some View {
        BotDockList(title: "Can use") {
            if case .ready(let items) = load {
                if items.isEmpty {
                    Section { BotSettingsInlineEmpty(kind: .key, text: "\(bot.botDisplayName) has no logins, keys or apps yet.") }
                }
                ForEach([("login", "Logins"), ("key", "Keys"), ("app", "App access")], id: \.0) { kind, title in
                    let rows = items.filter { $0.kind == kind }
                    if !rows.isEmpty {
                        Section(title) { ForEach(rows) { row($0) } }
                    }
                }
                Section {
                    if let error { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
                    Button { isVaultPresented = true } label: { BotSettingsRowLabel(title: "Open Vault", icon: "key") }
                        .buttonStyle(.plain)
                } footer: {
                    Text(items.contains(where: \.isKey) ? "\(VaultPolicy.ruleScope) \(VaultPolicy.keyInSession)" : VaultPolicy.ruleScope)
                }
            } else {
                Section { BotSettingsLoadState(load: load, what: "what this bot can use") { load = .loading; Task { await reload() } } }
            }
        }
        .task { await reload() }
        .sheet(isPresented: $isVaultPresented, onDismiss: { Task { await reload() } }) {
            NavigationStack {
                VaultSettingsPage()
                    .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { isVaultPresented = false } } }
            }
        }
        .sheet(isPresented: $isConnectionsPresented, onDismiss: { Task { await reload() } }) { ConnectorsListView() }
    }

    @ViewBuilder
    private func row(_ item: VaultItem) -> some View {
        if item.isApp {
            Button { isConnectionsPresented = true } label: {
                BotSettingsRowLabel(title: item.title, icon: "powerplug", sub: "Set in Connections")
            }
            .buttonStyle(.plain)
        } else if let mine = item.botList.first(where: { $0.botId == bot.id }) {
            HStack(spacing: 8) {
                BotSettingsRowLabel(title: item.title, icon: item.isKey ? "key" : "globe",
                                    longSub: mine.note ?? item.username ?? item.hint, chevron: false)
                VaultRuleMenu(item: item, bot: mine, onError: { error = $0 }, onSaved: { await reload(after: item.id) })
            }
        }
    }

    /// `ruleOf` is the item whose rule for this bot was just sent.
    private func reload(after ruleOf: String? = nil) async {
        switch await VaultClient.load() {
        case .ready(let items): load = .ready(items.filter { item in item.botList.contains { $0.botId == bot.id } })
        case .signedOut: load = .signedOut
        case .oldComputer: load = .unavailable
        case .noComputer: load = .failed("Connect a computer first. Logins and keys are saved on it.")
        case .failed(let message):
            // A failed refresh keeps the rows and says so.
            if let items = load.value {
                error = message
                if let ruleOf { load = .ready(items.map { $0.id == ruleOf ? $0.withUnknownRule(for: bot.id) : $0 }) }
            } else {
                load = .failed(message)
            }
        case .loading: break
        }
    }
}

struct BotLimitsPage: View {
    let bot: AgentRecord
    @EnvironmentObject private var navigator: BotNavigator
    @State private var load: BotLoad<BotAbilities> = .loading
    @State private var isPickerPresented = false
    @State private var quietHours: String? = nil

    var body: some View {
        BotDockList(title: "Limits") {
            Section {
                switch load {
                case .ready(let a):
                    Button { isPickerPresented = true } label: {
                        BotSettingsRowLabel(title: "Permission level", icon: "checkmark.shield",
                                         sub: "When \(bot.botDisplayName) asks before acting", value: a.permissionLevel.label)
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("bot-permission-level-row")
                case .loading:
                    BotSettingsRowLabel(title: "Permission level", icon: "checkmark.shield", sub: "Loading…", chevron: false)
                case .signedOut:
                    BotSettingsRowLabel(title: "Permission level", icon: "checkmark.shield", sub: "Sign in to change it", chevron: false)
                case .unavailable:
                    BotSettingsRowLabel(title: "Permission level", icon: "checkmark.shield", sub: "Not on this computer's runtime yet", chevron: false)
                case .failed:
                    Button { Task { await reload() } } label: {
                        BotSettingsRowLabel(title: "Permission level", icon: "checkmark.shield", sub: "Couldn't load it. Tap to try again.", chevron: false)
                    }
                    .buttonStyle(.plain)
                }
            }
            Section {
                Button { navigator.open(.quietHours) } label: {
                    BotSettingsRowLabel(title: "Quiet hours", icon: "moon", sub: "For all your bots", value: quietHours)
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("bot-quiet-hours-row")
            } footer: {
                Text("Quiet hours is one setting for your whole account, in Notifications.")
            }
        }
        .task {
            async let a = BotSettingsLoader.abilities(bot.id)
            async let q = BotQuietHoursSummary.load()
            (load, quietHours) = await (a, q)
            #if DEBUG
            if UserDefaults.standard.string(forKey: "open-bot-permission") != nil, load.value != nil { isPickerPresented = true }
            #endif
        }
        .sheet(isPresented: $isPickerPresented) {
            if let a = load.value {
                BotPermissionLevelSheet(bot: bot, current: a.permissionLevel) { load = .ready($0) }
            }
        }
    }

    private func reload() async { load = await BotSettingsLoader.abilities(bot.id) }
}

/// The account-wide quiet hours, for the bot Limits row: "Off", or "22:00 to 07:00".
enum BotQuietHoursSummary {
    static func load() async -> String? {
        guard let qh: NotificationsCloud.QuietHours = try? await NotificationsCloud.get("api/v1/notifications/quiet-hours") else {
            return nil
        }
        return qh.enabled ? "\(qh.start) to \(qh.end)" : "Off"
    }
}

struct BotPermissionLevelSheet: View {
    let bot: AgentRecord
    let current: BotPermissionLevel
    let onSaved: (BotAbilities) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var confirmAll = false
    @State private var busy: BotPermissionLevel? = nil
    @State private var error: String? = nil

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 10) {
                    ForEach(BotPermissionLevel.allCases) { level in option(level) }
                    if confirmAll {
                        VStack(alignment: .leading, spacing: 10) {
                            Label("Allow all runs sends, payments and deletes without asking. You can change it any time.",
                                  systemImage: "exclamationmark.triangle")
                                .font(.footnote)
                                .foregroundColor(Color("TextPrimary"))
                                .fixedSize(horizontal: false, vertical: true)
                            HStack(spacing: 8) {
                                Button { Task { await choose(.all) } } label: {
                                    Text("Allow all").font(.subheadline.weight(.medium))
                                        .foregroundColor(Color("BgPrimary"))
                                        .padding(.horizontal, 14).frame(minHeight: 40)
                                        .background(RoundedRectangle(cornerRadius: 10).fill(Color("TextPrimary")))
                                }
                                Button("Cancel") { confirmAll = false }
                                    .font(.subheadline)
                                    .foregroundColor(Color("TextSecondary"))
                                    .frame(minHeight: 40)
                            }
                            .disabled(busy != nil)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: 12).fill(Color("FillNeutral")))
                        .accessibilityElement(children: .contain)
                    }
                    if let error {
                        Text(error).font(.footnote).foregroundColor(Theme.statusError).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(16)
            }
            .background(Color("BgPrimary"))
            .navigationTitle("Permission level")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }

    private func option(_ level: BotPermissionLevel) -> some View {
        let on = level == current
        return Button { Task { await choose(level) } } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 18))
                    .foregroundColor(Color(on ? "TextPrimary" : "TextTertiary"))
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(level.label).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                        if busy == level { Text("Saving…").font(.caption).foregroundColor(Color("TextTertiary")) }
                    }
                    Text(level.line).font(.footnote).foregroundColor(Color("TextSecondary"))
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            .padding(12)
            .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color("BgPanel")))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color(on ? "TextPrimary" : "BorderSubtle")))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy != nil)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func choose(_ level: BotPermissionLevel) async {
        if level == current { dismiss(); return }
        if level == .all && !confirmAll { confirmAll = true; return }
        busy = level
        error = nil
        defer { busy = nil }
        do {
            onSaved(try await BotSettingsClient.saveAbilities(botId: bot.id, BotAbilitiesPatch(permissionLevel: level.rawValue)))
            dismiss()
        } catch {
            self.error = BotSettingsLoader.saveError(error, what: "a permission level")
        }
    }
}

// MARK: - Runs on

struct BotRunsOnPage: View {
    let bot: AgentRecord
    @EnvironmentObject private var navigator: BotNavigator
    @ObservedObject private var desktop = BotDesktopStore.shared

    var body: some View {
        BotDockList(title: "Runs on") {
            Section {
                BotRuntimeBrainRow(bot: bot)
                Button { navigator.open(.botComputer(bot.id)) } label: {
                    BotSettingsRowLabel(title: "Sandbox", icon: "desktopcomputer",
                                     sub: "The bot's own computer for browsing and running code",
                                     value: desktop.entry(for: bot.id)?.status?.status == .running ? "Running" : "Off")
                }
                .buttonStyle(.plain)
            }
        }
        .task { desktop.fetchStatusIfNeeded(botId: bot.id) }
    }
}
