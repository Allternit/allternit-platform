import XCTest
@testable import Allternit

final class McpInAppLinkTests: XCTestCase {
    private let known: (String) -> Bool = { $0 == "openai" || $0 == "xai" }

    func testFirstPartyLinksParse() {
        XCTAssertEqual(McpInAppLink.parse("allternit://connect/openai", isKnownPack: known), .connect(pack: "openai"))
        XCTAssertEqual(McpInAppLink.parse("allternit://runtime-card/rs_12-a", isKnownPack: known), .runtimeCard(id: "rs_12-a"))
    }

    func testUnknownPackBadIdAndOtherPathsAreRejected() {
        XCTAssertNil(McpInAppLink.parse("allternit://connect/nope", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("allternit://runtime-card/a.b", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("allternit://runtime-card/a%20b", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("allternit://runtime-card/a/b", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("allternit://runtime-card/", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("allternit://code/terminal/t1", isKnownPack: known))
        XCTAssertNil(McpInAppLink.parse("https://connect/openai", isKnownPack: known))
    }

    func testOnlyRuntimeCardAndBoardAreFirstParty() {
        func app(_ id: String) -> AnswerAppRegion { AnswerAppRegion(serverId: id, resourceUri: "ui://x/y", title: "T") }
        XCTAssertTrue(app("allternit-runtimes").isFirstPartyApp)
        XCTAssertTrue(app("allternit-board").isFirstPartyApp)
        XCTAssertFalse(app("linear").isFirstPartyApp)
    }

    func testRespondConfirmComesFromServerItem() {
        let approval = RuntimeSessionApproval(approvalId: "ap_1", variant: "allow3", title: "Run a script", detail: nil,
                                              what: "rm -rf build", options: [.init(id: "allow_once", label: "Allow once", kind: "approve")],
                                              status: "pending")
        let ask = McpRespondConfirm.ask(arguments: ["optionId": .string("allow_once")], approval: approval, botName: "Scout")
        XCTAssertEqual(ask?.question, "Allow: Run a script?")
        XCTAssertNil(McpRespondConfirm.ask(arguments: ["optionId": .string("bogus")], approval: approval, botName: "Scout"))
        XCTAssertNil(McpRespondConfirm.ask(arguments: ["optionId": .string("allow_once")], approval: nil, botName: "Scout"))
    }
}
