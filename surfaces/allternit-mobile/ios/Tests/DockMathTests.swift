import XCTest
@testable import Allternit

/// Bottom room for docking titles: a page that overflows by less than the dock
/// distance must still scroll far enough to finish the dock (TestFlight
/// feedback 2026-11-27, ACI Computers: "COMPUTER" docked, "S" stuck mid-flight).
final class DockMathTests: XCTestCase {
    private let dock = PolishTokens.dock

    func testShortOverflowGetsRoomUpToTheDockDistance() {
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: 100), dock - 100)
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: 2), dock - 2)
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: dock - 0.5), 1)
    }

    func testNoOverflowGetsNoRoomSoTheTitleStaysBig() {
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: 0), 0)
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: -240), 0)
        // Up to 1 pt of rounding is not overflow.
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: 0.6), 0)
    }

    func testPagesThatAlreadyScrollTheDockDistanceGetNoRoom() {
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: dock), 0)
        XCTAssertEqual(DockMath.bottomRoom(maxScroll: 900), 0)
    }

    func testEveryLetterLandsAtMaxScrollOnceTheRoomIsAdded() {
        let letters = 9  // "COMPUTERS"
        for maxScroll in stride(from: CGFloat(1.5), to: dock, by: 7.25) {
            let reach = maxScroll + DockMath.bottomRoom(maxScroll: maxScroll)
            let f = DockMath.frame(y: reach, n: letters, reduced: false)
            XCTAssertTrue(f.docked, "maxScroll \(maxScroll) reaches \(reach)")
            XCTAssertEqual(f.landed, letters, "maxScroll \(maxScroll)")
            XCTAssertEqual(DockMath.progress(t: f.t, n: letters, letter: letters - 1), 1,
                           "last letter still in flight at maxScroll \(maxScroll)")
        }
    }

    func testWithoutRoomTheLastLetterStaysInFlight() {
        // The bug: a page that scrolls 150 pt of a 170 pt dock leaves "S" mid-air.
        let f = DockMath.frame(y: 150, n: 9, reduced: false)
        XCTAssertFalse(f.docked)
        XCTAssertLessThan(DockMath.progress(t: f.t, n: 9, letter: 8), 1)
    }
}

/// CONTRACT.md Amendment A1 vectors: "NEEDS YOU", cols 50, S 2.2, width 390, barCenter 71.
final class DockLeadingMathTests: XCTestCase {
    private let width: CGFloat = 390, cols = 50, barCenter: CGFloat = 71

    func testDockXRootAndBackButton() {
        XCTAssertEqual(DockMath.dockX(leadEnd: 0), 16)
        XCTAssertEqual(DockMath.dockX(leadEnd: 42), 54)
    }

    func testRTLAnchorMirrors() {
        let o = DockMath.smallOrigin(width: width, leadEnd: 0, cols: cols, barCenter: barCenter, hasSub: false, rtl: true)
        XCTAssertEqual(o.x, 264, accuracy: 0.001)  // subtitle ends at width - 16 = 374
        XCTAssertEqual(width - DockMath.dockX(leadEnd: 0), 374)
    }

    func testSubtitleFrame() {
        let a = DockMath.barSubtitleFrame(t: 0.82)
        XCTAssertEqual(a.opacity, 0, accuracy: 1e-9); XCTAssertEqual(a.blur, 3, accuracy: 1e-9); XCTAssertEqual(a.rise, 4, accuracy: 1e-9)
        let b = DockMath.barSubtitleFrame(t: 0.91)
        XCTAssertEqual(b.opacity, 0.5, accuracy: 1e-9); XCTAssertEqual(b.blur, 1.5, accuracy: 1e-9); XCTAssertEqual(b.rise, 2, accuracy: 1e-9)
        let c = DockMath.barSubtitleFrame(t: 1)
        XCTAssertEqual(c.opacity, 1, accuracy: 1e-9); XCTAssertEqual(c.blur, 0, accuracy: 1e-9); XCTAssertEqual(c.rise, 0, accuracy: 1e-9)
    }

    func testSy0WithAndWithoutSubtitle() {
        let n = DockMath.smallOrigin(width: width, leadEnd: 0, cols: cols, barCenter: barCenter, hasSub: false, rtl: false)
        let s = DockMath.smallOrigin(width: width, leadEnd: 0, cols: cols, barCenter: barCenter, hasSub: true, rtl: false)
        XCTAssertEqual(n.y, 65.5, accuracy: 1e-9)
        XCTAssertEqual(s.y, 58.5, accuracy: 1e-9)
        XCTAssertEqual(n.x, 16)
    }

    func testSubtitleRule() {
        XCTAssertTrue(DockMath.barSubtitleAllowed("4 waiting"))
        XCTAssertFalse(DockMath.barSubtitleAllowed(nil))
        XCTAssertFalse(DockMath.barSubtitleAllowed(""))
        XCTAssertFalse(DockMath.barSubtitleAllowed(String(repeating: "x", count: 25)))
        XCTAssertTrue(DockMath.barSubtitleAllowed(String(repeating: "x", count: 24)))
    }
}

/// Bot avatar sheets: the portrait → sheet path rule and the row per state.
final class PetSheetRuleTests: XCTestCase {
    private func url(_ path: String) -> URL { URL(string: "https://ai.allternit.com" + path)! }

    func testPackPortraitMapsToItsSheet() {
        for ext in ["webp", "png", "svg"] {
            XCTAssertEqual(PetSheet.sheetURL(forPortrait: url("/avatar-packs/creatures/fern.\(ext)")),
                           url("/avatar-packs/creatures/fern-sheet.webp"))
        }
        XCTAssertNil(PetSheet.sheetURL(forPortrait: url("/avatar-packs/creatures/fern-sheet.webp")))
        XCTAssertNil(PetSheet.sheetURL(forPortrait: url("/uploads/me.png")))
    }

    func testRowsMatchTheWebRowMap() {
        let states = BotAvatarState.allCases // idle working thinking waiting done error asleep
        XCTAssertEqual(states.map { PetSheet.row(.petdexV2, $0).row }, [0, 7, 8, 6, 3, 5, 9])
        XCTAssertEqual(states.map { PetSheet.row(.legacyPack, $0).row }, [0, 0, 1, 7, 8, 5, 6])
        XCTAssertEqual(states.map { PetSheet.row(.legacyBrawl, $0).row }, [0, 0, 5, 7, 2, 8, 6])
    }
}
