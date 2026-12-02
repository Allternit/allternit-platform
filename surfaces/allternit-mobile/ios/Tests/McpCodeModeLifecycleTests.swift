import XCTest
@testable import Allternit

final class McpCodeModeLifecycleTests: XCTestCase {
    private func parse(_ fields: [String: Any]) throws -> McpScriptMeta {
        var script: [String: Any] = ["script": "return 1", "calls": []]
        for (key, value) in fields { script[key] = value }
        let data = try JSONSerialization.data(withJSONObject: ["state": ["metadata": ["mcpScript": script]]])
        return try XCTUnwrap(McpMetaReader.script(String(data: data, encoding: .utf8)))
    }

    func testLegacyMetadataPreservesOkAndMissingStatus() throws {
        let meta = try parse(["calls": [["server": "files", "tool": "read", "ok": true]]])
        XCTAssertNil(meta.status)
        XCTAssertTrue(meta.calls[0].succeeded)
        XCTAssertEqual(meta.calls[0].statusLabel, "Succeeded")
        XCTAssertTrue(meta.collapsedTitle.hasPrefix("Ran a script"))
    }

    func testExplicitUnknownAndMalformedStatusNeverFallBackToOk() throws {
        let statuses: [Any] = ["new_state", NSNull(), 42]
        for status in statuses {
            let meta = try parse(["status": status, "calls": [["status": status, "ok": true]]])
            XCTAssertEqual(meta.status, .unknown)
            XCTAssertFalse(meta.calls[0].succeeded)
            XCTAssertEqual(meta.calls[0].statusLabel, "Status unavailable")
            XCTAssertTrue(meta.needsAttention)
        }
    }

    func testPartialCancelledAndUnknownEffectAreDistinct() throws {
        for status in ["partial", "cancelled", "effect_unknown"] {
            let meta = try parse(["version": 1, "executionId": "execution-1", "status": status,
                                  "calls": [["id": "execution-1:1", "status": "cancelled", "ok": true,
                                             "startedAt": 100, "endedAt": 200]]])
            XCTAssertEqual(meta.version, 1)
            XCTAssertEqual(meta.executionId, "execution-1")
            XCTAssertEqual(meta.status?.rawValue, status)
            XCTAssertEqual(meta.calls[0].invocationId, "execution-1:1")
            XCTAssertEqual(meta.calls[0].startedAt, 100)
            XCTAssertEqual(meta.calls[0].endedAt, 200)
            XCTAssertFalse(meta.calls[0].succeeded)
            XCTAssertTrue(meta.needsAttention)
        }
    }

    func testCompletedParentCannotHideUnknownOrFailedChild() throws {
        let uncertain = try parse(["status": "completed", "calls": [["status": "effect_unknown", "ok": true]]])
        XCTAssertEqual(uncertain.displayStatus, .effectUnknown)
        let failed = try parse(["status": "completed", "calls": [["status": "failed", "ok": true]]])
        XCTAssertEqual(failed.displayStatus, .partial)
        let running = try parse(["status": "completed", "calls": [["status": "running", "ok": true]]])
        XCTAssertEqual(running.displayStatus, .partial)
        let success = try parse(["status": "completed", "calls": [["status": "succeeded", "ok": false]]])
        XCTAssertEqual(success.displayStatus, .completed)
        XCTAssertTrue(success.calls[0].succeeded)
    }

    func testDiagnosticAndIdentifierDisplayBounds() throws {
        let diagnostic = ["code": String(repeating: "C", count: 200), "message": String(repeating: "M", count: 1_000)]
        let meta = try parse(["diagnostics": Array(repeating: diagnostic, count: 30),
                              "executionId": String(repeating: "E", count: 300)])
        XCTAssertEqual(meta.diagnostics.count, 20)
        XCTAssertEqual(meta.diagnostics[0].code.count, 100)
        XCTAssertEqual(meta.diagnostics[0].message.count, 500)
        XCTAssertEqual(meta.executionId?.count, 200)
    }
}
