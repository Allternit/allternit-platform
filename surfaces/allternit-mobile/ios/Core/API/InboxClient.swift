import Foundation

/// The owner's "Needs you" inbox — runtime `GET /api/v1/inbox?scope=needs_you`
/// (allternit-api on the user's computer, relayed like Cowork sessions; the
/// web's src/lib/inbox/inbox-api.ts). Items come from where the work lives,
/// so approve / deny / dismiss / snooze / retry change the real thing.
struct InboxItem: Decodable, Identifiable, Equatable, Sendable {
    struct Primary: Decodable, Equatable, Sendable {
        /// approve · open · reply · callback · retry
        let action: String
        let label: String
    }

    struct Provenance: Decodable, Equatable, Sendable {
        let trust: String?
        let sourceKind: String?
        /// Native Bridge (contract §6.2 taint): the text was written in a turn
        /// that read the owner's messages.
        let tainted: Bool?
        let source: String?
    }

    let id: String
    let kind: String
    let botId: String
    let botName: String
    let threadId: String?
    let person: String?
    let summary: String
    let at: String
    let primary: Primary
    let actions: [String]
    let severity: String?
    let attentionKind: String?
    let provenance: Provenance?
    /// `peer_held` items: what the outside agent said.
    let text: String?
    /// Hash of the text and recipient; sent back with Approve so a changed item answers 409.
    let contentHash: String?
    /// `phone_action` on a phone approval hold (docs/api/phone-holds.mdx):
    /// Review only, never approved from a row, notification or Siri.
    let subkind: String?
    /// A phone hold's `detail.phone` (what the bot wants to do on which phone).
    let detail: Detail?
    /// Ready for you (CONTRACT.md §7): drafted ahead by the ready scan.
    let ready: Bool?
    let readySeq: Int?
    /// Ready v2: how the sequence answers this item (approve, reply, resolve, open).
    /// Cleared by `fetchReady` when the runtime answered v1 (no `kinds`).
    var readyAnswer: String?
    /// A kernel approval behind the row (`readyAnswer == "resolve"`).
    let kernel: ReadyKernel?
    /// The answer card (envelope v1 with `actions`); an unreadable card is nil, never a lost row.
    let card: LossyAnswerCard?
    /// true = a row, card or notification may offer Approve. Missing means no
    /// (docs/contracts/CONTRACT-need-you.md section 1); read `approvesInline`.
    let approveInline: Bool?
    /// The item's whole text and recipient, as the owner approves them.
    let full: Full?
    /// The `review` key of a text, call or email. nil: the item has no such key.
    let review: ReviewSlot?
    /// Why there is no review; shown as the computer wrote it.
    let reviewUnavailable: HeldSendReview.Unavailable?
    /// Text holds: the hash the review sheet shows and sends back with Send.
    let payloadHash: String?
    /// Text holds: the hold's deadline (ISO 8601).
    let expiresAt: String?

    struct Full: Decodable, Equatable, Sendable {
        let to: String?
        let toName: String?
        let text: String?
    }

    /// Tells `"review": null` (deny only) apart from no `review` key at all.
    struct ReviewSlot: Decodable, Equatable, Sendable {
        /// nil: the whole message is not on file, or not readable here.
        let review: HeldSendReview.Review?
    }

    struct ReadyKernel: Decodable, Equatable, Sendable {
        let requestId: String
        let actionSummary: String?
        let actionClass: String?
        let humanOnly: Bool?
        var trustHost: String? = nil
    }

    /// The card kind: the server's `readyAnswer`; a v1 item is a ready_action, so it approves.
    var answerKind: ReadyAnswerKind {
        if let raw = readyAnswer, let kind = ReadyAnswerKind(rawValue: raw) { return kind }
        if readyAnswer != nil { return .open }
        return kind == "ready_action" ? .approve : .open
    }

    /// A card the app can't read must not hide the item.
    struct LossyAnswerCard: Decodable, Equatable, Sendable {
        let envelope: AnswerCardEnvelope?
        init(from decoder: Decoder) throws { envelope = try? AnswerCardEnvelope(from: decoder) }
    }

    var answerCard: AnswerCardEnvelope? { card?.envelope }
    /// In the Ready sequence and at the top of the Inbox.
    var isReady: Bool { kind == "ready_action" || ready == true }

    struct Detail: Decodable, Equatable, Sendable {
        let phone: PhoneHoldDetail?
        /// A text an agent wants to send from the owner's iPhone (`subkind: "text_send"`).
        let textSend: TextSendDetail?
        /// An outside app asking to read Messages (`messages_access`).
        let messagesAccess: MessagesAccessDetail?
        /// A write an agent wants to make on the owner's Mac (`subkind: "device_write"`).
        let deviceWrite: DeviceWriteDetail?

        private enum CodingKeys: String, CodingKey { case phone, textSend, messagesAccess, deviceWrite }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            // One unreadable part must not hide the whole row.
            phone = try? c.decodeIfPresent(PhoneHoldDetail.self, forKey: .phone)
            textSend = try? c.decodeIfPresent(TextSendDetail.self, forKey: .textSend)
            messagesAccess = try? c.decodeIfPresent(MessagesAccessDetail.self, forKey: .messagesAccess)
            deviceWrite = try? c.decodeIfPresent(DeviceWriteDetail.self, forKey: .deviceWrite)
        }

        init(phone: PhoneHoldDetail?, textSend: TextSendDetail? = nil, messagesAccess: MessagesAccessDetail? = nil, deviceWrite: DeviceWriteDetail? = nil) {
            self.deviceWrite = deviceWrite
            self.phone = phone
            self.textSend = textSend
            self.messagesAccess = messagesAccess
        }
    }

    var canApprove: Bool { actions.contains("approve") }
    var canRetry: Bool { actions.contains("retry") }
    var isPeerHeld: Bool { attentionKind == "peer_held" }
    var isCritical: Bool { kind == "attention" && severity == "critical" }
    var isPhoneAction: Bool { subkind == "phone_action" }
    /// A text hold (Native Bridge): approved only on the full text review sheet.
    var isTextSend: Bool { subkind == "text_send" }
    /// A Mac write hold (device contract section 8): approved only on the full device write sheet.
    var isDeviceWrite: Bool { subkind == "device_write" }
    /// An outside app asking for Messages access: answered on this iPhone's own screen.
    var isMessagesAccess: Bool { subkind == "messages_access" || kind == "messages_access" }
    /// An agent's mail from the owner's own account (`mail:<id>`). Its text is not
    /// in the item and this app has no screen for it: denied here, approved on the web or computer.
    var isMailSend: Bool { subkind == "mail_send" }
    /// An email with no `review` key comes from an older computer that keeps only a preview.
    private var isEmailWithoutReview: Bool { kind == "email_draft" && review == nil }
    /// There is nothing whole to read, so Deny is the only answer.
    var isDenyOnly: Bool {
        !isMailSend && (review.map { $0.review == nil } ?? isEmailWithoutReview || (actions.contains("deny") && !canApprove))
    }
    var denyOnlyReason: String {
        if let message = reviewUnavailable?.message, !message.isEmpty { return message }
        return isEmailWithoutReview
            ? "This computer can't show the whole email. Update Allternit on it to read and approve emails here."
            : "The whole message can't be shown here, so it can't be approved. Deny it and ask the bot to send it again."
    }
    /// The only rule for Approve on a row, card, notification, widget or Siri.
    var approvesInline: Bool {
        approveInline == true && canApprove && review == nil
            && !isPhoneAction && !isTextSend && !isDeviceWrite && !isMessagesAccess && !isMailSend && !isDenyOnly
    }
    /// Answered on a review screen, never from a row, a notification, a widget or Siri.
    /// A ready draft is answered on its own card, which shows all of it.
    var needsReviewScreen: Bool {
        isPhoneAction || isTextSend || isDeviceWrite || isMessagesAccess || review != nil || isDenyOnly
            || (kind != "ready_action" && primary.action == "approve" && canApprove && !approvesInline)
            || isMailSend
    }
    /// The hold id behind an `approval:<id>` item.
    var holdId: String { id.hasPrefix("approval:") ? String(id.dropFirst("approval:".count)) : id }
}

extension KeyedDecodingContainer {
    /// Picked by `InboxItem`'s decoding for its `review`: a null or unreadable
    /// review is still a review item, one that can only be denied.
    func decodeIfPresent(_ type: InboxItem.ReviewSlot.Type, forKey key: Key) throws -> InboxItem.ReviewSlot? {
        guard contains(key) else { return nil }
        return InboxItem.ReviewSlot(review: try? decodeIfPresent(HeldSendReview.Review.self, forKey: key))
    }

    func decodeIfPresent(_ type: InboxItem.Full.Type, forKey key: Key) throws -> InboxItem.Full? {
        guard contains(key) else { return nil }
        return try? decode(InboxItem.Full.self, forKey: key)
    }

    func decodeIfPresent(_ type: HeldSendReview.Unavailable.Type, forKey key: Key) throws -> HeldSendReview.Unavailable? {
        guard contains(key) else { return nil }
        return try? decode(HeldSendReview.Unavailable.self, forKey: key)
    }
}

/// How a Ready item is answered (`readyAnswer` of Ready v2).
enum ReadyAnswerKind: String, Equatable, Sendable { case approve, reply, resolve, open }

/// `ready` of `GET /api/v1/inbox?scope=ready`: what the new-chat sequence and its show rule read.
struct ReadyCounts: Decodable, Equatable, Sendable {
    let count: Int
    let newestSeq: Int
    let seenSeq: Int

    /// Only when something is waiting that was not shown yet (`shouldShowReady`).
    var shouldShow: Bool { count > 0 && newestSeq > seenSeq }
}

struct ReadyInbox: Equatable, Sendable {
    let items: [InboxItem]
    let counts: ReadyCounts
    /// Transport provenance, not a server-supplied field. Trust must stay on the source computer.
    var runtimeId: String? = nil
    var runtimeOwnerId: String? = nil
}

/// `detail.textSend` of a text hold (contract §5.1). The text stays on the
/// owner's runtime and phone; the push carries none of it.
struct TextSendDetail: Decodable, Equatable, Sendable {
    let jobId: String?
    let phoneId: String?
    let principal: String?
    let conversationId: String?
    let conversationTitle: String?
    let isGroup: Bool?
    let groupLabel: String?
    let channel: String?
    let text: String?
    let payloadHash: String?
    let expiresAt: String?
}

/// `detail.deviceWrite` of a Mac write hold (device contract section 8).
struct DeviceWriteDetail: Decodable, Equatable, Sendable {
    let method: String?
    let params: [String: JSONValue]?
    let deviceName: String?
    let summary: String?
    let payloadHash: String?
    let expiresAt: String?
}

/// `detail.messagesAccess` of a "Grant messages access" item (contract §5.2).
struct MessagesAccessDetail: Decodable, Equatable, Sendable {
    let principal: String?
    let client: String?
    let phoneId: String?
    let scopes: [String]?
    let expiresAt: String?
}

/// Why Send on the text review sheet did not go through (contract §3.3).
enum TextSendApproveError: Error, Equatable, LocalizedError {
    /// 409 `changed`: the text or recipient changed after it was shown.
    case changed
    /// 409 `expired`: the 30 minutes ran out.
    case expired
    /// 409 `review_required`: this screen did not count as a full review.
    case reviewRequired
    /// 429 `rate_limited`: more than 5 texts to this chat in an hour.
    case rateLimited
    /// 404: already answered somewhere else.
    case alreadyHandled
    case other(String?)

    var errorDescription: String? {
        switch self {
        case .changed: return "This text changed after you opened it. Close this and review the new text."
        case .expired: return "This text waited more than 30 minutes, so it ran out of time. Nothing was sent."
        case .reviewRequired: return "This text can only be approved on its full review screen. Nothing was sent."
        case .rateLimited: return "Your agents already sent 5 texts to this chat in the last hour. Try again later. Nothing was sent."
        case .alreadyHandled: return "This text was already answered on another screen."
        case .other(let message): return message ?? "That didn't go through. Try again."
        }
    }

    /// Reads the runtime's answer. The status decides when the body has no code.
    static func from(status: Int, code: String?, message: String?) -> TextSendApproveError {
        switch (code, status) {
        case ("changed", _): return .changed
        case ("expired", _): return .expired
        case ("review_required", _): return .reviewRequired
        case ("rate_limited", _), (_, 429): return .rateLimited
        case (_, 404): return .alreadyHandled
        case (_, 409): return .changed
        default: return .other(message)
        }
    }
}

/// `detail.phone` of a phone approval hold. Every field is optional: the
/// runtime adds `to`/`text` only for a text or call.
struct PhoneHoldDetail: Decodable, Equatable, Sendable {
    let serial: String?
    let phoneName: String?
    let platform: String?
    let app: String?
    let effect: String?
    let tool: String?
    let intent: String?
    let goal: String?
    let runId: String?
    let step: Int?
    let to: String?
    let text: String?
    let element: Element?

    struct Element: Decodable, Equatable, Sendable {
        let label: String?
    }
}


/// A pending AllternitOS kernel approval, from the cloud relay
/// `GET /api/v1/kernel/relay/approvals`. The model never approves one: only
/// the signed-in person does, after reading the exact action.
struct KernelApproval: Decodable, Identifiable, Equatable, Sendable {
    struct Kernel: Decodable, Equatable, Sendable {
        let requestId: String
        let runId: String?
        /// Who asked (the agent or bot the kernel run belongs to).
        let assignee: String?
        let actionClass: String?
        /// The exact action, as the kernel wrote it. Shown whole in the detail.
        let actionSummary: String?
        let actionHash: String?
        /// ISO-8601 or epoch seconds/milliseconds; see `deadlineDate`.
        let deadline: Date?
        let humanOnly: Bool
        let trustHost: String?

        private enum CodingKeys: String, CodingKey {
            case requestId, runId, assignee, actionClass, actionSummary, actionHash, deadline, humanOnly, trustHost
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            requestId = try c.decode(String.self, forKey: .requestId)
            trustHost = try? c.decodeIfPresent(String.self, forKey: .trustHost)
            runId = try? c.decodeIfPresent(String.self, forKey: .runId)
            assignee = try? c.decodeIfPresent(String.self, forKey: .assignee)
            actionClass = try? c.decodeIfPresent(String.self, forKey: .actionClass)
            actionSummary = try? c.decodeIfPresent(String.self, forKey: .actionSummary)
            actionHash = try? c.decodeIfPresent(String.self, forKey: .actionHash)
            // Unknown means human-only: the safe reading.
            humanOnly = (try? c.decodeIfPresent(Bool.self, forKey: .humanOnly)) ?? true
            if let text = try? c.decodeIfPresent(String.self, forKey: .deadline) {
                let fractional = ISO8601DateFormatter()
                fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
                deadline = fractional.date(from: text) ?? ISO8601DateFormatter().date(from: text)
            } else if let number = try? c.decodeIfPresent(Double.self, forKey: .deadline) {
                deadline = Date(timeIntervalSince1970: number > 1e11 ? number / 1000 : number)
            } else {
                deadline = nil
            }
        }
    }

    let runtimeId: String
    let kernel: Kernel
    let resolveRoute: String?

    var requestId: String { kernel.requestId }
    var id: String { Self.key(runtimeId: runtimeId, requestId: requestId) }
    static func key(runtimeId: String, requestId: String) -> String { "\(runtimeId)/\(requestId)" }
}

/// Plain reasons a kernel approval could not be answered.
enum KernelResolveError: LocalizedError, Equatable {
    case forbiddenCaller
    case tokenExpired
    case kernelUnavailable
    case other(String)

    var errorDescription: String? {
        switch self {
        case .forbiddenCaller: return "Only you can answer this, from your signed-in account on this phone."
        case .tokenExpired: return "This request ran out of time. Ask the agent to send it again."
        case .kernelUnavailable: return "Your computer's kernel can't be reached right now. Try again in a moment."
        case .other(let text): return text
        }
    }
}

/// `GET /api/v1/inbox/{id}`.
private struct WaitingOne<Item: Decodable>: Decodable { let item: Item }

/// `GET /api/v1/inbox?scope=needs_you`; a row that can't be read is left out.
private struct WaitingList<Item: Decodable>: Decodable {
    struct Row: Decodable {
        let item: Item?
        init(from decoder: Decoder) throws { item = try? Item(from: decoder) }
    }
    let needsYou: [Row]?
}

final class InboxClient: @unchecked Sendable {
    static let shared = InboxClient()

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    /// nil = this computer's runtime has no inbox yet (404). A 503 is thrown, so the last list stays.
    func list() async throws -> [InboxItem]? {
        let request = try await client.authorizedRequest(path: "inbox?scope=needs_you")
        do {
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            try client.validate(response, data: data)
            // One row the app can't read (a newer kind) must not hide the rest.
            struct Lossy: Decodable {
                let item: InboxItem?
                init(from decoder: Decoder) throws { item = try? InboxItem(from: decoder) }
            }
            struct Body: Decodable { let needsYou: [Lossy]? }
            do {
                // `kernel:<request_id>` rows come from the relay (`kernelApprovals()`),
                // which can resolve them; the generic approve verb answers 409 USE_KERNEL_ROUTE.
                return try JSONDecoder().decode(Body.self, from: data).needsYou?
                    .compactMap(\.item).filter { !$0.id.hasPrefix("kernel:") } ?? []
            } catch {
                throw APIError.decoding(error)
            }
        } catch APIError.httpError(let status, _) where status == 404 {
            return nil
        }
    }

    /// One item that is still waiting, also when it was dismissed or snoozed;
    /// nil once it is decided. An older computer has no such route (404 without
    /// a code), so its list is read instead.
    func waiting(_ id: String) async throws -> InboxItem? {
        try await Self.waitingItem(id, as: InboxItem.self, client: client)
    }

    static func waitingItem<Item: Decodable & Identifiable & Sendable>(
        _ id: String, as type: Item.Type, client: APIClient
    ) async throws -> Item? where Item.ID == String {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        let request = try await client.authorizedRequest(path: "inbox/\(escaped)")
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        let status = (response as? HTTPURLResponse)?.statusCode
        if status == 404, APIErrorBody.parse(data).code != nil { return nil }
        do {
            if status != 404, status != 405 {
                try client.validate(response, data: data)
                return try JSONDecoder().decode(WaitingOne<Item>.self, from: data).item
            }
            let all = try await client.authorizedRequest(path: "inbox?scope=needs_you")
            let (rows, answer) = try await InstanceConnection.runtimeAPIData(for: all, session: client.session)
            try client.validate(answer, data: rows)
            return try JSONDecoder().decode(WaitingList<Item>.self, from: rows).needsYou?
                .compactMap(\.item).first { $0.id == id }
        } catch let error as DecodingError {
            throw APIError.decoding(error)
        }
    }

    /// The ready scan's drafts (`GET /api/v1/inbox?scope=ready&v=2`). nil = nothing to show:
    /// an older runtime with no ready scope (404 / 503), or an answer without `ready`.
    /// An answer without `kinds` is v1: every item keeps today's approve card.
    func fetchReady() async throws -> ReadyInbox? {
        let source = try? await TrustedHostsClient().target()
        let request = try await client.authorizedRequest(path: "inbox?scope=ready&v=2")
        do {
            let data: Data
            let response: URLResponse
            if let source {
                // Freeze the source so a runtime selection change cannot relabel an old card.
                if let runtimeId = source.runtimeId {
                    (data, response) = try await RuntimeRelayClient.shared.send(request, runtimeId: runtimeId)
                } else {
                    (data, response) = try await client.session.data(for: request)
                }
            } else {
                (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            }
            try client.validate(response, data: data)
            do {
                var ready = try Self.parseReady(data)
                // A changed account gets no trust provenance, even if the old fetch finishes.
                if let source, await AuthManager.shared.currentUserId == source.userId {
                    ready?.runtimeId = source.runtimeId
                    ready?.runtimeOwnerId = source.userId
                }
                return ready
            } catch {
                throw APIError.decoding(error)
            }
        } catch APIError.httpError(let status, _) where status == 404 || status == 503 {
            return nil
        }
    }

    /// Reads a ready answer. v2 = has `kinds`. Without `ready` there is nothing to show (nil).
    static func parseReady(_ data: Data) throws -> ReadyInbox? {
        struct Lossy: Decodable {
            let item: InboxItem?
            init(from decoder: Decoder) throws { item = try? InboxItem(from: decoder) }
        }
        struct Body: Decodable { let items: [Lossy]?; let ready: ReadyCounts?; let kinds: [String]? }
        let body = try JSONDecoder().decode(Body.self, from: data)
        guard let counts = body.ready else { return nil }
        let v2 = body.kinds != nil
        let items = (body.items ?? []).compactMap(\.item).map { item -> InboxItem in
            var item = item
            if !v2 { item.readyAnswer = nil }
            return item
        }
        return ReadyInbox(items: items, counts: counts)
    }

    /// Posts the seen marker (`POST /api/v1/inbox/ready/seen`); the runtime only moves it forward.
    /// 404 / 503 = an older runtime: nothing to mark, so it counts as done.
    func markReadySeen(_ seq: Int) async throws {
        var request = try await client.authorizedRequest(path: "inbox/ready/seen", method: "POST")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["seq": seq])
        do {
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            try client.validate(response, data: data)
        } catch APIError.httpError(let status, _) where status == 404 || status == 503 {
        }
    }

    // MARK: Ready for you setting

    /// `ready_scan_enabled` (Settings, "Prepare things for me"), `GET /api/v1/runtime/settings`.
    /// On unless the runtime says off; nil = the row stays hidden: the runtime has no such
    /// setting (404 / 503) or says `ready_scan_available` is false.
    func readyScanEnabled() async throws -> Bool? {
        let request = try await client.authorizedRequest(path: "runtime/settings")
        do {
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            try client.validate(response, data: data)
            let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            if (object?["ready_scan_available"] as? Bool) == false { return nil }
            return (object?["ready_scan_enabled"] as? Bool) ?? true
        } catch APIError.httpError(let status, _) where status == 404 || status == 503 {
            return nil
        }
    }

    func setReadyScanEnabled(_ on: Bool) async throws {
        var request = try await client.authorizedRequest(path: "runtime/settings", method: "PUT")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["ready_scan_enabled": on])
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
    }

    /// Answers the kernel approval behind a Ready card through the relay's resolve route.
    /// The request is matched on the relay list, so the route gets its runtime id.
    func resolveKernelRequest(_ requestId: String, approve: Bool) async throws {
        guard let match = try await kernelApprovals().first(where: { $0.requestId == requestId }) else {
            throw APIError.httpError(statusCode: 409, message: nil)
        }
        try await resolveKernel(match, approve: approve)
        await InboxStore.shared.noteReceipt(requestId: requestId)
    }

    /// Approve on a row the computer marked `approveInline`, pinned by the hash
    /// of what it showed.
    func approveInline(_ item: InboxItem) async throws {
        guard item.approvesInline else { throw SendRefusal.reviewRequired }
        try await approveReviewed(item.id, contentHash: item.contentHash)
    }

    /// Approve on a full review screen (docs/contracts/CONTRACT-need-you.md
    /// section 3): `surface: "ios_sheet"` and the `contentHash` it showed.
    /// A refusal the screen can explain is thrown as `SendRefusal`.
    func approveFromReview(_ id: String, contentHash: String?) async throws {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        var request = try await client.authorizedRequest(path: "inbox/\(escaped)/approve", method: "POST")
        var body = ["decision": "approve", "surface": "ios_sheet"]
        if let contentHash, !contentHash.isEmpty { body["contentHash"] = contentHash }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        try await request.addPersonProof()
        let (data, response) = try await SendProblem.data(for: request, session: client.session, maySend: true)
        if (response as? HTTPURLResponse)?.statusCode == 409,
           let refusal = SendRefusal(rawValue: (APIErrorBody.parse(data).code ?? "").lowercased()) {
            throw refusal
        }
        try SendProblem.check(response, data: data, approve: true)
        try client.validate(response, data: data)
    }

    /// Approve on a Ready card: `surface: "app"` and the hash the card showed,
    /// so a draft that changed meanwhile answers 409.
    /// Returns the response's `result.answerLine` (a ready card's answer line), if any.
    @discardableResult
    func approveReviewed(_ id: String, contentHash: String?) async throws -> String? {
        var body: [String: Any] = ["surface": "app"]
        if let contentHash, !contentHash.isEmpty { body["contentHash"] = contentHash }
        let data = try await act(id, "approve", body: body)
        return Self.answerLine(in: data)
    }

    /// `result.answerLine` of an approve response; nil when absent or blank.
    static func answerLine(in data: Data?) -> String? {
        guard let data,
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let result = object["result"] as? [String: Any],
              let line = (result["answerLine"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !line.isEmpty else { return nil }
        return line
    }
    /// Send on the text review sheet (contract §5.1): `surface: "ios_sheet"` and
    /// the `payloadHash` the sheet showed. Throws `TextSendApproveError` with
    /// the runtime's code, so the sheet can say exactly what happened.
    func approveTextSend(_ id: String, payloadHash: String) async throws {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        var request = try await client.authorizedRequest(path: "inbox/\(escaped)/approve", method: "POST")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["surface": "ios_sheet", "payloadHash": payloadHash])
        try await request.addPersonProof()
        let (data, response) = try await SendProblem.data(for: request, session: client.session, maySend: true)
        try SendProblem.check(response, data: data, approve: true)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200...299).contains(http.statusCode) else {
            let body = APIErrorBody.parse(data)
            throw TextSendApproveError.from(status: http.statusCode, code: body.code, message: body.calmMessage)
        }
    }

    /// Don't send on the text review sheet. Deny works from any surface.
    func denyTextSend(_ id: String) async throws {
        try await act(id, "approve", body: ["decision": "deny", "surface": "ios_sheet"])
    }

    /// Deny from a Ready card, pinned by the same content hash as Approve (a changed item answers 409).
    func denyReviewed(_ id: String, contentHash: String?) async throws {
        var body: [String: Any] = ["surface": "app", "decision": "deny"]
        if let contentHash, !contentHash.isEmpty { body["contentHash"] = contentHash }
        try await act(id, "approve", body: body)
    }
    func deny(_ id: String) async throws { try await act(id, "approve", body: ["decision": "deny"]) }
    /// Also how a held message from an outside agent is refused.
    func dismiss(_ id: String) async throws { try await act(id, "dismiss") }
    func retry(_ id: String) async throws { try await act(id, "retry") }
    func snooze(_ id: String, minutes: Int = 60) async throws { try await act(id, "snooze", body: ["minutes": minutes]) }

    /// Background path (notification buttons, Live Activity, App Intents):
    /// sends `bearer` as given, never asking AuthManager, and relays to
    /// `runtimeId` (the item's own computer) when set, else the active one.
    /// Unlike the sheet's calls it does not swallow 404, so the caller can
    /// tell "already handled" from "done".
    func act(_ id: String, verb: String, body: [String: Any] = [:], runtimeId: String?, bearer: String) async throws {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        var request = URLRequest(url: client.baseURL.appendingPathComponent("inbox/\(escaped)/\(verb)"))
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        // The person's session when Clerk has loaded; a device token isn't one and the runtime ignores it.
        let maySend = Self.maySend(verb, body)
        if verb == "approve", maySend { request.setValue(bearer, forHTTPHeaderField: URLRequest.personProofHeader) }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let data: Data
        let response: URLResponse
        if let runtimeId {
            let relay = RuntimeRelayClient(session: client.session, tokenProvider: { bearer })
            do {
                (data, response) = try await relay.send(request, runtimeId: runtimeId)
            } catch {
                throw SendProblem.lost(error, maySend: maySend)
            }
        } else {
            (data, response) = try await SendProblem.data(for: request, session: client.session, maySend: maySend)
        }
        if verb == "approve" || maySend { try SendProblem.check(response, data: data, approve: maySend) }
        try client.validate(response, data: data)
    }

    /// An approve or a resend can make something go out; a deny, dismiss or snooze can't.
    private static func maySend(_ verb: String, _ body: [String: Any]) -> Bool {
        verb == "retry" || (verb == "approve" && body["decision"] as? String != "deny")
    }

    @discardableResult
    private func act(_ id: String, _ verb: String, body: [String: Any] = [:]) async throws -> Data? {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        var request = try await client.authorizedRequest(path: "inbox/\(escaped)/\(verb)", method: "POST")
        let maySend = Self.maySend(verb, body)
        if verb == "approve", maySend { try await request.addPersonProof() }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        do {
            let (data, response) = try await SendProblem.data(for: request, session: client.session, maySend: maySend)
            if verb == "approve" || maySend { try SendProblem.check(response, data: data, approve: maySend) }
            try client.validate(response, data: data)
            return data
        } catch APIError.httpError(let status, _) where status == 404 {
            // Already handled elsewhere (another device, the bot). Never shown as approved.
            if verb == "approve", maySend { throw SendProblem.decided(NotificationStrings.alreadyHandled) }
            return nil
        }
    }

    // MARK: Kernel approvals (cloud relay, Clerk session only)

    private static let pathSegment = CharacterSet.urlPathAllowed.subtracting(["/"])

    /// Pending kernel approvals, newest first as the server sends them.
    func kernelApprovals() async throws -> [KernelApproval] {
        let request = try await client.authorizedRequest(path: "kernel/relay/approvals")
        let (data, response) = try await client.session.data(for: request)
        try client.validate(response, data: data)
        struct Lossy: Decodable {
            let item: KernelApproval?
            init(from decoder: Decoder) throws { item = try? KernelApproval(from: decoder) }
        }
        struct Body: Decodable { let items: [Lossy]? }
        do {
            return try JSONDecoder().decode(Body.self, from: data).items?.compactMap(\.item) ?? []
        } catch {
            throw APIError.decoding(error)
        }
    }

    /// Approve or deny one kernel request. Goes to the cloud with the signed-in
    /// session, never from a notification button, so the exact action was read first.
    func resolveKernel(_ approval: KernelApproval, approve: Bool, note: String? = nil) async throws {
        let rt = approval.runtimeId.addingPercentEncoding(withAllowedCharacters: Self.pathSegment) ?? approval.runtimeId
        let rq = approval.requestId.addingPercentEncoding(withAllowedCharacters: Self.pathSegment) ?? approval.requestId
        var request = try await client.authorizedRequest(path: "kernel/relay/approvals/\(rt)/\(rq)/resolve", method: "POST")
        var body: [String: Any] = ["decision": approve ? "approve" : "deny"]
        if let note, !note.isEmpty { body["note"] = note }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await client.session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        if (200...299).contains(http.statusCode) { return }
        let parsed = APIErrorBody.parse(data)
        switch (parsed.code, http.statusCode) {
        case ("forbidden_caller", _), (_, 403): throw KernelResolveError.forbiddenCaller
        case ("token_expired", _), (_, 409): throw KernelResolveError.tokenExpired
        case ("kernel_unavailable", _), (_, 503): throw KernelResolveError.kernelUnavailable
        default:
            try client.validate(response, data: data)
            throw KernelResolveError.other("That didn't go through. Try again.")
        }
    }
}

// MARK: - Runtime-owned trusted hosts (never the cloud kernel store)

struct TrustedHost: Decodable, Identifiable, Equatable, Sendable {
    let host: String
    let addedAt: String
    var id: String { host }

    private enum CodingKeys: String, CodingKey { case host, addedAt = "added_at" }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        host = try c.decode(String.self, forKey: .host)
        if let text = try? c.decode(String.self, forKey: .addedAt) { addedAt = text }
        else { addedAt = String(try c.decode(Double.self, forKey: .addedAt)) }
    }

    var addedLabel: String {
        let date: Date?
        if let epoch = Double(addedAt) {
            date = Date(timeIntervalSince1970: epoch > 1e11 ? epoch / 1000 : epoch)
        } else {
            let formatter = ISO8601DateFormatter()
            formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            date = formatter.date(from: addedAt) ?? ISO8601DateFormatter().date(from: addedAt)
        }
        return date.map { "Added " + $0.formatted(date: .abbreviated, time: .omitted) } ?? "Added \(addedAt)"
    }
}

struct TrustedHostsError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

@MainActor
struct TrustedHostsClient {
    /// Frozen before an owner check or a list load. No write may silently follow a new computer/account.
    struct Target: Equatable, Sendable {
        let runtimeId: String?
        let userId: String
        let baseURL: URL
    }

    static let noComputer = "Trusted hosts are kept on your computer. Pair a computer to see them."
    static let signedOut = "Sign in to see and manage your computer's trusted hosts."
    static let offline = "Your computer couldn't be reached. Check your connection and try again."
    static let askFirstNote = "Trusted hosts stop asking at Balanced and Hands-off."

    func target() async throws -> Target {
        guard AuthManager.shared.isSignedIn, let user = AuthManager.shared.currentUserId else {
            throw TrustedHostsError(message: Self.signedOut)
        }
        let environment = EnvironmentStore.shared
        let runtimeId: String?
        if environment.environment == .cloud {
            guard let paired = environment.pairedRuntimeId, !paired.isEmpty else {
                throw TrustedHostsError(message: Self.noComputer)
            }
            runtimeId = paired
        } else if AppConfig.apiBaseURL.host == AppConfig.cloudAPIBaseURL.host {
            runtimeId = await RuntimeRelayStore.shared.resolveActiveRuntimeId()
            guard runtimeId != nil else {
                let relay = RuntimeRelayStore.shared
                throw TrustedHostsError(message: relay.devices.isEmpty && relay.lastError == nil ? Self.noComputer : Self.offline)
            }
        } else {
            // An explicitly configured runtime gateway: direct, with a person's Clerk session.
            runtimeId = nil
        }
        guard AuthManager.shared.currentUserId == user, AuthManager.shared.isSignedIn else {
            throw TrustedHostsError(message: Self.signedOut)
        }
        return Target(runtimeId: runtimeId, userId: user, baseURL: AppConfig.apiBaseURL)
    }

    /// The approval must belong to this paired, active computer. A direct URL has no proven
    /// runtime-id association, so it can manage its list but cannot offer trust on a relay card.
    func approvalTarget(_ approval: KernelApproval) async -> Target? {
        guard let host = approval.kernel.trustHost, !host.isEmpty,
              let target = try? await target(), target.runtimeId == approval.runtimeId else { return nil }
        let relay = RuntimeRelayStore.shared
        _ = await relay.resolveActiveRuntimeId()
        guard let device = relay.devices.first(where: { $0.id == approval.runtimeId }),
              ["desktop", "vps", "hosted"].contains(device.runtimeType),
              !Task.isCancelled, (try? await self.target()) == target else { return nil }
        return target
    }

    func list(on target: Target) async throws -> [TrustedHost] {
        let data = try await call("GET", on: target)
        struct Body: Decodable { let ok: Bool; let hosts: [TrustedHost] }
        let body = try JSONDecoder().decode(Body.self, from: data)
        guard body.ok else { throw TrustedHostsError(message: "Couldn't read trusted hosts. Try again.") }
        return body.hosts.sorted { $0.host < $1.host }
    }

    func trust(_ approval: KernelApproval, on target: Target) async throws {
        guard target.runtimeId == approval.runtimeId, approval.kernel.trustHost?.isEmpty == false else {
            throw TrustedHostsError(message: "This approval isn't on your active computer.")
        }
        _ = try await call("POST", on: target, body: ["request_id": approval.requestId])
    }

    func remove(_ host: String, on target: Target) async throws {
        let escaped = host.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: ".-"))) ?? ""
        guard !escaped.isEmpty else { throw APIError.invalidResponse }
        _ = try await call("DELETE", suffix: "/\(escaped)", on: target)
    }

    private func call(_ method: String, suffix: String = "", on expected: Target,
                      body: [String: String]? = nil) async throws -> Data {
        guard try await target() == expected else {
            throw TrustedHostsError(message: "Your active computer changed. Reload trusted hosts and try again.")
        }
        try Task.checkCancellation()
        guard let token = try await AuthManager.shared.getToken(), !token.isEmpty else {
            throw TrustedHostsError(message: Self.signedOut)
        }
        guard AuthManager.shared.currentUserId == expected.userId else {
            throw TrustedHostsError(message: Self.signedOut)
        }
        var request = URLRequest(url: expected.baseURL.appendingPathComponent("kernel/trusted-hosts\(suffix)"))
        request.httpMethod = method
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        // The runtime relay supplies machine authentication; the Clerk session supplies
        // person proof for caller_and_proof. A phone device credential is not person proof.
        request.setValue(token, forHTTPHeaderField: "x-allternit-human-proof")
        if let body { request.httpBody = try JSONEncoder().encode(body) }
        try Task.checkCancellation()
        let data: Data
        let response: URLResponse
        do {
            if let runtimeId = expected.runtimeId {
                let relay = RuntimeRelayClient(session: APIClient.shared.session, tokenProvider: { token })
                (data, response) = try await relay.send(request, runtimeId: runtimeId)
            } else {
                (data, response) = try await APIClient.shared.session.data(for: request)
            }
        } catch is CancellationError { throw CancellationError() }
        catch { throw TrustedHostsError(message: Self.offline) }
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200...299).contains(http.statusCode) else {
            let code = APIErrorBody.parse(data).code
            throw TrustedHostsError(message: Self.failure(status: http.statusCode, code: code))
        }
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any], object["ok"] as? Bool == true else {
            throw APIError.invalidResponse
        }
        return data
    }

    static func failure(status: Int, code: String?) -> String {
        switch code {
        case "person_required": return "Only you can manage trusted hosts, signed in on this phone."
        case "presence_invalid": return "Allternit couldn't confirm it's you. Try again."
        case "already_trusted": return "This host is already trusted. Reload the list to see it."
        case "not_approved": return "The request hasn't been approved on your computer."
        case "request_not_found": return "This request is no longer on your computer."
        case "list_full": return "Your trusted-hosts list is full. Remove a host in Privacy settings first."
        case "host_not_trustable", "not_network": return "This request can't be used to trust a host."
        default:
            if status == 401 { return "Your sign-in ran out. Sign in again, then try again." }
            if status == 403 { return "Only you can manage trusted hosts, signed in on this phone." }
            if status == 404 { return "Trusted hosts aren't available on this computer yet." }
            return status >= 500 ? offline : "That didn't go through. Try again."
        }
    }
}
