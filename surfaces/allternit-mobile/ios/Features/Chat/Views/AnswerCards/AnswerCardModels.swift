import Foundation

// -----------------------------------------------------------------------------
// Answer cards on iPhone (Wave E, E1-5).
//
// Two sources, one envelope `{version: 1, template, title, summary?, data}`
// (allternit-ai src/lib/openui/answer-catalog.ts, synced to gizzi
// runtime/integrations/artifacts/answer-catalog.ts):
//
//   - the `lookup` tool's part metadata `{kind, card?, credit?, error?}`
//     (gizzi runtime/tools/builtins/lookup.ts). The runtime validated the card;
//     the model never retypes the numbers.
//   - a `writing` draft the model writes as a fenced ```openui block, because
//     iOS sends the turn hint `answer_cards: "widgets"`.
//
// Templates this app does not draw decode to `.other` and show as text.
//
// Envelope v1 additive fields (OpenUI channels step 5, CONTRACT.md §1): `app`
// (an MCP App drawn inside the card), `answerLine` and up to 4 `actions`. They
// sit on every template; an envelope without them decodes exactly as before.
// -----------------------------------------------------------------------------

/// The `lookup` tool part's metadata.
struct LookupToolMetadata: Decodable, Equatable, Sendable {
    static let toolName = "lookup"

    let kind: String
    let card: AnswerCardEnvelope?
    let credit: String?
    let error: String?

    private enum CodingKeys: String, CodingKey { case kind, card, credit, error }

    /// Needs `kind`, so another tool's metadata never reads as one.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.decode(String.self, forKey: .kind)
        card = (try? c.decodeIfPresent(AnswerCardEnvelope.self, forKey: .card)) ?? nil
        credit = (try? c.decodeIfPresent(String.self, forKey: .credit)) ?? nil
        error = (try? c.decodeIfPresent(String.self, forKey: .error)) ?? nil
    }
}

/// One catalog answer envelope.
struct AnswerCardEnvelope: Decodable, Equatable, Sendable {
    enum Payload: Equatable, Sendable {
        case weather(AnswerWeather)
        case timeZones(AnswerTimeZones)
        case conversion(AnswerConversion)
        case linkPreview(AnswerLinkPreview)
        case places(AnswerPlaces)
        case imageGallery(AnswerImageGallery)
        case writing(AnswerWritingDraft)
        /// A template this app draws as text (title and summary).
        case other
    }

    let template: String
    let title: String
    let summary: String?
    let payload: Payload
    /// The MCP App drawn in the card's app region (never in a channel).
    let app: AnswerAppRegion?
    /// One line under the card ("Gizzi: give ALT-218 to Dana.").
    let answerLine: String?
    /// The card's buttons: at most 4, at most 1 primary, ids unique.
    let actions: [AnswerAction]

    private enum CodingKeys: String, CodingKey { case template, title, summary, data, app, answerLine, actions }

    init(
        template: String,
        title: String,
        summary: String? = nil,
        payload: Payload,
        app: AnswerAppRegion? = nil,
        answerLine: String? = nil,
        actions: [AnswerAction] = []
    ) {
        self.template = template
        self.title = title
        self.summary = summary
        self.payload = payload
        self.app = app
        self.answerLine = answerLine
        self.actions = AnswerAction.sanitized(actions)
    }

    /// True when the card has an app, an answer line or buttons to draw.
    var hasExtras: Bool { app != nil || answerLine != nil || !actions.isEmpty }

    /// Needs `template`; a `data` that does not match its template becomes `.other`.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        template = try c.decode(String.self, forKey: .template)
        title = ((try? c.decodeIfPresent(String.self, forKey: .title)) ?? nil) ?? ""
        summary = ((try? c.decodeIfPresent(String.self, forKey: .summary)) ?? nil).flatMap { $0.isEmpty ? nil : $0 }
        func data<T: Decodable>(_ type: T.Type) -> T? { (try? c.decode(T.self, forKey: .data)) }
        switch template {
        case "weather": payload = data(AnswerWeather.self).map(Payload.weather) ?? .other
        case "time-zones": payload = data(AnswerTimeZones.self).map(Payload.timeZones) ?? .other
        case "conversion": payload = data(AnswerConversion.self).map(Payload.conversion) ?? .other
        case "link-preview": payload = data(AnswerLinkPreview.self).map(Payload.linkPreview) ?? .other
        case "places": payload = data(AnswerPlaces.self).map(Payload.places) ?? .other
        case "image-gallery": payload = data(AnswerImageGallery.self).map(Payload.imageGallery) ?? .other
        case "writing": payload = data(AnswerWritingDraft.self).map(Payload.writing) ?? .other
        default: payload = .other
        }
        // Additive fields: a bad value drops that field, never the card.
        app = (try? c.decodeIfPresent(AnswerAppRegion.self, forKey: .app)) ?? nil
        answerLine = AnswerContract.answerLine((try? c.decodeIfPresent(String.self, forKey: .answerLine)) ?? nil)
        let rawActions = (try? c.decodeIfPresent([LossyAnswerAction].self, forKey: .actions)) ?? nil
        actions = AnswerAction.sanitized((rawActions ?? []).compactMap(\.action))
    }

    /// The JSON inside a ```openui fence; nil when it isn't an envelope.
    static func parse(json: String) -> AnswerCardEnvelope? {
        guard let data = json.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(AnswerCardEnvelope.self, from: data)
    }
}

// MARK: - Envelope v1 extras (answer-contract.ts)

/// The shared limits (answer-contract.ts `ANSWER_APP_HEIGHT`,
/// `MAX_ANSWER_ACTIONS`, ...; Rust `answer_contract.rs`). One number everywhere.
enum AnswerContract {
    static let appHeightMin = 160
    static let appHeightMax = 480
    static let appHeightDefault = 280
    static let maxActions = 4
    static let maxPrimaryActions = 1
    static let maxActionLabelChars = 40
    static let maxAnswerLineChars = 240
    static let maxAppTitleChars = 240
    static let maxResourceUriChars = 2048

    /// `answerAppHeight`: the app region height, clamped to 160–480; 280 when
    /// unset or not a finite number.
    static func appHeight(_ height: Double?) -> Int {
        guard let height, height.isFinite else { return appHeightDefault }
        return min(appHeightMax, max(appHeightMin, Int(height.rounded())))
    }

    /// A trimmed answer line, nil when empty; clipped to 240 characters.
    static func answerLine(_ raw: String?) -> String? {
        guard let line = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !line.isEmpty else { return nil }
        return String(line.prefix(maxAnswerLineChars))
    }

    static func matches(_ value: String, _ pattern: String) -> Bool {
        value.range(of: pattern, options: .regularExpression) != nil
    }
}

/// `AnswerAppRegion`: the MCP App a card embeds. `serverId` is the connector
/// id the runtime's `POST /api/mcp/apps` bridge takes as `connectorId`.
struct AnswerAppRegion: Codable, Equatable, Sendable {
    let serverId: String
    /// `ui://...`
    let resourceUri: String
    let title: String
    /// The tool whose result this view shows.
    let toolName: String?
    let toolInput: [String: JSONValue]?
    /// As sent (160–480 by the schema); read `resolvedHeight`.
    let height: Double?
    /// Built-in runtime cards only (not on the wire): the runtime whose logo the header shows.
    var runtimeId: String? = nil

    /// The built-in `allternit-runtimes` connector is first-party: no "MCP App" label.
    static let runtimesConnectorId = "allternit-runtimes"
    var isFirstParty: Bool { serverId == Self.runtimesConnectorId }

    /// The collapsed height (`answerAppHeight`): 160–480, 280 when unset.
    var resolvedHeight: Int { AnswerContract.appHeight(height) }

    init(serverId: String, resourceUri: String, title: String, toolName: String? = nil, toolInput: [String: JSONValue]? = nil, height: Double? = nil, runtimeId: String? = nil) {
        self.runtimeId = runtimeId
        self.serverId = serverId
        self.resourceUri = resourceUri
        self.title = title
        self.toolName = toolName
        self.toolInput = toolInput
        self.height = height
    }

    private enum CodingKeys: String, CodingKey { case serverId, resourceUri, title, toolName, toolInput, height }

    /// Throws (so the envelope drops `app`) unless the server id, `ui://` uri
    /// and title follow the contract.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let serverId = try c.decode(String.self, forKey: .serverId)
        let resourceUri = try c.decode(String.self, forKey: .resourceUri)
        let title = try c.decode(String.self, forKey: .title).trimmingCharacters(in: .whitespacesAndNewlines)
        guard Self.isValid(serverId: serverId, resourceUri: resourceUri, title: title) else {
            throw DecodingError.dataCorruptedError(forKey: .resourceUri, in: c, debugDescription: "app region does not follow the contract")
        }
        self.serverId = serverId
        self.resourceUri = resourceUri
        self.title = String(title.prefix(AnswerContract.maxAppTitleChars))
        let toolName = (try? c.decodeIfPresent(String.self, forKey: .toolName)) ?? nil
        self.toolName = toolName.flatMap { AnswerContract.matches($0, #"^[a-zA-Z0-9_][a-zA-Z0-9._/-]{0,127}$"#) ? $0 : nil }
        self.toolInput = (try? c.decodeIfPresent([String: JSONValue].self, forKey: .toolInput)) ?? nil
        self.height = (try? c.decodeIfPresent(Double.self, forKey: .height)) ?? nil
    }

    static func isValid(serverId: String, resourceUri: String, title: String) -> Bool {
        AnswerContract.matches(serverId, #"^[a-zA-Z0-9_][a-zA-Z0-9._:-]{0,127}$"#)
            && AnswerContract.matches(resourceUri, #"^ui://\S+$"#)
            && resourceUri.count <= AnswerContract.maxResourceUriChars
            && !title.isEmpty
    }
}

/// `AnswerAction`: one card button.
struct AnswerAction: Codable, Equatable, Sendable, Identifiable {
    enum Role: String, Codable, Sendable { case primary, later, dismiss, edit, open }
    /// mutation = Allow, then the write; reply = the label becomes the next
    /// turn; inbox = later (snooze) / dismiss on the card's inbox item.
    enum Kind: String, Codable, Sendable { case mutation, reply, inbox }

    let id: String
    let label: String
    let role: Role
    let kind: Kind
    let serverId: String?
    let tool: String?
    let args: [String: JSONValue]?
    /// Set by the runtime when it stages the write; pins the inbox approve.
    let contentHash: String?

    init(id: String, label: String, role: Role, kind: Kind, serverId: String? = nil, tool: String? = nil, args: [String: JSONValue]? = nil, contentHash: String? = nil) {
        self.id = id
        self.label = label
        self.role = role
        self.kind = kind
        self.serverId = serverId
        self.tool = tool
        self.args = args
        self.contentHash = contentHash
    }

    var isPrimary: Bool { role == .primary }

    /// The per-action rules of answer-contract.ts `answerActionProblems`.
    var isValid: Bool {
        guard AnswerContract.matches(id, #"^[a-z][a-z0-9_]{0,39}$"#) else { return false }
        let trimmed = label.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, label.count <= AnswerContract.maxActionLabelChars else { return false }
        if let contentHash, contentHash.isEmpty || contentHash.count > 128 { return false }
        switch kind {
        case .mutation:
            guard let serverId, !serverId.isEmpty, let tool, !tool.isEmpty else { return false }
            return true
        case .reply, .inbox:
            return tool == nil && args == nil
        }
    }

    /// The buttons a card draws: valid ones, ids unique (first wins), at most
    /// one primary (later primaries are dropped), at most four.
    static func sanitized(_ actions: [AnswerAction]) -> [AnswerAction] {
        var seen = Set<String>()
        var primaries = 0
        var out: [AnswerAction] = []
        for action in actions where action.isValid {
            guard !seen.contains(action.id) else { continue }
            if action.isPrimary {
                guard primaries < AnswerContract.maxPrimaryActions else { continue }
                primaries += 1
            }
            seen.insert(action.id)
            out.append(action)
            if out.count == AnswerContract.maxActions { break }
        }
        return out
    }
}

/// Decodes one `actions[]` entry without failing the array: an entry with an
/// unknown role or kind becomes nil and is dropped.
private struct LossyAnswerAction: Decodable {
    let action: AnswerAction?
    init(from decoder: Decoder) throws {
        action = try? AnswerAction(from: decoder)
    }
}

// MARK: - Template data (field names match answer-catalog.ts)

struct AnswerWeather: Decodable, Equatable, Sendable {
    struct Day: Decodable, Equatable, Sendable {
        let day: String
        let high: Double
        let low: Double
        let conditions: String
        let precipitation: String?
    }

    let location: String
    let observedAt: String
    let temperature: Double
    /// "C" or "F".
    let unit: String
    let conditions: String
    let humidity: Double
    let wind: String
    let source: String
    let forecast: [Day]?
    let credit: String?
    let creditUrl: String?
}

struct AnswerTimeZones: Decodable, Equatable, Sendable {
    struct Zone: Decodable, Equatable, Sendable {
        let place: String
        let zone: String
        let time: String
        let date: String
        let offset: String
    }

    let reference: String
    let zones: [Zone]
    let credit: String
}

struct AnswerConversion: Decodable, Equatable, Sendable {
    struct Amount: Decodable, Equatable, Sendable {
        let value: Double
        let unit: String
    }

    /// "unit" or "currency".
    let kind: String
    let from: Amount
    let to: Amount
    let rate: Double?
    let asOf: String?
    let also: [Amount]?
    let credit: String
    let creditUrl: String?
}

struct AnswerLinkPreview: Decodable, Equatable, Sendable {
    let url: String
    let title: String
    let siteName: String?
    let description: String?
    let image: String?
    let imageAlt: String?
    let published: String?
    let credit: String
}

struct AnswerPlaces: Decodable, Equatable, Sendable {
    struct Place: Decodable, Equatable, Sendable {
        let name: String
        let address: String
        let category: String?
        let distance: String?
        let lat: Double?
        let lon: Double?
        let url: String?
    }

    let query: String
    let near: String?
    let places: [Place]
    let credit: String
    let creditUrl: String?
}

struct AnswerImageGallery: Decodable, Equatable, Sendable {
    struct Image: Decodable, Equatable, Sendable {
        let url: String
        let alt: String
        let caption: String
        let credit: String?
        let license: String?
        let sourceUrl: String?
    }

    let images: [Image]
}

/// A draft the user sends or keeps. Nothing in this app sends it.
struct AnswerWritingDraft: Decodable, Equatable, Sendable {
    struct Alternative: Decodable, Equatable, Sendable {
        let label: String
        let body: String
    }

    /// email, text_message, social_post, document or note.
    let variant: String
    let to: String?
    let subject: String?
    let body: String
    let alternatives: [Alternative]?

    var variantLabel: String {
        switch variant {
        case "email": return "Email"
        case "text_message": return "Text message"
        case "social_post": return "Social post"
        case "document": return "Document"
        default: return "Note"
        }
    }
}

// MARK: - openui fences in reply text

/// A reply split around its ```openui blocks.
enum AnswerTextSegment: Equatable {
    case markdown(String)
    /// A closed block that decoded to an envelope.
    case card(AnswerCardEnvelope)
    /// An openui block still streaming in (its closing fence hasn't arrived).
    case pendingCard
}

enum AnswerTextSplitter {
    private static let opener = "```openui"

    /// Cheap check before splitting, so plain replies keep the streaming reader.
    static func containsCards(_ text: String) -> Bool {
        text.contains(opener)
    }

    /// Splits `text` at ```openui fences. A block whose JSON isn't an envelope
    /// stays markdown (it shows as a code block); an unclosed block is
    /// `.pendingCard` while streaming and markdown once the reply ends.
    static func split(_ text: String, isStreaming: Bool) -> [AnswerTextSegment] {
        var segments: [AnswerTextSegment] = []
        var markdown: [Substring] = []
        var block: [Substring]? = nil
        var blockOpener: Substring = ""

        func flushMarkdown() {
            let joined = markdown.joined(separator: "\n")
            if !joined.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                segments.append(.markdown(joined))
            }
            markdown.removeAll()
        }

        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if var open = block {
                if trimmed == "```" {
                    let json = open.joined(separator: "\n")
                    if let card = AnswerCardEnvelope.parse(json: json) {
                        flushMarkdown()
                        segments.append(.card(card))
                    } else {
                        markdown.append(blockOpener)
                        markdown.append(contentsOf: open)
                        markdown.append(line)
                    }
                    block = nil
                } else {
                    open.append(line)
                    block = open
                }
            } else if trimmed == opener {
                block = []
                blockOpener = line
            } else {
                markdown.append(line)
            }
        }

        if let open = block {
            if isStreaming {
                flushMarkdown()
                segments.append(.pendingCard)
                return segments
            }
            markdown.append(blockOpener)
            markdown.append(contentsOf: open)
        }
        flushMarkdown()
        return segments
    }
}
