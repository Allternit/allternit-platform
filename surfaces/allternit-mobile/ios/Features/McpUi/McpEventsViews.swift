import SwiftUI

// MCP Events program step 4.11 (iOS), Part B. The "Events" row atop Settings > MCP servers, its list
// ("Wakes a bot" / "Watches" + templates), and the event / webhook rows in Automation tasks. Same words
// as the web (Catalog Events, Automation Tasks Events). No new rail tab.

/// Reads the overview, the templates and the connected apps; each can fail on its own.
@MainActor
final class McpEventsStore: ObservableObject {
    enum Phase<T> { case loading, failed, ready(T) }
    @Published var overview: Phase<McpEventsOverview> = .loading
    @Published var templates: Phase<[McpEventTemplate]> = .loading
    /// Lower-cased ids and names of the connected apps.
    @Published var connectedApps: Set<String> = []
    @Published var note: String?

    private struct ConnectorsBody: Decodable { let connectors: [Connector]? }

    var overviewValue: McpEventsOverview? { if case .ready(let o) = overview { return o } else { return nil } }

    func load() async {
        overview = .loading; templates = .loading
        async let o: Void = loadOverview()
        async let t: Void = loadTemplates()
        async let c: Void = loadConnected()
        _ = await (o, t, c)
    }

    func loadOverview() async {
        do { overview = .ready(try await McpServersClient.shared.eventsOverview()) } catch { overview = .failed }
    }

    private func loadTemplates() async {
        do { templates = .ready(try await McpServersClient.shared.eventTemplates()) } catch { templates = .failed }
    }

    private func loadConnected() async {
        let body: ConnectorsBody? = try? await APIClient.shared.get(path: "connectors")
        var ids = Set<String>()
        for c in body?.connectors ?? [] where c.isConnected { ids.insert(c.id.lowercased()); ids.insert(c.name.lowercased()) }
        connectedApps = ids
    }

    /// Allternit's own events need no app; an app's template needs that app connected.
    func isConnected(_ t: McpEventTemplate) -> Bool { t.isAllternitSource || connectedApps.contains(t.connectorId.lowercased()) }

    /// Plain words for a subscription that is not running well; nil when fine.
    static func problem(_ s: McpEventSubscription) -> String? {
        switch s.status {
        case "needs_reauth": return "Sign in to \(label(s.connectorId)) again to resume."
        case "error": return "Couldn’t read \(label(s.connectorId))’s events."
        default: return nil
        }
    }

    /// Brand names for connector ids; anything else gets its first letter capitalized.
    nonisolated private static let brandNames: [String: String] = [
        "github": "GitHub", "gitlab": "GitLab", "linear": "Linear", "stripe": "Stripe", "slack": "Slack",
        "gmail": "Gmail", "google_calendar": "Google Calendar", "gcal": "Google Calendar",
        "google_drive": "Google Drive", "hubspot": "HubSpot", "notion": "Notion", "jira": "Jira",
        "figma": "Figma", "sentry": "Sentry",
    ]

    nonisolated static func label(_ id: String) -> String {
        let key = id.lowercased()
        if key.hasPrefix("allternit") { return "Allternit" }
        if let brand = brandNames[key] { return brand }
        return id.first.map { $0.uppercased() + id.dropFirst() } ?? id
    }
}

extension McpServersClient {
    /// DELETE mcp/connectors/:id/events/subscriptions/:sid: stops an event waking a bot.
    func stopEventSubscription(connectorId: String, subscriptionId: String) async throws {
        let c = connectorId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? connectorId
        let s = subscriptionId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? subscriptionId
        try await APIClient.shared.delete(path: "mcp/connectors/\(c)/events/subscriptions/\(s)")
    }
}

/// The one row at the top of Settings > MCP servers: "Events", "N watching · M needs sign-in".
struct McpEventsSettingsRow: View {
    @StateObject private var store: McpEventsStore

    init(store: McpEventsStore = McpEventsStore()) { _store = StateObject(wrappedValue: store) }

    var body: some View {
        NavigationLink {
            McpEventsListView(store: store)
        } label: {
            HStack(spacing: 12) {
                Image(systemName: "bolt.fill").font(.system(size: 16)).frame(width: 24)
                    .foregroundColor(Color("TextPrimary")).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Events").font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary"))
                    Text(subtitle).font(.caption)
                        .foregroundColor(store.overviewValue?.needsSignInCount ?? 0 > 0 ? McpWatchStrip.warningText : Color("TextSecondary"))
                }
            }
            .frame(minHeight: 44)
        }
        .task { await store.load() }
    }

    private var subtitle: String {
        switch store.overview {
        case .loading: return "Checking…"
        case .failed: return "Couldn’t load your events"
        case .ready(let o): return o.summary ?? "Wake a bot or watch when something happens"
        }
    }
}

/// Events list: "Wakes a bot", "Watches", then the templates (A://TERNIT OFFICIAL, Community).
struct McpEventsListView: View {
    @ObservedObject var store: McpEventsStore
    @ObservedObject private var hub = AgentHubStore.shared
    @State private var busy: String?
    @State private var historyFor: McpSessionWatch?
    @State private var using: McpEventTemplate?
    @Environment(\.openURL) private var openURL

    static let templatesDocs = URL(string: "https://docs.allternit.com/guides/event-templates")!

    private func botName(_ id: String?) -> String {
        hub.agents.first { $0.id == id }?.botDisplayName ?? "a bot"
    }

    var body: some View {
        List {
            if let note = store.note {
                Section { Text(note).font(.footnote).foregroundColor(Color("TextSecondary")) }
            }
            switch store.overview {
            case .loading:
                Section { HStack(spacing: 8) { ProgressView(); Text("Loading events…").font(.subheadline) }.foregroundColor(Color("TextSecondary")) }
            case .failed:
                Section {
                    Text("Couldn’t load your events.").font(.subheadline).foregroundColor(Color("TextSecondary"))
                    Button("Try again") { Task { await store.load() } }.frame(minHeight: 44)
                }
            case .ready(let o):
                if o.subscriptions.isEmpty && o.watches.isEmpty {
                    Section {
                        Text("No events yet. Pick a template below to wake a bot when something happens, or watch it from a chat.")
                            .font(.subheadline).foregroundColor(Color("TextSecondary"))
                    }
                } else {
                    Section("Wakes a bot") {
                        if o.subscriptions.isEmpty { quiet("Nothing wakes a bot yet.") }
                        ForEach(o.subscriptions) { subscriptionRow($0) }
                    }
                    Section("Watches") {
                        if o.watches.isEmpty { quiet("Nothing is being watched.") }
                        ForEach(o.watches) { watchRow($0) }
                    }
                }
            }
            templatesSection
        }
        .navigationTitle("Events")
        .navigationBarTitleDisplayMode(.inline)
        .task { hub.fetchAgentsIfNeeded(); if store.overviewValue == nil { await store.load() } }
        .refreshable { await store.load() }
        .sheet(item: $historyFor) { McpWatchHistorySheet(watch: $0) }
        .sheet(item: $using) { t in
            McpWatchSheetView(connectorId: t.connectorId, event: t.event, title: t.title, sessionId: nil,
                              bots: hub.agents.filter(\.isBot).map { McpBotChoice(id: $0.id, name: $0.botDisplayName) },
                              needsReauth: false, template: t, onFinished: { Task { await store.loadOverview() } })
        }
    }

    private func quiet(_ text: String) -> some View {
        Text(text).font(.subheadline).foregroundColor(Color("TextSecondary"))
    }

    private func subscriptionRow(_ s: McpEventSubscription) -> some View {
        let title = McpWatchStrip.eventTitle(s.name)
        let problem = McpEventsStore.problem(s)
        let last = s.lastEventAt.map { McpWatchSheetView.when($0) }
        let line = "Wakes \(botName(s.botId)) · " + (last.map { "Last event \($0) (\(s.eventCount ?? 0))" } ?? "No events yet")
        return VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary"))
            Text("\(McpEventsStore.label(s.connectorId)) · \(McpEventTrigger.forSource(s.connectorId).label) · \(Self.status(s.status))")
                .font(.caption).foregroundColor(Color("TextSecondary"))
            Text(problem ?? line).font(.caption)
                .foregroundColor(problem != nil ? McpWatchStrip.warningText : Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 0) {
                if s.status == "needs_reauth" {
                    action("Sign in again", "Sign in again for \(title)") { await reauth(s) }
                }
                action("Stop", "Stop \(title) waking \(botName(s.botId))") { await stop(s) }
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, 4)
    }

    private func watchRow(_ w: McpSessionWatch) -> some View {
        let title = McpWatchStrip.eventTitle(w.event)
        let warn = w.state == "lapsed" || w.state == "paused"
        let last = w.lastEventAt.map { McpWatchSheetView.when($0) }
        let line = (w.resolvedMode == "webhook" ? "Keeps watching when closed" : "While the chat is open") + " · "
            + (last.map { "Last event \($0) (\(w.eventCount ?? 0))" } ?? "No events yet")
        let state = Self.watchState(w.state)
        return VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary"))
            Text("\(McpEventsStore.label(w.server)) · \(McpEventTrigger.forSource(w.server).label) · \(state)")
                .font(.caption).foregroundColor(Color("TextSecondary"))
            Text(line).font(.caption).foregroundColor(warn ? McpWatchStrip.warningText : Color("TextSecondary"))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 0) {
                Button("History") { historyFor = w }.font(.caption).frame(minHeight: 44).padding(.trailing, 14)
                    .accessibilityLabel("History for \(title)")
                action("Stop", "Stop watching \(title)") { await stopWatch(w) }
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, 4)
    }

    private func action(_ title: String, _ label: String, _ work: @escaping () async -> Void) -> some View {
        Button(busy == label ? "\(title == "Stop" ? "Stopping" : "Signing in")…" : title) { Task { busy = label; await work(); busy = nil } }
            .font(.caption).frame(minHeight: 44).padding(.trailing, 14).disabled(busy == label)
            .buttonStyle(.borderless).accessibilityLabel(label)
    }

    static func status(_ s: String?) -> String {
        switch s {
        case "active": return "Active"
        case "pending": return "Pending"
        case "error": return "Error"
        case "needs_reauth": return "Needs sign-in"
        case "ended": return "Stopping"
        default: return "Active"
        }
    }

    static func watchState(_ s: String?) -> String {
        switch s {
        case "paused": return "Paused"
        case "lapsed": return "Lapsed"
        case "ended": return "Ended"
        default: return "Watching"
        }
    }

    @MainActor private func reauth(_ s: McpEventSubscription) async {
        store.note = nil
        do {
            if let url = try await McpServersClient.shared.reauthEvents(connectorId: s.connectorId) {
                openURL(url); store.note = "Finish signing in in the page that opened, then it resumes by itself."
            } else { store.note = "Signed in again. It resumes in a moment." }
        } catch { store.note = "That did not work. Try again." }
        await store.loadOverview()
    }

    @MainActor private func stop(_ s: McpEventSubscription) async {
        store.note = nil
        do { try await McpServersClient.shared.stopEventSubscription(connectorId: s.connectorId, subscriptionId: s.id) }
        catch { store.note = "That did not work. Try again." }
        await store.loadOverview()
    }

    @MainActor private func stopWatch(_ w: McpSessionWatch) async {
        store.note = nil
        do { try await McpServersClient.shared.stopWatch(watchId: w.watchId) } catch { store.note = "That did not work. Try again." }
        await store.loadOverview()
    }

    // MARK: Templates

    @ViewBuilder private var templatesSection: some View {
        switch store.templates {
        case .loading:
            Section("Templates") { quiet("Loading templates…") }
        case .failed:
            Section("Templates") {
                Text("Couldn’t load the templates.").font(.subheadline).foregroundColor(Color("TextSecondary"))
                Button("Try again") { Task { await store.load() } }.frame(minHeight: 44)
            }
        case .ready(let all):
            let (official, community) = McpEventsListView.split(all)
            Section {
                ForEach(official) { templateRow($0) }
            } header: { PixelWordmark(height: 10, suffix: "OFFICIAL", ink: Color("TextSecondary")).accessibilityLabel("A://TERNIT OFFICIAL") }
            Section {
                if community.isEmpty {
                    Text("No community templates yet.").font(.subheadline).foregroundColor(Color("TextSecondary"))
                    Button { openURL(Self.templatesDocs) } label: {
                        Label("Add an event template", systemImage: "arrow.up.right.square")
                    }.font(.subheadline).frame(minHeight: 44)
                }
                ForEach(community) { templateRow($0) }
            } header: { Text("Community") }
        }
    }

    /// Official shelf first; everything else is Community (web `origin === "allternit"`).
    static func split(_ all: [McpEventTemplate]) -> (official: [McpEventTemplate], community: [McpEventTemplate]) {
        (all.filter(\.isOfficial), all.filter { !$0.isOfficial })
    }

    private func templateRow(_ t: McpEventTemplate) -> some View {
        let connected = store.isConnected(t)
        return VStack(alignment: .leading, spacing: 4) {
            Text(t.title).font(.subheadline.weight(.semibold)).foregroundColor(Color("TextPrimary"))
            Text(t.description).font(.caption).foregroundColor(Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
            if connected {
                Button("Use template") { using = t }.font(.caption.weight(.medium)).frame(minHeight: 44)
                    .accessibilityLabel("Use template \(t.title)")
            } else {
                NavigationLink {
                    ACIMcpAppsView()
                } label: {
                    Text("Connect \(McpEventsStore.label(t.connectorId))").font(.caption.weight(.medium))
                }
                .frame(minHeight: 44)
            }
        }
        .padding(.vertical, 4)
    }
}

/// A watch's history (web "History" panel): newest first.
struct McpWatchHistorySheet: View {
    let watch: McpSessionWatch
    @State private var lines: [McpWatchHistoryEntry]?
    @State private var failed = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if failed { Text("Couldn’t load the history.").foregroundColor(Theme.statusError) }
                else if let lines {
                    if lines.isEmpty { Text("Nothing has happened yet.").foregroundColor(Color("TextSecondary")) }
                    ForEach(lines) { h in
                        Text("\(McpWatchSheetView.when(h.at)) · \(h.line)").font(.footnote)
                    }
                } else { ProgressView() }
            }
            .navigationTitle("History · \(McpWatchStrip.eventTitle(watch.event))")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
            .task {
                do { lines = try await McpServersClient.shared.watchHistory(watchId: watch.watchId) } catch { failed = true }
            }
        }
        .presentationDetents([.medium, .large])
    }
}

// MARK: - Automation tasks: Events tab (C14)

/// The trigger chip: bolt for an event or webhook (routines keep the clock).
struct McpTriggerChip: View {
    let trigger: McpEventTrigger
    var body: some View {
        HStack(spacing: 4) {
            Image(systemName: "bolt.fill").font(.system(size: 9)).accessibilityHidden(true)
            Text(trigger.label).font(.system(size: 11))
        }
        .foregroundColor(Color("TextSecondary"))
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(Color("FillNeutral"), in: Capsule())
    }
}

/// Event rules, watches and webhooks as task rows in the Automation screen's Events tab.
struct McpAutomationEventsList: View {
    @StateObject private var store: McpEventsStore
    @ObservedObject private var hub = AgentHubStore.shared
    #if DEBUG
    private let preview: McpEventsOverview?
    #endif

    init(preview: McpEventsOverview? = nil) {
        let s = McpEventsStore()
        #if DEBUG
        self.preview = preview
        if let preview { s.overview = .ready(preview) }
        #endif
        _store = StateObject(wrappedValue: s)
    }

    private var tasks: [McpEventTask] {
        McpEventTask.from(store.overviewValue) { id in hub.agents.first { $0.id == id }?.botDisplayName }
    }

    var body: some View {
        Group {
            switch store.overview {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            case .failed:
                FriendlyStateView(style: .error, icon: "exclamationmark.triangle", title: "Couldn't load events",
                                  message: "Check your connection and try again.", actionTitle: "Try again",
                                  action: { Task { await store.loadOverview() } })
            case .ready:
                if tasks.isEmpty {
                    FriendlyStateView(style: .empty, icon: "bolt", title: "No events or webhooks yet",
                                      message: "Add event rules and webhooks from the Catalog.", actionTitle: nil, action: nil)
                } else {
                    List(tasks) { McpEventRow(task: $0, store: store) }.listStyle(.plain)
                }
            }
        }
        .task {
            hub.fetchAgentsIfNeeded()
            #if DEBUG
            if let preview { store.overview = .ready(preview); return }
            #endif
            await store.loadOverview()
        }
    }
}

/// One event row (or grid card). Web `openItem`: a watch opens its chat (no chat: Events),
/// a rule opens Events, a webhook opens Webhooks. Needs a NavigationStack above it.
struct McpEventRow: View {
    let task: McpEventTask
    @ObservedObject var store: McpEventsStore
    var card = false

    var body: some View {
        if task.kind == .watch, let sid = task.sessionId {
            Button { DeepLinkRouter.shared.enqueue(.session(sid)) } label: { content }
                .buttonStyle(.plain)
                .accessibilityHint("Opens the chat")
        } else if task.kind == .webhook {
            NavigationLink { WebhooksSettingsView() } label: { content }
                .buttonStyle(.plain)
                .accessibilityHint("Opens Webhooks")
        } else {
            NavigationLink { McpEventsListView(store: store) } label: { content }
                .buttonStyle(.plain)
                .accessibilityHint("Opens Events")
        }
    }

    private var content: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "bolt").font(.system(size: 15)).frame(width: 22).padding(.top, 2)
                .foregroundColor(Color("TextPrimary")).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(task.title).font(.subheadline.weight(.medium)).foregroundColor(Color("TextPrimary")).lineLimit(card ? 3 : 2)
                    .multilineTextAlignment(.leading)
                Text(task.sub + (task.paused ? " · Paused" : "")).font(.caption).foregroundColor(Color("TextSecondary"))
                    .lineLimit(card ? 3 : 2).fixedSize(horizontal: false, vertical: true)
                    .multilineTextAlignment(.leading)
                McpTriggerChip(trigger: task.trigger)
            }
            Spacer(minLength: 0)
        }
        .padding(card ? 12 : 4)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background {
            if card { RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color("BgPanel")) }
        }
        .overlay {
            if card { RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(Color("BorderStrong"), lineWidth: 1) }
        }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

#if DEBUG
/// Fixtures for `-render-watch-fixture`: the Events row, the Events list, the watch sheet and the Automation Events tab.
enum McpEventsFixtures {
    static let overviewJSON = """
    {"subscriptions":[{"id":"sub1","connectorId":"linear","name":"issue.assigned","botId":"bot1","status":"active","lastEventAt":"2026-12-04T12:00:00Z","eventCount":4},
                      {"id":"sub2","connectorId":"github","name":"pull_request.opened","botId":"bot1","status":"needs_reauth","eventCount":0}],
     "watches":[{"watchId":"w1","server":"allternit","event":"approval.requested","sessionId":"s1","eventCount":2,"lastEventAt":"2026-12-04T11:00:00Z","state":"active","mode":"webhook"},
                {"watchId":"w2","server":"stripe","event":"payment.failed","eventCount":0,"state":"lapsed","mode":"poll"}],
     "rules":[{"id":"r1","connectorId":"linear","subscriptionId":"sub1","config":{"botId":"bot1","instructions":"Plan the issue and post a summary","paused":false}}],
     "recent":[],
     "webhooks":[{"id":"wh1","name":"Deploys","target":"bot1","status":"active"}]}
    """
    static let templatesJSON = """
    {"templates":[
      {"id":"t1","origin":"allternit","author":"Allternit","title":"GitHub PR opened, review it","description":"Wake a bot to review each new pull request.","source":{"kind":"connector","connector":"github"},"event":"pull_request.opened","mode":"wake","when":[],"instruction":"Review this PR"},
      {"id":"t2","origin":"allternit","author":"Allternit","title":"Approval requested, watch it","description":"Get a notice when a bot asks for approval.","source":{"kind":"allternit"},"event":"approval.requested","mode":"watch","when":[],"instruction":"Tell me"},
      {"id":"t3","origin":"allternit","author":"Allternit","title":"Linear issue assigned, wake a bot","description":"Wake a bot to plan each issue assigned to you.","source":{"kind":"connector","connector":"linear"},"event":"issue.assigned","mode":"wake","when":[],"instruction":"Plan it"}]}
    """
    static var overview: McpEventsOverview { (try? JSONDecoder().decode(McpEventsOverview.self, from: Data(overviewJSON.utf8))) ?? McpEventsOverview() }
    static var templates: [McpEventTemplate] {
        struct B: Decodable { let templates: [McpEventTemplate] }
        return (try? JSONDecoder().decode(B.self, from: Data(templatesJSON.utf8)))?.templates ?? []
    }
    @MainActor static func store() -> McpEventsStore {
        let s = McpEventsStore()
        s.overview = .ready(overview); s.templates = .ready(templates); s.connectedApps = ["linear"]
        return s
    }
    static let bots = [McpBotChoice(id: "bot1", name: "Gizzi"), McpBotChoice(id: "bot2", name: "Ada")]
}

struct McpEventsRowFixtureView: View {
    var body: some View {
        NavigationStack {
            List {
                Section { McpEventsSettingsRow(store: McpEventsFixtures.store()) }
                Section { Text("everything-server").font(.subheadline) }
            }.navigationTitle("MCP servers").navigationBarTitleDisplayMode(.inline)
        }
    }
}

struct McpEventsListFixtureView: View {
    var body: some View { NavigationStack { McpEventsListView(store: McpEventsFixtures.store()) } }
}

struct McpAutomationEventsFixtureView: View {
    var body: some View {
        NavigationStack { VStack(spacing: 0) {
            Picker("View", selection: .constant(2)) {
                Text("Routines").tag(0); Text("Goals").tag(1); Text("Events").tag(2)
            }.pickerStyle(.segmented).padding(.horizontal, 16).padding(.vertical, 8)
            McpAutomationEventsList(preview: McpEventsFixtures.overview)
        }.background(Color("BgPrimary"))
        // Rows are NavigationLinks; outside a stack they draw disabled (grey), so render inside one like the app does.
        .toolbar(.hidden, for: .navigationBar) }
    }
}

/// The real Automation Tasks screen on the Events tab (or All), with canned events.
struct AutomationTasksEventsFixtureView: View {
    var tab: AutomationTasksPhoneView.TaskTab = .events
    var layout = "list"
    @State private var open = false
    init(tab: AutomationTasksPhoneView.TaskTab = .events, layout: String = "list") {
        self.tab = tab; self.layout = layout
        UserDefaults.standard.set(layout, forKey: "allternit.automation.layout")
    }
    var body: some View {
        AutomationTasksPhoneView(isSidebarOpen: $open, previewEvents: McpEventsFixtures.overview, tab: tab)
            .environmentObject(AppModeStore())
    }
}

struct McpWatchSheetFixtureView: View {
    enum Kind { case noChat, started, signIn }
    let kind: Kind
    var body: some View {
        switch kind {
        case .noChat:
            McpWatchSheetView(connectorId: "github", event: "pull_request.opened", title: "Pull request opened", sessionId: nil,
                              bots: McpEventsFixtures.bots, needsReauth: false, template: nil, onFinished: {})
        case .signIn:
            McpWatchSheetView(connectorId: "github", event: "pull_request.opened", title: "Pull request opened", sessionId: "s1",
                              bots: McpEventsFixtures.bots, needsReauth: true, template: nil, onFinished: {})
        case .started:
            let h = try? JSONDecoder().decode([McpWatchHistoryEntry].self, from: Data(
                "[{\"at\":\"2026-12-04T12:00:00Z\",\"kind\":\"wake\",\"eventCount\":3},{\"at\":\"2026-12-04T11:00:00Z\",\"kind\":\"state\",\"text\":\"Watch started\"}]".utf8))
            McpWatchSheetView(connectorId: "github", event: "pull_request.opened", title: "Pull request opened", sessionId: "s1",
                              bots: McpEventsFixtures.bots, needsReauth: false, template: nil, onFinished: {}, previewHistory: h ?? [])
        }
    }
}
#endif
