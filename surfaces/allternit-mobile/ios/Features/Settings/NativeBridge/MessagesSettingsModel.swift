import Foundation

/// State behind Settings > Device Access > Messages on your iPhone (plan I4).
///
/// The phone is the only place access widens (D4): choosing chats, allowing an
/// agent, turning on "Send texts (asks you every time)". Every change is saved
/// to the `MessageStore` at once; agents re-check it on every call.
@MainActor
final class MessagesSettingsModel: ObservableObject {
    static let shared = MessagesSettingsModel(store: .shared)

    enum LoadState: Equatable {
        case loading
        /// Never imported: show the setup guide.
        case notSetUp
        /// Protected data is off (the iPhone is locked).
        case locked
        case loaded
        case failed(String)
    }

    @Published private(set) var state: LoadState = .loading
    @Published private(set) var conversations: [StoredConversation] = []
    @Published private(set) var grants: [MessageGrant] = []
    @Published private(set) var requests: [MessageAccessRequest] = []
    @Published private(set) var lastSyncedAt: Date?
    @Published private(set) var syncMode: MessageSyncMode = .manual
    @Published var syncNote: String?

    let store: MessageStore
    var now: () -> Date = Date.init
    var syncRequester: @MainActor () -> Bool = MessagesProvider.runImportShortcut
    private var observer: NSObjectProtocol?

    init(store: MessageStore) {
        self.store = store
        observer = NotificationCenter.default.addObserver(
            forName: MessagesProvider.accessRequestsChanged, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.reloadRequests() }
        }
    }

    var sharedConversations: [StoredConversation] { conversations.filter(\.shared) }

    func reload() {
        guard store.exists else {
            state = .notSetUp
            conversations = []; grants = []; requests = []; lastSyncedAt = nil
            return
        }
        do {
            let sync = try store.syncState()
            conversations = try store.conversations(sharedOnly: false)
            grants = try store.allGrants()
            requests = try store.accessRequests()
            lastSyncedAt = sync.lastSyncedAt
            syncMode = sync.mode
            state = conversations.isEmpty && sync.lastSyncedAt == nil ? .notSetUp : .loaded
        } catch MessageStoreError.locked {
            state = .locked
        } catch {
            state = .failed("Allternit could not open the messages stored on this iPhone.")
        }
    }

    func reloadRequests() {
        guard store.exists else { return }
        requests = (try? store.accessRequests()) ?? requests
    }

    // MARK: - Sync

    func syncNow() {
        if syncRequester() {
            syncNote = "Running the \(MessagesProvider.importShortcutName) shortcut…"
        } else {
            syncNote = "Add the \(MessagesProvider.importShortcutName) shortcut first (below), then run it once."
        }
    }

    // MARK: - Chats (D4: widened only here)

    func setShared(_ id: String, _ shared: Bool) {
        perform { try store.setShared([id], shared) }
    }

    func setAllShared(_ shared: Bool) {
        perform { try store.setShared(Set(conversations.map(\.id)), shared) }
    }

    // MARK: - Agents

    /// Agents with a row on this iPhone, allowed first.
    var agents: [MessageGrant] {
        grants.sorted { a, b in
            if a.revoked != b.revoked { return !a.revoked }
            return a.principal < b.principal
        }
    }

    func grant(for principal: String) -> MessageGrant? { grants.first { $0.principal == principal } }

    /// Chats this agent may read right now: shared AND in its grant.
    func readableIds(for grant: MessageGrant) -> Set<String> {
        let shared = Set(sharedConversations.map(\.id))
        guard !grant.revoked, grant.canRead else { return [] }
        guard let ids = grant.conversationIds else { return shared }
        return shared.intersection(ids)
    }

    /// Lets `principal` read one more chat, or one fewer. Allowing a chat that
    /// is not shared yet shares it too (the owner just picked it here).
    func setChat(_ conversationId: String, allowed: Bool, for principal: String) {
        var grant = self.grant(for: principal) ?? Self.emptyGrant(principal, now())
        var ids = Set(grant.conversationIds ?? sharedConversations.map(\.id))
        if allowed { ids.insert(conversationId) } else { ids.remove(conversationId) }
        grant.conversationIds = conversations.map(\.id).filter(ids.contains)
        grant.canRead = !ids.isEmpty
        if ids.isEmpty { grant.canSend = false }
        grant.revoked = false
        grant.updatedAt = now()
        let final = grant
        perform {
            if allowed { try store.setShared([conversationId], true) }
            try store.saveGrant(final)
        }
        MessagesActivityLog.shared.record(principal: principal, kind: .accessChanged(chats: ids.count, canSend: final.canSend))
    }

    /// "Send texts (asks you every time)". Every text still waits for Send on
    /// a full review screen; this only lets the agent ask.
    func setCanSend(_ on: Bool, for principal: String) {
        guard var grant = self.grant(for: principal), !grant.revoked else { return }
        grant.canSend = on && grant.canRead
        grant.updatedAt = now()
        let final = grant
        perform { try store.saveGrant(final) }
        MessagesActivityLog.shared.record(principal: principal,
                                          kind: .accessChanged(chats: readableIds(for: final).count, canSend: final.canSend))
    }

    func revoke(_ principal: String) {
        var grant = self.grant(for: principal) ?? Self.emptyGrant(principal, now())
        grant.canRead = false
        grant.canSend = false
        grant.canAttachments = false
        grant.conversationIds = []
        grant.revoked = true
        grant.updatedAt = now()
        let final = grant
        perform { try store.saveGrant(final) }
        MessagesActivityLog.shared.record(principal: principal, kind: .revoked)
    }

    /// Adds an agent by its principal (the owner's own bots ask the same way
    /// outside apps do; this is the owner's shortcut to allow one directly).
    func allowAgent(_ principal: String) {
        guard NativeCaller(principal: principal) != nil else { return }
        if grant(for: principal) == nil {
            perform { try store.saveGrant(Self.emptyGrant(principal, now())) }
        }
    }

    // MARK: - Access requests

    /// Allow: the agent may read exactly `chats` (shared now if not yet), and
    /// ask to send texts only when the owner said so and it asked for it.
    func allow(_ request: MessageAccessRequest, chats: Set<String>, canSend: Bool) {
        let ordered = conversations.map(\.id).filter(chats.contains)
        let grant = MessageGrant(principal: request.principal, canRead: !ordered.isEmpty,
                                 canSend: canSend && !ordered.isEmpty && request.scopes.contains("messages:send"),
                                 canAttachments: false, conversationIds: ordered, updatedAt: now(), revoked: false)
        perform {
            if !ordered.isEmpty { try store.setShared(Set(ordered), true) }
            try store.saveGrant(grant)
            try store.removeAccessRequest(principal: request.principal)
        }
        MessagesActivityLog.shared.record(principal: request.principal, kind: .accessAllowed(chats: ordered.count, canSend: grant.canSend))
    }

    /// Don't Allow: leaves a revoked, empty row, so the app's repeats are
    /// ignored (MessagesProvider) and the runtime sees the answer.
    func deny(_ request: MessageAccessRequest) {
        var grant = Self.emptyGrant(request.principal, now())
        grant.revoked = true
        let final = grant
        perform {
            try store.saveGrant(final)
            try store.removeAccessRequest(principal: request.principal)
        }
        MessagesActivityLog.shared.record(principal: request.principal, kind: .accessDenied)
    }

    /// An access request seen in the inbox before the phone got it over the
    /// control socket: keep it here so the owner can answer it now.
    func adoptInboxRequest(principal: String, scopes: [String]) -> MessageAccessRequest? {
        if let existing = requests.first(where: { $0.principal == principal }) { return existing }
        guard store.exists, NativeCaller(principal: principal) != nil, grant(for: principal) == nil else { return nil }
        let known: Set<String> = ["messages:read", "messages:draft", "messages:send", "messages:attachments"]
        let request = MessageAccessRequest(principal: principal, scopes: scopes.filter(known.contains).sorted(),
                                           reason: nil, requestedAt: now())
        perform { try store.addAccessRequest(request) }
        return requests.first { $0.principal == principal }
    }

    // MARK: - Helpers

    private func perform(_ work: () throws -> Void) {
        do {
            try work()
        } catch MessageStoreError.locked {
            state = .locked
            return
        } catch {
            state = .failed("That change was not saved. Try again.")
            return
        }
        reload()
    }

    static func emptyGrant(_ principal: String, _ at: Date) -> MessageGrant {
        MessageGrant(principal: principal, canRead: false, canSend: false, canAttachments: false,
                     conversationIds: [], updatedAt: at, revoked: false)
    }
}

/// The names of the owner's tasks as last seen in Automation Tasks, so the
/// Messages screens can say which task has access. Ids and names only.
enum TaskNames {
    private static let key = "nativeBridge.messages.taskNames"

    static func name(_ id: String) -> String? {
        (UserDefaults.standard.dictionary(forKey: key) as? [String: String])?[id]
    }

    static func remember(_ names: [String: String]) {
        guard !names.isEmpty else { return }
        var all = (UserDefaults.standard.dictionary(forKey: key) as? [String: String]) ?? [:]
        all.merge(names) { $1 }
        UserDefaults.standard.set(all, forKey: key)
    }
}

/// Plain names for principals and scopes.
enum MessagesWords {
    static func agentName(_ principal: String) -> String {
        guard let colon = principal.firstIndex(of: ":") else { return principal }
        let kind = principal[..<colon]
        let rest = String(principal[principal.index(after: colon)...])
        switch kind {
        case "bot": return "Bot \(rest.count > 12 ? String(rest.prefix(8)) : rest)"
        case "mcp": return knownClients[rest] ?? rest
        case "runtime": return rest.prefix(1).uppercased() + rest.dropFirst()
        case "workflow": return TaskNames.name(rest) ?? "Automation task"
        case "local": return rest == "desktop" ? "Allternit on your computer" : (rest == "gizzi" ? "Gizzi Code" : "On-device \(rest)")
        default: return principal
        }
    }

    static func agentKind(_ principal: String) -> String {
        switch principal.split(separator: ":").first {
        case "bot": return "Your bot"
        case "mcp": return "Outside app"
        case "runtime": return "Agent runtime"
        case "workflow": return "Automation task"
        case "local": return "Allternit"
        default: return "Agent"
        }
    }

    static let knownClients: [String: String] = [
        "claude-desktop": "Claude Desktop", "claude-code": "Claude Code", "claude-ai": "Claude",
        "chatgpt": "ChatGPT", "cursor": "Cursor", "codex": "Codex", "api": "An app using your API key",
        "connector": "A connected app",
    ]

    static func scope(_ scope: String) -> String {
        switch scope {
        case "messages:read": return "Read the chats you pick"
        case "messages:draft": return "Draft texts for you to check"
        case "messages:send": return "Ask to send texts (you approve each one)"
        case "messages:attachments": return "See photos and files in those chats"
        default: return scope
        }
    }

    static func lastSync(_ date: Date?, now: Date = Date()) -> String {
        guard let date else { return "Never" }
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        return formatter.localizedString(for: date, relativeTo: now)
    }
}
