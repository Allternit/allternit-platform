import SwiftUI

/// One Edit sheet (Eoj 12-07; web `EditSheet` in allternit-ai). The tab an entry point opens on.
enum EditTab: String, CaseIterable, Identifiable {
    case rail, widgets, dock, modes, recents
    var id: String { rawValue }
    var title: String {
        switch self {
        case .rail: return "Rail"
        case .widgets: return "Widgets"
        case .dock: return "Dock"
        case .modes: return "Modes"
        case .recents: return "Recents"
        }
    }
}

/// Views added straight to the drawer as plain rows (not into a section). Same key and JSON as web
/// `SHELL_KEYS.railViews` (`allternit:rail:views`), device-local.
@MainActor
final class RailViewsStore: ObservableObject {
    static let shared = RailViewsStore()
    static let key = "allternit:rail:views"
    @Published private(set) var views: [String]
    @Published private var layouts: [String: [String: Any]]
    private let defaults: UserDefaults
    private static let layoutsKey = "allternit:rail:mode-layouts"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let raw = defaults.string(forKey: Self.key).flatMap { $0.data(using: .utf8) }
        let list = raw.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String] } ?? []
        views = Self.validViews(list)
        let profiles = defaults.string(forKey: Self.layoutsKey).flatMap { $0.data(using: .utf8) }
        layouts = profiles.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: [String: Any]] } ?? [:]
    }

    private static func validViews(_ ids: [String]) -> [String] {
        var seen = Set<String>()
        return ids.filter { ShellIA.aciViewIds.contains($0) && seen.insert($0).inserted }
    }
    private static func scope(_ mode: ShellMode) -> String {
        switch mode { case .home: return "chat"; case .code: return "code"; case .bots: return "bot"; case .aci: return "browser" }
    }
    func views(for mode: ShellMode) -> [String] {
        if let list = layouts[Self.scope(mode)]?["views"] as? [String] { return Self.validViews(list) }
        return mode == .bots ? [] : views
    }
    func toggle(_ id: String, in mode: ShellMode) {
        guard ShellIA.aciViewIds.contains(id) else { return }
        let now = views(for: mode)
        set("views", now.contains(id) ? now.filter { $0 != id } : now + [id], in: mode)
    }
    func move(fromOffsets source: IndexSet, toOffset destination: Int, in mode: ShellMode) {
        var ids = views(for: mode)
        ids.move(fromOffsets: source, toOffset: destination)
        set("views", ids, in: mode)
    }
    func recentsCount(for mode: ShellMode) -> Int {
        let value = layouts[Self.scope(mode)]?["recentsCount"] as? Int
            ?? (defaults.object(forKey: RailRecentsPrefs.countKey) as? Int) ?? RailRecentsPrefs.defaultCount
        return RailRecentsPrefs.options.contains(value) ? value : RailRecentsPrefs.defaultCount
    }
    func recentsMore(for mode: ShellMode) -> Bool {
        layouts[Self.scope(mode)]?["recentsMore"] as? Bool ?? (defaults.object(forKey: RailRecentsPrefs.moreKey) as? Bool) ?? true
    }
    func recentsSeeAll(for mode: ShellMode) -> Bool {
        layouts[Self.scope(mode)]?["recentsSeeAll"] as? Bool ?? (defaults.object(forKey: RailRecentsPrefs.seeAllKey) as? Bool) ?? true
    }
    func set(_ field: String, _ value: Any, in mode: ShellMode) {
        var layout = layouts[Self.scope(mode)] ?? [:]
        layout[field] = value
        layouts[Self.scope(mode)] = layout
        saveLayouts()
    }
    func reset(_ mode: ShellMode) {
        var layout = layouts[Self.scope(mode)] ?? [:]
        layout["views"] = [String]()
        layout["recentsCount"] = RailRecentsPrefs.defaultCount
        layout["recentsMore"] = true
        layout["recentsSeeAll"] = true
        layouts[Self.scope(mode)] = layout
        saveLayouts()
    }
    private func saveLayouts() {
        if let data = try? JSONSerialization.data(withJSONObject: layouts), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: Self.layoutsKey)
        }
    }
    func contains(_ id: String) -> Bool { views.contains(id) }
    func toggle(_ id: String) {
        if let i = views.firstIndex(of: id) { views.remove(at: i) } else { views.append(id) }
        save()
    }
    func move(fromOffsets source: IndexSet, toOffset destination: Int) {
        views.move(fromOffsets: source, toOffset: destination)
        save()
    }
    private func save() {
        if let data = try? JSONSerialization.data(withJSONObject: views), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: Self.key)
        }
    }
}

/// The mode switcher: order, hidden modes, and where it shows. Same key and JSON as web
/// `SHELL_KEYS.modes` (`allternit:rail:modes`, ids `chat` / `code` / `bot` / `browser`). Default: rail on, composer off.
/// One place always stays on and the last mode cannot be hidden.
@MainActor
final class ModesPrefs: ObservableObject {
    static let shared = ModesPrefs()
    static let key = "allternit:rail:modes"
    static let all: [ShellMode] = [.home, .code, .bots, .aci]

    @Published private(set) var order: [ShellMode]
    @Published private(set) var hidden: [ShellMode]
    /// The orb in the drawer header (the rail).
    @Published private(set) var inRail: Bool
    /// The orb on the composer line and ACI home's bottom bar.
    @Published private(set) var inComposer: Bool
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let raw = defaults.string(forKey: Self.key).flatMap { $0.data(using: .utf8) }
        let obj = raw.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        func modes(_ v: Any?) -> [ShellMode] {
            var seen = Set<ShellMode>()
            return ((v as? [String]) ?? []).compactMap(Self.mode(web:)).filter { seen.insert($0).inserted }
        }
        let saved = modes(obj["order"])
        order = saved + Self.all.filter { !saved.contains($0) }
        hidden = [] // All four modes stay reachable; the editor changes placement only.
        let rail = (obj["inRail"] as? Bool) ?? true
        let composer = (obj["inComposer"] as? Bool) ?? false
        inRail = rail || !composer
        inComposer = composer
    }

    var shown: [ShellMode] { order.filter { !hidden.contains($0) } }
    func shows(inRail rail: Bool) -> Bool { rail ? inRail : inComposer }

    func move(fromOffsets source: IndexSet, toOffset destination: Int) {
        order.move(fromOffsets: source, toOffset: destination)
        save()
    }
    func toggleHidden(_ m: ShellMode) {
        if let i = hidden.firstIndex(of: m) { hidden.remove(at: i) } else if shown.count > 1 { hidden.append(m) }
        save()
    }
    func setInRail(_ on: Bool) { guard on || inComposer else { return }; inRail = on; save() }
    func setInComposer(_ on: Bool) { guard on || inRail else { return }; inComposer = on; save() }
    func reset() { order = Self.all; hidden = []; inRail = true; inComposer = false; save() }

    private static func mode(web id: String) -> ShellMode? { ["chat": ShellMode.home, "code": .code, "bot": .bots, "browser": .aci][id] }
    private static func web(_ m: ShellMode) -> String { m == .home ? "chat" : m == .bots ? "bot" : m == .aci ? "browser" : m.rawValue }
    private func save() {
        let obj: [String: Any] = ["order": order.map(Self.web), "hidden": hidden.map(Self.web), "inRail": inRail, "inComposer": inComposer]
        if let data = try? JSONSerialization.data(withJSONObject: obj), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: Self.key)
        }
    }
}
