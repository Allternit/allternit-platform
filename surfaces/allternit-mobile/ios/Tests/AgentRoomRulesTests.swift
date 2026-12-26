import XCTest
@testable import Allternit

/// Agent rooms: which posts a poll reads again, and the words for a receipt and a sent message.
final class AgentRoomRulesTests: XCTestCase {
    private func post(_ seq: Int, _ state: String = "read") -> RoomPost {
        RoomPost(postId: "post_\(seq)", seq: seq,
                 author: RoomAuthor(kind: "person", userId: "user_1", display: "Sam"),
                 text: "hi", mentions: [], replyTo: nil, createdAt: "2026-12-25T12:00:00Z",
                 receipts: [RoomReceipt(memberId: "mem_1", state: state, stage: "cloud", note: "", at: "2026-12-25T12:00:00Z")])
    }

    func testAPollReadsTheLastThirtyPosts() {
        XCTAssertEqual([RoomPost]().readFrom, 0)
        XCTAssertEqual((1...10).map { post($0) }.readFrom, 0)
        XCTAssertEqual((1...80).map { post($0) }.readFrom, 50)
    }

    func testAPollGoesBackToTheOldestUnfinishedReceipt() {
        XCTAssertEqual((1...80).map { post($0, $0 == 12 ? "queued" : "read") }.readFrom, 11)
        XCTAssertEqual((1...80).map { post($0, $0 == 20 ? "pushed" : "read") }.readFrom, 19)
        // Not further back than 100 posts.
        XCTAssertEqual((1...300).map { post($0, $0 == 5 ? "queued" : "read") }.readFrom, 270)
    }

    func testAnOldComputerNeedsAnUpdateInsteadOfSending() {
        let member = { (online: Bool, old: Bool) in
            RoomMember(memberId: "mem_1", ownerId: "user_1", address: "sam/api-codex", runtimeId: "rt_1", harness: "codex",
                       display: "api-codex", online: online, needsUpdate: old)
        }
        let p = post(1, "queued")
        let state = { RoomReceiptState.of(p.receipts![0], post: p, member: $0, answered: false, working: false) }
        XCTAssertEqual(state(member(true, true)), .needsUpdate)
        XCTAssertEqual(state(member(false, true)), .needsUpdate)
        XCTAssertEqual(state(member(true, false)), .sending)
        XCTAssertEqual(state(member(false, false)), .kept)
    }

    func testASentMessageSaysHowItEnded() throws {
        func message(_ state: String, _ stage: String) throws -> TeamSentMessage {
            let json = """
            {"messageId":"msg_1","to":"sam/api-codex","state":"\(state)","stage":"\(stage)","tier":"pull","note":"",
             "createdAt":"2026-12-25T12:00:00Z","expiresAt":"2027-01-01T12:00:00Z","updatedAt":"2026-12-25T12:00:00Z"}
            """
            return try JSONDecoder().decode(TeamSentMessage.self, from: Data(json.utf8))
        }
        XCTAssertTrue(try message("queued", "cloud").kept)
        XCTAssertFalse(try message("queued", "computer").kept)
        XCTAssertEqual(try message("expired", "cloud").title, "Expired, so not delivered")
        XCTAssertEqual(try message("refused", "computer").title, "Refused, so not delivered")
        XCTAssertEqual(try message("failed", "cloud").title, "Not delivered")
    }
}
