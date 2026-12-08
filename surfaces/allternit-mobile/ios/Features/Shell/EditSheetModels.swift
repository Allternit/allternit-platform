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
    @Published private(set) var icons: [String]
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let iconData = defaults.string(forKey: "allternit:rail:icons").flatMap { $0.data(using: .utf8) }
        let savedIcons = iconData.flatMap { try? JSONDecoder().decode([String].self, from: $0) } ?? []
        var iconSeen = Set<String>()
        icons = savedIcons.filter { ShellIA.aciViewIds.contains($0) && iconSeen.insert($0).inserted }
        let raw = defaults.string(forKey: Self.key).flatMap { $0.data(using: .utf8) }
        let list = raw.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String] } ?? []
        var seen = Set<String>()
        views = list.filter { ShellIA.aciViewIds.contains($0) && seen.insert($0).inserted }
    }

    func toggleIcon(_ id: String) {
        guard ShellIA.aciViewIds.contains(id) else { return }
        if icons.contains(id) { icons.removeAll { $0 == id } } else { icons.append(id) }
        if let data = try? JSONEncoder().encode(icons), let text = String(data: data, encoding: .utf8) {
            defaults.set(text, forKey: "allternit:rail:icons")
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
        let h = modes(obj["hidden"])
        hidden = h.count >= Self.all.count ? [] : h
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
