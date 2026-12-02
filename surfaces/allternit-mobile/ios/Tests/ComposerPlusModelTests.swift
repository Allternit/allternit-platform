import XCTest
@testable import Allternit

/// The + sheet and chat ⋯ menu rules (phone calm pass step 22, contract C2):
/// which page the sheet opens on, the Computer row's value for each chip
/// state, and that the old + items stay reachable from the ⋯ menu.
final class ComposerPlusModelTests: XCTestCase {

    // MARK: - Opening page

    func testOpensOnTheGroupedListByDefault() {
        XCTAssertEqual(ComposerPlusPage.initial(openPermission: false, openComputer: false), .root)
        XCTAssertEqual(ComposerPlusPage.root.title, "Add to chat")
    }

    func testPermissionWinsOverComputer() {
        XCTAssertEqual(ComposerPlusPage.initial(openPermission: true, openComputer: true), .permission)
        XCTAssertEqual(ComposerPlusPage.initial(openPermission: false, openComputer: true), .computer)
    }

    func testPermissionPageNeedsAChatThatShowsIt() {
        // A bot thread has no permission choice: the sheet opens on the list.
        XCTAssertEqual(ComposerPlusPage.initial(openPermission: true, openComputer: false, permissionAvailable: false), .root)
    }

    // MARK: - Computer row value

    func testComputerRowNamesTheComputerWhenOneAnswers() {
        XCTAssertEqual(computerRowValue(.hidden, activeName: "Studio MacBook"), "Studio MacBook")
        XCTAssertEqual(computerRowValue(.hidden, activeName: nil), "Connected")
        XCTAssertEqual(computerRowValue(.hidden, activeName: ""), "Connected")
    }

    func testComputerRowReadsEachChipState() {
        let noComputer = computerChipState(ComputerChipInput(runtimeAvailable: false))
        let cantReach = computerChipState(ComputerChipInput(runtimeAvailable: false, paired: true))
        let waking = computerChipState(ComputerChipInput(waking: true, paired: true))
        let gate = computerChipState(ComputerChipInput(gate: true, runtimeAvailable: false))
        XCTAssertEqual(computerRowValue(noComputer, activeName: "Mac"), "No computer")
        XCTAssertEqual(computerRowValue(cantReach, activeName: "Mac"), "Can't reach")
        XCTAssertEqual(computerRowValue(waking, activeName: "Mac"), "Waking…")
        XCTAssertEqual(computerRowValue(gate, activeName: nil), "Connect")
    }

    func testComputerTextHasNoDigits() {
        let all = ["noComputer", "cantReach", "waking", "gate", "starting", "suspended", "runway"]
            .compactMap(computerChipFixture)
            .map { computerRowValue($0, activeName: nil) }
        XCTAssertEqual(all.count, 7)
        for value in all {
            XCTAssertNil(value.rangeOfCharacter(from: .decimalDigits), value)
        }
        for status in ["online", "busy", "offline", "error"] {
            XCTAssertNil(computerStatusLabel(status: status, wakeable: false).rangeOfCharacter(from: .decimalDigits))
        }
    }

    func testComputerStatusWords() {
        XCTAssertEqual(computerStatusLabel(status: "online", wakeable: false), "Online")
        XCTAssertEqual(computerStatusLabel(status: "offline", wakeable: false), "Offline")
        XCTAssertEqual(computerStatusLabel(status: "offline", wakeable: true), "Asleep · wakes when you send")
    }

    // MARK: - Chat ⋯ menu

    func testNewChatMenuKeepsTheItemsThatLeftThePlusSheet() {
        let items = chatMenuItems(ChatMenuInput(hasBrain: true))
        XCTAssertEqual(items, [.runOnPhone, .captureToBrain])
    }

    func testSavedChatAddsShareSaveAndArchive() {
        let items = chatMenuItems(ChatMenuInput(hasSession: true, hasMessages: true, pinned: false, hasBrain: true))
        XCTAssertEqual(items, [.runOnPhone, .captureToBrain, .shareLink, .pin, .saveTestCase, .archive])
        let pinned = chatMenuItems(ChatMenuInput(hasSession: true, hasMessages: true, pinned: true, hasBrain: false))
        XCTAssertEqual(pinned, [.runOnPhone, .shareLink, .unpin, .saveTestCase, .archive])
    }

    func testSaveTestCaseNeedsASavedChatWithMessages() {
        XCTAssertFalse(chatMenuItems(ChatMenuInput(hasSession: false, hasMessages: true)).contains(.saveTestCase))
        XCTAssertFalse(chatMenuItems(ChatMenuInput(hasSession: true, hasMessages: false)).contains(.saveTestCase))
        let items = chatMenuItems(ChatMenuInput(hasSession: true, hasMessages: true))
        XCTAssertEqual(items.firstIndex(of: .saveTestCase), items.firstIndex(of: .archive).map { $0 - 1 })
    }

    func testArtifactSessionHasNoPhoneRun() {
        let items = chatMenuItems(ChatMenuInput(hasSession: true, hasMessages: false, allowsPhoneRun: false))
        XCTAssertEqual(items, [.pin, .archive])
    }

    // MARK: - Upload on attach (phone uploads I1)

    @MainActor
    func testSendReusesAnUploadedFile() async throws {
        let network = FakeUploadNetwork()
        let store = AttachmentStore()
        store.bind(network.uploader)
        let photo = Self.photo()
        store.add(photo)
        try await Self.waitUntil { store.attachments.first?.uploadState == .uploaded(url: "https://files.test/1/a.png") }

        let url = try await store.uploadedURL(for: photo)
        XCTAssertEqual(url, "https://files.test/1/a.png")
        let requests = await network.requests
        XCTAssertEqual(requests, ["a.png"])
    }

    @MainActor
    func testSendWaitsForTheUploadInFlightAfterTheStripClears() async throws {
        let network = FakeUploadNetwork(holding: true)
        let store = AttachmentStore()
        store.bind(network.uploader)
        let photo = Self.photo()
        store.add(photo)
        try await Self.waitUntil { await network.requests.count == 1 }
        XCTAssertEqual(store.attachments.first?.uploadState, .uploading)

        store.clear() // Send empties the strip before it awaits the upload.
        async let sent = store.uploadedURL(for: photo)
        await network.release()
        let url = try await sent
        XCTAssertEqual(url, "https://files.test/1/a.png")
        let requests = await network.requests
        XCTAssertEqual(requests, ["a.png"])
    }

    @MainActor
    func testFailedUploadRetriesFromTheButtonAndFromSend() async throws {
        let network = FakeUploadNetwork(failures: 2)
        let store = AttachmentStore()
        store.bind(network.uploader)
        let photo = Self.photo()
        store.add(photo)
        try await Self.waitUntil { if case .failed = store.attachments.first?.uploadState { return true }; return false }

        store.retry(id: photo.id)
        try await Self.waitUntil { if case .failed = store.attachments.first?.uploadState, await network.requests.count == 2 { return true }; return false }

        // Send uploads a failed file once more itself.
        let url = try await store.uploadedURL(for: photo)
        XCTAssertEqual(url, "https://files.test/3/a.png")
        XCTAssertEqual(store.attachments.first?.uploadState, .uploaded(url: url))
    }

    @MainActor
    func testSendFailsWhenItsOwnUploadFails() async throws {
        let network = FakeUploadNetwork(failures: 2)
        let store = AttachmentStore()
        store.bind(network.uploader)
        let photo = Self.photo()
        store.add(photo)
        do {
            _ = try await store.uploadedURL(for: photo)
            XCTFail("the second failure must fail the send")
        } catch {}
        // A failed send puts the file back, still failed, for the retry button.
        store.clear()
        store.restore([photo])
        if case .failed = store.attachments.first?.uploadState {} else { XCTFail("restored as \(String(describing: store.attachments.first?.uploadState))") }
    }

    @MainActor
    func testRemoveStopsTheUpload() async throws {
        let network = FakeUploadNetwork(holding: true)
        let store = AttachmentStore()
        store.bind(network.uploader)
        let photo = Self.photo()
        store.add(photo)
        try await Self.waitUntil { await network.requests.count == 1 }

        store.remove(id: photo.id)
        await network.release()
        try await Self.waitUntil { await network.cancelled == 1 }
        let finished = await network.finished
        XCTAssertEqual(finished, 0)
        XCTAssertTrue(store.attachments.isEmpty)
    }

    @MainActor
    func testNewComputerPutsUploadedFilesBackToPendingAndUploadsThere() async throws {
        let first = FakeUploadNetwork(host: "first")
        let second = FakeUploadNetwork(host: "second")
        let store = AttachmentStore()
        store.bind(first.uploader)
        let photo = Self.photo()
        store.add(photo)
        try await Self.waitUntil { store.attachments.first?.uploadState == .uploaded(url: "https://first/1/a.png") }

        store.bind(nil)
        XCTAssertEqual(store.attachments.first?.uploadState, .pending)

        store.bind(second.uploader)
        let url = try await store.uploadedURL(for: photo)
        XCTAssertEqual(url, "https://second/1/a.png")
    }

    @MainActor
    func testDirectRouteKeepsFilesPendingUntilSend() async throws {
        let network = FakeUploadNetwork()
        let store = AttachmentStore()
        store.bind(AttachmentUploader(upload: network.uploader.upload, uploadsEarly: { false }))
        let photo = Self.photo()
        store.add(photo)
        XCTAssertEqual(store.attachments.first?.uploadState, .pending)
        let requests = await network.requests
        XCTAssertTrue(requests.isEmpty)
    }

    private static func photo() -> StagedAttachment {
        StagedAttachment(thumbnail: nil, data: Data("png".utf8), filename: "a.png", mediaType: "image/png")
    }

    @MainActor
    private static func waitUntil(_ condition: @MainActor () async -> Bool) async throws {
        for _ in 0..<400 {
            if await condition() { return }
            try await Task.sleep(nanoseconds: 5_000_000)
        }
        XCTFail("timed out")
    }
}

/// The network edge for the upload tests: answers each upload with a URL
/// (`https://<host>/<request number>/<name>`), fails the first `failures`
/// requests, and holds answers while `holding` until `release()`.
private actor FakeUploadNetwork {
    private(set) var requests: [String] = []
    private(set) var finished = 0
    private(set) var cancelled = 0
    private var failures: Int
    private var holding: Bool
    private let host: String
    private var waiting: [CheckedContinuation<Void, Never>] = []

    init(host: String = "files.test", failures: Int = 0, holding: Bool = false) {
        self.host = host
        self.failures = failures
        self.holding = holding
    }

    nonisolated var uploader: AttachmentUploader {
        AttachmentUploader(upload: { [self] name, _, _ in try await self.upload(name) })
    }

    func release() {
        holding = false
        waiting.forEach { $0.resume() }
        waiting = []
    }

    private func upload(_ name: String) async throws -> String {
        requests.append(name)
        let number = requests.count
        if holding { await withCheckedContinuation { waiting.append($0) } }
        if Task.isCancelled { cancelled += 1; throw CancellationError() }
        if failures > 0 {
            failures -= 1
            throw URLError(.notConnectedToInternet)
        }
        finished += 1
        return "https://\(host)/\(number)/\(name)"
    }
}
