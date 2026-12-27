import SwiftUI

/// Views added straight to the drawer as plain rows (not into a section). Same key and JSON as web
/// `SHELL_KEYS.railViews` (`allternit:rail:views`), device-local.
///
/// Each mode's own layout is a web `ModeLayout` in `allternit:rail:mode-layouts`. `views` holds every tab,
/// top ones first; `bottom` says which of them sit at the bottom. Fields this build does not know stay as saved.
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
    /// A mode's tabs in their two groups (Home, Code and Bots; ACI's are ACIHomeStore.tabs).
    func tabs(for mode: ShellMode) -> SidebarTabs {
        SidebarTabs(views(for: mode), bottom: layouts[Self.scope(mode)]?["bottom"] as? [String] ?? [])
    }
    func setTabs(_ tabs: SidebarTabs, in mode: ShellMode) {
        var layout = layouts[Self.scope(mode)] ?? [:]
        layout["views"] = Self.validViews(tabs.all)
        layout["bottom"] = tabs.bottom.isEmpty ? nil : tabs.bottom
        layouts[Self.scope(mode)] = layout
        saveLayouts()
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
        layout["bottom"] = nil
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

/// The tabs of one drawer: a top group and a bottom one (web `splitTabs`, `moveTab`, `addTab`, `removeTab`).
struct SidebarTabs: Equatable {
    var top: [String]
    var bottom: [String]

    /// `bottom` ids that are not visible tabs are ignored.
    init(_ visible: [String], bottom saved: [String]) {
        top = visible.filter { !saved.contains($0) }
        bottom = visible.filter(saved.contains)
    }

    /// Every tab in order, top ones first. The ACI dock and ACI home follow it.
    var all: [String] { top + bottom }

    /// A new tab goes to the end of the top group.
    mutating func add(_ id: String) { if !all.contains(id) { top.append(id) } }
    mutating func remove(_ id: String) {
        top.removeAll { $0 == id }
        bottom.removeAll { $0 == id }
    }
    /// To the end of the other group.
    mutating func flip(_ id: String) {
        guard all.contains(id) else { return }
        let low = bottom.contains(id)
        remove(id)
        if low { top.append(id) } else { bottom.append(id) }
    }

    /// The row between the two groups in the editor's one list.
    static let split = "|"
    var rows: [String] { top + [Self.split] + bottom }
    /// A drag in that list; dropped past the split, a tab changes group.
    mutating func move(fromOffsets source: IndexSet, toOffset destination: Int) {
        var list = rows
        list.move(fromOffsets: source, toOffset: destination)
        guard let at = list.firstIndex(of: Self.split) else { return }
        top = Array(list[..<at])
        bottom = Array(list[(at + 1)...])
    }
}

/// The mode switcher: order, hidden modes, and where it shows. Same key and JSON as web
/// `SHELL_KEYS.modes` (`allternit:rail:modes`, ids `chat` / `code` / `bot` / `browser`). Default: rail on, composer off.
/// One place always stays on and the last mode cannot be hidden. `hidden` counts only with `hideSet: true`, which
/// the hide control writes; a list saved before that control is ignored. Unknown fields stay as saved.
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
    private var hideSet: Bool
    /// As read, so a save keeps what this build does not know.
    private var saved: [String: Any]
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let raw = defaults.string(forKey: Self.key).flatMap { $0.data(using: .utf8) }
        let obj = raw.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        func modes(_ v: Any?) -> [ShellMode] {
            var seen = Set<ShellMode>()
            return ((v as? [String]) ?? []).compactMap(Self.mode(web:)).filter { seen.insert($0).inserted }
        }
        saved = obj
        let kept = modes(obj["order"])
        order = kept + Self.all.filter { !kept.contains($0) }
        hideSet = (obj["hideSet"] as? Bool) == true
        let off = hideSet ? modes(obj["hidden"]) : []
        hidden = off.count < Self.all.count ? off : []
        let rail = (obj["inRail"] as? Bool) ?? true
        let composer = (obj["inComposer"] as? Bool) ?? false
        inRail = rail || !composer
        inComposer = composer
    }

    var shown: [ShellMode] { order.filter { !hidden.contains($0) } }
    func shows(inRail rail: Bool) -> Bool { rail ? inRail : inComposer }

    /// True when `m` can be hidden: the last shown mode cannot.
    func canHide(_ m: ShellMode) -> Bool { shown != [m] }
    func toggleHidden(_ m: ShellMode) {
        if let i = hidden.firstIndex(of: m) {
            hidden.remove(at: i)
        } else {
            guard shown.count > 1 else { return }
            hidden.append(m)
        }
        hideSet = true
        save()
    }
    /// To the place of `other` in the switcher.
    func move(_ m: ShellMode, to other: ShellMode) {
        guard m != other, let from = order.firstIndex(of: m), let to = order.firstIndex(of: other) else { return }
        order.remove(at: from)
        order.insert(m, at: to)
        save()
    }
    func setInRail(_ on: Bool) { guard on || inComposer else { return }; inRail = on; save() }
    func setInComposer(_ on: Bool) { guard on || inRail else { return }; inComposer = on; save() }
    func reset() { order = Self.all; hidden = []; inRail = true; inComposer = false; save() }

    private static func mode(web id: String) -> ShellMode? { ["chat": ShellMode.home, "code": .code, "bot": .bots, "browser": .aci][id] }
    private static func web(_ m: ShellMode) -> String { m == .home ? "chat" : m == .bots ? "bot" : m == .aci ? "browser" : m.rawValue }
    private func save() {
        var obj = saved
        obj["order"] = order.map(Self.web)
        obj["hidden"] = hidden.map(Self.web)
        obj["inRail"] = inRail
        obj["inComposer"] = inComposer
        if hideSet { obj["hideSet"] = true }
        saved = obj
        if let data = try? JSONSerialization.data(withJSONObject: obj), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: Self.key)
        }
    }
}
