import XCTest
@testable import Allternit

/// The thread accounts contract (account card, 2026-12-27): wire shapes, the
/// older-server fallback, and what each state offers.
final class ThreadAccountsTests: XCTestCase {
    private func decode(_ json: String) throws -> ThreadAccounts {
        try JSONDecoder().decode(ThreadAccounts.self, from: Data(json.utf8))
    }

    private func wire(blocked: String = "null", workSignedIn: Bool = true, usage: String = #"{"state":"unavailable","windows":[],"observedAt":null,"source":"live"}"#) -> String {
        """
        {"kind":"cli","provider":"claude-cli","tool":"claude","tier":"multi","can_add":true,"can_switch":true,"blocked":\(blocked),
         "current":"default","revision":"r1","paused":true,"approaching":false,"resetAt":1798423260000,
         "accounts":[
          {"id":"default","label":"Personal","identity":"a@example.com","authenticated":true,"is_default":true,"plan":"Max",
           "usage":{"state":"ok","windows":[{"id":"7d","label":"Weekly","usedRatio":0.4,"resetAt":null},{"id":"5h","label":"5-hour","usedRatio":1,"resetAt":null}],"observedAt":null,"source":"live"}},
          {"id":"ca_0123456789ab","label":"Work","identity":null,"authenticated":\(workSignedIn),"is_default":false,"plan":null,"usage":\(usage)}]}
        """
    }

    func testDecodesTheContractAndOffersTheOtherAccount() throws {
        let view = try decode(wire())
        XCTAssertEqual(view.currentAccount?.title, "a@example.com")
        XCTAssertEqual(view.alternatives.map(\.label), ["Work"])
        XCTAssertEqual(view.pausedTitle, "Paused at the 5-hour limit")
        XCTAssertEqual(view.resetDate, Date(timeIntervalSince1970: 1_798_423_260))
        XCTAssertEqual(view.accounts[0].summary, "Personal · Max · 5-hour window 100%")
    }

    func testBlockedOrSignedOutAccountsAreNotOffered() throws {
        XCTAssertTrue(try decode(wire(blocked: #""busy""#)).alternatives.isEmpty)
        let signedOut = try decode(wire(workSignedIn: false))
        XCTAssertTrue(signedOut.alternatives.isEmpty)
        XCTAssertEqual(signedOut.accounts[1].summary, "Needs sign-in")
    }

    func testNoReadingIsNeverANumber() throws {
        XCTAssertEqual(try decode(wire()).accounts[1].summary, "Usage not available")
        // Windows sent with a failed reading are not drawn.
        let failed = try decode(wire(usage: #"{"state":"error","windows":[{"id":"5h","label":"5-hour","usedRatio":0.9,"resetAt":null}]}"#))
        XCTAssertTrue(failed.accounts[1].usage.shownWindows.isEmpty)
    }

    func testAsOfOnlyForOldOrLastRunReadings() {
        let now = Date(timeIntervalSince1970: 1_798_400_000)
        func text(_ age: TimeInterval, _ source: String) -> String? {
            ProviderAccount.Usage(state: "ok", windows: [], observedAt: ISO8601DateFormatter().string(from: now.addingTimeInterval(-age)), source: source)
                .asOfText(now: now)
        }
        XCTAssertNil(text(60, "live"))
        XCTAssertNotNil(text(660, "live"))
        XCTAssertNotNil(text(60, "last_run"))
        XCTAssertTrue(text(660, "page")?.hasPrefix("as of ") == true)
    }

    func testOlderServerFallback() throws {
        let old = try JSONDecoder().decode(LegacySubscriptions.self, from: Data(
            #"{"provider":"claude-cli","tool":"claude","current":"main","revision":"r","paused":false,"approaching":false,"accounts":["main","work"]}"#.utf8))
        let view = ThreadAccounts(legacy: old, mainPlan: "Max", mainWindows: [ProviderLimitWindow(id: "5h", label: "5-hour", usedRatio: 0.2, resetAt: nil)])
        XCTAssertTrue(view.isLegacy)
        XCTAssertFalse(view.canAdd)
        XCTAssertEqual(view.alternatives.map(\.id), ["work"])
        XCTAssertEqual(view.accounts[0].usage.shownWindows.count, 1)
        // The old quota route reads the default login only.
        XCTAssertEqual(view.accounts[1].summary, "Usage not available")

        let empty = try JSONDecoder().decode(LegacySubscriptions.self, from: Data(#"{"accounts":[]}"#.utf8))
        XCTAssertEqual(ThreadAccounts(legacy: empty).kind, "none")
    }
}
