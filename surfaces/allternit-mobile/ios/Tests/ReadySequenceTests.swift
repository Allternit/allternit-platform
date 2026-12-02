import XCTest
@testable import Allternit

/// Ready for you (OpenUI channels step 21): the show rule, the seen marker, and the
/// app model-context block. Written, not run here (the build train runs them).
@MainActor
final class ReadySequenceTests: XCTestCase {
    private func item(_ id: String, kind: String = "ready_action", seq: Int = 1) -> InboxItem {
        let json = """
        {"id":"\(id)","kind":"\(kind)","botId":"b","botName":"Gizzi","summary":"Draft","at":"2026-12-01T10:00:00Z",
         "primary":{"action":"approve","label":"Send"},"actions":["approve","dismiss","snooze"],"readySeq":\(seq),"contentHash":"h-\(id)"}
        """
        return try! JSONDecoder().decode(InboxItem.self, from: Data(json.utf8))
    }

    private func inbox(_ ids: [String], count: Int? = nil, newest: Int = 5, seen: Int = 0) -> ReadyInbox {
        ReadyInbox(items: ids.map { item($0) }, counts: ReadyCounts(count: count ?? ids.count, newestSeq: newest, seenSeq: seen))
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
