import Foundation

// MARK: - Wire models (cmd/allternit-cloud-api/src/routes/artifacts_v2.rs)
//
// One account-level store of typed artifacts every surface reads and writes
// (Desktop, ai.allternit.com, the PWA, this app). Shapes follow
// `summary_json` / `artifact_json` / `version_json` in artifacts_v2.rs and
// the web client's types (allternit-ai src/lib/artifacts/types.ts).

/// The v2 kinds (artifacts/kinds.rs KINDS). Unknown kinds decode as raw
/// strings on the models, so a newer server never breaks the list.
enum ArtifactV2Kind: String, CaseIterable, Sendable, Identifiable {
    case doc, sheet, slides, design, dashboard, ops, motion, page, card, diagram, image, code, pdf, video, plan

    var id: String { rawValue }

    /// Kinds offered as library filters (the web's FILTER_KINDS order).
    static let filterKinds: [ArtifactV2Kind] = [
        .doc, .slides, .sheet, .design, .dashboard, .motion, .page, .card, .diagram, .image, .code, .pdf,
    ]

    var label: String {
        switch self {
        case .doc: return "Docs"
        case .sheet: return "Sheets"
        case .slides: return "Slides"
        case .design: return "Designs"
        case .dashboard: return "Dashboards"
        case .ops: return "Ops sheets"
        case .motion: return "Motion"
        case .page: return "Pages"
        case .card: return "Cards"
        case .diagram: return "Diagrams"
        case .image: return "Images"
        case .code: return "Code"
        case .pdf: return "PDFs"
        case .video: return "Videos"
        case .plan: return "Plans"
        }
    }

    var noun: String {
        switch self {
        case .doc: return "Doc"
        case .sheet: return "Sheet"
        case .slides: return "Deck"
        case .design: return "Design"
        case .dashboard: return "Dashboard"
        case .ops: return "Ops sheet"
        case .motion: return "Motion"
        case .page: return "Page"
        case .card: return "Card"
        case .diagram: return "Diagram"
        case .image: return "Image"
        case .code: return "Code"
        case .pdf: return "PDF"
        case .video: return "Video"
        case .plan: return "Plan"
        }
    }

    var systemImage: String {
        switch self {
        case .doc: return "doc.text"
        case .sheet: return "tablecells"
        case .slides: return "rectangle.on.rectangle"
        case .design: return "paintbrush.pointed"
        case .dashboard: return "chart.bar.xaxis"
        case .ops: return "gauge.with.dots.needle.33percent"
        case .motion: return "film.stack"
        case .page: return "globe"
        case .card: return "square.text.square"
        case .diagram: return "point.3.connected.trianglepath.dotted"
        case .image: return "photo"
        case .code: return "chevron.left.forwardslash.chevron.right"
        case .pdf: return "doc.richtext"
        case .video: return "video"
        case .plan: return "list.bullet"
        }
    }

    /// The kind's Allternit icon family tile (web ArtifactKindIcon KIND_ICON,
    /// Assets.xcassets/DeckIcons); unknown kinds use Docs, as on the web.
    static func iconAsset(for kind: String) -> String {
        switch ArtifactV2Kind(rawValue: kind) {
        case .doc, .plan, nil: return "deck-docs"
        case .sheet: return "deck-sheets"
        case .slides: return "deck-slides"
        case .design: return "deck-design"
        case .dashboard: return "deck-dashboard"
        case .ops: return "deck-ops"
        case .motion: return "deck-motion"
        case .page: return "deck-page"
        case .card: return "deck-card"
        case .diagram: return "deck-diagram"
        case .image: return "deck-image"
        case .code: return "deck-code"
        case .pdf: return "deck-pdf"
        case .video: return "deck-video"
        }
    }

    /// SF Symbol for any kind string, known or not.
    static func systemImage(for kind: String) -> String {
        ArtifactV2Kind(rawValue: kind)?.systemImage ?? "doc"
    }
}

struct ArtifactV2Owner: Decodable, Hashable, Sendable {
    let id: String
    let name: String?
    let imageURL: String?

    enum CodingKeys: String, CodingKey {
        case id, name
        case imageURL = "image_url"
    }
}

/// `origin` — the owner sees every field; others see `surface` /
/// `legacy_source` only (origin_json).
struct ArtifactV2Origin: Codable, Hashable, Sendable {
    var surface: String?
    var sessionId: String?
    var messageId: String?
    var computerId: String?
    var legacySource: String?
    var legacyId: String?
    /// Written at save time for plans (the Plans list groups on these).
    var projectTitle: String?
    var sessionTitle: String?
    var chatTitle: String?

    init(surface: String? = nil, sessionId: String? = nil) {
        self.surface = surface
        self.sessionId = sessionId
    }

    enum CodingKeys: String, CodingKey {
        case surface
        case sessionId = "session_id"
        case messageId = "message_id"
        case computerId = "computer_id"
        case legacySource = "legacy_source"
        case legacyId = "legacy_id"
        case projectTitle = "project_title"
        case sessionTitle = "session_title"
        case chatTitle = "chat_title"
    }
}

/// `summary_json.plan` on a plan row.
struct ArtifactV2PlanInfo: Decodable, Hashable, Sendable {
    /// open | approved | done; anything else reads as open.
    let status: String?
}

/// A list row (`summary_json`).
struct ArtifactV2Summary: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let kind: String
    let title: String
    let icon: String?
    let owner: ArtifactV2Owner
    let updatedAt: String
    let currentVersion: Int
    /// private | people | org | link
    let visibility: String
    /// owner | edit | comment | view
    let myAccess: String
    let origin: ArtifactV2Origin?
    let runtimeVersion: Int?
    let thumbnailURL: String?
    /// Plans only: `summary_json.plan` (open | approved | done).
    var plan: ArtifactV2PlanInfo? = nil

    enum CodingKeys: String, CodingKey {
        case id, kind, title, icon, owner, visibility, origin, plan
        case updatedAt = "updated_at"
        case currentVersion = "current_version"
        case myAccess = "my_access"
        case runtimeVersion = "runtime_version"
        case thumbnailURL = "thumbnail_url"
    }

    var knownKind: ArtifactV2Kind? { ArtifactV2Kind(rawValue: kind) }
    var isMine: Bool { myAccess == "owner" }
    /// `runtime_version: 1` records were copied from a pre-v2 store.
    var isLegacy: Bool { runtimeVersion == 1 }
    var updatedDate: Date? { ArtifactV2Dates.parse(updatedAt) }
}

/// `version_json` with the body.
struct ArtifactV2Version: Decodable, Hashable, Sendable {
    let version: Int
    let body: String
    let bodyFormat: String
    let meta: [String: JSONValue]?
    let authorId: String?
    let createdAt: String?

    enum CodingKeys: String, CodingKey {
        case version, body, meta
        case bodyFormat = "body_format"
        case authorId = "author_id"
        case createdAt = "created_at"
    }

    func metaString(_ key: String) -> String? {
        if case .string(let value)? = meta?[key] { return value }
        return nil
    }

    // JSONValue is only Equatable, so hash on the fields that identify a version.
    func hash(into hasher: inout Hasher) {
        hasher.combine(version)
        hasher.combine(body)
    }
}

/// A row of `GET /api/v2/artifacts/:id/versions` (no body).
struct ArtifactV2VersionInfo: Decodable, Identifiable, Hashable, Sendable {
    let version: Int
    let authorId: String?
    let createdAt: String?
    /// The bot that saved it (`meta.author_bot.name`), and what the save said.
    let botName: String?
    let note: String?

    var id: Int { version }

    private enum CodingKeys: String, CodingKey {
        case version, meta
        case authorId = "author_id"
        case createdAt = "created_at"
    }

    init(version: Int, authorId: String?, createdAt: String?, botName: String? = nil, note: String? = nil) {
        self.version = version
        self.authorId = authorId
        self.createdAt = createdAt
        self.botName = botName
        self.note = note
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        version = try c.decode(Int.self, forKey: .version)
        authorId = try c.decodeIfPresent(String.self, forKey: .authorId)
        createdAt = try c.decodeIfPresent(String.self, forKey: .createdAt)
        let meta = (try? c.decodeIfPresent([String: JSONValue].self, forKey: .meta)) ?? nil
        func text(_ value: JSONValue?) -> String? {
            guard case .string(let raw)? = value else { return nil }
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        if case .object(let bot)? = meta?["author_bot"] { botName = text(bot["name"]) } else { botName = nil }
        note = text(meta?["note"])
    }
}

/// The full artifact (`artifact_json`): the summary plus the version the
/// caller sees (viewers see `shared_version`, editors the latest).
struct ArtifactV2: Decodable, Identifiable, Sendable {
    let id: String
    let kind: String
    let title: String
    let icon: String?
    let owner: ArtifactV2Owner
    let updatedAt: String
    let currentVersion: Int
    let visibility: String
    let myAccess: String
    let origin: ArtifactV2Origin?
    let runtimeVersion: Int?
    let thumbnailURL: String?
    let templateId: String?
    let capabilities: JSONValue?
    let sharedVersion: Int?
    let createdAt: String?
    let version: ArtifactV2Version

    enum CodingKeys: String, CodingKey {
        case id, kind, title, icon, owner, visibility, origin, capabilities, version
        case updatedAt = "updated_at"
        case currentVersion = "current_version"
        case myAccess = "my_access"
        case runtimeVersion = "runtime_version"
        case thumbnailURL = "thumbnail_url"
        case templateId = "template_id"
        case sharedVersion = "shared_version"
        case createdAt = "created_at"
    }

    var knownKind: ArtifactV2Kind? { ArtifactV2Kind(rawValue: kind) }
    var canEdit: Bool { myAccess == "owner" || myAccess == "edit" }
    var isMine: Bool { myAccess == "owner" }

    /// The same record showing an older version, to look at only.
    func showing(_ old: ArtifactV2Version) -> ArtifactV2 {
        ArtifactV2(id: id, kind: kind, title: title, icon: icon, owner: owner, updatedAt: updatedAt,
                   currentVersion: currentVersion, visibility: visibility, myAccess: "view", origin: origin,
                   runtimeVersion: runtimeVersion, thumbnailURL: thumbnailURL, templateId: templateId,
                   capabilities: capabilities, sharedVersion: sharedVersion, createdAt: createdAt, version: old)
    }
}

/// `GET /api/v2/artifacts` page.
struct ArtifactV2ListPage: Decodable, Sendable {
    let items: [ArtifactV2Summary]
    let nextCursor: String?
    let archiveSupported: Bool?

    enum CodingKeys: String, CodingKey {
        case items
        case nextCursor = "next_cursor"
        case archiveSupported = "archive_supported"
    }
}

/// `GET /api/v2/org/artifact-settings` (OrgSettings). Signed-in users with
/// no org get the defaults (all on).
struct ArtifactV2OrgSettings: Decodable, Sendable {
    let enabled: Bool
    let templates: [String: Bool]?
    let externalSharing: Bool?
    let outsideInvites: Bool?
    let presence: Bool?
    let connectors: Bool?

    enum CodingKeys: String, CodingKey {
        case enabled, templates, presence, connectors
        case externalSharing = "external_sharing"
        case outsideInvites = "outside_invites"
    }

    /// A template is off only when the org turned it off explicitly.
    func allows(kind: String) -> Bool {
        guard enabled else { return false }
        return templates?[kind] ?? true
    }
}

/// `POST /api/v2/artifacts` body (CreateRequest).
struct ArtifactV2CreateInput: Encodable, Sendable {
    /// Client id (`art_` + [A-Za-z0-9_-], ≤128): create is idempotent for an
    /// id the caller already owns (returns that artifact, 200).
    var id: String?
    var kind: String
    var title: String
    var body: String
    var bodyFormat: String
    var meta: [String: JSONValue]?
    var origin: ArtifactV2Origin?
    /// e.g. `{storage: true}` for an image or video kept in cloud storage.
    var capabilities: [String: JSONValue]? = nil

    enum CodingKeys: String, CodingKey {
        case id, kind, title, body, meta, origin, capabilities
        case bodyFormat = "body_format"
    }
}

/// `GET /api/v2/artifacts` query.
struct ArtifactV2ListQuery: Sendable, Equatable {
    /// mine | shared | all
    var scope: String = "all"
    var kind: String? = nil
    var query: String? = nil
    var cursor: String? = nil
    var limit: Int = 50
    var archived: Bool = false
}

/// One comment (`comment_json` in routes/artifacts_comments.rs). Threads are
/// one level deep: a reply's `parent_id` is its thread's root. The opaque
/// `anchor` is not decoded (the phone lists threads, it doesn't pin them).
struct ArtifactComment: Decodable, Identifiable, Hashable, Sendable {
    let id: String
    let artifactId: String?
    let version: Int?
    let parentId: String?
    /// The user id, or `assistant` for an agent's comment.
    let authorId: String
    let authorName: String?
    let authorImageURL: String?
    let body: String
    let toAssistant: Bool?
    let resolvedAt: String?
    let createdAt: String
    let agentName: String?

    init(id: String, artifactId: String? = nil, version: Int? = nil, parentId: String? = nil, authorId: String,
         authorName: String? = nil, authorImageURL: String? = nil, body: String, toAssistant: Bool? = nil,
         resolvedAt: String? = nil, createdAt: String, agentName: String? = nil) {
        self.id = id
        self.artifactId = artifactId
        self.version = version
        self.parentId = parentId
        self.authorId = authorId
        self.authorName = authorName
        self.authorImageURL = authorImageURL
        self.body = body
        self.toAssistant = toAssistant
        self.resolvedAt = resolvedAt
        self.createdAt = createdAt
        self.agentName = agentName
    }

    enum CodingKeys: String, CodingKey {
        case id, version, body
        case artifactId = "artifact_id"
        case parentId = "parent_id"
        case authorId = "author_id"
        case authorName = "author_name"
        case authorImageURL = "author_image_url"
        case toAssistant = "to_assistant"
        case resolvedAt = "resolved_at"
        case createdAt = "created_at"
        case agentName = "agent_name"
    }

    var isRoot: Bool { parentId == nil }
    var isResolved: Bool { resolvedAt != nil }
    var createdDate: Date? { ArtifactV2Dates.parse(createdAt) }
}

/// One row of `GET /api/v2/artifacts/:id/sharing` `shares` (sharing_json).
struct ArtifactV2Share: Decodable, Hashable, Sendable {
    /// user | email | group
    let principalType: String
    let principalId: String
    /// view | comment | edit
    let level: String
    let display: String?
    let expiresAt: String?
    let acceptedAt: String?

    init(principalType: String, principalId: String, level: String, display: String? = nil,
         expiresAt: String? = nil, acceptedAt: String? = nil) {
        self.principalType = principalType
        self.principalId = principalId
        self.level = level
        self.display = display
        self.expiresAt = expiresAt
        self.acceptedAt = acceptedAt
    }

    enum CodingKeys: String, CodingKey {
        case level, display
        case principalType = "principal_type"
        case principalId = "principal_id"
        case expiresAt = "expires_at"
        case acceptedAt = "accepted_at"
    }

    /// The PUT body's shape (ShareInput).
    var input: ArtifactV2ShareInput {
        ArtifactV2ShareInput(principalType: principalType, principalId: principalId, level: level)
    }
}

/// `PUT /api/v2/artifacts/:id/sharing` share (artifacts/sharing.rs ShareInput).
struct ArtifactV2ShareInput: Encodable, Hashable, Sendable {
    let principalType: String
    let principalId: String
    let level: String

    enum CodingKeys: String, CodingKey {
        case level
        case principalType = "principal_type"
        case principalId = "principal_id"
    }
}

/// `Sharing.policy`: what this artifact may do right now.
struct ArtifactV2SharingPolicy: Decodable, Hashable, Sendable {
    let linkAllowed: Bool
    let outsideInvitesAllowed: Bool
    let reason: String?

    enum CodingKeys: String, CodingKey {
        case reason
        case linkAllowed = "link_allowed"
        case outsideInvitesAllowed = "outside_invites_allowed"
    }
}

/// `GET|PUT /api/v2/artifacts/:id/sharing` (owner only).
struct ArtifactV2Sharing: Decodable, Hashable, Sendable {
    /// private | people | org | link
    let visibility: String
    let shares: [ArtifactV2Share]
    let policy: ArtifactV2SharingPolicy
    /// Present when `visibility == link`.
    let linkURL: String?

    enum CodingKeys: String, CodingKey {
        case visibility, shares, policy
        case linkURL = "link_url"
    }
}

enum ArtifactV2Dates {
    /// Server timestamps are RFC 3339 with microseconds (`ts`).
    static func parse(_ value: String) -> Date? {
        if let date = try? Date(value, strategy: Date.ISO8601FormatStyle(includingFractionalSeconds: true)) {
            return date
        }
        return try? Date(value, strategy: Date.ISO8601FormatStyle())
    }
}

// MARK: - Client

/// Artifacts v2 client — `/api/v2/artifacts*` on allternit-cloud-api.
///
/// Requests go DIRECT to `AppConfig.cloudAPIBaseURL` (never the runtime
/// relay), with the Clerk session token first: the server resolves Clerk
/// users with their org and email, which "Shared with me" (org + email
/// invites) needs. A paired runtime device token is accepted as a fallback
/// (artifacts_v2.rs `caller`) but acts as the owner with no org or email.
final class ArtifactsV2Client: @unchecked Sendable {
    static let shared = ArtifactsV2Client()

    private let baseURL: URL
    private let session: URLSession

    init(baseURL: URL = AppConfig.cloudAPIBaseURL, session: URLSession = .shared) {
        self.baseURL = baseURL
        self.session = session
    }

    /// The bearer v2 should see: Clerk first, then the runtime device token.
    static func bearerToken() async -> String? {
        if let clerk = try? await AuthManager.shared.getToken(), !clerk.isEmpty {
            return clerk
        }
        if let device = try? await AuthManager.shared.effectiveToken(), !device.isEmpty {
            return device
        }
        return nil
    }

    // MARK: Library

    func list(_ query: ArtifactV2ListQuery) async throws -> ArtifactV2ListPage {
        var items: [URLQueryItem] = [
            URLQueryItem(name: "scope", value: query.scope),
            URLQueryItem(name: "limit", value: String(query.limit)),
        ]
        if let kind = query.kind, !kind.isEmpty { items.append(URLQueryItem(name: "kind", value: kind)) }
        if let q = query.query?.trimmingCharacters(in: .whitespacesAndNewlines), !q.isEmpty {
            items.append(URLQueryItem(name: "q", value: q))
        }
        if let cursor = query.cursor, !cursor.isEmpty { items.append(URLQueryItem(name: "cursor", value: cursor)) }
        if query.archived { items.append(URLQueryItem(name: "archived", value: "true")) }
        return try await send(path: "api/v2/artifacts", query: items)
    }

    /// `GET /api/v1/artifacts/counts?scope=` (platform #3053). Callers treat
    /// a failure as "no counts" so an older server shows none.
    func counts(scope: String) async throws -> ArtifactV2Counts {
        try await send(path: "api/v1/artifacts/counts", query: [URLQueryItem(name: "scope", value: scope)])
    }

    func imageRevision(id: String, version: Int) async throws -> ArtifactV2Version {
        try await send(path: "api/v2/artifacts/\(Self.escape(id))/versions/\(version)")
    }

    func get(id: String) async throws -> ArtifactV2 {
        try await send(path: "api/v2/artifacts/\(Self.escape(id))")
    }

    /// Every version, latest first (owner and editors; others get the shared one).
    func versions(id: String) async throws -> [ArtifactV2VersionInfo] {
        struct Page: Decodable { let items: [ArtifactV2VersionInfo] }
        let page: Page = try await send(path: "api/v2/artifacts/\(Self.escape(id))/versions")
        return page.items
    }

    func version(id: String, number: Int) async throws -> ArtifactV2Version {
        try await send(path: "api/v2/artifacts/\(Self.escape(id))/versions/\(number)")
    }

    func create(_ input: ArtifactV2CreateInput) async throws -> ArtifactV2 {
        try await send(path: "api/v2/artifacts", method: "POST", body: try JSONEncoder().encode(input))
    }

    /// `POST /api/v2/artifacts/:id/versions` (AppendRequest) — saves an edit
    /// as a new version. `baseVersion` is the version the edit started from;
    /// the server answers 409 when someone saved after it. `meta` replaces
    /// the version meta (the server defaults it to `{}`), so pass the
    /// current version's meta to keep it.
    func appendVersion(id: String, baseVersion: Int, body: String, bodyFormat: String, meta: [String: JSONValue]?) async throws -> ArtifactV2 {
        struct Body: Encodable {
            let baseVersion: Int
            let body: String
            let bodyFormat: String
            let meta: [String: JSONValue]?
            let author: String
            enum CodingKeys: String, CodingKey {
                case body, meta, author
                case baseVersion = "base_version"
                case bodyFormat = "body_format"
            }
        }
        let payload = Body(baseVersion: baseVersion, body: body, bodyFormat: bodyFormat, meta: meta, author: "user")
        return try await send(path: "api/v2/artifacts/\(Self.escape(id))/versions", method: "POST", body: try JSONEncoder().encode(payload))
    }

    func delete(id: String) async throws {
        try await sendNoContent(path: "api/v2/artifacts/\(Self.escape(id))", method: "DELETE")
    }

    /// `PUT /api/v2/artifacts/:id/library` — per-viewer archive (any viewer).
    func setArchived(id: String, archived: Bool) async throws {
        struct Body: Encodable { let archived: Bool }
        try await sendNoContent(
            path: "api/v2/artifacts/\(Self.escape(id))/library",
            method: "PUT",
            body: try JSONEncoder().encode(Body(archived: archived))
        )
    }

    func orgSettings() async throws -> ArtifactV2OrgSettings {
        try await send(path: "api/v2/org/artifact-settings")
    }

    // MARK: Comments (routes/artifacts_comments.rs)
    //
    // list = any access, create = comment, resolve = author or edit (thread
    // root only), edit body = author only, delete = author or owner (a
    // root's replies go with it). `ArtifactCommentRules` mirrors these.

    func comments(id: String) async throws -> [ArtifactComment] {
        struct Page: Decodable { let items: [ArtifactComment] }
        let page: Page = try await send(path: "api/v2/artifacts/\(Self.escape(id))/comments")
        return page.items
    }

    /// A new thread, or a reply when `parentId` is a thread's root. A body
    /// that mentions @gizzi asks the server's assistant to answer (billed to
    /// the commenter, as on the web).
    func addComment(id: String, body: String, parentId: String? = nil) async throws -> ArtifactComment {
        struct Body: Encodable {
            let body: String
            let parentId: String?
            enum CodingKeys: String, CodingKey {
                case body
                case parentId = "parent_id"
            }
        }
        return try await send(
            path: "api/v2/artifacts/\(Self.escape(id))/comments",
            method: "POST",
            body: try JSONEncoder().encode(Body(body: body, parentId: parentId))
        )
    }

    func resolveComment(id: String, commentId: String, resolved: Bool) async throws -> ArtifactComment {
        struct Body: Encodable { let resolved: Bool }
        return try await send(
            path: "api/v2/artifacts/\(Self.escape(id))/comments/\(Self.escape(commentId))",
            method: "PATCH",
            body: try JSONEncoder().encode(Body(resolved: resolved))
        )
    }

    func editComment(id: String, commentId: String, body: String) async throws -> ArtifactComment {
        struct Body: Encodable { let body: String }
        return try await send(
            path: "api/v2/artifacts/\(Self.escape(id))/comments/\(Self.escape(commentId))",
            method: "PATCH",
            body: try JSONEncoder().encode(Body(body: body))
        )
    }

    func deleteComment(id: String, commentId: String) async throws {
        try await sendNoContent(path: "api/v2/artifacts/\(Self.escape(id))/comments/\(Self.escape(commentId))", method: "DELETE")
    }

    // MARK: Sharing (owner only; artifacts_v2.rs get_sharing / put_sharing)

    func sharing(id: String) async throws -> ArtifactV2Sharing {
        try await send(path: "api/v2/artifacts/\(Self.escape(id))/sharing")
    }

    /// Replaces who can open the artifact: `shares` is the whole list (rows
    /// left out are removed).
    func setSharing(id: String, visibility: String, shares: [ArtifactV2ShareInput]) async throws -> ArtifactV2Sharing {
        struct Body: Encodable {
            let visibility: String
            let shares: [ArtifactV2ShareInput]
        }
        return try await send(
            path: "api/v2/artifacts/\(Self.escape(id))/sharing",
            method: "PUT",
            body: try JSONEncoder().encode(Body(visibility: visibility, shares: shares))
        )
    }

    // MARK: Transport

    private static func escape(_ id: String) -> String {
        id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))) ?? id
    }

    private func request(path: String, query: [URLQueryItem] = [], method: String, body: Data?) async throws -> URLRequest {
        try await NativeDeleteContext.checkBinding()
        guard var components = URLComponents(url: baseURL.appendingPathComponent(path), resolvingAgainstBaseURL: false) else {
            throw APIError.invalidResponse
        }
        if !query.isEmpty { components.queryItems = query }
        guard let url = components.url else { throw APIError.invalidResponse }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        guard let token = await Self.bearerToken() else {
            throw APIError.httpError(statusCode: 401, message: "Sign in to see your artifacts.")
        }
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        return request
    }

    private func perform(_ request: URLRequest) async throws -> Data {
        try await NativeDeleteContext.checkBinding()
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
            try await NativeDeleteContext.checkBinding()
        } catch {
            throw APIError.transport(error)
        }
        guard let http = response as? HTTPURLResponse else { throw APIError.invalidResponse }
        guard (200...299).contains(http.statusCode) else {
            throw APIError.httpError(statusCode: http.statusCode, message: Self.message(status: http.statusCode, data: data))
        }
        return data
    }

    private func send<T: Decodable>(path: String, query: [URLQueryItem] = [], method: String = "GET", body: Data? = nil) async throws -> T {
        let data = try await perform(try await request(path: path, query: query, method: method, body: body))
        do {
            return try JSONDecoder().decode(T.self, from: data)
        } catch {
            throw APIError.decoding(error)
        }
    }

    private func sendNoContent(path: String, method: String, body: Data? = nil) async throws {
        _ = try await perform(try await request(path: path, method: method, body: body))
    }

    /// Server `{message|error}` first, then the web client's wording
    /// (lib/artifacts/api.ts errorMessage).
    private static func message(status: Int, data: Data) -> String {
        struct Body: Decodable { let message: String?; let error: String? }
        if let body = try? JSONDecoder().decode(Body.self, from: data) {
            if let m = body.message, !m.isEmpty { return m }
            if let e = body.error, !e.isEmpty { return e }
        }
        switch status {
        case 401: return "Sign in to see your artifacts."
        case 403: return "You don’t have access to do that."
        case 404: return "This artifact doesn’t exist or isn’t shared with you."
        case 409: return "Someone saved a newer version."
        case 413: return "This artifact is too large (16 MB max)."
        default: return "Something went wrong. Try again."
        }
    }
}

extension APIError {
    /// HTTP status for `.httpError`, nil otherwise.
    var httpStatus: Int? {
        if case .httpError(let status, _) = self { return status }
        return nil
    }
}


// MARK: - Who can reach this (data access)

/// `GET /api/v2/artifacts/:id/data-access`, owner only: what data an app keeps
/// and who can reach it. Counts and field names, never a stored value.
struct AppDataAccess: Decodable, Equatable, Sendable {
    struct Resource: Decodable, Identifiable, Equatable, Sendable {
        /// shared_data | personal_data | form_answers | site
        let id: String
        let enabled: Bool
        let editable: Bool
        /// invited | owner | self | workspace | anyone | nobody
        let read: String
        let write: String
        let entries: Int?
        let people: Int?
        let fields: [String]
        let fieldsTruncated: Bool

        enum CodingKeys: String, CodingKey {
            case id, enabled, editable, read, write, entries, people, fields
            case fieldsTruncated = "fields_truncated"
        }
    }

    /// private | people | org | link
    let visibility: String
    let resources: [Resource]
}

/// Why a data-access call failed. The screen needs the server's error code, to
/// tell a missing route (older server) from its own NOT_FOUND.
struct AppDataAccessFailure: Error {
    var status: Int?
    var code: String?
    var offline = false
}

extension ArtifactsV2Client {
    func dataAccess(id: String) async throws -> AppDataAccess {
        try await dataAccessCall(path: "api/v2/artifacts/\(Self.escape(id))/data-access")
    }

    /// Changes one rule of the shared data: `action` is read or write,
    /// `audience` invited or owner. The owner's own sign-in only.
    func setSharedDataRule(id: String, action: String, audience: String) async throws -> AppDataAccess {
        let body = try JSONEncoder().encode(["action": action, "audience": audience])
        return try await dataAccessCall(path: "api/v2/artifacts/\(Self.escape(id))/data-access/shared_data", method: "PUT", body: body)
    }

    private func dataAccessCall<T: Decodable>(path: String, method: String = "GET", body: Data? = nil) async throws -> T {
        let request: URLRequest
        do {
            request = try await self.request(path: path, method: method, body: body)
        } catch let error as APIError {
            throw AppDataAccessFailure(status: error.httpStatus)
        }
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw AppDataAccessFailure(offline: true)
        }
        try await NativeDeleteContext.checkBinding()
        guard let http = response as? HTTPURLResponse else { throw AppDataAccessFailure() }
        guard (200...299).contains(http.statusCode) else {
            throw AppDataAccessFailure(status: http.statusCode, code: APIErrorBody.parse(data).code)
        }
        return try JSONDecoder().decode(T.self, from: data)
    }
}

// MARK: - App settings (release, website and domains)

/// `app` in `GET|PATCH /api/v2/artifacts/:id/app`. An older server leaves out
/// `update_mode` and every field after it.
struct AppRelease: Decodable, Equatable, Sendable {
    struct LastUpdate: Decodable, Equatable, Sendable {
        let version: Int
        let previousVersion: Int?

        enum CodingKeys: String, CodingKey {
            case version
            case previousVersion = "previous_version"
        }
    }

    /// What the waiting version may do that the approved one may not, and the reverse.
    struct PendingPermissions: Decodable, Equatable, Sendable {
        /// Short plain names, e.g. "Use AI".
        let added: [String]
        let removed: [String]
        /// Sent back as received: the server compares it with the version's own.
        let capabilities: JSONValue

        /// Only taking permissions away needs no review.
        var needsReview: Bool { !added.isEmpty || removed.isEmpty }
    }

    let slug: String
    let name: String?
    let pinnedVersion: Int?
    let autoPublish: Bool?
    /// ask | mine | bots
    let updateMode: String?
    let currentVersion: Int?
    /// nil when the live version is the latest.
    let pendingVersion: Int?
    let lastUpdate: LastUpdate?
    let canUndo: Bool?
    /// Owner only; nil when the waiting version asks for nothing different.
    let pendingPermissions: PendingPermissions?

    enum CodingKeys: String, CodingKey {
        case slug, name
        case pinnedVersion = "pinned_version"
        case autoPublish = "auto_publish"
        case updateMode = "update_mode"
        case currentVersion = "current_version"
        case pendingVersion = "pending_version"
        case lastUpdate = "last_update"
        case canUndo = "can_undo"
        case pendingPermissions = "pending_permissions"
    }
}

/// `PATCH /api/v2/artifacts/:id/app`. Fields left nil are not sent.
struct AppReleaseChange: Encodable, Sendable {
    /// The live version this change starts from; the server answers 409 when it moved.
    let expectedVersion: Int
    var version: Int? = nil
    var updateMode: String? = nil
    /// Only for an older server, which needs it with every change.
    var autoPublish: Bool? = nil
    /// The permissions the owner approved for `version`.
    var approveCapabilities: JSONValue? = nil

    enum CodingKeys: String, CodingKey {
        case version
        case expectedVersion = "expected_version"
        case updateMode = "update_mode"
        case autoPublish = "auto_publish"
        case approveCapabilities = "approve_capabilities"
    }
}

/// `GET /api/v2/artifacts/:id/site`, owner only.
struct AppWebsite: Decodable, Equatable, Sendable {
    let enabled: Bool
    let formHandle: String?

    enum CodingKeys: String, CodingKey {
        case enabled
        case formHandle = "form_handle"
    }
}

/// `GET /api/v2/artifacts/:id/site/domains`, owner only.
struct AppDomains: Decodable, Equatable, Sendable {
    struct Domain: Decodable, Identifiable, Equatable, Sendable {
        let id: String
        let hostname: String
        let txtName: String
        let txtValue: String
        /// dns | certificate | active | paused | conflict | error
        let status: String

        enum CodingKeys: String, CodingKey {
            case id, hostname, status
            case txtName = "txt_name"
            case txtValue = "txt_value"
        }
    }

    /// The CNAME value; nil while custom domains are off.
    let target: String?
    /// The app has a public website a domain can point at.
    let ready: Bool
    let domains: [Domain]
}

/// `POST /api/v2/artifacts/:id/site/domains/:key/check`. A look at DNS only;
/// the server's own checker decides when a domain connects.
struct AppDomainCheck: Decodable, Equatable, Sendable {
    /// found | missing | wrong | unknown
    let txt: String
    /// found | missing | unknown
    let cname: String
}

extension ArtifactsV2Client {
    private struct AppReleaseBody: Decodable { let app: AppRelease? }
    private struct Ignored: Decodable {}

    private static func appPath(_ id: String, _ rest: String) -> String {
        "api/v2/artifacts/\(escape(id))/\(rest)"
    }

    /// nil when the artifact is not an app.
    func appRelease(id: String) async throws -> AppRelease? {
        let result: AppReleaseBody = try await dataAccessCall(path: Self.appPath(id, "app"))
        return result.app
    }

    func changeAppRelease(id: String, _ change: AppReleaseChange) async throws {
        let _: Ignored = try await dataAccessCall(path: Self.appPath(id, "app"), method: "PATCH",
                                                  body: try JSONEncoder().encode(change))
    }

    func appWebsite(id: String) async throws -> AppWebsite {
        try await dataAccessCall(path: Self.appPath(id, "site"))
    }

    func appDomains(id: String) async throws -> AppDomains {
        try await dataAccessCall(path: Self.appPath(id, "site/domains"))
    }

    func connectAppDomain(id: String, hostname: String) async throws {
        let _: Ignored = try await dataAccessCall(path: Self.appPath(id, "site/domains"), method: "POST",
                                                  body: try JSONEncoder().encode(["hostname": hostname]))
    }

    func checkAppDomain(id: String, domain: String) async throws -> AppDomainCheck {
        try await dataAccessCall(path: Self.appPath(id, "site/domains/\(Self.escape(domain))/check"), method: "POST")
    }

    func removeAppDomain(id: String, domain: String) async throws {
        let _: Ignored = try await dataAccessCall(path: Self.appPath(id, "site/domains/\(Self.escape(domain))"), method: "DELETE")
    }
}


/// `{total, byKind}` from `GET /api/v1/artifacts/counts`.
struct ArtifactV2Counts: Decodable, Equatable, Sendable {
    let total: Int
    let byKind: [String: Int]
}

struct AppWorkspaceSettings: Decodable {
    struct Version<T: Codable>: Decodable {
        let settings: T
        let revision: Int
    }
    struct Defaults: Codable {
        var chat = false
        var browser = false
        var computer = false
        var dock = "right"
        var accent = "system"
        var spacing = "comfortable"
        var corners = "rounded"
        var layout = "list"
    }
    struct Preferences: Codable {
        var start = "app"
        var resume = false
    }
    let owner: Bool
    let binding: String?
    let defaults: Version<Defaults>?
    let preferences: Version<Preferences>?
}

extension ArtifactsV2Client {
    private struct WorkspaceChange<Payload: Encodable>: Encodable {
        let revision: Int
        let scope: String
        let settings: Payload
        let binding: String?
    }

    func appWorkspace(id: String) async throws -> AppWorkspaceSettings {
        try await send(path: "api/v2/artifacts/\(Self.escape(id))/workspace")
    }

    func saveWorkspace<T: Encodable>(id: String, scope: String, revision: Int, settings: T, binding: String? = nil) async throws {
        let change = WorkspaceChange(revision: revision, scope: scope, settings: settings, binding: binding)
        try await sendNoContent(path: "api/v2/artifacts/\(Self.escape(id))/workspace",
                                method: "PUT", body: JSONEncoder().encode(change))
    }
}

extension ArtifactsV2Client {
    struct WidgetChoice: Decodable, Identifiable {
        let id: String
        let name: String
        let app_artifact_id: String
    }

    func widgetChoices(id: String) async throws -> [WidgetChoice] {
        struct Choices: Decodable { let items: [WidgetChoice] }
        let page: Choices = try await send(path: "api/v1/widgets")
        return page.items.filter { $0.app_artifact_id == id }
    }

    @MainActor
    func connectWidget(id: String, widget: String) async throws -> String {
        guard let account = AuthManager.shared.currentUserId else { throw URLError(.userAuthenticationRequired) }
        let device = AppGroup.defaults?.string(forKey: "surfaces.accountWidgetDevice") ?? UUID().uuidString
        AppGroup.defaults?.set(device, forKey: "surfaces.accountWidgetDevice")
        var result: [String: String] = try await send(path: "api/v1/widgets/tokens", method: "POST",
            body: JSONEncoder().encode(["device": device, "app_artifact_id": id, "widget_id": widget]))
        result["device"] = device
        guard AuthManager.shared.currentUserId == account, !Task.isCancelled,
              result["id"] == widget, let name = result["name"], result["token"]?.hasPrefix("wgt_") == true,
              SharedAccess.widgetGrant(try JSONEncoder().encode(result)) != nil else {
            throw URLError(.cannotDecodeContentData)
        }
        return name
    }
}

/// Only explicit personal display changes. The server rechecks account,
/// organization, app and revision on every replay.
@MainActor
enum WorkspaceRetry {
    private struct Change: Codable {
        let id: String
        let binding: String
        let revision: Int
        let settings: AppWorkspaceSettings.Preferences
        let until: Date
    }
    private static var directory: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("AppPreferences")
    }
    private static func file(_ binding: String?) -> URL? {
        guard let binding, binding.count == 64, binding.allSatisfy({ $0.isHexDigit }) else { return nil }
        return directory.appendingPathComponent(binding)
    }
    static func pending(_ binding: String?) -> Bool {
        guard let url = file(binding) else { return false }
        return FileManager.default.fileExists(atPath: url.path)
    }
    static func discard(_ binding: String?) {
        if let url = file(binding) { try? FileManager.default.removeItem(at: url) }
    }
    static func keep(id: String, binding: String, revision: Int, settings: AppWorkspaceSettings.Preferences) -> Bool {
        guard let url = file(binding) else { return false }
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let change = Change(id: id, binding: binding, revision: revision, settings: settings, until: Date().addingTimeInterval(86400))
            try JSONEncoder().encode(change).write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            BackgroundRefreshManager.scheduleNextRefresh()
            return true
        } catch { return false }
    }
    static func flush(only: String? = nil) async {
        guard let urls = try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) else { return }
        for url in urls {
            if Task.isCancelled { return }
            guard let raw = try? Data(contentsOf: url), let item = try? JSONDecoder().decode(Change.self, from: raw),
                  file(item.binding) == url else { continue }
            if let only, item.id != only { continue }
            if item.until < Date() { discard(item.binding); continue }
            do {
                let current = try await ArtifactsV2Client.shared.appWorkspace(id: item.id)
                guard current.binding == item.binding, (try? Data(contentsOf: url)) == raw else { continue }
                if (current.preferences?.revision ?? 0) == item.revision {
                    try await ArtifactsV2Client.shared.saveWorkspace(id: item.id, scope: "preferences", revision: item.revision,
                        settings: item.settings, binding: item.binding)
                } else if current.preferences?.settings.start != item.settings.start || current.preferences?.settings.resume != item.settings.resume { continue }
                if (try? Data(contentsOf: url)) == raw { discard(item.binding) }
            } catch { continue }
        }
    }
}
