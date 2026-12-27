import XCTest
@testable import Allternit

/// Shell IA I3: the drawer's sections and Recents count read and write the
/// same keys and JSON shape as allternit-ai src/shell/rail/rail-model.ts.
@MainActor
final class RailSectionsStoreTests: XCTestCase {
    private var suite = ""
    private var defaults: UserDefaults!

    override func setUp() {
        super.setUp()
        suite = "RailSectionsStoreTests-\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        defaults.removePersistentDomain(forName: suite)
        defaults = nil
        super.tearDown()
    }

    /// The web's localStorage value (a JSON string, recents count "5") reads
    /// here; bad entries are dropped and a missing `open` means open.
    func testReadsWebShapeAndDropsBadEntries() {
        defaults.set(#"""
        [{"id":"sec-a","name":"Work","items":[{"kind":"view","id":"projects"},{"kind":"session","id":"s1"},{"kind":"bogus","id":"x"},{"id":"no-kind"}],"open":false},
         {"id":"sec-b","name":"Later","items":[]},
         {"name":"no id"},
         7]
        """#, forKey: ShellIA.Keys.sections)
        defaults.set("5", forKey: ShellIA.Keys.recentsCount)

        let store = RailSectionsStore(defaults: defaults)

        XCTAssertEqual(store.sections.map(\.id), ["sec-a", "sec-b"])
        XCTAssertEqual(store.sections[0].items, [.view("projects"), .session("s1")])
        XCTAssertFalse(store.sections[0].open)
        XCTAssertTrue(store.sections[1].open)
        XCTAssertEqual(store.recentsCount, 5)
    }

    /// What this app writes is the web's shape, so the web reads it back.
    func testWritesWebShape() throws {
        let store = RailSectionsStore(defaults: defaults)
        store.addSection(name: "  Work ", id: "sec-1")
        store.addItem(.view("browser"), to: "sec-1")

        let raw = try XCTUnwrap(defaults.string(forKey: ShellIA.Keys.sections))
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [[String: Any]])
        XCTAssertEqual(json.count, 1)
        XCTAssertEqual(json[0]["id"] as? String, "sec-1")
        XCTAssertEqual(json[0]["name"] as? String, "Work")
        XCTAssertEqual(json[0]["open"] as? Bool, true)
        let items = try XCTUnwrap(json[0]["items"] as? [[String: String]])
        XCTAssertEqual(items, [["kind": "view", "id": "browser"]])

        // A second store on the same defaults sees the same sections.
        XCTAssertEqual(RailSectionsStore(defaults: defaults).sections, store.sections)
    }

    func testRecentsCountOnlyTakesThreeFiveTen() {
        defaults.set("7", forKey: ShellIA.Keys.recentsCount)
        let store = RailSectionsStore(defaults: defaults)
        XCTAssertEqual(store.recentsCount, 10)

        store.setRecentsCount(4)
        XCTAssertEqual(store.recentsCount, 10)
        store.setRecentsCount(3)
        XCTAssertEqual(store.recentsCount, 3)
        XCTAssertEqual(RailSectionsStore(defaults: defaults).recentsCount, 3)
    }

    func testRenameBlankKeepsNameAndNewSectionDefaultsName() {
        let store = RailSectionsStore(defaults: defaults)
        let id = store.addSection(name: "   ")
        XCTAssertEqual(store.sections.first?.name, "New section")
        XCTAssertTrue(id.hasPrefix("sec-"))

        store.renameSection(id, to: "  ")
        XCTAssertEqual(store.sections.first?.name, "New section")
        store.renameSection(id, to: " Reading ")
        XCTAssertEqual(store.sections.first?.name, "Reading")
    }

    /// The picker's tap adds once, a second tap takes it out; adding unfolds.
    func testToggleItemAddsOnceAndUnfolds() {
        let store = RailSectionsStore(defaults: defaults)
        store.addSection(name: "Work", id: "w")
        store.toggleSection("w")
        XCTAssertFalse(store.sections[0].open)

        XCTAssertTrue(store.toggleItem(.session("s1"), in: "w"))
        store.addItem(.session("s1"), to: "w")
        XCTAssertEqual(store.sections[0].items, [.session("s1")])
        XCTAssertTrue(store.sections[0].open)

        XCTAssertFalse(store.toggleItem(.session("s1"), in: "w"))
        XCTAssertEqual(store.sections[0].items, [])
    }

    /// Move up / Move down for sections and items; out-of-range moves do nothing.
    func testMovesSectionsAndItems() {
        let store = RailSectionsStore(defaults: defaults)
        store.addSection(name: "A", id: "a")
        store.addSection(name: "B", id: "b")
        store.addSection(name: "C", id: "c")
        store.moveSection(from: 2, to: 1)
        XCTAssertEqual(store.sections.map(\.id), ["a", "c", "b"])
        store.moveSection(from: 0, to: -1)
        store.moveSection(from: 2, to: 3)
        XCTAssertEqual(store.sections.map(\.id), ["a", "c", "b"])

        for v in ["browser", "projects", "teach"] { store.addItem(.view(v), to: "a") }
        store.moveItem(in: "a", from: 0, to: 1)
        XCTAssertEqual(store.sections[0].items, [.view("projects"), .view("browser"), .view("teach")])

        // List drag: move "teach" (offset 2) to the top.
        store.moveItems(in: "a", fromOffsets: IndexSet(integer: 2), toOffset: 0)
        XCTAssertEqual(store.sections[0].items, [.view("teach"), .view("projects"), .view("browser")])
        // And "teach" back to the end (toOffset counts the old list).
        store.moveItems(in: "a", fromOffsets: IndexSet(integer: 0), toOffset: 3)
        XCTAssertEqual(store.sections[0].items, [.view("projects"), .view("browser"), .view("teach")])
    }

    /// A deleted chat leaves every section; delete removes the section.
    func testRemoveSessionAndSection() {
        let store = RailSectionsStore(defaults: defaults)
        store.addSection(name: "A", id: "a")
        store.addSection(name: "B", id: "b")
        store.addItem(.session("s1"), to: "a")
        store.addItem(.session("s1"), to: "b")
        store.addItem(.view("files"), to: "b")

        store.removeSession("s1")
        XCTAssertEqual(store.sections.map(\.items), [[], [.view("files")]])

        store.removeSection("a")
        XCTAssertEqual(RailSectionsStore(defaults: defaults).sections.map(\.id), ["b"])
    }

    // MARK: Tabs at the bottom, hidden modes (Customize > Sidebar)

    private func json(_ key: String) throws -> [String: Any] {
        let text = try XCTUnwrap(defaults.string(forKey: key))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any])
    }

    /// A layout saved before `bottom` reads the same, and a save keeps fields this build does not know.
    func testOldLayoutDecodesAndUnknownFieldsSurvive() throws {
        let key = "allternit:rail:mode-layouts"
        defaults.set(#"{"chat":{"views":["files","projects"],"recentsCount":5,"drawerWidgets":["code",null]}}"#, forKey: key)
        let store = RailViewsStore(defaults: defaults)
        var tabs = store.tabs(for: .home)
        XCTAssertEqual(tabs.top, ["files", "projects"])
        XCTAssertEqual(tabs.bottom, [])
        XCTAssertEqual(store.recentsCount(for: .home), 5)

        tabs.flip("files")
        store.setTabs(tabs, in: .home)
        let chat = try XCTUnwrap(json(key)["chat"] as? [String: Any])
        XCTAssertEqual(chat["views"] as? [String], ["projects", "files"])
        XCTAssertEqual(chat["bottom"] as? [String], ["files"])
        XCTAssertNotNil(chat["drawerWidgets"])
        XCTAssertEqual(RailViewsStore(defaults: defaults).tabs(for: .home), tabs)
    }

    /// ACI: hidden tabs stay hidden, a dragged tab changes group, and the dock follows top then bottom.
    func testAciBottomTabsOrderTheDock() {
        defaults.set(true, forKey: "allternit:aci:modesShown1207")
        defaults.set(#"{"order":["browser","computers","projects"],"hidden":["computers"],"big":[]}"#, forKey: ShellIA.Keys.aciViews)
        let store = ACIHomeStore(defaults: defaults)
        var tabs = store.tabs
        XCTAssertEqual(Array(tabs.top.prefix(2)), ["browser", "projects"])
        tabs.move(fromOffsets: IndexSet(integer: 0), toOffset: tabs.rows.count)
        store.setTabs(tabs)
        XCTAssertEqual(store.tabs.bottom, ["browser"])
        XCTAssertEqual(store.dockPins.last, "browser")
        XCTAssertTrue(store.isHidden("computers"))
        XCTAssertEqual(ACIHomeStore(defaults: defaults).tabs, store.tabs)
    }

    /// `hidden` counts only once the hide control wrote it, and the last shown mode stays.
    func testHiddenModesNeedHideSet() throws {
        defaults.set(#"{"order":["code","chat"],"hidden":["bot"],"later":1}"#, forKey: ModesPrefs.key)
        let old = ModesPrefs(defaults: defaults)
        XCTAssertEqual(old.hidden, [])
        XCTAssertEqual(old.order, [.code, .home, .bots, .aci])

        for mode in ModesPrefs.all { old.toggleHidden(mode) }
        XCTAssertEqual(old.shown, [.aci])
        XCTAssertFalse(old.canHide(.aci))
        let saved = try json(ModesPrefs.key)
        XCTAssertEqual(saved["hideSet"] as? Bool, true)
        XCTAssertEqual(saved["hidden"] as? [String], ["chat", "code", "bot"])
        XCTAssertEqual(saved["later"] as? Int, 1)
        XCTAssertEqual(ModesPrefs(defaults: defaults).hidden, [.home, .code, .bots])
    }
}
