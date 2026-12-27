import CryptoKit
import Foundation
import MessageUI
import UIKit

// Native Bridge send lane on the iPhone (plan I5, D10; contract
// CONTRACT-native-bridge-2026-12-04 §2.8, §4 "send.execute rules", §7).
//
// The runtime sends `device.messages.send.execute` only for a job the owner
// approved on a full review screen. `MessagesProvider` has already checked the
// caller may send to this chat. This type:
//   1. claims `idempotency_key` once (a replay returns the first outcome),
//   2. refuses after `expires_at`,
//   3. recomputes `payload_hash` and refuses a mismatch,
//   4. refuses a chat with no history (a number the owner typed into a task
//      has none: the owner says yes to that exact number and text),
//   5. sends through the "Allternit Send Texts" shortcut when it is set up
//      (the I3 queue), otherwise opens a prefilled compose sheet (D10) that
//      the person taps Send on,
//   6. never answers `confirmed_sent` until an import found the outgoing text.
// Nothing here logs or stores message text: jobs keep ids, hashes and states.

/// `payload_hash` = SHA-256 hex of `"phone.messages.send/v1\0" + conversation_id + "\0" + body` (§2.8).
enum MessagePayloadHash {
    static func compute(conversationId: String, body: String) -> String {
        var data = Data("phone.messages.send/v1".utf8)
        data.append(0)
        data.append(Data(conversationId.utf8))
        data.append(0)
        data.append(Data(body.utf8))
        return SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    static func isWellFormed(_ hash: String) -> Bool {
        hash.count == 64 && hash.allSatisfy { $0.isHexDigit && !$0.isUppercase }
    }
}

/// Job outcomes on the phone (contract §4 result `outcome`).
enum SendOutcomeState: String, Codable, Sendable {
    case executing, submittedToOS = "submitted_to_os", confirmedSent = "confirmed_sent"
    case failed, cancelled, unknown

    var isFinal: Bool { self == .confirmedSent || self == .failed || self == .cancelled }
}

/// How a text left the phone.
enum SendRoute: String, Codable, Sendable {
    case shortcut, composeSheet = "compose_sheet"
}

/// One job as the phone remembers it. Metadata only: never the text.
struct SendJobRecord: Codable, Sendable, Equatable {
    let jobId: String
    let principal: String
    let conversationId: String
    let payloadHash: String
    let idempotencyKey: String
    var outcome: SendOutcomeState
    var route: SendRoute?
    let createdAt: Date
    var submittedAt: Date?
    var finishedAt: Date?
    var foundOutgoing: Bool
    /// A plain code for a failure (`compose_failed`, `shortcut_failed`), never text.
    var failure: String?

    var evidence: [String: Any] {
        var out: [String: Any] = ["found_outgoing": foundOutgoing]
        if let route { out["route"] = route.rawValue }
        if route == .composeSheet { out["compose_sheet"] = outcome == .cancelled ? "cancelled" : (outcome == .failed ? "failed" : "sent") }
        if let submittedAt { out["submitted_at"] = MessageTime.iso(submittedAt) }
        if let failure { out["failure"] = failure }
        return out
    }

    var wire: [String: Any] { ["outcome": outcome.rawValue, "evidence": evidence] }
}

/// The compose sheet's answer (`MessageComposeResult`).
enum ComposeOutcome: Equatable, Sendable {
    case sent, cancelled, failed
    /// The sheet could not be shown: the app is not in front, or this iPhone
    /// cannot send texts. Nothing went out.
    case unavailable(String)
}

/// Shows a prefilled compose sheet and waits for the person (D10).
@MainActor
protocol MessageComposing: AnyObject {
    func compose(recipient: String, body: String) async -> ComposeOutcome
    /// Closes an open sheet (send.cancel). True when one was open.
    func dismissOpenSheet() -> Bool
}

/// Runs the send shortcut and returns its contract envelope (ShortcutBridge.run).
typealias SendShortcutRunner = @MainActor (_ name: String, _ timeoutSeconds: Int) async -> [String: Any]

/// One approved text handed to the send shortcut. Lives in memory only while
/// its job is executing.
struct QueuedText: Sendable, Equatable {
    let id: String
    let recipient: String
    let body: String
    let idempotencyKey: String
    let expiresAt: Date
    /// Set as the text is handed out. A text is handed out once, so running the
    /// shortcut twice cannot send it twice.
    var handedOut = false
}

/// What the send shortcut said it did.
enum QueuedTextResult: String, Sendable {
    case sent, failed, cancelled
}

@MainActor
final class SendExecutor: MessagesSendHandling {
    static let shared = SendExecutor(store: .shared, composer: ComposeSheetPresenter.shared)

    /// The shortcut the I3 lane ships (Resources/Shortcuts).
    static let sendShortcutName = "Allternit Send Texts"

    let store: MessageStore
    let composer: MessageComposing
    let defaults: UserDefaults
    var now: () -> Date = Date.init
    /// I3 join point: set to true when `MessagesSendQueueRegistry` has this
    /// executor installed (see the extension in the I3 lane). Until then every
    /// send uses the compose sheet.
    var shortcutQueueInstalled = false
    var isShortcutKnown: @MainActor () -> Bool = { ShortcutBridge.shared.knownShortcuts.contains(SendExecutor.sendShortcutName) }
    var runShortcut: SendShortcutRunner = { name, timeout in
        await ShortcutBridge.shared.run(name: name, input: nil, timeoutSeconds: timeout)
    }

    private static let jobsKey = "nativeBridge.messages.sendJobs"
    private static let keepJobs = 200
    private static let keepFor: TimeInterval = 7 * 24 * 3600
    /// An import counts as evidence only for an outgoing text dated after this
    /// much before the hand-off (clock skew between Messages and the app).
    static let evidenceSlack: TimeInterval = 120

    private var queued: [QueuedText] = []
    private var queueResults: [String: QueuedTextResult] = [:]

    private var ingestObserver: NSObjectProtocol?

    init(store: MessageStore, composer: MessageComposing, defaults: UserDefaults = .standard) {
        self.store = store
        self.composer = composer
        self.defaults = defaults
        // Every import that added messages may hold the evidence for a sent text.
        ingestObserver = NotificationCenter.default.addObserver(forName: MessageStore.didIngest, object: store, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.confirmFromImport() }
        }
    }

    // MARK: - MessagesSendHandling

    func execute(params p: [String: Any], caller: NativeCaller, conversation: StoredConversation) async throws -> Any {
        try await execute(p, caller, conversationId: conversation.id) {
            // 4. Only to a chat that already has history.
            guard conversation.messageCount > 0 else {
                throw AppPhoneRPCError(code: "no_prior_thread", message: "Texts go only to a chat that already has messages.")
            }
            guard !conversation.isGroup,
                  let recipient = try? self.store.recipientHandle(conversationId: conversation.id), !recipient.isEmpty else {
                throw AppPhoneRPCError(code: "unsupported_os",
                                       message: "This chat cannot be texted from Allternit yet (group chats, or a chat to import again).")
            }
            return recipient
        }
    }

    func executeTyped(params p: [String: Any], caller: NativeCaller, number: String) async throws -> Any {
        try await execute(p, caller, conversationId: TypedNumber.conversationId(number)) { number }
    }

    func firstText(by principal: String, to number: String) -> Date? {
        let id = TypedNumber.conversationId(number)
        return jobs().filter { $0.principal == principal && $0.conversationId == id && $0.outcome != .cancelled && $0.outcome != .failed }
            .map(\.createdAt).min()
    }

    private func execute(_ p: [String: Any], _ caller: NativeCaller, conversationId: String,
                         recipient find: () throws -> String) async throws -> Any {
        guard let jobId = Self.string(p["job_id"]), jobId.count <= 200 else { throw Self.bad("job_id is required.") }
        guard let body = p["body"] as? String, !body.isEmpty, body.count <= 4000 else {
            throw Self.bad("body must be 1-4000 characters.")
        }
        guard let hash = Self.string(p["payload_hash"]), MessagePayloadHash.isWellFormed(hash) else {
            throw Self.bad("payload_hash must be 64 lowercase hex characters.")
        }
        guard let key = Self.string(p["idempotency_key"]), key.count <= 200 else { throw Self.bad("idempotency_key is required.") }
        guard let expiresAt = MessageTime.parse(p["expires_at"]) else { throw Self.bad("expires_at must be an ISO 8601 time.") }
        let recomputed = MessagePayloadHash.compute(conversationId: conversationId, body: body)

        // 1. A replay returns the first outcome and never sends again.
        if let earlier = jobs().first(where: { $0.idempotencyKey == key && $0.principal == caller.principal }) {
            guard earlier.payloadHash == recomputed, earlier.conversationId == conversationId else {
                throw AppPhoneRPCError(code: "changed", message: "That key was already used for a different text.")
            }
            return refreshed(earlier).wire
        }
        // A cancel that arrived before the job: answer cancelled, send nothing.
        if let tomb = jobs().first(where: { $0.jobId == jobId && $0.outcome == .cancelled }) {
            return tomb.wire
        }
        // 2. Expiry.
        guard now() < expiresAt else {
            throw AppPhoneRPCError(code: "expired", message: "This text's approval ran out of time. Nothing was sent.")
        }
        // 3. The text must be exactly what the owner approved.
        guard recomputed == hash else {
            throw AppPhoneRPCError(code: "changed", message: "The text is not the one that was approved. Nothing was sent.")
        }
        let recipient = try find()

        // Claim before sending, so a second call while this one runs is a replay.
        var job = SendJobRecord(jobId: jobId, principal: caller.principal, conversationId: conversationId,
                                payloadHash: hash, idempotencyKey: key, outcome: .executing, route: nil,
                                createdAt: now(), submittedAt: nil, finishedAt: nil, foundOutgoing: false, failure: nil)
        save(job)

        // 5. Shortcut first when it is set up; the compose sheet otherwise (D10).
        var handled = false
        if shortcutQueueInstalled, isShortcutKnown() {
            handled = await sendViaShortcut(&job, recipient: recipient, body: body, expiresAt: expiresAt)
            if !handled, now() >= expiresAt {
                removeJob(job.jobId)
                throw AppPhoneRPCError(code: "expired", message: "This text's approval ran out of time. Nothing was sent.")
            }
        }
        if !handled {
            await sendViaComposeSheet(&job, recipient: recipient, body: body)
        }
        if job.outcome == .executing {
            // The sheet could not be shown: nothing went out, and no claim is
            // left behind, so the runtime may try again when the app is open.
            removeJob(job.jobId)
            throw AppPhoneRPCError(code: "confirmation_required",
                                   message: "Open the Allternit app on the iPhone to send this text.")
        }
        save(job)
        MessagesActivityLog.shared.record(principal: caller.principal, kind: .send(job.outcome), conversationId: conversationId)
        return job.wire
    }

    func status(params p: [String: Any], caller: NativeCaller) async throws -> Any {
        guard let jobId = Self.string(p["job_id"]) else { throw Self.bad("job_id is required.") }
        guard let job = jobs().first(where: { $0.jobId == jobId && $0.principal == caller.principal }) else {
            return ["outcome": SendOutcomeState.unknown.rawValue, "evidence": ["found_outgoing": false, "job_known": false]]
        }
        return refreshed(job).wire
    }

    func cancel(params p: [String: Any], caller: NativeCaller) async throws -> Any {
        guard let jobId = Self.string(p["job_id"]) else { throw Self.bad("job_id is required.") }
        if var job = jobs().first(where: { $0.jobId == jobId && $0.principal == caller.principal }) {
            // Only a text still waiting on the person (the sheet open) can be stopped.
            guard job.outcome == .executing, job.route == .composeSheet, composer.dismissOpenSheet() else {
                return ["cancelled": false]
            }
            job.outcome = .cancelled
            job.finishedAt = now()
            save(job)
            return ["cancelled": true]
        }
        // Not here yet: remember it so a late execute sends nothing.
        save(SendJobRecord(jobId: jobId, principal: caller.principal, conversationId: "", payloadHash: "",
                           idempotencyKey: "cancelled:\(jobId)", outcome: .cancelled, route: nil, createdAt: now(),
                           submittedAt: nil, finishedAt: now(), foundOutgoing: false, failure: nil))
        return ["cancelled": true]
    }

    // MARK: - Routes

    /// True when the shortcut route settled the job (sent, failed, cancelled
    /// or unknown); false when it never picked the text up, so the compose
    /// sheet goes next.
    private func sendViaShortcut(_ job: inout SendJobRecord, recipient: String, body: String, expiresAt: Date) async -> Bool {
        let text = QueuedText(id: job.jobId, recipient: recipient, body: body, idempotencyKey: job.idempotencyKey,
                              expiresAt: expiresAt)
        queued.append(text)
        job.route = .shortcut
        _ = await runShortcut(Self.sendShortcutName, 90)
        let handedOut = queued.contains { $0.id == text.id && $0.handedOut }
        queued.removeAll { $0.id == text.id }
        let reported = queueResults.removeValue(forKey: text.id)
        switch reported {
        case .sent:
            job.outcome = .submittedToOS
            job.submittedAt = now()
        case .failed:
            job.outcome = .failed
            job.failure = "shortcut_failed"
            job.finishedAt = now()
        case .cancelled:
            job.outcome = .cancelled
            job.finishedAt = now()
        case nil:
            // Never handed out, and no longer in the queue: nothing went out and
            // nothing can, whatever the run answered.
            guard handedOut else {
                job.route = nil
                return false
            }
            // Handed out with no report, a timeout included: it may have gone, so
            // the compose sheet must not offer it a second time.
            job.outcome = .unknown
            job.failure = "shortcut_no_report"
        }
        return true
    }

    private func sendViaComposeSheet(_ job: inout SendJobRecord, recipient: String, body: String) async {
        job.route = .composeSheet
        save(job)
        switch await composer.compose(recipient: recipient, body: body) {
        case .sent:
            job.outcome = .submittedToOS
            job.submittedAt = now()
        case .cancelled:
            // The person tapped Cancel, or send.cancel closed the sheet.
            job.outcome = .cancelled
            job.finishedAt = now()
        case .failed:
            job.outcome = .failed
            job.failure = "compose_failed"
            job.finishedAt = now()
        case .unavailable:
            job.outcome = .executing
            job.route = nil
        }
    }

    // MARK: - I3 queue (the send shortcut drains it)

    /// Approved texts for the send shortcut, oldest first. Each is marked as it
    /// is handed out and never handed out again; an expired one stays here.
    func takeTexts() -> [QueuedText] {
        let time = now()
        var out: [QueuedText] = []
        for i in queued.indices where !queued[i].handedOut && time < queued[i].expiresAt {
            queued[i].handedOut = true
            out.append(queued[i])
        }
        return out
    }

    /// What the send shortcut did for one text. `detail` is never kept or logged.
    func completeText(id: String, result: QueuedTextResult) {
        guard queued.contains(where: { $0.id == id }) else { return }
        queueResults[id] = result
    }

    // MARK: - Evidence (6)

    /// Upgrades `submitted_to_os` to `confirmed_sent` when an import found the
    /// outgoing text: from me, in that chat, same payload hash, not older than
    /// the hand-off. Anything else stays as it is.
    func refreshed(_ job: SendJobRecord) -> SendJobRecord {
        guard job.outcome == .submittedToOS || job.outcome == .unknown else { return job }
        let since = job.submittedAt ?? job.createdAt
        let chats: [String]
        if let number = TypedNumber.number(in: job.conversationId) {
            guard store.exists else { return job }
            chats = ((try? store.conversations(withNumber: number)) ?? []).map(\.id)
        } else {
            chats = [job.conversationId]
        }
        let recent = chats.flatMap { (try? store.messages(conversationId: $0, before: nil, limit: 50)) ?? [] }
        let found = recent.contains { m in
            m.fromMe && m.date >= since.addingTimeInterval(-Self.evidenceSlack)
                && MessagePayloadHash.compute(conversationId: job.conversationId, body: m.body) == job.payloadHash
        }
        guard found else { return job }
        var updated = job
        updated.outcome = .confirmedSent
        updated.foundOutgoing = true
        updated.finishedAt = now()
        save(updated)
        MessagesActivityLog.shared.record(principal: job.principal, kind: .send(.confirmedSent), conversationId: job.conversationId)
        return updated
    }

    /// After an import: confirm every job waiting on evidence.
    func confirmFromImport() {
        for job in jobs() where job.outcome == .submittedToOS { _ = refreshed(job) }
    }

    // MARK: - Job records (metadata only)

    func jobs() -> [SendJobRecord] {
        guard let data = defaults.data(forKey: Self.jobsKey),
              let list = try? JSONDecoder().decode([SendJobRecord].self, from: data) else { return [] }
        return list
    }

    func jobs(for principal: String) -> [SendJobRecord] {
        jobs().filter { $0.principal == principal && !$0.conversationId.isEmpty }
    }

    private func save(_ job: SendJobRecord) {
        var list = jobs().filter { $0.jobId != job.jobId }
        list.insert(job, at: 0)
        let cutoff = now().addingTimeInterval(-Self.keepFor)
        list = Array(list.filter { $0.createdAt >= cutoff }.prefix(Self.keepJobs))
        if let data = try? JSONEncoder().encode(list) { defaults.set(data, forKey: Self.jobsKey) }
    }

    private func removeJob(_ jobId: String) {
        let list = jobs().filter { $0.jobId != jobId }
        if let data = try? JSONEncoder().encode(list) { defaults.set(data, forKey: Self.jobsKey) }
    }

    private static func string(_ value: Any?) -> String? {
        guard let text = (value as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
        return text
    }

    private static func bad(_ message: String) -> AppPhoneRPCError { AppPhoneRPCError(code: "bad_request", message: message) }
}

// MARK: - Compose sheet (D10)

/// Presents `MFMessageComposeViewController` over the top screen, prefilled
/// with the exact recipient and text. The person taps Send; the result maps
/// to `.sent` / `.cancelled` / `.failed`.
@MainActor
final class ComposeSheetPresenter: NSObject, MessageComposing, MFMessageComposeViewControllerDelegate {
    static let shared = ComposeSheetPresenter()

    private var continuation: CheckedContinuation<ComposeOutcome, Never>?
    private weak var sheet: MFMessageComposeViewController?

    func compose(recipient: String, body: String) async -> ComposeOutcome {
        guard MFMessageComposeViewController.canSendText() else { return .unavailable("cannot_send_text") }
        guard continuation == nil else { return .unavailable("busy") }
        guard UIApplication.shared.applicationState == .active, let top = Self.topController() else {
            return .unavailable("not_in_front")
        }
        let controller = MFMessageComposeViewController()
        controller.recipients = [recipient]
        controller.body = body
        controller.messageComposeDelegate = self
        sheet = controller
        return await withCheckedContinuation { continuation in
            self.continuation = continuation
            top.present(controller, animated: true)
        }
    }

    func dismissOpenSheet() -> Bool {
        guard let sheet, continuation != nil else { return false }
        sheet.dismiss(animated: true)
        finish(.cancelled)
        return true
    }

    nonisolated func messageComposeViewController(_ controller: MFMessageComposeViewController,
                                                  didFinishWith result: MessageComposeResult) {
        MainActor.assumeIsolated {
            controller.dismiss(animated: true)
            switch result {
            case .sent: finish(.sent)
            case .cancelled: finish(.cancelled)
            case .failed: finish(.failed)
            @unknown default: finish(.failed)
            }
        }
    }

    private func finish(_ outcome: ComposeOutcome) {
        let pending = continuation
        continuation = nil
        sheet = nil
        pending?.resume(returning: outcome)
    }

    private static func topController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let window = scenes.flatMap(\.windows).first { $0.isKeyWindow } ?? scenes.first?.windows.first
        var top = window?.rootViewController
        while let presented = top?.presentedViewController { top = presented }
        return top
    }
}

// MARK: - Recent activity (per agent; metadata only)

/// What happened on this iPhone for each agent: texts and access changes.
/// Ids and states only, never text, names or numbers.
@MainActor
final class MessagesActivityLog: ObservableObject {
    static let shared = MessagesActivityLog()

    enum Kind: Equatable, Sendable {
        case send(SendOutcomeState)
        case accessAllowed(chats: Int, canSend: Bool)
        case accessChanged(chats: Int, canSend: Bool)
        case accessDenied
        case revoked

        var code: String {
            switch self {
            case .send(let state): return "send.\(state.rawValue)"
            case .accessAllowed: return "access.allowed"
            case .accessChanged: return "access.changed"
            case .accessDenied: return "access.denied"
            case .revoked: return "access.revoked"
            }
        }
    }

    struct Entry: Codable, Identifiable, Equatable, Sendable {
        let id: String
        let principal: String
        let code: String
        let chats: Int?
        let canSend: Bool?
        let conversationId: String?
        let at: Date

        /// Plain words for the activity list.
        var title: String {
            switch code {
            case "send.submitted_to_os": return "Text handed to Messages"
            case "send.confirmed_sent": return "Text sent (seen in Messages)"
            case "send.failed": return "Text not sent"
            case "send.cancelled": return "Text cancelled"
            case "send.unknown": return "Text may not have gone out"
            case "access.allowed": return "Access allowed"
            case "access.changed": return "Access changed"
            case "access.denied": return "Access request declined"
            case "access.revoked": return "Access revoked"
            default: return "Activity"
            }
        }

        var detail: String? {
            guard let chats else { return nil }
            let chatWord = "\(chats) chat\(chats == 1 ? "" : "s")"
            return canSend == true ? "\(chatWord) · can ask to send texts" : chatWord
        }
    }

    @Published private(set) var entries: [Entry] = []
    private let defaults: UserDefaults
    private static let key = "nativeBridge.messages.activity"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if let data = defaults.data(forKey: Self.key), let list = try? JSONDecoder().decode([Entry].self, from: data) {
            entries = list
        }
    }

    func record(principal: String, kind: Kind, conversationId: String? = nil, at: Date = Date()) {
        var chats: Int?
        var canSend: Bool?
        switch kind {
        case .accessAllowed(let c, let s), .accessChanged(let c, let s): chats = c; canSend = s
        default: break
        }
        let entry = Entry(id: UUID().uuidString, principal: principal, code: kind.code, chats: chats, canSend: canSend,
                          conversationId: conversationId, at: at)
        entries = Array(([entry] + entries).prefix(300))
        if let data = try? JSONEncoder().encode(entries) { defaults.set(data, forKey: Self.key) }
    }

    func entries(for principal: String) -> [Entry] { entries.filter { $0.principal == principal } }
}

// MARK: - I3 join: the send shortcut drains this executor's queue

extension SendExecutor: MessagesSendQueue {
    func pendingSends() async throws -> [PendingSend] {
        takeTexts().map {
            PendingSend(id: $0.id, recipient: $0.recipient, body: $0.body, idempotencyKey: $0.idempotencyKey)
        }
    }

    func complete(id: String, outcome: SendOutcome, detail: String?) async throws {
        // `detail` is free text from the Shortcut: never kept or logged.
        completeText(id: id, result: QueuedTextResult(rawValue: outcome.rawValue) ?? .failed)
    }

    /// Called once at app launch: the I3 intents read approved texts from this
    /// executor, and sends go through the send shortcut when it is installed
    /// (otherwise the compose sheet, D10).
    static func installShortcutQueue() {
        MessagesSendQueueRegistry.install(shared)
        shared.shortcutQueueInstalled = true
    }
}
