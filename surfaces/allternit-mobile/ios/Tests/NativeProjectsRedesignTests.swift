import XCTest
@testable import Allternit

@MainActor
final class NativeProjectsRedesignTests: XCTestCase {
    func testCancelledAndStaleHoldsCannotCommitANewerAction() throws {
        let gate = NativeDeleteIntentGate()
        let cancelled = try XCTUnwrap(gate.begin())
        gate.cancel(cancelled)
        let current = try XCTUnwrap(gate.begin())
        XCTAssertFalse(gate.consume(cancelled))
        XCTAssertTrue(gate.consume(current))
        XCTAssertFalse(gate.consume(current))
    }

    func testOnePendingHoldCannotBeReplacedOrCommittedTwice() throws {
        let gate = NativeDeleteIntentGate()
        let token = try XCTUnwrap(gate.begin())
        XCTAssertNil(gate.begin())
        XCTAssertTrue(gate.consume(token))
        XCTAssertFalse(gate.consume(token))
        XCTAssertNotNil(gate.begin())
    }

    /// The path that was deleted may be a content file path. Restore must use
    /// the server-generated receipt UUID and kind instead of guessing from it.
    func testReceiptProvidesCanonicalRestoreIdentityAndDeadline() throws {
        let data = Data(#"{"id":"file-receipt-uuid","kind":"file","name":"Report","deleted_at":"2026-12-08T12:00:00Z","undo_until":"2026-12-08T12:00:10.000Z","purge_at":"2027-01-07T12:00:00Z"}"#.utf8)
        let receipt = try JSONDecoder().decode(NativeTrashReceipt.self, from: data)
        XCTAssertEqual(receipt.restorePath, "trash/file/file-receipt-uuid/restore")
        XCTAssertEqual(try XCTUnwrap(receipt.undoDeadline).timeIntervalSince(try XCTUnwrap(NativeTrashReceipt.date(receipt.deleted_at))), 10, accuracy: 0.001)
        XCTAssertThrowsError(try JSONDecoder().decode(NativeTrashReceipt.self, from: Data(#"{"success":true}"#.utf8)))
    }

    func testPartialOrLegacyCoverageNeverEnablesEmptyTrash() throws {
        let partial = try JSONDecoder().decode(NativeTrashPage.self, from: Data(#"{"items":[{"id":"a","kind":"project","name":"Local project","purge_at":"2027-01-07T12:00:00Z"}],"next_cursor":null,"coverage":{"local":true,"cloud_spaces":false},"warnings":["Cloud Spaces unavailable"]}"#.utf8))
        XCTAssertEqual(partial.items.first?.name, "Local project")
        XCTAssertFalse(partial.complete)
        XCTAssertEqual(partial.warnings, ["Cloud Spaces unavailable"])
        let legacy = try JSONDecoder().decode(NativeTrashPage.self, from: Data(#"{"items":[],"next_cursor":null}"#.utf8))
        XCTAssertFalse(legacy.complete)
    }
}

extension NativeProjectsRedesignTests {
    private func reviewRuntime() -> APIClient {
        PadStubProtocol.seen = []
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [PadStubProtocol.self]
        return APIClient(baseURL: URL(string: "https://runtime.test/api/v1")!, session: URLSession(configuration: configuration), tokenProvider: { nil })
    }

    func testDriveSearchUsesNumericLimitAndReturnsRealEnvelope() async throws {
        PadStubProtocol.handler = { method, path, body in
            guard method == "POST", path == "/api/v1/drive/mounts/mount-a/search",
                  let data = body,
                  let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
                  object["limit"] is NSNumber,
                  (object["limit"] as? Int) == 20 else { return (400, #"{"error":{"message":"Numeric limit required"}}"#) }
            return (200, #"[{"file_id":"f-a","name":"report.csv","snippet":"Selected source result"}]"#)
        }
        let hits = try await NativeDriveClient(runtime: reviewRuntime()).search("mount-a", query: "report")
        XCTAssertEqual(hits.first?.name, "report.csv")
        XCTAssertEqual(hits.first?.snippet, "Selected source result")
    }

    func testWorkspacePlacementResolvesRegistrationToCanonicalCoworkRow() async throws {
        PadStubProtocol.handler = { method, path, _ in
            switch (method, path) {
            case ("GET", "/api/v1/project-workspaces/code-native-ws"):
                return (200, #"{"projectId":"canonical-cowork","settings":{"nativeId":"native-ws"}}"#)
            case ("GET", "/api/v1/cowork/projects/canonical-cowork"):
                return (200, #"{"project":{"id":"canonical-cowork"}}"#)
            case ("PUT", "/api/v1/projects/canonical-cowork/space"):
                return (200, #"{"id":"canonical-cowork","space_id":"team-a"}"#)
            default: return (404, #"{"error":{"message":"Wrong project identity"}}"#)
            }
        }
        let workspace = WorkspaceLibraryProject(id: "stale-registration-id", nativeId: "native-ws", title: "Code project", description: nil,
                                                directory: nil, createdAt: nil, updatedAt: nil, status: nil)
        let project = LibraryProject(mode: .code, nativeId: "native-ws", title: "Code project", description: nil, isFavorite: false,
                                     isArchived: false, updatedAt: nil, createdAt: nil, countLine: "", waiting: 0, working: 0,
                                     cowork: nil, bot: nil, workspace: workspace)
        let runtime = reviewRuntime()
        let client = NativeSpacesClient(runtime: runtime)
        let canonical = try await client.canonicalProjectId(project, runtime: runtime)
        XCTAssertEqual(canonical, "canonical-cowork")
        try await client.place(project, spaceId: "team-a")
    }
}

extension NativeProjectsRedesignTests {
    func testDeferredDeleteCancelsBeforeAnySideEffectAndCannotCommitTwice() {
        let deadline = Date(timeIntervalSince1970: 100)
        let cancelled = NativeDeferredDeleteIntent(identity: "account-a|runtime-a", deadline: deadline)
        cancelled.cancel()
        XCTAssertFalse(cancelled.consume(identity: "account-a|runtime-a", now: deadline.addingTimeInterval(20)))
        let intent = NativeDeferredDeleteIntent(identity: "account-a|runtime-a", deadline: deadline)
        XCTAssertFalse(intent.consume(identity: "account-a|runtime-a", now: deadline.addingTimeInterval(-1)))
        XCTAssertTrue(intent.consume(identity: "account-a|runtime-a", now: deadline))
        XCTAssertFalse(intent.consume(identity: "account-a|runtime-a", now: deadline.addingTimeInterval(1)))
    }

    func testDeferredDeleteContextChangeCancelsRatherThanRetargets() {
        let deadline = Date(timeIntervalSince1970: 100)
        let intent = NativeDeferredDeleteIntent(identity: "session-a|runtime-a", deadline: deadline)
        XCTAssertFalse(intent.consume(identity: "session-b|runtime-b", now: deadline))
        XCTAssertFalse(intent.consume(identity: "session-a|runtime-a", now: deadline.addingTimeInterval(1)))
    }

    func testMountedCitationHasSeparateSourceAndExactTextHash() throws {
        let text = "first\nsecond\nthird"
        let digest = MountedDriveCitationReference.digest(text)
        let reference = try XCTUnwrap(MountedDriveCitationReference(ref: "file:gdrive:original-runtime:mount-a:file-a:" + digest))
        let citation = FileCitation(ref: "file:gdrive:original-runtime:mount-a:file-a:" + digest, start: 2, end: 3)
        let document = NativeDriveText(name: "report.txt", text: text, truncated: false)
        guard case .verified(let name, let lines) = reference.evaluate(document, citation: citation) else { return XCTFail("Expected exact cited lines") }
        XCTAssertEqual(name, "report.txt")
        XCTAssertEqual(lines.map(\.text), ["second", "third"])
        XCTAssertEqual(lines.map(\.number), [2, 3])
        guard case .googleDrive(let source)? = CitationAttachments.source(for: citation.ref) else { return XCTFail("Virtual mount must never be a Files engine source") }
        XCTAssertEqual(source.runtimeId, "original-runtime")
        XCTAssertEqual(source.noWakeReadPath, "/api/v1/files/v2/drive/mounts/mount-a/files/file-a/text")
        guard case .drive(let id, _)? = CitationAttachments.source(for: "file:drive:ordinary-item") else { return XCTFail("Preserve ordinary Files citations") }
        XCTAssertEqual(id, "ordinary-item")
    }

    func testMountedCitationChangedTextDoesNotBecomeCitedLines() throws {
        let ref = "file:gdrive:original:mount:file:" + MountedDriveCitationReference.digest("old content")
        let reference = try XCTUnwrap(MountedDriveCitationReference(ref: ref))
        let result = reference.evaluate(NativeDriveText(name: "note.txt", text: "different content", truncated: false), citation: FileCitation(ref: ref, start: 1, end: nil))
        guard case .changed(let latest) = result else { return XCTFail("Changed text must not verify old line numbers") }
        XCTAssertEqual(latest.text, "different content")
    }

    func testMountedCitationRejectsMetadataAndOutOfBoundsLines() throws {
        let text = "one line"
        let ref = "file:gdrive:original:mount:file:" + MountedDriveCitationReference.digest(text)
        let reference = try XCTUnwrap(MountedDriveCitationReference(ref: ref))
        guard case .unavailable = reference.evaluate(NativeDriveText(name: "report.txt", text: text, truncated: true), citation: FileCitation(ref: ref, start: 2, end: nil)) else { return XCTFail("Missing bounded lines cannot verify") }
        let notice = "No document content was read."
        let noticeRef = "file:gdrive:original:mount:file:" + MountedDriveCitationReference.digest(notice)
        let metadata = try XCTUnwrap(MountedDriveCitationReference(ref: noticeRef))
        guard case .unavailable = metadata.evaluate(NativeDriveText(name: "note.txt", text: notice, truncated: false), citation: FileCitation(ref: noticeRef, start: 1, end: nil)) else { return XCTFail("Metadata is not factual source content") }
        XCTAssertNil(MountedDriveCitationReference(ref: "file:gdrive:original:mount:file:bad-hash"))
    }

    func testDesktopLocalCitationCannotBeGuessedOnPhone() async throws {
        let reference = try XCTUnwrap(MountedDriveCitationReference(ref: "file:gdrive:local:mount:file:" + MountedDriveCitationReference.digest("text")))
        do { _ = try await MountedDriveCitationRead.read(reference); XCTFail("Desktop local must fail closed before a network lookup") }
        catch let error as APIError { XCTAssertEqual(error.httpStatus, 409) }
    }
}

private final class ReviewAuthIdentityBox: @unchecked Sendable {
    private let lock = NSLock()
    private var value = NativeAccountSessionIdentity(userId: "owner", sessionId: "starting-session")
    func read() -> NativeAccountSessionIdentity { lock.lock(); defer { lock.unlock() }; return value }
    func switchSession() { lock.lock(); value = .init(userId: "owner", sessionId: "different-session"); lock.unlock() }
}

extension NativeProjectsRedesignTests {
    func testUnauthorizedReplyCannotRenewUnderAChangedStartingSession() async throws {
        let identity = ReviewAuthIdentityBox()
        PadStubProtocol.handler = { _, _, _ in
            identity.switchSession()
            return (401, #"{"error":{"message":"Session expired"}}"#)
        }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [PadStubProtocol.self]
        let client = APIClient(baseURL: URL(string: "https://runtime.test/api/v1")!, session: URLSession(configuration: configuration),
                               tokenProvider: { "starting-token" }, identityProvider: { identity.read() })
        do { let _: [String: String] = try await client.get(path: "owner-only"); XCTFail("A new sign-in session must not renew and replay this old request") }
        catch is CancellationError { /* Expected: stopped before global auth recovery/replay. */ }
    }
}

extension NativeProjectsRedesignTests {
    func testMountedCitationHashesExactUTF8WithoutNormalizingLineEndings() throws {
        XCTAssertEqual(MountedDriveCitationReference.digest("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        let text = "first\r\nsecond"
        let ref = "file:gdrive:original:mount:file:" + MountedDriveCitationReference.digest(text)
        let reference = try XCTUnwrap(MountedDriveCitationReference(ref: ref))
        guard case .verified(_, let lines) = reference.evaluate(NativeDriveText(name: "data.txt", text: text, truncated: false), citation: FileCitation(ref: ref, start: 2, end: nil)) else { return XCTFail("Verify exact UTF8 before displaying lines") }
        XCTAssertEqual(lines.first?.text, "second")
        guard case .changed = reference.evaluate(NativeDriveText(name: "data.txt", text: "first\nsecond", truncated: false), citation: FileCitation(ref: ref, start: 2, end: nil)) else { return XCTFail("Line-ending changes are changes to cited text") }
    }
}
