import XCTest
@testable import Allternit

final class BotReportCardRulesTests: XCTestCase {
    func testDecisionTimeWording() {
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: nil), "No decisions yet")
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: .infinity), "No decisions yet")
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: 0.5), "under an hour")
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: 3), "about 3 h")
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: 30), "about 30 h")
        XCTAssertEqual(BotReportCardRules.decisionTime(hours: 72), "about 3 days")
    }

    func testVisibility() {
        XCTAssertFalse(BotReportCardRules.isVisible(canOpenPrs: false, prsOpened: 0))
        XCTAssertTrue(BotReportCardRules.isVisible(canOpenPrs: true, prsOpened: 0))
        XCTAssertTrue(BotReportCardRules.isVisible(canOpenPrs: false, prsOpened: 2))
    }
}
