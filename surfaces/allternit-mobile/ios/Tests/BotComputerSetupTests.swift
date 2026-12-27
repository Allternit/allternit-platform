import XCTest
@testable import Allternit

final class BotComputerSetupTests: XCTestCase {
    private let now = ISO8601DateFormatter().date(from: "2026-12-25T20:00:00Z")!
    private let utc = TimeZone(identifier: "UTC")!

    private func when(_ raw: String) -> String { ComputerSetup.copyWhen(raw, now: now, timeZone: utc) }

    func testCopyTimesReadEveryServerFormat() {
        XCTAssertEqual(when("2026-12-25T15:04:05Z"), "today, 3:04 PM")
        XCTAssertEqual(when("2026-12-25T15:04:05.123456789Z"), "today, 3:04 PM")
        XCTAssertEqual(when("2026-12-25 15:04:05"), "today, 3:04 PM")
        XCTAssertEqual(when("2026-12-03T10:00:00+01:00"), "Dec 3, 9:00 AM")
        XCTAssertEqual(when("not a time"), "not a time")
    }

    func testOnlyTheComputerWithTheSameIdMatches() throws {
        let rows = try JSONDecoder().decode([ComputerRecord].self, from: Data(#"[{"id":"c1","native_id":"box-1"},{"id":"c2"}]"#.utf8))
        XCTAssertEqual(ComputerSetup.computer(behind: "box-1", in: rows)?.id, "c1")
        for other in ["box-2", "c2", "", nil] { XCTAssertNil(ComputerSetup.computer(behind: other, in: rows)) }
    }

    func testOnlyTheServersYesIsAYes() {
        func read(_ status: Int?, _ body: String = "") -> ComputerCopyAnswer { .read(status: status, data: Data(body.utf8)) }
        XCTAssertEqual(read(200, #"{"success":true}"#), .done)
        XCTAssertEqual(read(200, "<html>"), .unknown)
        for status in [nil, 408, 500, 502, 503, 504, 524] { XCTAssertEqual(read(status), .unknown) }
        XCTAssertEqual(read(409, #"{"error":"this_device","message":"It can't be done here."}"#), .refused("It can't be done here."))
    }
}
