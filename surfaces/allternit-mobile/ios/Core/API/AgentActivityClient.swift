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

    /// `GET /api/v1/inbox?scope=needs_you`, only the item with this id. nil =
    /// it is no longer waiting.
    func heldReview(itemId: String) async throws -> HeldSendReview? {
        struct Lossy: Decodable {
            let item: HeldSendReview?
            init(from decoder: Decoder) throws { item = try? HeldSendReview(from: decoder) }
        }
        struct Body: Decodable { let needsYou: [Lossy] }
        let request = try await client.authorizedRequest(path: "inbox?scope=needs_you")
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        try client.validate(response, data: data)
        do {
            return try JSONDecoder().decode(Body.self, from: data).needsYou.compactMap(\.item).first { $0.id == itemId }
        } catch {
            throw APIError.decoding(error)
        }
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
        let (data, response) = try await InstanceConnection.runtimeAPIData(for: request, session: client.session)
        if (response as? HTTPURLResponse)?.statusCode == 409,
           let refusal = SendRefusal(rawValue: (APIErrorBody.parse(data).code ?? "").lowercased()) {
            throw refusal
        }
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
        case .changed: return "This email changed, so nothing was sent. Read it again below."
        case .expired: return "This ran out of time. Nothing was sent."
        case .reviewRequired: return "Nothing was sent. Read the full email below, then approve it."
        case .fullTextMissing: return "The whole email isn't on file, so it can't be sent. Reject it and ask the bot to send it again."
        }
    }
}

/// The review part of a Needs you item (docs/contracts/CONTRACT-need-you.md
/// section 2): everything a person must read before a text, call or email goes out.
struct HeldSendReview: Decodable, Equatable, Sendable {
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
