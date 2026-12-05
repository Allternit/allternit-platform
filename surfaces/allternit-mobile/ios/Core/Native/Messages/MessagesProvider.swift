import Foundation

/// The send lane (plan M4: `send.execute`, `send.status`, `send.cancel`)
/// plugs in here. `MessagesProvider` has already checked that the caller is
/// not revoked, may send, and that the chat is shared with it; the handler
/// owns idempotency, `payload_hash`, expiry, the compose sheet or Shortcut,
/// and evidence (contract §4 "send.execute rules on the phone").
@MainActor
protocol MessagesSendHandling: AnyObject {
    func execute(params: [String: Any], caller: NativeCaller, conversation: StoredConversation) async throws -> Any
    func status(params: [String: Any], caller: NativeCaller) async throws -> Any
    func cancel(params: [String: Any], caller: NativeCaller) async throws -> Any
}

/// Messages on your iPhone, as a native capability (contract §4).
///
/// Every call re-checks the asking principal's grant on the phone:
/// - a revoked principal, or one with no read access, gets `permission_denied`;
/// - a chat that is not shared, or not in the principal's grant, gets the
///   same `permission_denied` as a chat that does not exist (no oracle).
///
/// No grant row means no access, for every principal: the owner's own agents
/// (`bot:`, `workflow:`, `local:`) and outside clients (`mcp:`, `runtime:`)
/// alike. The owner allows each agent, chat by chat, on the iPhone
/// (Settings > Device Access > Messages on your iPhone, plan I4). Sending
/// always needs an explicit `can_send` set there too.
/// Access widens only on the iPhone (D4): `permissions.reduce` refuses any `true`.
@MainActor
final class MessagesProvider: NativeCapabilityProvider {
    static let shared: MessagesProvider = {
        let provider = MessagesProvider(store: .shared)
        provider.sendHandler = SendExecutor.shared
        return provider
    }()

    /// Posted on the main queue when an agent asked for access, so the
    /// iPhone's screens can show the request (plan I4).
    static let accessRequestsChanged = Notification.Name("MessagesProvider.accessRequestsChanged")

    /// The shortcut `sync.request` runs when the person installed it (plan I3).
    static let importShortcutName = "Allternit Messages Import"

    nonisolated static let readMethods = [
        "device.messages.describe",
        "device.messages.conversations.list",
        "device.messages.search",
        "device.messages.read",
        "device.messages.attachments.get",
        "device.messages.permissions.get",
        "device.messages.permissions.reduce",
        "device.messages.access.request",
        "device.messages.sync.request",
    ]
    nonisolated static let sendMethods = [
        "device.messages.send.execute",
        "device.messages.send.status",
        "device.messages.send.cancel",
    ]

    let descriptor = NativeCapabilityDescriptor(
        id: "messages",
        title: "Messages",
        minOS: "17.0",
        methods: MessagesProvider.readMethods + MessagesProvider.sendMethods,
        // Contract §4: these work with the Messages switch off.
        methodsWithoutSwitch: [
            "device.messages.describe", "device.messages.permissions.get",
            "device.messages.permissions.reduce", "device.messages.access.request",
        ],
        requiredPermissions: ["none"],
        executionModes: [.nativeBridge])

    let store: MessageStore
    /// Set by the send lane at launch. nil: send methods answer a clear "not yet".
    var sendHandler: MessagesSendHandling?
    /// Starts the import shortcut; returns whether it was started.
    var syncRequester: @MainActor () -> Bool = MessagesProvider.runImportShortcut
    var now: () -> Date = Date.init

    init(store: MessageStore) {
        self.store = store
    }

    // MARK: - NativeCapabilityProvider

    func availability() -> NativeCapabilityAvailability {
        // Never imported: say what to do without creating the file or the key.
        guard store.exists else {
            return .needsSetup(["Add the \(Self.importShortcutName) shortcut", "Run it once to bring in your messages",
                                "Pick the chats your agents can read"])
        }
        guard let sync = try? store.syncState(), let shared = try? store.conversations(sharedOnly: true) else {
            return .needsSetup(["Unlock your iPhone"])
        }
        var steps: [String] = []
        if sync.lastSyncedAt == nil {
            steps.append("Add the \(Self.importShortcutName) shortcut")
            steps.append("Run it once to bring in your messages")
        }
        if shared.isEmpty { steps.append("Pick the chats your agents can read") }
        return steps.isEmpty ? .available : .needsSetup(steps)
    }

    func describeSnapshot() -> [String: Any] {
        let availability = availability()
        var out = descriptor.wire
        out["available"] = availability == .available
        out["availability"] = availability.wire
        out["needsSetup"] = availability.setupSteps
        out["allowFallback"] = NativeCapabilityRegistry.fallbackAllowed(descriptor.id)
        return out
    }

    func invoke(method: String, params: [String: Any], caller: NativeCaller) async throws -> Any {
        switch method {
        case "device.messages.describe": return try describe()
        case "device.messages.conversations.list": return try await listConversations(params, caller)
        case "device.messages.search": return try await search(params, caller)
        case "device.messages.read": return try await read(params, caller)
        case "device.messages.attachments.get":
            _ = try readableConversations(caller)
            throw AppPhoneRPCError(code: "unsupported_os",
                                   message: "Attachments from Messages are not available in this version of Allternit yet.")
        case "device.messages.permissions.get": return try permissionsGet(caller)
        case "device.messages.permissions.reduce": return try permissionsReduce(params, caller)
        case "device.messages.access.request": return try accessRequest(params, caller)
        case "device.messages.sync.request": return try syncRequest()
        case "device.messages.send.execute": return try await sendExecute(params, caller)
        case "device.messages.send.status", "device.messages.send.cancel":
            let handler = try requireSendHandler()
            _ = try sendableConversations(caller)
            if method.hasSuffix(".status") { return try await handler.status(params: params, caller: caller) }
            return try await handler.cancel(params: params, caller: caller)
        default:
            throw AppPhoneRPCError(code: "unknown_method", message: "Unknown method \(method)")
        }
    }

    // MARK: - describe / sync

    private func describe() throws -> Any {
        let availability = availability()
        let sync = try storeCall { try self.store.syncState() }
        let shared = try storeCall { try self.store.conversations(sharedOnly: true) }
        return [
            "available": availability == .available,
            "minOS": descriptor.minOS,
            "executionModes": descriptor.executionModes.map(\.rawValue),
            "needsSetup": availability.setupSteps,
            "sync": [
                "last_synced_at": sync.lastSyncedAt.map(MessageTime.iso) ?? NSNull(),
                "mode": sync.mode.rawValue,
                "conversations": shared.count,
                "messages": shared.reduce(0) { $0 + $1.messageCount },
            ] as [String: Any],
        ] as [String: Any]
    }

    private func syncRequest() throws -> Any {
        let sync = try storeCall { try self.store.syncState() }
        return ["requested": syncRequester(), "mode": sync.mode.rawValue]
    }

    /// Runs the import shortcut when the person has it; the answer comes back
    /// as an import, not through this call.
    static func runImportShortcut() -> Bool {
        guard ShortcutBridge.shared.knownShortcuts.contains(importShortcutName) else { return false }
        Task { @MainActor in _ = await ShortcutBridge.shared.run(name: importShortcutName, input: nil, timeoutSeconds: 120) }
        return true
    }

    // MARK: - Reads

    private func listConversations(_ p: [String: Any], _ caller: NativeCaller) async throws -> Any {
        let limit = try intParam(p, "limit", default: 50, range: 1...200)
        let offset: Int
        if let cursor = p["cursor"], !(cursor is NSNull) {
            guard let text = cursor as? String, text.hasPrefix("o:"), let n = Int(text.dropFirst(2)), n >= 0 else {
                throw bad("cursor is not one this phone gave out.")
            }
            offset = n
        } else {
            offset = 0
        }
        let allowed = try readableConversations(caller)
        let page = Array(allowed.dropFirst(offset).prefix(limit))
        let next: Any = offset + page.count < allowed.count ? "o:\(offset + page.count)" as Any : NSNull() as Any
        return [
            "conversations": page.map { c -> [String: Any] in
                [
                    "id": c.id, "title": c.title, "is_group": c.isGroup, "service": c.service.rawValue,
                    "last_message_at": c.lastMessageAt.map(MessageTime.iso) ?? NSNull(),
                    "message_count": c.messageCount,
                ]
            },
            "cursor": next,
            "freshness": try freshness().wire,
        ] as [String: Any]
    }

    private func search(_ p: [String: Any], _ caller: NativeCaller) async throws -> Any {
        guard let query = (p["query"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              (1...400).contains(query.count) else { throw bad("query must be 1-400 characters.") }
        let limit = try intParam(p, "limit", default: 20, range: 1...100)
        let since = try dateParam(p, "since")
        let until = try dateParam(p, "until")
        let allowed = try readableConversations(caller)
        let allowedIds = Set(allowed.map(\.id))
        var scope = allowedIds
        if let raw = p["conversation_ids"], !(raw is NSNull) {
            guard let ids = raw as? [String], ids.count <= 50 else { throw bad("conversation_ids must be a list of up to 50 ids.") }
            // An id outside the caller's chats is refused the same way as one that does not exist.
            guard ids.allSatisfy(allowedIds.contains) else { throw Self.denied }
            scope = Set(ids)
        }
        let store = self.store
        let finalScope = scope
        let hits = try await offMain { try store.search(query, conversationIds: finalScope, since: since, until: until, limit: limit) }
        let contacts = Set(allowed.filter(\.isContact).map(\.id))
        return [
            "hits": hits.map { h -> [String: Any] in
                [
                    "conversation_id": h.conversationId, "message_id": h.messageId, "date": MessageTime.iso(h.date),
                    "from_me": h.fromMe, "sender": h.sender, "snippet": h.snippet,
                ]
            },
            "freshness": try freshness().wire,
            "provenance": provenance(contact: !hits.isEmpty && hits.allSatisfy { contacts.contains($0.conversationId) }),
        ] as [String: Any]
    }

    private func read(_ p: [String: Any], _ caller: NativeCaller) async throws -> Any {
        guard let conversationId = p["conversation_id"] as? String, !conversationId.isEmpty else {
            throw bad("conversation_id is required.")
        }
        let limit = try intParam(p, "limit", default: 50, range: 1...200)
        let waitSeconds = try intParam(p, "wait_s", default: 0, range: 0...20)
        let before: MessageStore.PageMark?
        if let cursor = p["cursor"], !(cursor is NSNull) {
            guard let text = cursor as? String, let mark = Self.decodeMark(text) else {
                throw bad("cursor is not one this phone gave out.")
            }
            before = mark
        } else {
            before = nil
        }
        guard let conversation = try readableConversations(caller).first(where: { $0.id == conversationId }) else {
            throw Self.denied
        }
        let store = self.store
        let startRevision = store.revision
        var page = try await offMain { try store.messages(conversationId: conversationId, before: before, limit: limit) }
        // wait_s: hold the answer until a newer message arrives or the time runs out.
        if waitSeconds > 0, before == nil {
            let newest = page.first?.date
            let deadline = now().addingTimeInterval(Double(waitSeconds))
            var seen = startRevision
            while now() < deadline {
                try await Task.sleep(for: .milliseconds(500))
                let revision = store.revision
                guard revision != seen else { continue }
                seen = revision
                let fresh = try await offMain { try store.messages(conversationId: conversationId, before: nil, limit: limit) }
                if let top = fresh.first?.date, newest.map({ top > $0 }) ?? true {
                    page = fresh
                    break
                }
            }
            // The chat may have been unshared or the grant revoked while waiting.
            guard try readableConversations(caller).contains(where: { $0.id == conversationId }) else { throw Self.denied }
        }
        var next: Any = NSNull()
        if page.count == limit, let oldest = page.last {
            next = Self.encodeMark(MessageStore.PageMark(dateMs: MessageTime.ms(oldest.date), id: oldest.id))
        }
        return [
            "conversation": [
                "id": conversation.id, "title": conversation.title, "is_group": conversation.isGroup,
                "service": conversation.service.rawValue, "message_count": conversation.messageCount,
            ] as [String: Any],
            // Oldest first within the page; `cursor` pages further back.
            "messages": page.reversed().map { m -> [String: Any] in
                [
                    "id": m.id, "date": MessageTime.iso(m.date), "from_me": m.fromMe, "sender": m.sender, "body": m.body,
                    "attachments": m.attachments.map { ["id": $0.id, "type": $0.type, "bytes": $0.bytes] as [String: Any] },
                ]
            },
            "cursor": next,
            "freshness": try freshness().wire,
            "provenance": provenance(contact: conversation.isContact),
        ] as [String: Any]
    }

    // MARK: - Permissions

    private func permissionsGet(_ caller: NativeCaller) throws -> Any {
        guard let grant = try effectiveGrant(caller) else { return ["platform": "ios", "grants": [] as [Any]] }
        let shared = try storeCall { try self.store.conversations(sharedOnly: true) }.map(\.id)
        let ids = grant.conversationIds.map { list in list.filter(shared.contains) } ?? shared
        return [
            "platform": "ios",
            "grants": [[
                "principal": grant.principal,
                "can_read": grant.canRead && !grant.revoked,
                "can_send": grant.canSend && !grant.revoked,
                "can_attachments": grant.canAttachments && !grant.revoked,
                "conversation_ids": grant.revoked ? [] : ids,
                "updated_at": MessageTime.iso(grant.updatedAt),
                "revoked": grant.revoked,
            ] as [String: Any]],
        ] as [String: Any]
    }

    /// Only ever narrows `caller`'s own grant (D4).
    private func permissionsReduce(_ p: [String: Any], _ caller: NativeCaller) throws -> Any {
        for key in ["can_read", "can_send", "can_attachments"] {
            guard let value = p[key], !(value is NSNull) else { continue }
            guard let flag = value as? Bool else { throw bad("\(key) must be false.") }
            if flag { throw AppPhoneRPCError(code: "permission_denied", message: "Access can only be widened on the iPhone.") }
        }
        var removed: Set<String> = []
        if let raw = p["remove_conversation_ids"], !(raw is NSNull) {
            guard let ids = raw as? [String], ids.count <= 500 else { throw bad("remove_conversation_ids must be a list of ids.") }
            removed = Set(ids)
        }
        let revoke: Bool
        switch p["revoke"] {
        case nil, is NSNull: revoke = false
        case let flag as Bool: revoke = flag
        default: throw bad("revoke must be true or false.")
        }
        var grant = try effectiveGrant(caller) ?? MessageGrant(
            principal: caller.principal, canRead: false, canSend: false, canAttachments: false,
            conversationIds: [], updatedAt: now(), revoked: false)
        if p["can_read"] as? Bool == false { grant.canRead = false }
        if p["can_send"] as? Bool == false { grant.canSend = false }
        if p["can_attachments"] as? Bool == false { grant.canAttachments = false }
        if !removed.isEmpty {
            // "Every shared chat" becomes an explicit list so the removal sticks.
            let base = try grant.conversationIds ?? storeCall { try self.store.conversations(sharedOnly: true) }.map(\.id)
            grant.conversationIds = base.filter { !removed.contains($0) }
        }
        if revoke { grant.revoked = true }
        grant.updatedAt = now()
        let final = grant
        try storeCall { try self.store.saveGrant(final) }
        return ["applied": true]
    }

    private func accessRequest(_ p: [String: Any], _ caller: NativeCaller) throws -> Any {
        let known: Set<String> = ["messages:read", "messages:draft", "messages:send", "messages:attachments"]
        guard let scopes = p["scopes"] as? [String], !scopes.isEmpty, scopes.allSatisfy(known.contains) else {
            throw bad("scopes must list messages:read, messages:draft, messages:send or messages:attachments.")
        }
        // Repeats from the same app are ignored: one open request per app,
        // and an app the owner already answered (Allow or Don't Allow leaves a
        // grant row) does not get to ask again. The owner can still change it
        // on the agent's page.
        if try storeCall({ try self.store.grant(for: caller.principal) }) != nil {
            return ["requested": false, "answered": true]
        }
        if try storeCall({ try self.store.accessRequests() }).contains(where: { $0.principal == caller.principal }) {
            return ["requested": true]
        }
        let reason = (p["reason"] as? String).map { String($0.prefix(500)) }
        let request = MessageAccessRequest(principal: caller.principal, scopes: Array(Set(scopes)).sorted(),
                                           reason: reason, requestedAt: now())
        try storeCall { try self.store.addAccessRequest(request) }
        NotificationCenter.default.post(name: Self.accessRequestsChanged, object: nil)
        return ["requested": true]
    }

    // MARK: - Send (the send lane plugs in through `sendHandler`)

    private func sendExecute(_ p: [String: Any], _ caller: NativeCaller) async throws -> Any {
        let handler = try requireSendHandler()
        guard let conversationId = p["conversation_id"] as? String, !conversationId.isEmpty else {
            throw bad("conversation_id is required.")
        }
        guard let conversation = try sendableConversations(caller).first(where: { $0.id == conversationId }) else {
            throw Self.denied
        }
        return try await handler.execute(params: p, caller: caller, conversation: conversation)
    }

    private func requireSendHandler() throws -> MessagesSendHandling {
        guard let sendHandler else {
            throw AppPhoneRPCError(code: "unsupported_os",
                                   message: "Sending texts from this iPhone is not available in this version of Allternit yet.")
        }
        return sendHandler
    }

    // MARK: - Grant checks (every call)

    /// The stored grant, or nil. No row means no access for every principal,
    /// the owner's own agents included: the owner grants each one on the iPhone.
    func effectiveGrant(_ caller: NativeCaller) throws -> MessageGrant? {
        try storeCall { try self.store.grant(for: caller.principal) }
    }

    /// Chats this caller may read right now: shared by the owner AND in its grant.
    func readableConversations(_ caller: NativeCaller) throws -> [StoredConversation] {
        guard let grant = try effectiveGrant(caller), !grant.revoked, grant.canRead else { throw Self.denied }
        return try within(grant)
    }

    /// Chats this caller may send to: shared, in its grant, and `can_send`.
    func sendableConversations(_ caller: NativeCaller) throws -> [StoredConversation] {
        guard let grant = try effectiveGrant(caller), !grant.revoked, grant.canSend else { throw Self.denied }
        return try within(grant)
    }

    private func within(_ grant: MessageGrant) throws -> [StoredConversation] {
        let shared = try storeCall { try self.store.conversations(sharedOnly: true) }
        guard let ids = grant.conversationIds else { return shared }
        let set = Set(ids)
        return shared.filter { set.contains($0.id) }
    }

    static let denied = AppPhoneRPCError(code: "permission_denied",
                                         message: "This agent may not read that. The owner chooses chats on their iPhone.")

    // MARK: - Helpers

    private func freshness() throws -> MessageFreshness {
        MessageFreshness(lastSyncedAt: try storeCall { try self.store.syncState() }.lastSyncedAt, now: now())
    }

    private func provenance(contact: Bool) -> [String: Any] {
        ["trust": contact ? "contact" : "stranger", "source": "phone_messages"]
    }

    private func storeCall<T>(_ work: () throws -> T) throws -> T {
        do { return try work() } catch let error as MessageStoreError { throw Self.rpcError(error) }
    }

    /// Decrypting and searching run off the main actor.
    private func offMain<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        do {
            return try await Task.detached(priority: .userInitiated) { try work() }.value
        } catch let error as MessageStoreError {
            throw Self.rpcError(error)
        }
    }

    static func rpcError(_ error: MessageStoreError) -> AppPhoneRPCError {
        switch error {
        case .locked: return AppPhoneRPCError(code: "device_offline", message: "The iPhone is locked. Unlock it and try again.")
        default: return AppPhoneRPCError(code: "internal", message: "The iPhone could not read its message store.")
        }
    }

    private func bad(_ message: String) -> AppPhoneRPCError { AppPhoneRPCError(code: "bad_request", message: message) }

    private func intParam(_ p: [String: Any], _ key: String, default value: Int, range: ClosedRange<Int>) throws -> Int {
        guard let raw = p[key], !(raw is NSNull) else { return value }
        guard let n = raw as? Int, range.contains(n) else { throw bad("\(key) must be \(range.lowerBound)-\(range.upperBound).") }
        return n
    }

    private func dateParam(_ p: [String: Any], _ key: String) throws -> Date? {
        guard let raw = p[key], !(raw is NSNull) else { return nil }
        guard let date = MessageTime.parse(raw) else { throw bad("\(key) must be an ISO 8601 time.") }
        return date
    }

    static func encodeMark(_ mark: MessageStore.PageMark) -> String {
        "p:" + Data("\(mark.dateMs)|\(mark.id)".utf8).base64EncodedString()
    }

    static func decodeMark(_ text: String) -> MessageStore.PageMark? {
        guard text.hasPrefix("p:"), let data = Data(base64Encoded: String(text.dropFirst(2))) else { return nil }
        let parts = String(decoding: data, as: UTF8.self).split(separator: "|", maxSplits: 1)
        guard parts.count == 2, let ms = Int64(parts[0]), parts[1].hasPrefix("m_") else { return nil }
        return MessageStore.PageMark(dateMs: ms, id: String(parts[1]))
    }
}
