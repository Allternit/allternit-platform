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
    /// false = Answer must not approve from the sequence (open the item instead).
    let approveInline: Bool?

    struct ReadyKernel: Decodable, Equatable, Sendable {
        let requestId: String
        let actionSummary: String?
        let actionClass: String?
        let humanOnly: Bool?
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
    }

    var canApprove: Bool { actions.contains("approve") }
    var canRetry: Bool { actions.contains("retry") }
    var isPeerHeld: Bool { attentionKind == "peer_held" }
    var isCritical: Bool { kind == "attention" && severity == "critical" }
    var isPhoneAction: Bool { subkind == "phone_action" }
    /// The hold id behind an `approval:<id>` item.
    var holdId: String { id.hasPrefix("approval:") ? String(id.dropFirst("approval:".count)) : id }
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

        private enum CodingKeys: String, CodingKey {
            case requestId, runId, assignee, actionClass, actionSummary, actionHash, deadline, humanOnly
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            requestId = try c.decode(String.self, forKey: .requestId)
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

final class InboxClient: @unchecked Sendable {
    static let shared = InboxClient()

    private let client: APIClient

    init(client: APIClient = .shared) {
        self.client = client
    }

    /// nil = this computer's runtime has no inbox yet (404 / 503).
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
        } catch APIError.httpError(let status, _) where status == 404 || status == 503 {
            return nil
        }
    }

    /// The ready scan's drafts (`GET /api/v1/inbox?scope=ready&v=2`). nil = nothing to show:
    /// an older runtime with no ready scope (404 / 503), or an answer without `ready`.
    /// An answer without `kinds` is v1: every item keeps today's approve card.
    func fetchReady() async throws -> ReadyInbox? {
        let request = try await client.authorizedRequest(path: "inbox?scope=ready&v=2")
        do {
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            try client.validate(response, data: data)
            do {
                return try Self.parseReady(data)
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

    func approve(_ id: String) async throws { try await act(id, "approve") }
    /// Approve from the open item (the Review pane): `surface: "app"` and the
    /// hash it showed, so a hold that changed meanwhile answers 409.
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
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let data: Data
        let response: URLResponse
        if let runtimeId {
            let relay = RuntimeRelayClient(session: client.session, tokenProvider: { bearer })
            (data, response) = try await relay.send(request, runtimeId: runtimeId)
        } else {
            (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        }
        try client.validate(response, data: data)
    }

    @discardableResult
    private func act(_ id: String, _ verb: String, body: [String: Any] = [:]) async throws -> Data? {
        let escaped = id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(["/"])) ?? id
        var request = try await client.authorizedRequest(path: "inbox/\(escaped)/\(verb)", method: "POST")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        do {
            let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
            try client.validate(response, data: data)
            return data
        } catch APIError.httpError(let status, _) where status == 404 {
            // Already handled elsewhere (another device, the bot).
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
