import XCTest
@testable import Allternit

/// Ready for you (OpenUI channels step 21): the show rule, the seen marker, and the
/// app model-context block. Written, not run here (the build train runs them).
@MainActor
final class ReadySequenceTests: XCTestCase {
    private func item(_ id: String, kind: String = "ready_action", seq: Int = 1) -> InboxItem {
        let json = """
        {"id":"\(id)","kind":"\(kind)","botId":"b","botName":"Gizzi","summary":"Draft","at":"2026-12-01T10:00:00Z",
         "primary":{"action":"approve","label":"Send"},"actions":["approve","dismiss","snooze"],"approveInline":true,"readySeq":\(seq),"contentHash":"h-\(id)"}
        """
        return try! JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
    }

    private func inbox(_ ids: [String], count: Int? = nil, newest: Int = 5, seen: Int = 0) -> ReadyInbox {
        ReadyInbox(items: ids.map { item($0) }, counts: ReadyCounts(count: count ?? ids.count, newestSeq: newest, seenSeq: seen))
    }

    private func v2Item(_ id: String, kind: String, answer: String?, extra: String = "") -> InboxItem {
        let answerField = answer.map { ",\"readyAnswer\":\"\($0)\"" } ?? ""
        let json = """
        {"id":"\(id)","kind":"\(kind)","botId":"b","botName":"Gizzi","summary":"S","at":"2026-12-01T10:00:00Z",
         "primary":{"action":"approve","label":"Send"},"actions":["approve"],"approveInline":true,"ready":true,"readySeq":1,"contentHash":"h-\(id)"\(answerField)\(extra)}
        """
        return try! JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
    }

    // MARK: Ready v2

    func testV2AnswerIsReadFromReadyAnswer() throws {
        let data = Data("""
        {"items":[{"id":"t","kind":"thread","botId":"b","botName":"G","threadId":"th","summary":"Which?","at":"x",
        "primary":{"action":"reply","label":"Reply"},"actions":[],"ready":true,"readySeq":2,"readyAnswer":"reply"}],
        "ready":{"count":1,"newestSeq":2,"seenSeq":0},"kinds":["thread"]}
        """.utf8)
        let ready = try XCTUnwrap(try InboxClient.parseReady(data))
        XCTAssertEqual(ready.items.first?.answerKind, .reply)
    }

    func testV1AnswerWithoutKindsKeepsTheApproveCard() throws {
        let data = Data("""
        {"items":[{"id":"a","kind":"ready_action","botId":"b","botName":"G","summary":"S","at":"x",
        "primary":{"action":"approve","label":"Send"},"actions":["approve"],"readySeq":1,"readyAnswer":"reply"}],
        "ready":{"count":1,"newestSeq":1,"seenSeq":0}}
        """.utf8)
        let ready = try XCTUnwrap(try InboxClient.parseReady(data))
        XCTAssertEqual(ready.items.first?.answerKind, .approve)
    }

    func testMissingReadyShowsNothing() throws {
        let data = Data(#"{"items":[{"id":"a","kind":"ready_action","botId":"b","botName":"G","summary":"S","at":"x","primary":{"action":"approve","label":"Send"},"actions":["approve"],"readySeq":1}]}"#.utf8)
        XCTAssertNil(try InboxClient.parseReady(data))
    }

    func testUnknownAnswerFallsBackToOpen() {
        XCTAssertEqual(v2Item("x", kind: "attention", answer: "later").answerKind, .open)
        XCTAssertEqual(v2Item("x", kind: "attention", answer: nil).answerKind, .open)
    }

    func testApproveCardSendsContentHashForApproveAndDeny() async {
        var approved: [String?] = []
        var denied: [String?] = []
        let model = ReadySequenceModel(
            fetch: { ReadyInbox(items: [self.v2Item("a", kind: "held_send", answer: "approve"), self.v2Item("b", kind: "held_send", answer: "approve")], counts: ReadyCounts(count: 2, newestSeq: 3, seenSeq: 0)) },
            markSeen: { _ in },
            approve: { _, hash in approved.append(hash); return nil },
            deny: { _, hash in denied.append(hash) }
        )
        await model.load()
        await model.answer()
        await model.denyCurrent()
        XCTAssertEqual(approved, ["h-a"])
        XCTAssertEqual(denied, ["h-b"])
    }

    func testReplyCardSendsToTheBotThread() async {
        var sent: [(String, String)] = []
        let item = v2Item("t", kind: "thread", answer: "reply", extra: ",\"threadId\":\"th-9\"")
        let model = ReadySequenceModel(
            fetch: { ReadyInbox(items: [item], counts: ReadyCounts(count: 1, newestSeq: 2, seenSeq: 0)) },
            markSeen: { _ in },
            reply: { sent.append(($0, $1)) }
        )
        await model.load()
        await model.sendReply("  The blue one  ")
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(sent.first?.0, "th-9")
        XCTAssertEqual(sent.first?.1, "The blue one")
        XCTAssertEqual(model.phase, .caught)
    }

    func testResolveCardUsesTheKernelRoute() async {
        var resolved: [(String, Bool)] = []
        let item = v2Item("k", kind: "kernel_approval", answer: "resolve", extra: ",\"kernel\":{\"requestId\":\"rq1\",\"actionSummary\":\"Deploy\",\"actionClass\":\"deploy\"}")
        let model = ReadySequenceModel(
            fetch: { ReadyInbox(items: [item], counts: ReadyCounts(count: 1, newestSeq: 2, seenSeq: 0)) },
            markSeen: { _ in },
            resolve: { resolved.append(($0, $1)) },
            confirmApprove: { _ in .passed }
        )
        await model.load()
        await model.answer()
        XCTAssertEqual(resolved.first?.0, "rq1")
        XCTAssertEqual(resolved.first?.1, true)
    }

    /// D2-16i: a cancelled Face ID / passcode check approves nothing; the card stays with a plain line.
    /// Deny never asks.
    func testKernelApproveNeedsTheOwnerCheckAndDenyDoesNot() async {
        var resolved: [(String, Bool)] = []
        var asked: [String] = []
        let item = v2Item("k", kind: "kernel_approval", answer: "resolve", extra: ",\"kernel\":{\"requestId\":\"rq1\",\"actionSummary\":\"Deploy   site\",\"actionClass\":\"deploy\"}")
        let model = ReadySequenceModel(
            fetch: { ReadyInbox(items: [item], counts: ReadyCounts(count: 1, newestSeq: 2, seenSeq: 0)) },
            markSeen: { _ in },
            resolve: { resolved.append(($0, $1)) },
            confirmApprove: { asked.append($0); return .cancelled }
        )
        await model.load()
        await model.answer()
        XCTAssertEqual(asked, ["Approve: Deploy site"])
        XCTAssertTrue(resolved.isEmpty)
        XCTAssertEqual(model.item?.id, "k")
        XCTAssertEqual(model.kernelNote?.text, KernelApproveAuth.cancelled)
        XCTAssertFalse(model.busy)

        await model.denyCurrent()
        XCTAssertEqual(asked.count, 1)
        XCTAssertEqual(resolved.first?.1, false)
    }

    func testConflictReloadsTheCardInsteadOfFailing() async {
        var fresh = v2Item("a", kind: "held_send", answer: "approve")
        var calls = 0
        let model = ReadySequenceModel(
            fetch: {
                calls += 1
                return ReadyInbox(items: [fresh], counts: ReadyCounts(count: 1, newestSeq: 4, seenSeq: 0))
            },
            markSeen: { _ in },
            approve: { _, _ in throw APIError.httpError(statusCode: 409, message: "changed") }
        )
        await model.load()
        fresh = v2Item("a", kind: "held_send", answer: "approve", extra: ",\"text\":\"New text\"")
        await model.answer()
        XCTAssertEqual(model.phase, .feed)
        XCTAssertEqual(model.item?.text, "New text")
        XCTAssertEqual(calls, 2)
    }

    func testAnUnclearSendKeepsItsMessageAndIsNeverSentAgain() async {
        var calls = 0
        let card = v2Item("a", kind: "held_send", answer: "approve")
        let model = ReadySequenceModel(
            fetch: { ReadyInbox(items: [card], counts: ReadyCounts(count: 1, newestSeq: 4, seenSeq: 0)) },
            markSeen: { _ in },
            approve: { _, _ in calls += 1; throw SendProblem.unconfirmed("This may have gone out.") }
        )
        await model.load()
        await model.answer()
        await model.answer()
        XCTAssertEqual(calls, 1)
        XCTAssertEqual(model.error, "This may have gone out.")
        XCTAssertEqual(model.item?.id, "a")
    }

    // MARK: Show rule

    func testShowRuleNeedsCountAndNewerSeq() {
        XCTAssertTrue(ReadySequenceModel.shouldShow(ReadyCounts(count: 2, newestSeq: 5, seenSeq: 4)))
        XCTAssertFalse(ReadySequenceModel.shouldShow(ReadyCounts(count: 0, newestSeq: 5, seenSeq: 4)))
        XCTAssertFalse(ReadySequenceModel.shouldShow(ReadyCounts(count: 2, newestSeq: 5, seenSeq: 5)))
        XCTAssertFalse(ReadySequenceModel.shouldShow(nil))
    }

    func testLoadShowsOnlyWhenRulePasses() async {
        let hidden = ReadySequenceModel(fetch: { self.inbox(["a"], newest: 3, seen: 3) }, markSeen: { _ in })
        await hidden.load()
        XCTAssertEqual(hidden.phase, .idle)

        let shown = ReadySequenceModel(fetch: { self.inbox(["a", "b"], newest: 4, seen: 1) }, markSeen: { _ in })
        await shown.load()
        XCTAssertEqual(shown.phase, .feed)
        XCTAssertEqual(shown.total, 2)
    }

    func testOlderRuntimeShowsNothing() async {
        let model = ReadySequenceModel(fetch: { nil }, markSeen: { _ in })
        await model.load()
        XCTAssertEqual(model.phase, .idle)
    }

    // MARK: Seen marker

    func testSeenPostedWithNewestSeqWhenEverythingAnswered() async throws {
        var posted: [Int] = []
        let model = ReadySequenceModel(
            fetch: { self.inbox(["a", "b"], newest: 7) },
            markSeen: { posted.append($0) },
            approve: { _, _ in nil }
        )
        await model.load()
        await model.answer()
        XCTAssertEqual(model.index, 1)
        await model.answer()
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(posted, [7])
        XCTAssertEqual(model.phase, .caught)
        XCTAssertEqual(model.answered, 2)
    }

    func testSkipPostsSeenToo() async throws {
        var posted: [Int] = []
        let model = ReadySequenceModel(fetch: { self.inbox(["a"], newest: 9) }, markSeen: { posted.append($0) })
        await model.load()
        model.skip()
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(posted, [9])
        XCTAssertEqual(model.skipped, 1)
    }

    func testGoHomeSkipsTheRestAndGlidesAtOnce() async throws {
        var glided: (Bool, Int)?
        var posted: [Int] = []
        let model = ReadySequenceModel(fetch: { self.inbox(["a", "b", "c"], newest: 3) }, markSeen: { posted.append($0) })
        model.onGlide = { glided = ($0, $1) }
        await model.load()
        model.goHome()
        try await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertEqual(model.phase, .home)
        XCTAssertEqual(posted, [3])
        XCTAssertEqual(glided?.0, false)
        XCTAssertEqual(glided?.1, 3)
    }

    func testDoesNotShowAgainForTheSameSeqButDoesForANewerOne() async {
        var newest = 2
        let model = ReadySequenceModel(fetch: { self.inbox(["a"], newest: newest, seen: 0) }, markSeen: { _ in })
        await model.load()
        model.goHome()
        XCTAssertEqual(model.phase, .home)
        // The seen post may fail offline: the same seq still must not re-show.
        await model.load()
        XCTAssertNotEqual(model.phase, .feed)
        newest = 3
        await model.load()
        XCTAssertEqual(model.phase, .feed)
    }

    func testFailedApproveStaysOnCardWithError() async {
        struct Boom: Error {}
        let model = ReadySequenceModel(fetch: { self.inbox(["a"]) }, markSeen: { _ in }, approve: { _, _ in throw Boom() })
        await model.load()
        await model.answer()
        XCTAssertEqual(model.index, 0)
        XCTAssertNotNil(model.error)
        XCTAssertEqual(model.phase, .feed)
    }

    // MARK: Trusted-host wire compatibility and source provenance (D2 I1)

    func testKernelTrustHostSurvivesBothApprovalDecodersAndOlderRequestsStillDecode() throws {
        let ready = v2Item("k", kind: "kernel_approval", answer: "resolve",
                           extra: ",\"kernel\":{\"requestId\":\"rq1\",\"trustHost\":\"docs.example.com\"}")
        XCTAssertEqual(ready.kernel?.trustHost, "docs.example.com")
        let old = v2Item("old", kind: "kernel_approval", answer: "resolve",
                         extra: ",\"kernel\":{\"requestId\":\"rq2\"}")
        XCTAssertEqual(old.kernel?.requestId, "rq2")
        XCTAssertNil(old.kernel?.trustHost)
        let approval = try JSONDecoder().decode(KernelApproval.self, from: Data(#"{"runtimeId":"computer-a","kernel":{"requestId":"rq1","trustHost":"docs.example.com"}}"#.utf8))
        XCTAssertEqual(approval.kernel.trustHost, "docs.example.com")
        let oldApproval = try JSONDecoder().decode(KernelApproval.self, from: Data(#"{"runtimeId":"computer-a","kernel":{"requestId":"rq2"}}"#.utf8))
        XCTAssertEqual(oldApproval.requestId, "rq2")
        XCTAssertNil(oldApproval.kernel.trustHost)
    }

    /// Regression: a Ready response must never assert which computer supplied it.
    /// That identity is captured from the transport, so a stale card cannot trust another box.
    func testReadyJSONCannotSupplyTrustSourceIdentity() throws {
        let ready = try XCTUnwrap(InboxClient.parseReady(Data(#"{"items":[],"ready":{"count":0,"newestSeq":1,"seenSeq":0},"kinds":[],"runtimeId":"another-computer","runtimeOwnerId":"another-person"}"#.utf8)))
        XCTAssertNil(ready.runtimeId)
        XCTAssertNil(ready.runtimeOwnerId)
    }

    // MARK: App model context

    func testAppContextReplacesPerAppAndStripsBack() {
        let store = AppModelContextStore.shared
        store.set(key: "k", appName: "Board", text: "Selected: Task 1")
        store.set(key: "k", appName: "Board", text: "Selected: Task 2")
        let wrapped = store.wrap("hello")
        XCTAssertTrue(wrapped.contains("Selected: Task 2"))
        XCTAssertFalse(wrapped.contains("Task 1"))
        XCTAssertEqual(AppModelContextStore.strip(wrapped), "hello")
        store.clear(key: "k")
        XCTAssertEqual(store.wrap("hello"), "hello")
    }

    func testFormatCutsLongText() {
        let long = String(repeating: "x", count: AppModelContextStore.perAppMax + 10)
        let value = JSONValue.object(["content": .array([.object(["type": .string("text"), "text": .string(long)])])])
        XCTAssertTrue(AppModelContextStore.format(value).contains("more characters not shown"))
    }
}
