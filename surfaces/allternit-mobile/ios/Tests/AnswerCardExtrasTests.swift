import XCTest
@testable import Allternit

/// Envelope v1 extras (`app`, `answerLine`, `actions`; CONTRACT.md §1, §2) as
/// iOS decodes them, against the same rules as answer-contract.ts
/// (`answerAppHeight`, `answerActionProblems`). Old envelopes must decode as before.
@MainActor
final class AnswerCardExtrasTests: XCTestCase {
    private func decode(_ json: String) throws -> AnswerCardEnvelope {
        try XCTUnwrap(AnswerCardEnvelope.parse(json: json), "envelope did not decode")
    }

    // MARK: Old envelopes

    func testEnvelopeWithoutExtrasDecodesAsBefore() throws {
        let card = try decode("""
        {"version":1,"template":"time-zones","title":"Team clocks","data":{"reference":"Now","zones":[{"place":"Austin","zone":"America/Chicago","time":"9:00 AM","date":"Tue","offset":"UTC-6"}],"credit":"IANA"}}
        """)
        XCTAssertEqual(card.template, "time-zones")
        guard case .timeZones(let data) = card.payload else { return XCTFail("payload is \(card.payload)") }
        XCTAssertEqual(data.zones.first?.place, "Austin")
        XCTAssertNil(card.app)
        XCTAssertNil(card.answerLine)
        XCTAssertTrue(card.actions.isEmpty)
        XCTAssertFalse(card.hasExtras)
    }

    // MARK: New fields

    func testDecodesAppAnswerLineAndActions() throws {
        let card = try decode("""
        {"version":1,"template":"linear-change","title":"ALT-218 blocks the pricing launch",
         "data":{},
         "app":{"serverId":"linear","resourceUri":"ui://linear/issue","title":"ALT-218 Pricing page copy",
                "toolName":"get_issue","toolInput":{"id":"ALT-218"},"height":320},
         "answerLine":"Gizzi: give ALT-218 to Dana. It blocks the launch.",
         "actions":[
           {"id":"apply","label":"Apply changes","role":"primary","kind":"mutation","serverId":"linear","tool":"update_issue","args":{"assignee":"dana"},"contentHash":"abc123"},
           {"id":"later","label":"Later","role":"later","kind":"inbox"},
           {"id":"open_app","label":"Open","role":"open","kind":"reply"}
         ]}
        """)
        XCTAssertEqual(card.payload, .other)
        let app = try XCTUnwrap(card.app)
        XCTAssertEqual(app.serverId, "linear")
        XCTAssertEqual(app.resourceUri, "ui://linear/issue")
        XCTAssertEqual(app.toolName, "get_issue")
        XCTAssertEqual(app.toolInput?["id"], .string("ALT-218"))
        XCTAssertEqual(app.resolvedHeight, 320)
        XCTAssertEqual(card.answerLine, "Gizzi: give ALT-218 to Dana. It blocks the launch.")
        XCTAssertEqual(card.actions.map(\.id), ["apply", "later", "open_app"])
        let apply = card.actions[0]
        XCTAssertEqual(apply.kind, .mutation)
        XCTAssertTrue(apply.isPrimary)
        XCTAssertEqual(apply.tool, "update_issue")
        XCTAssertEqual(apply.args?["assignee"], .string("dana"))
        XCTAssertEqual(apply.contentHash, "abc123")
        XCTAssertTrue(card.hasExtras)
    }

    func testBadAppDropsOnlyTheApp() throws {
        let card = try decode("""
        {"version":1,"template":"note","title":"T","data":{},
         "app":{"serverId":"linear","resourceUri":"https://linear.app/x","title":"Issue"},
         "answerLine":"Still here"}
        """)
        XCTAssertNil(card.app, "a non-ui:// resource must not render")
        XCTAssertEqual(card.answerLine, "Still here")
        XCTAssertEqual(card.title, "T")
    }

    func testActionRulesMatchTheContract() throws {
        let card = try decode("""
        {"version":1,"template":"note","title":"T","data":{},"actions":[
          {"id":"a","label":"One","role":"primary","kind":"reply"},
          {"id":"b","label":"Two","role":"primary","kind":"reply"},
          {"id":"a","label":"Dup","role":"later","kind":"inbox"},
          {"id":"w","label":"Write","role":"edit","kind":"mutation","tool":"x"},
          {"id":"r","label":"Reply","role":"edit","kind":"reply","tool":"x"},
          {"id":"Bad","label":"Caps id","role":"later","kind":"inbox"},
          {"id":"z","label":"Zed","role":"someday","kind":"inbox"},
          {"id":"c","label":"Three","role":"later","kind":"inbox"},
          {"id":"d","label":"Four","role":"dismiss","kind":"inbox"},
          {"id":"e","label":"Five","role":"edit","kind":"reply"},
          {"id":"f","label":"Six","role":"edit","kind":"reply"}
        ]}
        """)
        // Second primary, duplicate id, mutation without serverId, reply with a
        // tool, bad id and unknown role are dropped; at most four remain.
        XCTAssertEqual(card.actions.map(\.id), ["a", "c", "d", "e"])
        XCTAssertEqual(card.actions.filter(\.isPrimary).count, 1)
    }

    func testLabelOverFortyCharactersIsDropped() throws {
        let long = String(repeating: "x", count: 41)
        let card = try decode("""
        {"version":1,"template":"note","title":"T","data":{},"actions":[
          {"id":"a","label":"\(long)","role":"later","kind":"inbox"},
          {"id":"b","label":"\(String(repeating: "y", count: 40))","role":"later","kind":"inbox"}
        ]}
        """)
        XCTAssertEqual(card.actions.map(\.id), ["b"])
    }

    func testAnswerLineIsTrimmedAndClipped() throws {
        let long = String(repeating: "a", count: 300)
        let card = try decode("""
        {"version":1,"template":"note","title":"T","data":{},"answerLine":"  \(long)  "}
        """)
        XCTAssertEqual(card.answerLine?.count, AnswerContract.maxAnswerLineChars)
        let blank = try decode(#"{"version":1,"template":"note","title":"T","data":{},"answerLine":"   "}"#)
        XCTAssertNil(blank.answerLine)
    }

    // MARK: Height clamp (answerAppHeight: 160–480, default 280)

    func testHeightClamp() {
        XCTAssertEqual(AnswerContract.appHeight(nil), 280)
        XCTAssertEqual(AnswerContract.appHeight(.nan), 280)
        XCTAssertEqual(AnswerContract.appHeight(.infinity), 280)
        XCTAssertEqual(AnswerContract.appHeight(100), 160)
        XCTAssertEqual(AnswerContract.appHeight(160), 160)
        XCTAssertEqual(AnswerContract.appHeight(333.4), 333)
        XCTAssertEqual(AnswerContract.appHeight(480), 480)
        XCTAssertEqual(AnswerContract.appHeight(2000), 480)
    }

    func testDecodedAppHeightIsClamped() throws {
        let tall = try decode(#"{"version":1,"template":"note","title":"T","data":{},"app":{"serverId":"s","resourceUri":"ui://s/a","title":"A","height":900}}"#)
        XCTAssertEqual(tall.app?.resolvedHeight, 480)
        let unset = try decode(#"{"version":1,"template":"note","title":"T","data":{},"app":{"serverId":"s","resourceUri":"ui://s/a","title":"A"}}"#)
        XCTAssertEqual(unset.app?.resolvedHeight, 280)
    }

    // MARK: Runtime CSP (mirror of mcp_apps.rs build_csp)

    func testCspAllowsOnlyDeclaredOrigins() {
        let csp = McpAppCSP.build(.object([
            "connectDomains": .array([.string("https://api.linear.app"), .string("javascript:alert(1)"), .string("https://x.com; script-src *")]),
            "resourceDomains": .array([.string("https://*.linear.app")]),
        ]))
        XCTAssertTrue(csp.hasPrefix("default-src 'none'"))
        XCTAssertTrue(csp.contains("connect-src https://api.linear.app;"))
        XCTAssertTrue(csp.contains("script-src 'unsafe-inline' https://*.linear.app;"))
        XCTAssertTrue(csp.contains("frame-src 'none'"))
        XCTAssertFalse(csp.contains("javascript"))
        XCTAssertFalse(csp.contains("x.com"))
        XCTAssertTrue(McpAppCSP.build(nil).contains("connect-src 'none'"))
    }
}
