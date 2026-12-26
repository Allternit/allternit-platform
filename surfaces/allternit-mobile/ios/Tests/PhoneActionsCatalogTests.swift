import XCTest
@testable import Allternit

/// The app must ship what Settings offers. What is inside each shortcut is
/// checked by tools/check-shortcuts.py.
@MainActor
final class PhoneActionsCatalogTests: XCTestCase {
    func testEveryCatalogShortcutHasASignedFileInTheApp() throws {
        let catalog = PhoneActionsCatalog.shared
        XCTAssertFalse(catalog.apps.isEmpty, "the bundled catalog did not load")
        for name in catalog.shortcutNames {
            let file = try XCTUnwrap(MessagesShortcutSetupView.shortcutFile(name), "\(name) is not in the app")
            // AEA1 is Apple's signed container; an unsigned file cannot be added on an iPhone.
            XCTAssertEqual(try Data(contentsOf: file).prefix(4), Data("AEA1".utf8), "\(name) is not signed")
        }
    }
}
