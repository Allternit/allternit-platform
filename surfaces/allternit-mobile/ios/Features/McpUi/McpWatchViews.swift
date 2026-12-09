import SwiftUI

/// A watch paused from the strip: the server dropped it (DELETE), the request stays here so
/// Resume can POST it again. Kept per chat session (web useSessionWatches `PausedWatch`).
struct McpPausedWatch: Codable, Identifiable, Equatable {
    let key: String
    let server: String
    let event: String
    let arguments: JSONValue?
    let eventCount: Int?
    let lastEventAt: String?
    var id: String { key }

    static func key(_ sessionId: String) -> String { "mcp.pausedWatches.\(sessionId)" }
    static func read(_ sessionId: String) -> [McpPausedWatch] {
        guard let data = UserDefaults.standard.data(forKey: key(sessionId)) else { return [] }
        return (try? JSONDecoder().decode([McpPausedWatch].self, from: data)) ?? []
    }
    static func write(_ rows: [McpPausedWatch], _ sessionId: String) {
        UserDefaults.standard.set(try? JSONEncoder().encode(rows), forKey: key(sessionId))
    }
}

/// Watching rows above the composer (web WatchingStrip): live / webhook / poll,
/// the last 3 lines, "Open all N lines", Pause and Stop. Hidden when there are none.
struct McpWatchStrip: View {
    let sessionId: String?
    #if DEBUG
    /// Preview fixture only; never set in app code.
    var previewWatches: [McpSessionWatch]?
    init(sessionId: String?, previewWatches: [McpSessionWatch]? = nil) {
        self.sessionId = sessionId
        self.previewWatches = previewWatches
        _watches = State(initialValue: previewWatches ?? [])
    }
    #endif
    @State private var watches: [McpSessionWatch] = []
    @State private var paused: [McpPausedWatch] = []
    @State private var error: String?
    /// Stored watches whose Resume came back not_resumable: Stop only.
    @State private var ended: Set<String> = []
    @State private var allLines: McpSessionWatch?
    @State private var tick = 0
    /// The user's wake limits, read once when a watch has hit a limit (Raise limit needs the current value).
    @State private var limits: McpWakeLimits?
    @State private var raising: Set<String> = []
    @State private var limitErrors: [String: String] = [:]
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            if watches.contains(where: { $0.state != "ended" }) || !paused.isEmpty {
                VStack(spacing: 0) {
                    ForEach(watches.filter { !$0.isStored && $0.state != "ended" }) { row($0) }
                    ForEach(watches.filter { $0.isStored }) { storedRow($0) }
                    ForEach(paused) { pausedRow($0) }
                    if let error { Text(error).font(.caption).foregroundColor(Theme.statusError).padding(.vertical, 6) }
                }
                .padding(.horizontal, 12)
                .background(Color("FillNeutral").opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
                .padding(.horizontal, 16).padding(.bottom, 6)
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Watching")
            }
        }
        .task(id: sessionId) { await poll() }
        .sheet(item: $allLines) { McpWatchLinesSheet(watch: $0) }
    }

    private func icon(_ mode: String) -> String {
        switch mode {
        case "live": return "dot.radiowaves.left.and.right"
        case "webhook": return "bell"
        default: return "clock"
        }
    }

    private func note(_ w: McpSessionWatch) -> String {
        switch w.resolvedMode {
        case "live": return "Live"
        case "webhook": return "Wakes this chat when it fires"
        default: return "Checks every \(max(1, (w.pollMs ?? 30_000) / 1000)) s while open"
        }
    }

    private func wokeText(_ iso: String?, count: Int?) -> String? {
        guard let iso, !iso.isEmpty else { return nil }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return nil }
        let r = RelativeDateTimeFormatter()
        r.unitsStyle = .full
        let batch = (count ?? 0) > 1 ? " · \(count ?? 0) events in one wake" : ""
        return "Woke this chat \(r.localizedString(for: d, relativeTo: Date()))\(batch)"
    }

    /// Same words as the web strip `limitNote`.
    static func limitNote(_ w: McpSessionWatch) -> String {
        switch McpWakeLimitRaise.kind(of: w.budgetReached) {
        case .user: return "Your daily wake limit across all watches is reached. Events wait until tomorrow."
        case .spend: return "Today’s event spend limit is reached. Events wait until tomorrow."
        case .watch:
            if let limit = w.wakeLimit, limit > 0 {
                return "Daily limit reached: \(w.wakesToday ?? limit) of \(limit) wakes today. Events wait until tomorrow."
            }
            return "Daily limit reached. Events wait until tomorrow."
        }
    }

    private func currentLimit(_ w: McpSessionWatch) -> Double {
        McpWakeLimitRaise.current(kind: McpWakeLimitRaise.kind(of: w.budgetReached), wakeLimit: w.wakeLimit, limits: limits)
    }

    private func raiseAtMax(_ w: McpSessionWatch) -> Bool {
        McpWakeLimitRaise.atMax(kind: McpWakeLimitRaise.kind(of: w.budgetReached), current: currentLimit(w))
    }

    private func limitWarning(_ text: String) -> some View {
        Text(text).font(.caption).foregroundColor(Self.warningText).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func limitError(_ w: McpSessionWatch) -> some View {
        if let e = limitErrors[w.watchId] { limitWarning(e).accessibilityAddTraits(.isStaticText) }
    }

    private func raiseButton(_ w: McpSessionWatch, then: (() async -> Void)? = nil) -> some View {
        button("Raise limit") { Task { await raise(w, then: then) } }
            .disabled(raising.contains(w.watchId) || raiseAtMax(w))
            .accessibilityLabel("Raise limit for \(Self.eventTitle(w.event))")
    }

    /// Raise limit: +20 wakes (watch), +60 (user) or +$1 (spend), then `then` (Resume, or a re-read of the list).
    @MainActor private func raise(_ w: McpSessionWatch, then: (() async -> Void)?) async {
        limitErrors[w.watchId] = nil
        raising.insert(w.watchId)
        defer { raising.remove(w.watchId) }
        let step = McpWakeLimitRaise.make(watchId: w.watchId, budgetReached: w.budgetReached, current: currentLimit(w))
        do {
            try await McpServersClient.shared.raiseLimit(step)
            if step.kind != .watch { limits = try? await McpServersClient.shared.wakeLimits() }
            await then?()
        } catch {
            limitErrors[w.watchId] = "Couldn’t raise the limit. Try again."
        }
        if let sessionId, let list = try? await McpServersClient.shared.watches(sessionId: sessionId) { watches = list }
    }

    private func row(_ w: McpSessionWatch) -> some View {
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Image(systemName: icon(w.resolvedMode))
                    .font(.system(size: 16))
                    .symbolEffect(.pulse, options: .nonRepeating, value: reduceMotion ? 0 : tick)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Watching \(Self.eventTitle(w.event))").font(.footnote.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    Text("\(w.server) · \(note(w)) · \(McpWatchStrip.eventCountText(w.eventCount ?? 0))")
                        .font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    if w.truncated == true { missedLine }
                    if w.budgetReached != nil { limitWarning(Self.limitNote(w)) }
                    limitError(w)
                    if w.resolvedMode == "webhook" {
                        if let woke = wokeText(w.lastWokeAt, count: w.lastWakeCount) {
                            Text(woke).font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                        }
                        if let err = w.lastWakeError, !err.isEmpty {
                            Text(err).font(.caption).foregroundColor(Theme.statusWarning).lineLimit(1).truncationMode(.tail)
                        }
                    }
                }
                Spacer(minLength: 4)
                if w.budgetReached == nil {
                    button("Pause") { Task { await pause(w) } }
                    button("Stop") { Task { await stop(w) } }
                }
            }
            if w.budgetReached != nil {
                HStack(spacing: 0) {
                    raiseButton(w)
                    button("Pause") { Task { await pause(w) } }
                    button("Stop") { Task { await stop(w) } }
                    Spacer(minLength: 0)
                }
            }
            if w.resolvedMode == "live", let tail = w.tail, !tail.isEmpty {
                ForEach(Array(tail.suffix(3).enumerated()), id: \.offset) { _, line in
                    Text(line).font(.system(size: 11, design: .monospaced))
                        .foregroundColor(Color("TextSecondary")).lineLimit(1)
                }
                if let n = w.lineCount, n > 0 {
                    Button("Open all \(n) lines") { allLines = w }
                        .font(.caption).foregroundColor(Color("TextSecondary"))
                        .frame(minHeight: 44, alignment: .leading)
                }
            }
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.vertical, 6)
    }

    /// "1 event", "3 events".
    static func eventCountText(_ n: Int) -> String { n == 1 ? "1 event" : "\(n) events" }

    /// "invoice.paid" -> "Invoice paid" (web fallbackEventTitle).
    static func eventTitle(_ name: String) -> String {
        let words = name.replacingOccurrences(of: "[._]+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
        guard let first = words.first else { return name }
        return first.uppercased() + words.dropFirst()
    }

    /// Warning text on the row: web --status-warning #b45309 on light; the app's lighter amber on dark.
    static let warningText = Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(Theme.statusWarning) : UIColor(red: 0xB4/255, green: 0x53/255, blue: 0x09/255, alpha: 1) })

    private var missedLine: some View {
        Text("Some events were missed").font(.caption).foregroundColor(Self.warningText).lineLimit(1)
    }

    /// Plain words for `stateReason` (same wording as the web strip). A budget stop shows `limitNote` instead.
    static func lapsedReason(_ reason: String?) -> String {
        switch reason {
        case "lease_expired": return "The watch timed out while this chat was closed"
        case "restart": return "The watch stopped when the app restarted"
        case "compute_required": return "No computer was running this watch"
        case "stopped": return "The watch was stopped"
        case "budget": return "Daily wake limit reached"
        default: return "The watch stopped"
        }
    }

    /// Plain words for a refused Resume, by status (the client drops the raw code).
    static func resumeProblem(_ e: Error) -> (text: String, ended: Bool) {
        if let api = e as? APIError {
            if api.isComputeGateRefusal {
                return ("Watches run on your own computer: Desktop, an Allternit cloud computer or a self-hosted server.", false)
            }
            if case .httpError(let status, _) = api {
                if status == 409 { return ("This watch has ended. Stop it and start a new one.", true) }
                if status == 422 { return ("This chat has no bot to wake, so the watch can't start again.", false) }
            }
        }
        return ("Couldn't resume this watch. Try again.", false)
    }

    private func storedRow(_ w: McpSessionWatch) -> some View {
        let isPaused = w.state == "paused"
        let canResume = w.resumable != false && !ended.contains(w.watchId)
        let budget = w.stateReason == "budget" || w.budgetReached != nil
        var reason = budget ? Self.limitNote(w) : isPaused ? "Paused" : Self.lapsedReason(w.stateReason)
        if !budget, let ago = agoText(w.stateAt ?? w.lastEventAt) { reason += " · \(ago)" }
        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 8) {
                Circle().fill(Color("TextSecondary").opacity(0.5)).frame(width: 8, height: 8).padding(.top, 5).accessibilityHidden(true)
                Image(systemName: "eye").font(.system(size: 16))
                VStack(alignment: .leading, spacing: 1) {
                    Text("\(isPaused ? "Paused" : "Stopped"): \(Self.eventTitle(w.event))").font(.footnote.weight(.medium)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    Text("\(w.server) · \(w.eventCount ?? 0) event\(w.eventCount == 1 ? "" : "s")")
                        .font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    Text(reason).font(.caption).foregroundColor(budget ? Self.warningText : Color("TextSecondary")).fixedSize(horizontal: false, vertical: true)
                    limitError(w)
                    if w.truncated == true { missedLine }
                }
                Spacer(minLength: 0)
            }
            HStack(spacing: 0) {
                if budget && canResume {
                    raiseButton(w) { await resumeStored(w) }
                }
                if canResume {
                    button("Resume") { Task { await resumeStored(w) } }
                        .accessibilityLabel("Resume watching \(Self.eventTitle(w.event))")
                }
                button("Stop") { Task { await stop(w) } }
                    .accessibilityLabel("Stop watching \(Self.eventTitle(w.event))")
                Spacer(minLength: 0)
            }
            .padding(.leading, 24)
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.vertical, 6)
    }

    private func agoText(_ iso: String?) -> String? {
        guard let iso, !iso.isEmpty else { return nil }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return nil }
        let r = RelativeDateTimeFormatter()
        r.unitsStyle = .full
        return r.localizedString(for: d, relativeTo: Date())
    }

    @MainActor private func resumeStored(_ w: McpSessionWatch) async {
        error = nil
        do { try await McpServersClient.shared.resumeWatch(watchId: w.watchId) } catch {
            let p = Self.resumeProblem(error)
            self.error = p.text
            if p.ended { ended.insert(w.watchId) }
            return
        }
        if let sessionId, let list = try? await McpServersClient.shared.watches(sessionId: sessionId) { watches = list }
    }

    private func pausedRow(_ p: McpPausedWatch) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "pause.circle").font(.system(size: 16))
            VStack(alignment: .leading, spacing: 1) {
                Text("Watching \(Self.eventTitle(p.event))").font(.footnote.weight(.medium)).lineLimit(1)
                Text("\(p.server) · Paused · \(McpWatchStrip.eventCountText(p.eventCount ?? 0))")
                    .font(.caption).foregroundColor(Color("TextSecondary")).lineLimit(1)
            }
            Spacer(minLength: 4)
            button("Resume") { Task { await resume(p) } }
            button("Stop") { savePaused(paused.filter { $0.key != p.key }) }
        }
        .foregroundColor(Color("TextPrimary"))
        .padding(.vertical, 6)
    }

    private func savePaused(_ rows: [McpPausedWatch]) {
        paused = rows
        if let sessionId { McpPausedWatch.write(rows, sessionId) }
    }

    @MainActor private func pause(_ w: McpSessionWatch) async {
        error = nil
        do { try await McpServersClient.shared.stopWatch(watchId: w.watchId) } catch { self.error = "Couldn't pause this watch. Try again."; return }
        watches.removeAll { $0.watchId == w.watchId }
        savePaused(paused + [McpPausedWatch(key: w.watchId, server: w.server, event: w.event, arguments: w.arguments,
                                            eventCount: w.eventCount, lastEventAt: w.lastEventAt)])
    }

    @MainActor private func resume(_ p: McpPausedWatch) async {
        guard let sessionId else { return }
        error = nil
        do {
            try await McpServersClient.shared.startWatch(server: p.server, event: p.event, sessionId: sessionId, arguments: p.arguments)
        } catch { self.error = "Couldn't resume this watch. Try again."; return }
        savePaused(paused.filter { $0.key != p.key })
        if let list = try? await McpServersClient.shared.watches(sessionId: sessionId) { watches = list }
    }

    private func button(_ title: String, _ action: @escaping () -> Void) -> some View {
        Button(title) { Haptics.light(); action() }
            .font(.caption).foregroundColor(Color("TextPrimary"))
            .padding(.horizontal, 10).frame(minHeight: 44)
    }

    @MainActor private func stop(_ w: McpSessionWatch) async {
        do { try await McpServersClient.shared.stopWatch(watchId: w.watchId) } catch { return }
        watches.removeAll { $0.watchId == w.watchId }
    }

    /// Re-reads the list while the chat is open (the server keeps it in memory with a lease).
    @MainActor private func poll() async {
        #if DEBUG
        if let previewWatches { watches = previewWatches; return }
        #endif
        guard let sessionId, !sessionId.isEmpty else { watches = []; paused = []; return }
        paused = McpPausedWatch.read(sessionId)
        while !Task.isCancelled {
            if let list = try? await McpServersClient.shared.watches(sessionId: sessionId) {
                watches = list
                tick += 1
                if limits == nil, list.contains(where: { $0.budgetReached != nil }) {
                    limits = try? await McpServersClient.shared.wakeLimits()
                }
            }
            try? await Task.sleep(for: .seconds(watches.contains { $0.resolvedMode == "live" } ? 3 : 10))
        }
    }
}

/// "Open all N lines".
struct McpWatchLinesSheet: View {
    let watch: McpSessionWatch
    @State private var lines: [McpWatchLine] = []
    @State private var failed = false
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if failed { Text("Couldn't load the lines.").foregroundColor(Theme.statusError) }
                ForEach(lines) { l in
                    Text(l.text).font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
                }
            }
            .listStyle(.plain)
            .navigationTitle("Watching \(McpWatchStrip.eventTitle(watch.event))")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
            .task {
                do { lines = try await McpServersClient.shared.watchLines(watchId: watch.watchId) } catch { failed = true }
            }
        }
        .presentationDetents([.medium, .large])
    }
}

/// "Watch an app event" (decision B): pick a connected app, then one of its events.
struct McpWatchAppEventSheet: View {
    let sessionId: String?
    @State private var connectors: [Item] = []
    @State private var picked: Item?
    @State private var events: [EventDef] = []
    @State private var message: String?
    @State private var loading = true
    @Environment(\.dismiss) private var dismiss

    struct Item: Decodable, Identifiable, Hashable { let id: String; let name: String? }
    struct EventDef: Decodable, Identifiable, Hashable { let name: String; let title: String?; var id: String { name } }
    private struct ConnectorsBody: Decodable { let connectors: [Item]? }
    private struct EventsBody: Decodable {
        struct Problem: Decodable { let needsReauth: Bool? }
        let supported: Bool?; let events: [EventDef]?; let error: Problem?
    }
    @State private var needsReauth = false
    @State private var watchFor: EventDef?
    @ObservedObject private var hub = AgentHubStore.shared

    var body: some View {
        NavigationStack {
            List {
                if let picked {
                    Section(picked.name ?? picked.id) {
                        if events.isEmpty { Text(loading ? "Loading…" : "This app offers no events.").foregroundColor(Color("TextSecondary")) }
                        ForEach(events) { e in
                            Button { watchFor = e } label: {
                                HStack { Image(systemName: "dot.radiowaves.left.and.right"); Text(e.title ?? e.name); Spacer() }
                                    .frame(minHeight: 44)
                            }
                        }
                    }
                } else {
                    if connectors.isEmpty { Text(loading ? "Loading…" : "No connected apps.").foregroundColor(Color("TextSecondary")) }
                    ForEach(connectors) { c in
                        Button { Task { await pick(c) } } label: {
                            HStack { Text(c.name ?? c.id); Spacer(); Image(systemName: "chevron.right").font(.caption) }
                                .frame(minHeight: 44)
                        }
                    }
                }
                if let message { Text(message).font(.footnote).foregroundColor(Color("TextSecondary")) }
            }
            .navigationTitle("Watch an app event")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } } }
            .task {
                hub.fetchAgentsIfNeeded()
                let body: ConnectorsBody? = try? await APIClient.shared.get(path: "mcp/connectors")
                connectors = body?.connectors ?? []
                loading = false
            }
            .sheet(item: $watchFor) { e in
                if let picked {
                    McpWatchSheetView(
                        connectorId: picked.id, event: e.name, title: e.title ?? McpWatchStrip.eventTitle(e.name),
                        sessionId: sessionId, bots: hub.agents.filter(\.isBot).map { McpBotChoice(id: $0.id, name: $0.botDisplayName) },
                        needsReauth: needsReauth, template: nil, onFinished: { dismiss() })
                }
            }
        }
    }

    @MainActor private func pick(_ c: Item) async {
        picked = c; loading = true; message = nil
        let seg = c.id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? c.id
        let body: EventsBody? = try? await APIClient.shared.get(path: "mcp/connectors/\(seg)/events")
        events = body?.events ?? []
        needsReauth = body?.error?.needsReauth ?? false
        loading = false
    }
}

/// A bot the watch can wake.
struct McpBotChoice: Identifiable, Equatable, Hashable { let id: String; let name: String }

/// Plain words for a refused start (web `watchProblem`).
func mcpWatchProblem(_ error: Error) -> String {
    if let api = error as? APIError, api.isComputeGateRefusal {
        return "Watches run on your own computer: Desktop, an Allternit cloud computer or a self-hosted server."
    }
    return "Couldn't start this watch. Try again."
}

/// The watch sheet (MCP Events M8 = A): "While this chat is open" greys out when no chat is open;
/// "Even when the chat is closed" asks what happens when the event fires ("Just notify me" or "Wake <bot>").
/// After it starts, the last 5 history entries show. Same words as the web `WatchSheet`.
struct McpWatchSheetView: View {
    let connectorId: String
    let event: String
    let title: String
    let sessionId: String?
    let bots: [McpBotChoice]
    let needsReauth: Bool
    /// Template prefill: filter, digest window and instruction ride on the request.
    let template: McpEventTemplate?
    let onFinished: () -> Void
    #if DEBUG
    /// Preview fixture only: shows the started state with this history.
    private let previewHistory: [McpWatchHistoryEntry]?
    #endif

    @State private var delivery: McpWatchDelivery
    @State private var target: String
    @State private var busy = false
    @State private var error: String?
    @State private var watchStarted = false
    @State private var history: [McpWatchHistoryEntry]?
    @State private var signingIn = false
    @State private var lapsed: Bool
    @Environment(\.openURL) private var openURL
    @Environment(\.dismiss) private var dismiss

    private var hasChat: Bool { !(sessionId ?? "").isEmpty }

    init(connectorId: String, event: String, title: String, sessionId: String?, bots: [McpBotChoice],
         needsReauth: Bool, template: McpEventTemplate?, onFinished: @escaping () -> Void,
         previewHistory: [McpWatchHistoryEntry]? = nil) {
        #if DEBUG
        self.previewHistory = previewHistory
        #endif
        _watchStarted = State(initialValue: previewHistory != nil)
        _history = State(initialValue: previewHistory)
        self.connectorId = connectorId; self.event = event; self.title = title; self.sessionId = sessionId
        self.bots = bots; self.needsReauth = needsReauth; self.template = template; self.onFinished = onFinished
        let hasChat = !(sessionId ?? "").isEmpty
        // A "wake" template means a bot acts, so it starts on the closed-chat choice with the first bot picked.
        let wake = template?.mode == "wake"
        _delivery = State(initialValue: wake ? .webhook : McpWatchChoice.initial(hasChat: hasChat))
        _target = State(initialValue: wake ? (bots.first?.id ?? "") : "")
        _lapsed = State(initialValue: needsReauth)
    }

    var body: some View {
        NavigationStack {
            Form {
                if let template, !watchStarted {
                    Section {
                        Text(template.description).font(.footnote).foregroundColor(Color("TextSecondary"))
                        Text("Review it, change what you want, then start. Nothing starts until you do.")
                            .font(.footnote).foregroundColor(Color("TextSecondary"))
                    }
                }
                Section {
                    ForEach(McpWatchChoice.choices(hasChat: hasChat), id: \.delivery) { c in
                        Button { delivery = c.delivery } label: {
                            HStack(alignment: .top, spacing: 10) {
                                Image(systemName: delivery == c.delivery ? "largecircle.fill.circle" : "circle")
                                    .foregroundColor(Color("TextPrimary")).padding(.top, 2)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(c.title).font(.subheadline).foregroundColor(Color("TextPrimary"))
                                    Text(c.reason).font(.caption).foregroundColor(Color("TextSecondary"))
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Spacer(minLength: 0)
                            }
                            .frame(minHeight: 44, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!c.enabled || watchStarted)
                        .opacity(c.enabled ? 1 : 0.5)
                        .accessibilityAddTraits(delivery == c.delivery ? .isSelected : [])
                    }
                } header: { Text("How long to watch") }

                if delivery == .webhook {
                    Section {
                        Picker("When it fires", selection: $target) {
                            Text("Just notify me").tag("")
                            ForEach(bots) { Text("Wake \($0.name)").tag($0.id) }
                        }
                        .disabled(watchStarted)
                        if let template, !template.instruction.isEmpty {
                            Text(template.instruction).font(.caption).foregroundColor(Color("TextSecondary"))
                        }
                    }
                }

                if lapsed {
                    Section {
                        Text("The app’s sign-in has lapsed, so a watch can’t start.")
                            .font(.footnote).foregroundColor(McpWatchStrip.warningText)
                        Button(signingIn ? "Signing in…" : "Sign in again") { Task { await signInAgain() } }
                            .disabled(signingIn).frame(minHeight: 44)
                    }
                }
                if let error {
                    Section { Text(error).font(.footnote).foregroundColor(Theme.statusError) }
                }
                if watchStarted {
                    Section("Started. Recent activity:") {
                        if let history {
                            if history.isEmpty { Text("Nothing yet.").font(.footnote).foregroundColor(Color("TextSecondary")) }
                            ForEach(Array(history.prefix(5))) { h in
                                Text("\(Self.when(h.at)) · \(h.line)").font(.caption).foregroundColor(Color("TextSecondary"))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        } else {
                            HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Loading…").font(.caption) }
                                .foregroundColor(Color("TextSecondary"))
                        }
                    }
                }
            }
            .navigationTitle("Watch \(title)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button(watchStarted ? "Done" : "Cancel") { dismiss(); if watchStarted { onFinished() } }
                }
                if !watchStarted && !lapsed {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button(busy ? "Starting…" : "Start watching") { Task { await start() } }.disabled(busy)
                    }
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    static func when(_ iso: String) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        guard let d = f.date(from: iso) ?? ISO8601DateFormatter().date(from: iso) else { return iso }
        return d.formatted(date: .abbreviated, time: .shortened)
    }

    @MainActor private func start() async {
        busy = true; error = nil
        defer { busy = false }
        let bot = target.isEmpty ? nil : target
        let req: McpStartWatchRequest
        if let template {
            req = McpStartWatchRequest(template: template, server: connectorId, sessionId: sessionId, delivery: delivery, botId: bot)
        } else {
            req = McpStartWatchRequest(server: connectorId, event: event, session_id: sessionId ?? "", arguments: nil,
                                       delivery: delivery, bot_id: delivery == .webhook ? bot : nil)
        }
        do {
            let id = try await McpServersClient.shared.startWatch(req)
            watchStarted = true
            if let id {
                history = (try? await McpServersClient.shared.watchHistory(watchId: id)) ?? []
            } else { history = [] }
        } catch { self.error = mcpWatchProblem(error) }
    }

    @MainActor private func signInAgain() async {
        signingIn = true; error = nil
        defer { signingIn = false }
        do {
            if let url = try await McpServersClient.shared.reauthEvents(connectorId: connectorId) { openURL(url) }
            else { lapsed = false }
        } catch { self.error = "Couldn’t sign in to \(connectorId). Try again." }
    }
}

#if DEBUG
/// Fixture for the preview: stopped rows, a limit-reached webhook row, a batched wake, a budget-stopped row.
struct McpWatchFixtureView: View {
    var body: some View {
        let json = """
        [{"watchId":"w1","server":"Stripe","event":"invoice.paid","eventCount":3,"lastEventAt":"2026-12-04T12:00:00Z","mode":"poll","state":"lapsed","stateReason":"lease_expired","stateAt":"2026-12-04T09:00:00Z","truncated":true,"resumable":true},
         {"watchId":"w2","server":"GitHub","event":"pull_request.opened","eventCount":1,"mode":"poll","state":"active","truncated":true},
         {"watchId":"w4","server":"Linear","event":"ENDED.ROW.MUST.NOT.SHOW","eventCount":9,"mode":"poll","state":"ended"},
         {"watchId":"w3","server":"Sentry","event":"issue.created","eventCount":0,"mode":"poll","state":"lapsed","stateReason":"restart","resumable":true},
         {"watchId":"w5","server":"Stripe","event":"payment.failed","eventCount":41,"lastEventAt":"2026-12-04T12:00:00Z","lastWokeAt":"2026-12-04T11:55:00Z","lastWakeCount":1,"mode":"webhook","state":"active","budgetReached":"watch","wakeLimit":20,"wakesToday":20},
         {"watchId":"w6","server":"Linear","event":"issue.updated","eventCount":12,"lastEventAt":"2026-12-04T12:00:00Z","lastWokeAt":"2026-12-04T11:50:00Z","lastWakeCount":6,"mode":"webhook","state":"active"},
         {"watchId":"w7","server":"GitHub","event":"push","eventCount":8,"mode":"webhook","state":"paused","stateReason":"budget","budgetReached":"user","resumable":true}]
        """
        let list = (try? JSONDecoder().decode([McpSessionWatch].self, from: Data(json.utf8))) ?? []
        VStack { Spacer(); McpWatchStrip(sessionId: "preview", previewWatches: list) }
            .background(Color.white)
    }
}

/// The Notifications "Events from apps" section with a fixture (a stored per-event row, a non-default window).
struct EventsFromAppsFixtureView: View {
    var body: some View {
        let prefs = EventNotifyPrefs(items: [
            .init(key: "mcp_event_approval", mode: .push),
            .init(key: "app_event", mode: .mute),
            .init(key: "stripe:invoice.paid", mode: .push),
        ], digestWindowSeconds: 7200)
        VStack(alignment: .leading) { EventsFromAppsSection(preview: prefs).padding(.horizontal, 20); Spacer() }
            .background(Color.white)
    }
}

/// `-render-watch-fixture <name.png>`: draws the fixtures with ImageRenderer (393 pt, scale 3, light)
/// into Documents (`<name.png>` and `<name>-notify.png`) and exits. Debug builds only; lets the rows be
/// checked without sign-in.
enum McpWatchFixtureRender {
    static var outputName: String? {
        let a = ProcessInfo.processInfo.arguments
        guard let i = a.firstIndex(of: "-render-watch-fixture"), a.indices.contains(i + 1) else { return nil }
        return a[i + 1]
    }

    @MainActor private static func write<V: View>(_ view: V, height: CGFloat, _ name: String) {
        let framed = view.frame(width: 393, height: height).environment(\.colorScheme, .light)
        let r = ImageRenderer(content: framed)
        r.scale = 3
        if let png = r.uiImage?.pngData(),
           let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first {
            try? png.write(to: dir.appendingPathComponent(name))
        }
    }

    /// UIKit-backed controls (segmented Picker, Menu) do not draw in ImageRenderer, so host the view in an
    /// offscreen window and snapshot the real hierarchy.
    @MainActor private static func writeHosted<V: View>(_ view: V, height: CGFloat, _ name: String) {
        let size = CGSize(width: 393, height: height)
        let host = UIHostingController(rootView: view.background(Color.white))
        host.overrideUserInterfaceStyle = .light
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        let window = scene.map { UIWindow(windowScene: $0) } ?? UIWindow()
        window.frame = CGRect(origin: .zero, size: size)
        window.overrideUserInterfaceStyle = .light
        window.rootViewController = host
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        host.view.frame = window.bounds
        host.view.setNeedsLayout()
        host.view.layoutIfNeeded()
        RunLoop.current.run(until: Date().addingTimeInterval(1.5))
        host.view.layoutIfNeeded()
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 3
        let img = UIGraphicsImageRenderer(size: size, format: fmt).image { ctx in
            UIColor.white.setFill(); ctx.fill(CGRect(origin: .zero, size: size))
            host.view.layer.render(in: ctx.cgContext)
        }
        if let png = img.pngData(), let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first {
            try? png.write(to: dir.appendingPathComponent(name))
        }
    }

    @MainActor static func renderAndExit(_ name: String) {
        write(McpWatchFixtureView(), height: 760, name)
        let base = name.replacingOccurrences(of: ".png", with: "")
        writeHosted(McpEventsRowFixtureView(), height: 300, "\(base)-events-row.png")
        writeHosted(McpEventsListFixtureView(), height: 1500, "\(base)-events-list.png")
        writeHosted(McpAutomationEventsFixtureView(), height: 520, "\(base)-automation.png")
        writeHosted(AutomationTasksEventsFixtureView(), height: 900, "\(base)-tasks-events.png")
        writeHosted(AutomationTasksEventsFixtureView(tab: .all, layout: "list"), height: 2100, "\(base)-tasks-all.png")
        writeHosted(AutomationTasksEventsFixtureView(layout: "grid"), height: 900, "\(base)-tasks-events-grid.png")
        writeHosted(McpWatchSheetFixtureView(kind: .noChat), height: 760, "\(base)-sheet-nochat.png")
        writeHosted(McpWatchSheetFixtureView(kind: .started), height: 760, "\(base)-sheet-started.png")
        writeHosted(McpWatchSheetFixtureView(kind: .signIn), height: 760, "\(base)-sheet-signin.png")
        writeHosted(EventsFromAppsFixtureView(), height: 900, name.replacingOccurrences(of: ".png", with: "-notify.png"))
        exit(0)
    }
}

#Preview("Stopped watch rows") { McpWatchFixtureView() }
#Preview("Events from apps") { EventsFromAppsFixtureView() }
#endif
