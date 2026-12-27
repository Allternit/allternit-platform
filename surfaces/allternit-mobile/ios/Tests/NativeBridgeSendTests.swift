import CryptoKit
import XCTest
@testable import Allternit

/// Native Bridge send lane and text review (plan I5; contract
/// CONTRACT-native-bridge-2026-12-04 §2, §3.3, §4). Real store on a temp
/// folder; only the compose sheet (a system edge) is replaced.
@MainActor
final class NativeBridgeSendTests: XCTestCase {
    private var folder: URL!
    private var store: MessageStore!
    private var defaults: UserDefaults!
    private var composer: FakeComposer!
    private var executor: SendExecutor!
    /// What the send shortcut got, one entry per time it asked.
    private var handed: [[QueuedText]] = []
    private let bot = NativeCaller(principal: "bot:helper")!

    /// Stands in for `MFMessageComposeViewController` (needs a device and a person).
    @MainActor final class FakeComposer: MessageComposing {
        var answer: ComposeOutcome = .sent
        var opened: [(recipient: String, body: String)] = []
        func compose(recipient: String, body: String) async -> ComposeOutcome {
            opened.append((recipient, body))
            return answer
        }
        func dismissOpenSheet() -> Bool { false }
    }

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("nb-send-\(UUID().uuidString)", isDirectory: true)
        store = MessageStore(directory: folder, keyProvider: StaticMessageKeyProvider(key: SymmetricKey(size: .bits256)))
        defaults = UserDefaults(suiteName: "nb-send-\(UUID().uuidString)")
        composer = FakeComposer()
        executor = SendExecutor(store: store, composer: composer, defaults: defaults)
    }

    override func tearDown() async throws {
        store.close()
        try? FileManager.default.removeItem(at: folder)
    }

    private func importRows(_ rows: [[String: Any]]) throws {
        let data = try JSONSerialization.data(withJSONObject: ["version": 1, "mode": "manual", "messages": rows])
        _ = try MessageImporter(store: store).importPayload(data)
    }

    private func chat() throws -> StoredConversation {
        try importRows([[
            "conversation": "+16125550100", "conversation_title": "Samantha Rivers", "service": "iMessage",
            "date": MessageTime.iso(Date().addingTimeInterval(-3600)), "from_me": false,
            "sender": "+16125550100", "body": "are we still on?", "id": "in-1",
        ]])
        return try XCTUnwrap(store.conversations(sharedOnly: false).first)
    }

    private func params(_ c: StoredConversation, body: String = "Yes, see you at 7", hashBody: String? = nil,
                        key: String = "idem-1", expires: Date = Date().addingTimeInterval(600)) -> [String: Any] {
        [
            "job_id": "pmj_\(key)", "conversation_id": c.id, "body": body,
            "payload_hash": MessagePayloadHash.compute(conversationId: c.id, body: hashBody ?? body),
            "idempotency_key": key, "is_group": false, "expires_at": MessageTime.iso(expires),
        ]
    }

    private func code(_ work: () async throws -> Any) async -> String? {
        do { _ = try await work(); return nil } catch let e as AppPhoneRPCError { return e.code } catch { return "other" }
    }

    // MARK: - Executor

    func testPayloadHashMatchesTheContract() {
        // SHA-256("phone.messages.send/v1\0c_1\0hi"), computed independently.
        var data = Data("phone.messages.send/v1".utf8); data.append(0); data.append(Data("c_1".utf8)); data.append(0); data.append(Data("hi".utf8))
        let expected = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        XCTAssertEqual(MessagePayloadHash.compute(conversationId: "c_1", body: "hi"), expected)
        XCTAssertTrue(MessagePayloadHash.isWellFormed(expected))
    }

    func testHashMismatchRefusesAndNothingIsSent() async throws {
        let c = try chat()
        let edited = params(c, body: "Yes, and bring cash", hashBody: "Yes, see you at 7")
        let refused = await code { try await self.executor.execute(params: edited, caller: self.bot, conversation: c) }
        XCTAssertEqual(refused, "changed")
        XCTAssertTrue(composer.opened.isEmpty, "no compose sheet for a text that was not approved")
        XCTAssertTrue(executor.jobs().isEmpty, "a refused text leaves no claim")
    }

    func testReplayReturnsTheFirstOutcomeAndNeverSendsTwice() async throws {
        let c = try chat()
        let first = try await executor.execute(params: params(c), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(first?["outcome"] as? String, "submitted_to_os")
        XCTAssertEqual(composer.opened.map(\.recipient), ["+16125550100"])
        XCTAssertEqual(composer.opened.map(\.body), ["Yes, see you at 7"])

        let replay = try await executor.execute(params: params(c), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(replay?["outcome"] as? String, "submitted_to_os")
        XCTAssertEqual(composer.opened.count, 1)

        let reused = await code { try await self.executor.execute(params: self.params(c, body: "Other text"), caller: self.bot, conversation: c) }
        XCTAssertEqual(reused, "changed")
        XCTAssertEqual(composer.opened.count, 1)
    }

    func testExpiredApprovalSendsNothing() async throws {
        let c = try chat()
        let late = await code {
            try await self.executor.execute(params: self.params(c, expires: Date().addingTimeInterval(-1)), caller: self.bot, conversation: c)
        }
        XCTAssertEqual(late, "expired")
        XCTAssertTrue(composer.opened.isEmpty)
    }

    func testConfirmedSentOnlyAfterAnImportFindsTheOutgoingText() async throws {
        let c = try chat()
        _ = try await executor.execute(params: params(c), caller: bot, conversation: c)
        let before = try await executor.status(params: ["job_id": "pmj_idem-1"], caller: bot) as? [String: Any]
        XCTAssertEqual(before?["outcome"] as? String, "submitted_to_os")
        XCTAssertEqual((before?["evidence"] as? [String: Any])?["found_outgoing"] as? Bool, false)

        // A different outgoing text is not evidence.
        try importRows([["conversation": "+16125550100", "service": "iMessage", "date": MessageTime.iso(Date()),
                         "from_me": true, "sender": "me", "body": "something else", "id": "out-0"]])
        let still = try await executor.status(params: ["job_id": "pmj_idem-1"], caller: bot) as? [String: Any]
        XCTAssertEqual(still?["outcome"] as? String, "submitted_to_os")

        try importRows([["conversation": "+16125550100", "service": "iMessage", "date": MessageTime.iso(Date()),
                         "from_me": true, "sender": "me", "body": "Yes, see you at 7", "id": "out-1"]])
        let after = try await executor.status(params: ["job_id": "pmj_idem-1"], caller: bot) as? [String: Any]
        XCTAssertEqual(after?["outcome"] as? String, "confirmed_sent")
        XCTAssertEqual((after?["evidence"] as? [String: Any])?["found_outgoing"] as? Bool, true)

        // Another agent cannot read this job.
        let other = NativeCaller(principal: "bot:other")!
        let foreign = try await executor.status(params: ["job_id": "pmj_idem-1"], caller: other) as? [String: Any]
        XCTAssertEqual(foreign?["outcome"] as? String, "unknown")
    }

    func testComposeSheetCancelAndFailMapToOutcomes() async throws {
        let c = try chat()
        composer.answer = .cancelled
        let cancelled = try await executor.execute(params: params(c, key: "k-cancel"), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(cancelled?["outcome"] as? String, "cancelled")
        composer.answer = .failed
        let failed = try await executor.execute(params: params(c, key: "k-fail"), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(failed?["outcome"] as? String, "failed")
        composer.answer = .unavailable("not_in_front")
        let away = await code { try await self.executor.execute(params: self.params(c, key: "k-away"), caller: self.bot, conversation: c) }
        XCTAssertEqual(away, "confirmation_required")
        XCTAssertNil(executor.jobs().first { $0.idempotencyKey == "k-away" }, "nothing went out, so the key stays free")
    }

    // MARK: - Send shortcut queue

    func testTheSendShortcutGetsATextOnceEvenWhenItRunsTwice() async throws {
        let c = try chat()
        executor.shortcutQueueInstalled = true
        executor.isShortcutKnown = { true }
        // Two runs take the texts and neither reports back; then the run times out.
        executor.runShortcut = { [unowned self] _, _ in
            self.handed = [self.executor.takeTexts(), self.executor.takeTexts()]
            return ["ok": false, "detail": ["error": "timeout"]]
        }
        let result = try await executor.execute(params: params(c), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(handed.map { $0.map(\.body) }, [["Yes, see you at 7"], []])
        XCTAssertEqual(result?["outcome"] as? String, "unknown", "it may have gone")
        XCTAssertTrue(composer.opened.isEmpty, "a text that may have gone is not offered again")
    }

    func testATextTheShortcutNeverTookGoesToTheComposeSheet() async throws {
        let c = try chat()
        executor.shortcutQueueInstalled = true
        executor.isShortcutKnown = { true }
        executor.runShortcut = { _, _ in ["ok": false, "detail": ["error": "shortcut_not_installed"]] }
        _ = try await executor.execute(params: params(c), caller: bot, conversation: c)
        XCTAssertEqual(composer.opened.count, 1)
        XCTAssertTrue(executor.takeTexts().isEmpty)
    }

    func testAnApprovalThatRunsOutWhileQueuedIsNotHandedOut() async throws {
        let c = try chat()
        executor.shortcutQueueInstalled = true
        executor.isShortcutKnown = { true }
        executor.runShortcut = { [unowned self] _, _ in
            self.executor.now = { Date().addingTimeInterval(700) }
            self.handed = [self.executor.takeTexts()]
            return ["ok": true]
        }
        let refused = await code { try await self.executor.execute(params: self.params(c), caller: self.bot, conversation: c) }
        XCTAssertEqual(refused, "expired")
        XCTAssertEqual(handed.map(\.count), [0])
        XCTAssertTrue(composer.opened.isEmpty)
    }

    func testCancelBeforeExecuteMeansTheTextNeverOpens() async throws {
        let c = try chat()
        let cancel = try await executor.cancel(params: ["job_id": "pmj_idem-1"], caller: bot) as? [String: Any]
        XCTAssertEqual(cancel?["cancelled"] as? Bool, true)
        let late = try await executor.execute(params: params(c), caller: bot, conversation: c) as? [String: Any]
        XCTAssertEqual(late?["outcome"] as? String, "cancelled")
        XCTAssertTrue(composer.opened.isEmpty)
    }

    // MARK: - Text review sheet (409 / 429 handling)

    func testReviewSheetReadsEveryRefusal() {
        XCTAssertEqual(TextSendApproveError.from(status: 409, code: "changed", message: nil), .changed)
        XCTAssertEqual(TextSendApproveError.from(status: 409, code: "expired", message: nil), .expired)
        XCTAssertEqual(TextSendApproveError.from(status: 409, code: "review_required", message: nil), .reviewRequired)
        XCTAssertEqual(TextSendApproveError.from(status: 429, code: nil, message: nil), .rateLimited)
        XCTAssertEqual(TextSendApproveError.from(status: 429, code: "rate_limited", message: nil), .rateLimited)
        XCTAssertEqual(TextSendApproveError.from(status: 409, code: nil, message: nil), .changed)
        XCTAssertEqual(TextSendApproveError.from(status: 404, code: nil, message: nil), .alreadyHandled)

        XCTAssertEqual(TextSendReview.phase(for: .changed), .changed)
        XCTAssertEqual(TextSendReview.phase(for: .expired), .expired)
        XCTAssertEqual(TextSendReview.phase(for: .reviewRequired), .reviewRequired)
        XCTAssertEqual(TextSendReview.phase(for: .rateLimited), .rateLimited)
        XCTAssertNil(TextSendReview.phase(for: .other("boom")))
        // Every refusal says plainly that nothing was sent or what to do.
        XCTAssertTrue(TextSendApproveError.expired.errorDescription!.contains("Nothing was sent"))
        XCTAssertTrue(TextSendApproveError.rateLimited.errorDescription!.contains("5 texts"))
    }

    func testCountdown() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        XCTAssertEqual(TextSendReview.timeLeft(until: now.addingTimeInterval(724), now: now), "12:04 left to answer")
        XCTAssertTrue(TextSendReview.timeLeft(until: now, now: now).hasPrefix("Ran out of time"))
    }

    func testTextHoldDecodesAsReviewOnly() throws {
        let json = """
        {"id":"approval:ap_1","kind":"approval","botId":"b1","botName":"Helper","summary":"A text is waiting for you",
         "at":"2026-12-05T10:00:00Z","primary":{"action":"approve","label":"Approve"},"actions":["approve","deny"],
         "subkind":"text_send","approveInline":false,"payloadHash":"\(String(repeating: "a", count: 64))",
         "expiresAt":"2026-12-05T10:30:00Z","provenance":{"trust":"stranger","tainted":true,"source":"phone_messages","reads":3},
         "detail":{"textSend":{"jobId":"pmj_1","conversationId":"c_1","conversationTitle":"Samantha Rivers","isGroup":false,
         "channel":"imessage","text":"Yes, see you at 7","payloadHash":"\(String(repeating: "a", count: 64))"}}}
        """
        let item = try JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
        XCTAssertTrue(item.isTextSend)
        XCTAssertTrue(item.needsReviewScreen)
        XCTAssertEqual(item.detail?.textSend?.text, "Yes, see you at 7")
        XCTAssertEqual(item.provenance?.tainted, true)
    }

    func testAgentMailIsReviewOrDeclineOnly() throws {
        let json = """
        {"id":"mail:ask_1","kind":"approval","botId":"b1","botName":"Helper","summary":"Helper needs your OK in Gmail. Open it to review.",
         "at":"2026-12-25T10:00:00Z","primary":{"action":"open","label":"Review"},"actions":["dismiss","snooze"],
         "subkind":"mail_send","approveInline":false}
        """
        let item = try JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
        XCTAssertTrue(item.isMailSend)
        XCTAssertEqual(item.webReviewURL?.absoluteString, "https://ai.allternit.com/?allternit_inbox=mail:ask_1")
        XCTAssertTrue(item.needsReviewScreen)
        XCTAssertFalse(item.isDenyOnly)
        XCTAssertFalse(item.approvesInline)
    }

    // MARK: - Notifications never approve a text

    func testNotificationApproveRefusedForTextHoldsAndAccessRequests() {
        XCTAssertFalse(NotificationActions.approveAllowed(category: "APPROVAL_INLINE", data: ["subkind": "text_send"]))
        XCTAssertFalse(NotificationActions.approveAllowed(category: "APPROVAL_INLINE", data: ["subkind": "messages_access"]))
        XCTAssertFalse(NotificationActions.approveAllowed(category: "APPROVAL_INLINE", data: ["approveInline": false]))
        XCTAssertFalse(NotificationActions.approveAllowed(category: NotificationCategoryID.textHold, data: [:]))
        XCTAssertFalse(NotificationActions.approveAllowed(category: "APPROVAL_INLINE", data: ["kind": "approval"]))
        XCTAssertTrue(NotificationActions.approveAllowed(category: "APPROVAL_INLINE", data: ["kind": "approval", "approveInline": true]))
        let textHold = NotificationCategories.all().first { $0.identifier == NotificationCategoryID.textHold }
        XCTAssertEqual(textHold?.actions.map(\.identifier), [NotificationActionID.review.rawValue, NotificationActionID.deny.rawValue])
    }
}
