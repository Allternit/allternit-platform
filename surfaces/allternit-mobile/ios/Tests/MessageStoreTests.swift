import CryptoKit
import XCTest
@testable import Allternit

/// Native Bridge iOS store and Messages provider (plan I1, I2; contract
/// CONTRACT-native-bridge-2026-12-04 §4, §6.1). Real store on a temp folder
/// with a fixed key; no mocks of our own code.
@MainActor
final class MessageStoreTests: XCTestCase {
    private var folder: URL!
    private var store: MessageStore!

    override func setUp() async throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("nb-store-\(UUID().uuidString)", isDirectory: true)
        store = MessageStore(directory: folder, keyProvider: StaticMessageKeyProvider(key: SymmetricKey(size: .bits256)))
    }

    override func tearDown() async throws {
        store.close()
        try? FileManager.default.removeItem(at: folder)
    }

    private func payload(_ rows: [[String: Any]]) -> Data {
        try! JSONSerialization.data(withJSONObject: ["version": 1, "mode": "manual", "messages": rows])
    }

    private func row(_ i: Int, chat: String = "+1 (612) 555-0100", id: String? = nil, body: String? = nil,
                     minute: Int? = nil) -> [String: Any] {
        var r: [String: Any] = [
            "conversation": chat, "conversation_title": "Samantha Rivers", "service": "iMessage",
            "date": MessageTime.iso(Date(timeIntervalSince1970: 1_796_000_000 + Double((minute ?? i) * 60))),
            "from_me": i % 2 == 0, "sender": "+16125550100", "body": body ?? "secret plan number \(i)",
        ]
        if let id { r["id"] = id }
        return r
    }

    // MARK: - I1

    func testRepeatImportAddsNoRows() throws {
        let importer = MessageImporter(store: store)
        let data = payload((0..<30).map { row($0, id: "guid-\($0)") })
        let first = try importer.importPayload(data)
        XCTAssertEqual(first.added, 30)
        let again = try importer.importPayload(data)
        XCTAssertEqual(again.added, 0)
        XCTAssertEqual(again.duplicates, 30)
        XCTAssertEqual(try store.messageCount(), 30)
    }

    func testRepeatImportWithoutSourceIdsKeepsIdenticalTwinsAndAddsNothing() throws {
        let importer = MessageImporter(store: store)
        // Two real "ok" texts in the same second, same sender: two rows.
        let twins = payload([row(1, body: "ok", minute: 5), row(1, body: "ok", minute: 5), row(3)])
        XCTAssertEqual(try importer.importPayload(twins).added, 3)
        // The overlap window brings the same three back.
        let repeatRun = try importer.importPayload(twins)
        XCTAssertEqual(repeatRun.added, 0)
        XCTAssertEqual(repeatRun.duplicates, 3)
        XCTAssertEqual(try store.messageCount(), 3)
    }

    func testMalformedBatchIsRejectedWhole() throws {
        var rows = (0..<10).map { row($0, id: "g\($0)") }
        rows[4]["date"] = "not a date"
        let receipt = try MessageImporter(store: store).importPayload(payload(rows))
        XCTAssertEqual(receipt.added, 0)
        XCTAssertEqual(receipt.rejectedBatch, 0)
        XCTAssertEqual(receipt.rejectedReason, "message 5: missing or unreadable date")
        XCTAssertEqual(try store.messageCount(), 0)
        // Not fresh: the payload did not all go in.
        XCTAssertNil(try store.syncState().lastSyncedAt)
        // The reason never carries message text.
        XCTAssertFalse(receipt.summary.contains("secret"))
    }

    func testLaterBatchMalformedKeepsEarlierBatchesAndCursorBeforeTheGap() throws {
        let size = MessageImporter.batchSize
        var rows = (0..<(size + 10)).map { row($0, id: "g\($0)") }
        rows[size + 3]["from_me"] = "maybe"
        let receipt = try MessageImporter(store: store).importPayload(payload(rows))
        XCTAssertEqual(receipt.added, size)
        XCTAssertEqual(receipt.batchesCommitted, 1)
        XCTAssertEqual(receipt.rejectedBatch, 1)
        XCTAssertEqual(try store.messageCount(), size)
        let lastCommitted = Date(timeIntervalSince1970: 1_796_000_000 + Double((size - 1) * 60))
        XCTAssertEqual(try store.syncState().cursor, lastCommitted)
        XCTAssertEqual(try MessageImporter(store: store).windowStart(), lastCommitted.addingTimeInterval(-MessageImporter.overlap))
    }

    func testFileIsCompleteProtectionExcludedFromBackupAndSealed() throws {
        _ = try MessageImporter(store: store).importPayload(payload([row(1, id: "a", body: "the vault code is 4417")]))
        let attributes = try FileManager.default.attributesOfItem(atPath: store.fileURL.path)
        XCTAssertEqual(attributes[.protectionKey] as? FileProtectionType, .complete)
        let values = try store.fileURL.resourceValues(forKeys: [.isExcludedFromBackupKey])
        XCTAssertEqual(values.isExcludedFromBackup, true)
        store.close()
        // Body, sender and chat key never reach the file in plaintext.
        let raw = try Data(contentsOf: store.fileURL)
        for secret in ["vault code", "4417", "+16125550100", "Samantha"] {
            XCTAssertNil(raw.range(of: Data(secret.utf8)), "\(secret) found on disk")
        }
        // No WAL/SHM side files.
        XCTAssertFalse(FileManager.default.fileExists(atPath: store.fileURL.path + "-wal"))
    }

    func testSearchUsesInMemoryIndexAndOnlyAllowedChats() throws {
        _ = try MessageImporter(store: store).importPayload(payload([
            row(1, chat: "+16125550100", id: "a", body: "dinner at eight"),
            row(2, chat: "+16125550199", id: "b", body: "dinner moved"),
        ]))
        let chats = try store.conversations(sharedOnly: false)
        XCTAssertEqual(chats.count, 2)
        let first = try XCTUnwrap(chats.first { c in try! store.messages(conversationId: c.id, before: nil, limit: 5).first?.body == "dinner at eight" })
        let hits = try store.search("dinn", conversationIds: [first.id], since: nil, until: nil, limit: 10)
        XCTAssertEqual(hits.map(\.snippet), ["dinner at eight"])
        // FTS syntax in a query is plain text, not an operator.
        XCTAssertNoThrow(try store.search("\"dinner\" AND NEAR(", conversationIds: [first.id], since: nil, until: nil, limit: 10))
    }

    // MARK: - I2 provider: grants re-checked on every call

    private func sharedSetup() throws -> (provider: MessagesProvider, shared: String, unshared: String) {
        _ = try MessageImporter(store: store).importPayload(payload([
            row(1, chat: "+16125550100", id: "a", body: "shared chat text"),
            row(2, chat: "+16125550199", id: "b", body: "private chat text"),
        ]))
        let chats = try store.conversations(sharedOnly: false)
        let shared = try XCTUnwrap(chats.first { $0.messageCount == 1 && (try? store.messages(conversationId: $0.id, before: nil, limit: 1).first?.body) == "shared chat text" })
        let unshared = try XCTUnwrap(chats.first { $0.id != shared.id })
        try store.setShared([shared.id], true)
        // The owner allowed this bot on the iPhone (no grant = no access).
        try store.saveGrant(MessageGrant(principal: "bot:helper", canRead: true, canSend: false, canAttachments: false,
                                         conversationIds: nil, updatedAt: Date(), revoked: false))
        let provider = MessagesProvider(store: store)
        provider.syncRequester = { false }
        return (provider, shared.id, unshared.id)
    }

    private func code(_ work: () async throws -> Any) async -> String? {
        do { _ = try await work(); return nil } catch let e as AppPhoneRPCError { return e.code } catch { return "other" }
    }

    func testUnsharedChatIsPermissionDeniedLikeAMissingOne() async throws {
        let (provider, shared, unshared) = try sharedSetup()
        let bot = try XCTUnwrap(NativeCaller(principal: "bot:helper"))
        let page = try await provider.invoke(method: "device.messages.read", params: ["conversation_id": shared], caller: bot) as? [String: Any]
        XCTAssertEqual((page?["messages"] as? [[String: Any]])?.first?["body"] as? String, "shared chat text")

        let unsharedCode = await code { try await provider.invoke(method: "device.messages.read", params: ["conversation_id": unshared], caller: bot) }
        let missingCode = await code { try await provider.invoke(method: "device.messages.read", params: ["conversation_id": "c_nope"], caller: bot) }
        XCTAssertEqual(unsharedCode, "permission_denied")
        XCTAssertEqual(missingCode, "permission_denied")
        let searchCode = await code {
            try await provider.invoke(method: "device.messages.search", params: ["query": "chat", "conversation_ids": [unshared]], caller: bot)
        }
        XCTAssertEqual(searchCode, "permission_denied")
        let list = try await provider.invoke(method: "device.messages.conversations.list", params: [:], caller: bot) as? [String: Any]
        XCTAssertEqual((list?["conversations"] as? [[String: Any]])?.compactMap { $0["id"] as? String }, [shared])
    }

    func testRevokedPrincipalIsPermissionDeniedOnEveryRead() async throws {
        let (provider, shared, _) = try sharedSetup()
        let bot = try XCTUnwrap(NativeCaller(principal: "bot:helper"))
        _ = try await provider.invoke(method: "device.messages.permissions.reduce", params: ["revoke": true], caller: bot)
        for (method, params) in [("device.messages.read", ["conversation_id": shared] as [String: Any]),
                                 ("device.messages.search", ["query": "chat"]),
                                 ("device.messages.conversations.list", [:])] {
            let c = await code { try await provider.invoke(method: method, params: params, caller: bot) }
            XCTAssertEqual(c, "permission_denied", method)
        }
        let grants = try await provider.invoke(method: "device.messages.permissions.get", params: [:], caller: bot) as? [String: Any]
        let grant = (grants?["grants"] as? [[String: Any]])?.first
        XCTAssertEqual(grant?["revoked"] as? Bool, true)
        XCTAssertEqual(grant?["can_read"] as? Bool, false)
    }

    func testReduceNeverWidensAndOutsideClientsNeedAGrant() async throws {
        let (provider, shared, _) = try sharedSetup()
        let bot = try XCTUnwrap(NativeCaller(principal: "bot:helper"))
        let widen = await code { try await provider.invoke(method: "device.messages.permissions.reduce", params: ["can_send": true], caller: bot) }
        XCTAssertEqual(widen, "permission_denied")
        _ = try await provider.invoke(method: "device.messages.permissions.reduce", params: ["remove_conversation_ids": [shared]], caller: bot)
        let narrowed = await code { try await provider.invoke(method: "device.messages.read", params: ["conversation_id": shared], caller: bot) }
        XCTAssertEqual(narrowed, "permission_denied")

        let outside = try XCTUnwrap(NativeCaller(principal: "mcp:some-client"))
        let outsideCode = await code { try await provider.invoke(method: "device.messages.read", params: ["conversation_id": shared], caller: outside) }
        XCTAssertEqual(outsideCode, "permission_denied")
        XCTAssertNil(NativeCaller(principal: "platform:x"))
    }

    /// #3738 let the owner's own agents read every shared chat with no grant
    /// row. Now no grant means no access for every principal kind.
    func testNoGrantMeansNoAccessForEveryPrincipal() async throws {
        let (provider, shared, _) = try sharedSetup()
        for principal in ["bot:other", "workflow:daily", "local:gizzi", "mcp:claude-desktop", "runtime:openclaw"] {
            let caller = try XCTUnwrap(NativeCaller(principal: principal))
            for (method, params) in [("device.messages.read", ["conversation_id": shared] as [String: Any]),
                                     ("device.messages.search", ["query": "chat"]),
                                     ("device.messages.conversations.list", [:])] {
                let c = await code { try await provider.invoke(method: method, params: params, caller: caller) }
                XCTAssertEqual(c, "permission_denied", "\(principal) \(method)")
            }
            let grants = try await provider.invoke(method: "device.messages.permissions.get", params: [:], caller: caller) as? [String: Any]
            XCTAssertEqual((grants?["grants"] as? [Any])?.count, 0, principal)
        }
    }

    /// One open request per app; an app the owner already answered cannot ask again.
    func testAccessRequestRepeatsFromTheSameAppAreIgnored() async throws {
        let (provider, _, _) = try sharedSetup()
        let app = try XCTUnwrap(NativeCaller(principal: "mcp:claude-desktop"))
        let first = try await provider.invoke(method: "device.messages.access.request",
                                              params: ["scopes": ["messages:read"], "reason": "first"], caller: app) as? [String: Any]
        XCTAssertEqual(first?["requested"] as? Bool, true)
        let firstAt = try XCTUnwrap(store.accessRequests().first?.requestedAt)
        _ = try await provider.invoke(method: "device.messages.access.request",
                                      params: ["scopes": ["messages:read", "messages:send"], "reason": "again"], caller: app)
        let requests = try store.accessRequests()
        XCTAssertEqual(requests.count, 1)
        XCTAssertEqual(requests.first?.reason, "first")
        XCTAssertEqual(requests.first?.scopes, ["messages:read"])
        XCTAssertEqual(requests.first?.requestedAt, firstAt)

        // Don't Allow on the iPhone leaves a revoked row; later asks are ignored.
        try store.removeAccessRequest(principal: app.principal)
        try store.saveGrant(MessageGrant(principal: app.principal, canRead: false, canSend: false, canAttachments: false,
                                         conversationIds: [], updatedAt: Date(), revoked: true))
        let after = try await provider.invoke(method: "device.messages.access.request",
                                              params: ["scopes": ["messages:read"]], caller: app) as? [String: Any]
        XCTAssertEqual(after?["requested"] as? Bool, false)
        XCTAssertTrue(try store.accessRequests().isEmpty)
    }

    func testRecipientHandleIsKeptSealedForOneToOneChatsOnly() throws {
        _ = try MessageImporter(store: store).importPayload(payload([
            row(1, chat: "+16125550100", id: "a"),
            ["conversation": "chat8812345", "conversation_title": "Family", "is_group": true, "service": "iMessage",
             "date": MessageTime.iso(Date(timeIntervalSince1970: 1_796_000_000)), "from_me": false,
             "sender": "+16125550111", "body": "group text", "id": "g"],
        ]))
        let chats = try store.conversations(sharedOnly: false)
        let direct = try XCTUnwrap(chats.first { !$0.isGroup })
        let group = try XCTUnwrap(chats.first { $0.isGroup })
        XCTAssertNotNil(try store.recipientHandle(conversationId: direct.id))
        XCTAssertNil(try store.recipientHandle(conversationId: group.id))
        store.close()
        let raw = try Data(contentsOf: store.fileURL)
        XCTAssertNil(raw.range(of: Data("5550100".utf8)), "the handle is sealed on disk")
    }

    @MainActor private final class SwitchBox { var on = false }

    /// Stands in for the send lane (not built yet): records what reached it.
    @MainActor private final class RecordingSend: MessagesSendHandling {
        var executed: [String] = []
        func execute(params: [String: Any], caller: NativeCaller, conversation: StoredConversation) async throws -> Any {
            executed.append(conversation.id)
            return ["outcome": "submitted_to_os"]
        }
        func status(params: [String: Any], caller: NativeCaller) async throws -> Any { ["outcome": "unknown"] }
        func cancel(params: [String: Any], caller: NativeCaller) async throws -> Any { ["cancelled": false] }
    }

    func testRegistryNeedsPrincipalAndSwitch() async throws {
        let (provider, shared, _) = try sharedSetup()
        let box = SwitchBox()
        let registry = NativeCapabilityRegistry(providers: [provider], isSwitchOn: { _ in box.on })
        let noPrincipal = await code { try await registry.handle(method: "device.messages.describe", params: [:]) }
        XCTAssertEqual(noPrincipal, "permission_denied")
        // describe works with the switch off; reads do not.
        let described = try await registry.handle(method: "device.messages.describe", params: ["principal": "bot:helper"]) as? [String: Any]
        XCTAssertEqual(described?["available"] as? Bool, true)
        let off = await code { try await registry.handle(method: "device.messages.read", params: ["principal": "bot:helper", "conversation_id": shared]) }
        XCTAssertEqual(off, "device_access_off")
        box.on = true
        let on = try await registry.handle(method: "device.messages.read", params: ["principal": "bot:helper", "conversation_id": shared]) as? [String: Any]
        XCTAssertNotNil(on?["messages"])
        XCTAssertFalse(registry.handles("device.calendar.list"))
    }

    func testSendNeedsTheSendLaneAndCanSendSetOnTheIPhone() async throws {
        let (provider, shared, unshared) = try sharedSetup()
        let bot = try XCTUnwrap(NativeCaller(principal: "bot:helper"))
        let params: [String: Any] = ["conversation_id": shared]
        let notYet = await code { try await provider.invoke(method: "device.messages.send.execute", params: params, caller: bot) }
        XCTAssertEqual(notYet, "unsupported_os")

        let lane = RecordingSend()
        provider.sendHandler = lane
        // The owner allowed this bot to read; sending is a separate switch.
        let noSend = await code { try await provider.invoke(method: "device.messages.send.execute", params: params, caller: bot) }
        XCTAssertEqual(noSend, "permission_denied")
        try store.saveGrant(MessageGrant(principal: "bot:helper", canRead: true, canSend: true, canAttachments: false,
                                         conversationIds: nil, updatedAt: Date(), revoked: false))
        let toUnshared = await code {
            try await provider.invoke(method: "device.messages.send.execute", params: ["conversation_id": unshared], caller: bot)
        }
        XCTAssertEqual(toUnshared, "permission_denied")
        _ = try await provider.invoke(method: "device.messages.send.execute", params: params, caller: bot)
        XCTAssertEqual(lane.executed, [shared])
    }
}
