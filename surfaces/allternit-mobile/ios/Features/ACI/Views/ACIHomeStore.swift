import Foundation
import SwiftUI

// Shell IA 2026-12-04 (I5): the ACI views store, read by ACI home and the ACI
// drawer list (one list, PLAN decision 4). Same keys and JSON shapes as
// allternit-ai src/shell/rail/rail-model.ts (`readAciViews` / `writeAciViews`),
// device-local like the web's localStorage:
//
//   allternit:aci:views    JSON string {"order":[id…],"hidden":[id…],"big":[id…],"bottom":[id…]}
//                          (`bottom`: which shown tabs sit at the bottom of the drawer; missing = none)
//   allternit:aci:layout   "list" | "grid" | "deck"            (default grid)
//   allternit:aci:widgets  JSON string ["computers","needs-you","next-task"]
//
// Ids are ShellIA.aciViewIds (contract order O5). A saved order keeps its
// order; ids it lacks follow in their O5 place (`normalizeOrder`).

@MainActor
final class ACIHomeStore: ObservableObject {
    static let shared = ACIHomeStore()

    @Published private(set) var order: [String]
    @Published private(set) var hidden: [String]
    /// Shown tabs at the bottom of the ACI drawer. `order` holds every tab, top ones first.
    @Published private(set) var bottom: [String]
    @Published private(set) var big: [String]
    /// Per-mode Big previews (Home, Code, Bots, ACI), keyed by ShellMode raw value.
    /// A mode without an entry uses the shared `big`.
    @Published private(set) var bigOverrides: [String: [String]]
    @Published private(set) var layout: OverviewLayout
    @Published private(set) var widgets: [String]
    /// Pinned views in the glass dock (key allternit:aci:dock, JSON array of view ids).
    @Published private(set) var dock: [String]

    static let widgetIds = ["computers", "needs-you", "usage", "next-task"]
    /// A phone draws two, so Next task starts off here (it stays in the shared default).
    static let defaultWidgets = ShellIA.aciDefaultWidgets.filter { $0 != "next-task" }

    private let defaults: UserDefaults
    /// `allternit:aci:views` as read, so a save keeps what this build does not know.
    private var savedViews: [String: Any]

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let views = Self.json(defaults.object(forKey: ShellIA.Keys.aciViews)) as? [String: Any]
        savedViews = views ?? [:]
        bottom = (views?["bottom"] as? [Any]).map(Self.idList) ?? []
        let savedOrder = (views?["order"] as? [Any]).map(Self.idList)
        order = savedOrder.map(Self.normalizeOrder) ?? ShellIA.aciItemIds
        var hiddenIds = (views?["hidden"] as? [Any]).map(Self.idList) ?? ShellIA.aciDefaultHidden
        // Mode items show by default (Eoj 12-07). One-time: a saved list that hid them
        // (the old opt-in default) shows them; after that the user's choice sticks.
        if !defaults.bool(forKey: Self.modesShownKey) {
            hiddenIds.removeAll { ShellIA.aciModeItemIds.contains($0) }
        }
        hidden = hiddenIds
        big = Array((views?["big"] as? [Any]).map(Self.idList) ?? ShellIA.aciDefaultBig).suffix(ShellIA.aciMaxBig).map { $0 }
        var overrides: [String: [String]] = [:]
        if let raw = views?["bigByMode"] as? [String: Any] {
            for (k, v) in raw where ShellMode(rawValue: k) != nil {
                if let list = v as? [Any] { overrides[k] = Array(Self.idList(list).prefix(ShellIA.aciMaxBig)) }
            }
        }
        bigOverrides = overrides
        layout = (defaults.string(forKey: ShellIA.Keys.aciLayout)).flatMap(OverviewLayout.init(stored:))
            ?? OverviewLayout(rawValue: ShellIA.aciDefaultLayout.rawValue) ?? .grid
        if let saved = Self.json(defaults.object(forKey: ShellIA.Keys.aciWidgets)) as? [Any] {
            widgets = saved.compactMap { $0 as? String }.filter(Self.widgetIds.contains)
        } else {
            widgets = Self.defaultWidgets
        }
        if let saved = Self.json(defaults.object(forKey: ShellIA.Keys.aciDock)) as? [Any] {
            dock = Self.idList(saved)
        } else {
            dock = ShellIA.aciDockDefaultPins
        }
    }

    // MARK: Reads

    /// The shown tabs in their two groups.
    var tabs: SidebarTabs { SidebarTabs(order.filter { !hidden.contains($0) }, bottom: bottom) }
    /// Views to show, in the user's order (top tabs, then bottom ones), hidden ones left out.
    var visible: [String] { tabs.all }
    /// Big views that show, in order (the drawer's cards on top; Grid spans both columns).
    var visibleBig: [String] { visible.filter(big.contains) }
    func isHidden(_ id: String) -> Bool { hidden.contains(id) }
    func isBig(_ id: String) -> Bool { big.contains(id) }
    /// The Big previews a mode shows: its own list, else the shared one.
    func big(for mode: ShellMode) -> [String] { bigOverrides[mode.rawValue] ?? big }
    func isBig(_ id: String, in mode: ShellMode) -> Bool { big(for: mode).contains(id) }
    func hasOverride(_ mode: ShellMode) -> Bool { bigOverrides[mode.rawValue] != nil }
    /// `mode`'s list, or the shared one for nil.
    private func bigList(scope mode: ShellMode?) -> [String] { mode.map(big(for:)) ?? big }
    /// Back to the shared previews for `mode`.
    func clearOverride(_ mode: ShellMode) {
        guard bigOverrides[mode.rawValue] != nil else { return }
        bigOverrides[mode.rawValue] = nil
        save()
    }
    func showsWidget(_ id: String) -> Bool { widgets.contains(id) }
    /// Dock pins that still show (a hidden view leaves the dock too).
    /// The dock in rail order (Eoj 12-07): the ACI views order, not the order the pins were added.
    var dockPins: [String] { visible.filter(dock.contains) }
    /// The two widgets drawn as 2x2 tiles: the first two the user keeps on, in console order.
    var homeWidgets: [String] { Array(Self.widgetIds.filter(widgets.contains).prefix(2)) }

    // MARK: Writes (each one saves all three keys, as writeAciViews does)

    func setLayout(_ value: OverviewLayout) {
        guard value != layout else { return }
        layout = value
        save()
    }

    func toggleDock(_ id: String) {
        guard ShellIA.aciViewIds.contains(id) else { return }
        dock = Self.toggled(dock, id)
        save()
    }

    /// Stores both groups. A tab left out is hidden; hidden tabs keep their places in `order` (web `groupPatch`).
    func setTabs(_ tabs: SidebarTabs) {
        let shown = tabs.all.filter(ShellIA.aciItemIds.contains)
        hidden = hidden.filter { !shown.contains($0) } + order.filter { !shown.contains($0) && !hidden.contains($0) }
        bottom = tabs.bottom
        var next = shown.makeIterator()
        order = order.map { shown.contains($0) ? (next.next() ?? $0) : $0 }
        save()
    }
    /// True when another view can still be made Big (Up to 2 big cards).
    var canAddBig: Bool { big.count < ShellIA.aciMaxBig }
    /// Big on/off. Refuses a third Big (the Edit sheet disables the toggle and says why).
    @discardableResult
    func toggleBig(_ id: String) -> Bool {
        if big.contains(id) {
            big = big.filter { $0 != id }
        } else {
            guard canAddBig else { return false }
            big = big + [id]
        }
        save()
        return true
    }
    /// Put `id` in Big slot `slot` (0 or 1), replacing what was there. If it sat in the other slot, the two swap.
    /// `mode` nil edits the shared list; a mode edits (and creates) its own override.
    func setBig(slot: Int, id: String, mode: ShellMode? = nil) {
        guard (0..<ShellIA.aciMaxBig).contains(slot) else { return }
        var arr = bigList(scope: mode)
        let old: String? = slot < arr.count ? arr[slot] : nil
        if let j = arr.firstIndex(of: id) {
            if j == slot { return }
            if let old { arr[j] = old; arr[slot] = id } else { arr.remove(at: j); arr.append(id) }
        } else if old != nil {
            arr[slot] = id
        } else {
            arr.append(id)
        }
        writeBig(Array(arr.prefix(ShellIA.aciMaxBig)), mode: mode)
    }
    /// Empty Big slot `slot`; a later slot moves up.
    func removeBig(_ slot: Int, mode: ShellMode? = nil) {
        var arr = bigList(scope: mode)
        guard arr.indices.contains(slot) else { return }
        arr.remove(at: slot)
        writeBig(arr, mode: mode)
    }
    private func writeBig(_ list: [String], mode: ShellMode?) {
        if let mode { bigOverrides[mode.rawValue] = list } else { big = list }
        save()
    }
    func toggleWidget(_ id: String) {
        guard Self.widgetIds.contains(id) else { return }
        widgets = Self.toggled(widgets, id)
        save()
    }

    func resetBig(for mode: ShellMode) { writeBig(ShellIA.aciDefaultBig, mode: mode) }

    /// ACI home's widgets and dock back to the shipped ones (Customize > ACI).
    func resetHome() {
        widgets = Self.defaultWidgets
        dock = ShellIA.aciDockDefaultPins
        save()
    }

    /// Reset the ACI drawer without erasing other modes' widget choices.
    func resetAciLayout() {
        order = ShellIA.aciItemIds
        hidden = ShellIA.aciDefaultHidden
        bottom = []
        dock = ShellIA.aciDockDefaultPins
        bigOverrides[ShellMode.aci.rawValue] = ShellIA.aciDefaultBig
        save()
    }

    /// Reset to O5: order, hidden, Big, layout and widgets.
    func reset() {
        order = ShellIA.aciItemIds
        hidden = ShellIA.aciDefaultHidden
        bottom = []
        big = ShellIA.aciDefaultBig
        bigOverrides = [:]
        layout = OverviewLayout(rawValue: ShellIA.aciDefaultLayout.rawValue) ?? .grid
        widgets = Self.defaultWidgets
        dock = ShellIA.aciDockDefaultPins
        save()
    }

    /// Set on the first save after the modes-shown migration, so a later hide sticks.
    private static let modesShownKey = "allternit:aci:modesShown1207"

    private func save() {
        defaults.set(true, forKey: Self.modesShownKey)
        var views = savedViews
        views["order"] = order
        views["hidden"] = hidden
        views["big"] = big
        views["bigByMode"] = bigOverrides
        views["bottom"] = bottom.isEmpty ? nil : bottom
        savedViews = views
        if let data = try? JSONSerialization.data(withJSONObject: views), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: ShellIA.Keys.aciViews)
        }
        defaults.set(layout.rawValue, forKey: ShellIA.Keys.aciLayout)
        if let data = try? JSONSerialization.data(withJSONObject: widgets), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: ShellIA.Keys.aciWidgets)
        }
        if let data = try? JSONSerialization.data(withJSONObject: dock), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: ShellIA.Keys.aciDock)
        }
    }

    // MARK: Helpers (rail-model.ts)

    /// The web stores JSON text; accept text or raw data.
    private static func json(_ value: Any?) -> Any? {
        let data: Data?
        if let text = value as? String { data = text.data(using: .utf8) } else { data = value as? Data }
        guard let data else { return nil }
        return try? JSONSerialization.jsonObject(with: data)
    }

    /// Known ids only, first occurrence kept.
    static func idList(_ raw: [Any]) -> [String] {
        var seen = Set<String>()
        return raw.compactMap { $0 as? String }.filter { ShellIA.aciItemIds.contains($0) && seen.insert($0).inserted }
    }

    /// Saved order first; ids the saved order lacks keep their O5 place after it.
    static func normalizeOrder(_ saved: [String]) -> [String] {
        let have = Set(saved)
        return saved + ShellIA.aciItemIds.filter { !have.contains($0) }
    }

    private static func toggled(_ list: [String], _ id: String) -> [String] {
        list.contains(id) ? list.filter { $0 != id } : list + [id]
    }
}

// MARK: - View meta

/// Label, SF Symbol and one-line blurb per ACI view (web ACI_VIEW_META; the
/// labels and symbols are the rail's, RailViewMeta).
enum ACIViewMeta {
    /// The mode a "mode.<mode>" item opens (Home, Bots, Code), nil for a view.
    static func mode(_ id: String) -> ShellMode? {
        guard id.hasPrefix("mode.") else { return nil }
        return ShellMode(rawValue: String(id.dropFirst(5)))
    }

    static func label(_ id: String) -> String { mode(id)?.label ?? RailViewMeta.label(id) }
    /// SF Symbol fallback for the list rows that cannot draw a mode glyph; ACIViewIcon draws the real glyph.
    static func symbol(_ id: String) -> String {
        switch mode(id) {
        case .home: return "house"
        case .bots: return "cpu"
        case .code: return "terminal"
        default: return RailViewMeta.symbol(id)
        }
    }

    static let blurbs: [String: String] = [
        "browser": "Search or enter a URL. Your agents browse here too.",
        "computers": "Every computer your agents can use, and the servers you run.",
        "projects": "Your projects and their chats.",
        "artifacts": "Everything your agents made.",
        "automation": "Scheduled and recurring tasks.",
        "catalog": "Skills, MCP apps and connectors.",
        "files": "Files on your computers, in one place.",
        "freeweights": "Train and test open models.",
        "extensions": "Extensions for the ACI browser.",
        "teach": "Show a task once and a bot repeats it.",
        "meetings": "Meetings your bots join.",
        "phones": "Your bots’ phones.",
        "mode.home": "Open Home.",
        "mode.bots": "Open the Bots rail.",
        "mode.code": "Open Code.",
    ]

    static func blurb(_ id: String) -> String { blurbs[id] ?? "" }
}

// MARK: - Live data (widgets, header status line, key lines)

/// The console widgets' data (web AciWidgets: useAciConsole, useNeedsYou,
/// useNextTask). Loaded when ACI home appears; the last answer stays for the
/// next visit. A load that has not answered in 8 s stops showing a skeleton.
@MainActor
final class ACIHomeLive: ObservableObject {
    static let shared = ACIHomeLive()

    enum Computers: Equatable {
        case loading
        case ready([ACIComputersClient.ConsoleComputer])
        case signedOut
        case unavailable(String)
    }

    struct NextTask: Equatable, Identifiable {
        let id: String
        let name: String
        let at: Date
    }

    enum Usage: Equatable {
        case loading
        case ready(UsageStore.WeekReport)
        case signedOut
        case unavailable(String)
    }

    enum Tasks: Equatable {
        case loading
        case ready([NextTask])
        case failed(signedOut: Bool)
    }

    @Published private(set) var computers: Computers = .loading
    @Published private(set) var tasks: Tasks = .loading
    @Published private(set) var usage: Usage = .loading
    /// True once the inbox answered or timed out (InboxStore holds the rows).
    @Published private(set) var inboxSettled = false

    private var loading = false

    func refresh() async {
        guard !loading else { return }
        loading = true
        defer { loading = false }
        let timeout = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(8))
            guard let self, !Task.isCancelled else { return }
            if self.computers == .loading { self.computers = .unavailable("Couldn’t reach your computers.") }
            if self.tasks == .loading { self.tasks = .failed(signedOut: false) }
            self.inboxSettled = true
        }
        async let c: Void = loadComputers()
        async let t: Void = loadTasks()
        async let i: Void = loadInbox()
        _ = await (c, t, i)
        timeout.cancel()
    }

    /// Usage widget data; called only while that widget is on.
    func refreshUsage() async {
        guard AuthManager.shared.isSignedIn else { usage = .signedOut; return }
        do {
            usage = .ready(try await UsageStore.shared.fetchWeekReport())
        } catch is CancellationError {
        } catch APIError.httpError(let status, _) where status == 401 {
            usage = .signedOut
        } catch {
            usage = .unavailable("Usage isn’t available right now.")
        }
    }

    private func loadComputers() async {
        guard AuthManager.shared.isSignedIn else { computers = .signedOut; return }
        do {
            computers = .ready(try await ACIComputersClient.shared.listConsole())
        } catch ACIComputersClient.Failure.signedOut {
            computers = .signedOut
        } catch ACIComputersClient.Failure.notAvailable {
            computers = .unavailable("Computers console isn’t on your account yet.")
        } catch is CancellationError {
        } catch {
            computers = .unavailable(FriendlyErrorMessage.from(error.localizedDescription))
        }
    }

    private func loadTasks() async {
        guard AuthManager.shared.isSignedIn else { tasks = .failed(signedOut: true); return }
        do {
            tasks = .ready(Self.nextTasks(try await AutomationClient.shared.listRoutines(recentRuns: 0)))
        } catch is CancellationError {
        } catch {
            tasks = .failed(signedOut: false)
        }
    }

    private func loadInbox() async {
        await InboxStore.shared.refresh()
        inboxSettled = true
    }

    // MARK: Derived

    /// Same rule as the web console: running, online and ready count as online
    /// (ConsoleComputer.isOnline is the console's own wider rule).
    nonisolated static func isOnline(_ c: ACIComputersClient.ConsoleComputer) -> Bool {
        ["running", "online", "ready"].contains(c.status.lowercased())
    }

    var onlineCount: Int? {
        if case .ready(let rows) = computers { return rows.filter(Self.isOnline).count }
        return nil
    }

    var totalCount: Int? {
        if case .ready(let rows) = computers { return rows.count }
        return nil
    }

    /// "2 of 3 computers online" and its loading / error words (aciStatusLine).
    var computersPhrase: String {
        switch computers {
        case .loading: return "Checking your computers…"
        case .signedOut: return "Sign in to see your computers"
        case .unavailable: return "Computers unavailable"
        case .ready(let rows):
            if rows.isEmpty { return "No computers yet" }
            let online = rows.filter(Self.isOnline).count
            return "\(online) of \(rows.count) computer\(rows.count == 1 ? "" : "s") online"
        }
    }

    /// The active routines that run next, soonest first (web pickNextTasks).
    nonisolated static func nextTasks(_ routines: [AutomationRoutine], limit: Int = 3, now: Date = Date()) -> [NextTask] {
        routines.compactMap { r -> NextTask? in
            guard r.status == "active", let raw = r.nextRunAt, let at = parseDate(raw),
                  at >= now.addingTimeInterval(-60) else { return nil }
            return NextTask(id: r.id, name: r.name, at: at)
        }
        .sorted { $0.at < $1.at }
        .prefix(limit)
        .map { $0 }
    }

    nonisolated static func parseDate(_ raw: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: raw) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: raw)
    }

    /// "9:00 AM" today, "Tue 9:00 AM" this week, "Dec 12" later (web formatRunTime).
    nonisolated static func formatRunTime(_ at: Date, now: Date = Date()) -> String {
        let cal = Calendar.current
        let time = at.formatted(date: .omitted, time: .shortened)
        if cal.isDate(at, inSameDayAs: now) { return time }
        if at.timeIntervalSince(now) < 6 * 86_400 { return "\(at.formatted(.dateTime.weekday(.abbreviated))) \(time)" }
        return at.formatted(.dateTime.month(.abbreviated).day())
    }
}

// MARK: - View icon

/// A view's icon: the custom mode glyph for the Home, Bots and Code items, the SF Symbol for the rest.
struct ACIViewIcon: View {
    let id: String
    var size: CGFloat = 15

    var body: some View {
        if let mode = ACIViewMeta.mode(id) {
            ModeGlyphView(kind: mode.glyph, size: size + 3)
        } else {
            Image(systemName: ACIViewMeta.symbol(id)).font(.system(size: size))
        }
    }
}
