import Foundation

// Shell IA 2026-12-04 (I3): the user's own rail sections and the Recents
// count, for the Home and Code drawers (one list for both; ships with none).
// Same keys and JSON shape as allternit-ai src/shell/rail/rail-model.ts, so a
// key means the same thing on every surface. Device-local (UserDefaults),
// like the web's localStorage.
//
//   allternit:rail:sections      [{ "id", "name", "items": [{ "kind": "view"|"session", "id" }], "open" }]
//   allternit:rail:recents-count 3 | 5 | 10 (default 10)

/// One entry of a section: an ACI view (contract id) or a chat (session id).
struct RailSectionItem: Codable, Hashable, Sendable {
    enum Kind: String, Codable, Sendable { case view, session }
    let kind: Kind
    let id: String

    static func view(_ id: String) -> RailSectionItem { RailSectionItem(kind: .view, id: id) }
    static func session(_ id: String) -> RailSectionItem { RailSectionItem(kind: .session, id: id) }
}

struct RailSection: Codable, Identifiable, Equatable, Sendable {
    let id: String
    var name: String
    var items: [RailSectionItem]
    var open: Bool
}

/// Label and SF Symbol per ACI view (the web's RAIL_VIEW_META labels).
enum RailViewMeta {
    static let labels: [String: String] = [
        "browser": "Browser",
        "computers": "Computers",
        "projects": "Projects",
        "artifacts": "Artifacts",
        "automation": "Automation Tasks",
        "catalog": "Catalog",
        "files": "Files",
        "freeweights": "Freeweights Studio",
        "extensions": "ACI Extensions",
        "teach": "Teach",
        "meetings": "Meetings",
        "phones": "Phones",
    ]

    static let symbols: [String: String] = [
        "browser": "globe",
        "computers": "desktopcomputer",
        "projects": "folder",
        "artifacts": "square.on.circle",
        "automation": "timer",
        "catalog": "slider.horizontal.3",
        "files": "doc.on.doc",
        "freeweights": "dumbbell",
        "extensions": "puzzlepiece.extension",
        "teach": "record.circle",
        "meetings": "video",
        "phones": "iphone",
    ]

    static func isView(_ id: String) -> Bool { ShellIA.aciViewIds.contains(id) }
    static func label(_ id: String) -> String { labels[id] ?? id }
    static func symbol(_ id: String) -> String { symbols[id] ?? "square.grid.2x2" }
}

@MainActor
final class RailSectionsStore: ObservableObject {
    static let shared = RailSectionsStore()

    @Published private(set) var sections: [RailSection]
    @Published private(set) var recentsCount: Int

    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        sections = Self.decodeSections(defaults.object(forKey: ShellIA.Keys.sections))
        recentsCount = Self.decodeRecentsCount(defaults.object(forKey: ShellIA.Keys.recentsCount))
    }

    /// Reads the keys again (another screen or a test wrote them).
    func reload() {
        sections = Self.decodeSections(defaults.object(forKey: ShellIA.Keys.sections))
        recentsCount = Self.decodeRecentsCount(defaults.object(forKey: ShellIA.Keys.recentsCount))
    }

    // MARK: Sections

    /// Adds a section at the end and returns its id. A blank name becomes "New section".
    @discardableResult
    func addSection(name: String = "New section", id: String? = nil) -> String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let newId = id ?? Self.newId()
        sections.append(RailSection(id: newId, name: trimmed.isEmpty ? "New section" : trimmed, items: [], open: true))
        saveSections()
        return newId
    }

    func removeSection(_ id: String) {
        sections.removeAll { $0.id == id }
        saveSections()
    }

    /// A blank name keeps the old one.
    func renameSection(_ id: String, to name: String) {
        let next = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !next.isEmpty, let i = index(of: id), sections[i].name != next else { return }
        sections[i].name = next
        saveSections()
    }

    /// Fold or unfold.
    func toggleSection(_ id: String) {
        guard let i = index(of: id) else { return }
        sections[i].open.toggle()
        saveSections()
    }

    /// Moves a section from one index to another; out-of-range moves do nothing.
    func moveSection(from: Int, to: Int) {
        guard from != to, sections.indices.contains(from), sections.indices.contains(to) else { return }
        let section = sections.remove(at: from)
        sections.insert(section, at: to)
        saveSections()
    }

    // MARK: Items

    /// Adds an item (once) and unfolds the section.
    func addItem(_ item: RailSectionItem, to sectionId: String) {
        guard let i = index(of: sectionId), !sections[i].items.contains(item) else { return }
        sections[i].items.append(item)
        sections[i].open = true
        saveSections()
    }

    func removeItem(_ item: RailSectionItem, from sectionId: String) {
        guard let i = index(of: sectionId), sections[i].items.contains(item) else { return }
        sections[i].items.removeAll { $0 == item }
        saveSections()
    }

    /// The picker's tap: adds the item, or takes it out when it is already
    /// there. Returns whether the item is in the section afterwards.
    @discardableResult
    func toggleItem(_ item: RailSectionItem, in sectionId: String) -> Bool {
        guard let section = sections.first(where: { $0.id == sectionId }) else { return false }
        if section.items.contains(item) {
            removeItem(item, from: sectionId)
            return false
        }
        addItem(item, to: sectionId)
        return true
    }

    /// Moves an item inside one section; out-of-range moves do nothing.
    func moveItem(in sectionId: String, from: Int, to: Int) {
        guard let i = index(of: sectionId), from != to,
              sections[i].items.indices.contains(from), sections[i].items.indices.contains(to) else { return }
        let item = sections[i].items.remove(at: from)
        sections[i].items.insert(item, at: to)
        saveSections()
    }

    /// List `.onMove` offsets inside one section.
    func moveItems(in sectionId: String, fromOffsets: IndexSet, toOffset: Int) {
        guard let i = index(of: sectionId) else { return }
        // Same result as SwiftUI's move(fromOffsets:toOffset:), without importing SwiftUI here.
        let items = sections[i].items
        let moving = fromOffsets.filter { items.indices.contains($0) }.map { items[$0] }
        guard !moving.isEmpty else { return }
        var rest = items.enumerated().filter { !fromOffsets.contains($0.offset) }.map(\.element)
        let insertAt = min(rest.count, toOffset - fromOffsets.filter { $0 < toOffset }.count)
        rest.insert(contentsOf: moving, at: max(0, insertAt))
        guard rest != items else { return }
        sections[i].items = rest
        saveSections()
    }

    /// Drops a deleted chat from every section.
    func removeSession(_ sessionId: String) {
        let item = RailSectionItem.session(sessionId)
        guard sections.contains(where: { $0.items.contains(item) }) else { return }
        for i in sections.indices { sections[i].items.removeAll { $0 == item } }
        saveSections()
    }

    // MARK: Recents count

    /// 3, 5 or 10; any other value is ignored.
    func setRecentsCount(_ n: Int) {
        guard ShellIA.recentsOptions.contains(n), n != recentsCount else { return }
        recentsCount = n
        defaults.set(n, forKey: ShellIA.Keys.recentsCount)
    }

    // MARK: Storage

    private func index(of id: String) -> Int? { sections.firstIndex { $0.id == id } }

    /// Written as a JSON string, the same value the web keeps in localStorage.
    private func saveSections() {
        guard let data = try? JSONEncoder().encode(sections), let json = String(data: data, encoding: .utf8) else { return }
        defaults.set(json, forKey: ShellIA.Keys.sections)
    }

    /// `sec-<base36 ms>`, the web's id form.
    static func newId(now: Date = Date()) -> String {
        "sec-" + String(Int64(now.timeIntervalSince1970 * 1000), radix: 36)
    }

    /// Tolerant read (the web's cleanSections): a JSON string or data; entries
    /// without a string id and name are dropped, items keep only view/session
    /// kinds with a string id, and `open` is true unless it is false.
    static func decodeSections(_ raw: Any?) -> [RailSection] {
        let data: Data?
        switch raw {
        case let s as String: data = s.data(using: .utf8)
        case let d as Data: data = d
        default: data = nil
        }
        guard let data, let list = (try? JSONSerialization.jsonObject(with: data)) as? [Any] else { return [] }
        return list.compactMap { entry -> RailSection? in
            guard let o = entry as? [String: Any], let id = o["id"] as? String, let name = o["name"] as? String else { return nil }
            let items = (o["items"] as? [Any] ?? []).compactMap { raw -> RailSectionItem? in
                guard let i = raw as? [String: Any], let kindRaw = i["kind"] as? String,
                      let kind = RailSectionItem.Kind(rawValue: kindRaw), let itemId = i["id"] as? String else { return nil }
                return RailSectionItem(kind: kind, id: itemId)
            }
            return RailSection(id: id, name: name, items: items, open: (o["open"] as? Bool) != false)
        }
    }

    /// The web writes the count as a string ("10"); this app writes a number. Both read.
    static func decodeRecentsCount(_ raw: Any?) -> Int {
        let n: Int?
        switch raw {
        case let i as Int: n = i
        case let s as String: n = Int(s.trimmingCharacters(in: .whitespacesAndNewlines))
        case let num as NSNumber: n = num.intValue
        default: n = nil
        }
        guard let n, ShellIA.recentsOptions.contains(n) else { return ShellIA.recentsDefault }
        return n
    }
}
