import Foundation

/// Client for the Factory mail / ledger endpoints that back Agent Activity
/// (served in process by allternit-api's `factory_core_router()`).
///
/// The Factory core router is mounted directly under `/api`
/// (cmd/allternit-api/src/main.rs, `.nest("/api/factory",
/// factory_core_router())`) — NOT under `/api/v1` — so, exactly like
/// `ACIAgentClient` for `/api/aci/*`, requests go through
/// `APIClient.authorizedRequest(url:)` against `AppConfig.factoryBaseURL`
/// rather than `APIClient.get/post(path:)`. Sent through
/// `InstanceConnection.runtimeAPIData` — the Factory routes live on the
/// user's allternit-api, so Release relays them to the active computer.
final class AgentActivityClient: @unchecked Sendable {
    private let client: APIClient
    private let baseURL: URL

    init(client: APIClient = .shared, baseURL: URL = AppConfig.factoryBaseURL) {
        self.client = client
        self.baseURL = baseURL
    }

    // MARK: - Threads

    /// `GET /api/factory/mail/threads` (`list_mail_threads`) →
    /// `{ threads: [{ thread_id, messages: <count>,
    /// last_ts }] }`.
    func listThreads() async throws -> [AgentActivityThreadSummary] {
        let request = try await client.authorizedRequest(url: baseURL.appendingPathComponent("mail/threads"))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        do {
            return try JSONDecoder().decode(AgentActivityThreadListResponse.self, from: data).threads
        } catch {
            throw APIError.decoding(error)
        }
    }

    /// `GET /api/factory/mail/thread/:thread_id` (`read_mail_thread`) →
    /// `{ messages: [{ message_id, thread_id,
    /// from_agent, body, event_type, timestamp }] }`.
    func getThreadMessages(threadId: String) async throws -> [AgentActivityMessage] {
        let request = try await client.authorizedRequest(
            url: baseURL.appendingPathComponent("mail/thread/\(Self.escape(threadId))")
        )
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        do {
            return try JSONDecoder().decode(AgentActivityMessageListResponse.self, from: data).messages
        } catch {
            throw APIError.decoding(error)
        }
    }

    // MARK: - Actions

    private struct SendBody: Encodable {
        let thread: String
        let body: String
    }

    /// `POST /api/factory/mail/send` (`mail_send`) — the
    /// legacy `{ thread, body }` shape is sufficient for a human reply (the
    /// richer `from_agent`/`to_agents`/`subject`/`importance` fields are the
    /// agent-to-agent typed-envelope path, not needed here) →
    /// `{ sent, thread_id }`, discarded — callers refresh the thread's
    /// messages separately.
    func send(threadId: String, body: String) async throws {
        var request = try await client.authorizedRequest(
            url: baseURL.appendingPathComponent("mail/send"), method: "POST"
        )
        request.httpBody = try JSONEncoder().encode(SendBody(thread: threadId, body: body))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
    }

    private struct DecideBody: Encodable {
        let thread: String
        let approve: Bool
        let surface: String?
        let contentHash: String?
    }

    /// The held email behind a thread (`mail:email-out-<id>` is `email:<id>`
    /// in the Needs you list), or nil for any other thread.
    static func heldEmailId(threadId: String) -> String? {
        let prefix = "mail:email-out-"
        return threadId.hasPrefix(prefix) ? "email:" + threadId.dropFirst(prefix.count) : nil
    }

    /// The held email, also when its item was dismissed or snoozed. nil = it is
    /// no longer waiting.
    func heldReview(itemId: String) async throws -> HeldSendReview? {
        try await InboxClient.waitingItem(itemId, as: HeldSendReview.self, client: client)
    }

    /// `POST /api/factory/mail/decide` (`mail_decide`) —
    /// `approve` is strictly boolean server-side (`MailDecideRequest`
    /// resolves it to `"accepted"`/`"rejected"`; there's no N-way decision)
    /// → `{ decided, thread_id }`, discarded.
    /// A thread that holds an email is approved only with `reviewedHash`, the
    /// `contentHash` of the full review that was on screen
    /// (docs/contracts/CONTRACT-need-you.md section 3); without it: 409.
    func decide(threadId: String, approve: Bool, reviewedHash: String? = nil) async throws {
        var request = try await client.authorizedRequest(
            url: baseURL.appendingPathComponent("mail/decide"), method: "POST"
        )
        request.httpBody = try JSONEncoder().encode(DecideBody(
            thread: threadId, approve: approve,
            surface: approve && reviewedHash != nil ? "ios_sheet" : nil,
            contentHash: approve ? reviewedHash : nil))
        if approve { try await request.addPersonProof() }
        let (data, response) = try await SendProblem.data(for: request, session: client.session, maySend: approve)
        if (response as? HTTPURLResponse)?.statusCode == 409,
           let refusal = SendRefusal(rawValue: (APIErrorBody.parse(data).code ?? "").lowercased()) {
            throw refusal
        }
        try SendProblem.check(response, data: data, approve: approve)
        try client.validate(response, data: data)
    }

    private struct ShareBody: Encodable {
        let thread: String
        let assetRef: String
        let note: String?

        private enum CodingKeys: String, CodingKey {
            case thread
            case assetRef = "asset_ref"
            case note
        }
    }

    /// `POST /api/factory/mail/share` (`mail_share`) →
    /// `{ shared, share_id, thread_id }`, discarded.
    func share(threadId: String, assetRef: String, note: String? = nil) async throws {
        var request = try await client.authorizedRequest(
            url: baseURL.appendingPathComponent("mail/share"), method: "POST"
        )
        request.httpBody = try JSONEncoder().encode(ShareBody(thread: threadId, assetRef: assetRef, note: note))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
    }

    // MARK: - Ledger

    private struct LedgerTailBody: Encodable {
        let count: Int
    }

    /// `POST /api/factory/ledger/tail` (`tail_ledger`) —
    /// body `{ count }` → bare `UiLedgerEvent[]`, no envelope. This is the
    /// real (and only) mechanism for reservation/guard/review visibility:
    /// `AgentActivityStore` fetches a batch and filters client-side by
    /// `LedgerEvent.relatedThreadId`.
    func tailLedger(count: Int) async throws -> [LedgerEvent] {
        var request = try await client.authorizedRequest(
            url: baseURL.appendingPathComponent("ledger/tail"), method: "POST"
        )
        request.httpBody = try JSONEncoder().encode(LedgerTailBody(count: count))
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        do {
            return try JSONDecoder().decode([LedgerEvent].self, from: data)
        } catch {
            throw APIError.decoding(error)
        }
    }

    /// Web uses plain thread ids in the path; percent-encode anyway as
    /// parity insurance (same as ACIAgentClient.escape).
    private static func escape(_ threadId: String) -> String {
        threadId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? threadId
    }
}

/// Why an approve was refused (409). Nothing was sent.
enum SendRefusal: String, LocalizedError {
    case changed, expired
    case reviewRequired = "review_required"
    case fullTextMissing = "full_text_missing"

    var errorDescription: String? {
        switch self {
        case .changed: return "This changed, so nothing was approved. Read it again below."
        case .expired: return "This ran out of time. Nothing was sent."
        case .reviewRequired: return "Nothing was approved. Read all of it below, then approve it."
        case .fullTextMissing: return "The whole message isn't on file, so it can't be sent. Deny it and ask the bot to send it again."
        }
    }
}

/// An approve or deny of a held send that did not end as asked. `message` is
/// the computer's own sentence and is shown as it is.
enum SendProblem: LocalizedError, Equatable {
    /// It did not go out. The item is still waiting unless the reloaded list says otherwise.
    case notSent(String)
    /// It may have gone out. Never sent again by itself.
    case unconfirmed(String)
    /// It was decided before this tap, which changed nothing.
    case decided(String)
    /// Only the signed-in person can approve this. The item is still waiting.
    case personOnly(String)

    static let unclear = "It isn't clear whether this went out. Check before you approve it again."

    var message: String {
        switch self {
        case .notSent(let text), .unconfirmed(let text), .decided(let text), .personOnly(let text): return text
        }
    }
    var errorDescription: String? { message }

    /// The item leaves the screen with its message; Approve is not offered again.
    var isClosed: Bool {
        switch self {
        case .unconfirmed, .decided: return true
        case .notSent, .personOnly: return false
        }
    }

    /// nil: nothing about the send went wrong, or the error is not about a send.
    static func read(status: Int, data: Data?, approve: Bool) -> SendProblem? {
        let object = data.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
        if (200...299).contains(status) {
            // An older computer answers 200 even when the send failed.
            let result = object?["result"] as? [String: Any]
            let send = (result?["send"] ?? object?["send"]) as? [String: Any]
            if let state = send?["state"] as? String, state != "sent" {
                return state == "unconfirmed" ? .unconfirmed(unclear) : .notSent("Not sent. The channel did not take it.")
            }
            let email = object?["email"] as? [String: Any]
            if let actioned = email?["actioned"] as? Bool, !actioned {
                return .notSent(approve ? "Not sent. The mail service did not take it." : "Not denied. The mail service did not take the answer.")
            }
            return nil
        }
        let body = APIErrorBody.parse(data)
        let said = body.message.flatMap { $0.isEmpty ? nil : $0 }
        switch body.code?.lowercased() {
        case "send_failed": return .notSent(said ?? "Not sent.")
        case "send_unconfirmed": return .unconfirmed(said ?? unclear)
        case "already_decided": return .decided(said ?? NotificationStrings.alreadyHandled)
        case "person_required", "forbidden_caller":
            return .personOnly(said ?? "Only you can approve this, in the Allternit app while signed in.")
        default:
            // A server error without an answer we know: the send may have run. A 503 with a code never started.
            guard approve, status >= 500 || status == 408, status != 503 || body.code == nil else { return nil }
            return .unconfirmed(unclear)
        }
    }

    /// The call behind an approve, a resend or a deny. When it may send something, a
    /// connection lost after it left the phone is an unknown outcome, not a plain error.
    static func data(for request: URLRequest, session: URLSession, maySend: Bool) async throws -> (Data, URLResponse) {
        do {
            return try await InstanceConnection.runtimeAPIData(for: request, session: session)
        } catch {
            throw lost(error, maySend: maySend)
        }
    }

    /// `error` as it is, or `.unconfirmed` when the request may have reached the computer.
    static func lost(_ error: Error, maySend: Bool) -> Error {
        guard maySend else { return error }
        if error is NotificationActionTimeout { return unconfirmed(unclear) }
        var cause = error
        if case APIError.transport(let inner) = error { cause = inner }
        guard let cause = cause as? URLError else { return error }
        switch cause.code {
        // These fail before anything leaves the phone.
        case .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff, .callIsActive,
             .cannotFindHost, .dnsLookupFailed, .cannotConnectToHost: return error
        default: return unconfirmed(unclear)
        }
    }

    static func check(_ response: URLResponse, data: Data, approve: Bool) throws {
        guard let status = (response as? HTTPURLResponse)?.statusCode else { return }
        if let problem = read(status: status, data: data, approve: approve) { throw problem }
    }
}

/// The review part of a Needs you item (docs/contracts/CONTRACT-need-you.md
/// section 2): everything a person must read before a text, call or email goes out.
struct HeldSendReview: Decodable, Identifiable, Equatable, Sendable {
    struct Party: Decodable, Equatable, Sendable {
        let role: String?
        let name: String?
        let address: String?

        var line: String {
            let name = name ?? "", address = address ?? ""
            if !name.isEmpty, !address.isEmpty { return "\(name) <\(address)>" }
            return !name.isEmpty ? name : !address.isEmpty ? address : "Unknown"
        }
    }
    struct Attachment: Decodable, Equatable, Sendable {
        let filename: String?
        let contentType: String?
        let size: Int64?

        var line: String {
            [filename ?? "Unnamed file", contentType, size.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) }]
                .compactMap { $0 }.joined(separator: " · ")
        }
    }
    struct Review: Decodable, Equatable, Sendable {
        let kind: String
        let from: Party?
        // Not optional: a review that can't be read whole must not be approvable.
        let recipients: [Party]
        let subject: String?
        let body: String
        let bodyHtml: String?
        let purpose: String?
        let attachments: [Attachment]
    }
    struct Unavailable: Decodable, Equatable, Sendable { let message: String? }

    let id: String
    let contentHash: String?
    /// nil: the whole message is not on file (or not readable here), so it can only be denied.
    let review: Review?
    let reviewUnavailable: Unavailable?

    private enum CodingKeys: String, CodingKey { case id, contentHash, review, reviewUnavailable }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        contentHash = try? c.decodeIfPresent(String.self, forKey: .contentHash)
        review = try? c.decodeIfPresent(Review.self, forKey: .review)
        reviewUnavailable = try? c.decodeIfPresent(Unavailable.self, forKey: .reviewUnavailable)
    }

    /// The hash to send with Approve; nil while Approve must stay off.
    var approvableHash: String? { review == nil || contentHash?.isEmpty != false ? nil : contentHash }
}
