import Foundation

// Mirrors docs/INTERPRET_CONTRACT_V1.ts. No provider configuration belongs here.
enum InterpretLanguage: String, Codable, CaseIterable, Identifiable, Sendable {
  case so, en, am, om, ar, es
  var id: String { rawValue }
  var label: String {
    switch self {
    case .so: return "Soomaali"
    case .en: return "English"
    case .am: return "አማርኛ"
    case .om: return "Afaan Oromoo"
    case .ar: return "العربية"
    case .es: return "Español"
    }
  }
}
struct InterpretFailure: Codable, LocalizedError, Sendable {
  let code: String
  let message: String
  var requestId: String = ""
  var retryable: Bool = false
  var retryAfterMs: Int?
  var operationId: String?
  var billingUrl: String?
  var errorDescription: String? { "\(message) (\(code))" }
  static func local(_ code: String, _ message: String) -> Self {
    .init(code: code, message: message)
  }
}
struct InterpretCapability: Decodable, Sendable {
  let state: String
  let reason: String?
  let provider: String?
  let validationId: String?
  // Additive 2026-12-10, speech ops only. Optional so older servers still decode.
  let sttMode: String?  // "live" | "segmented"
  let tts: String?  // "ready" | "unsupported"
  let evidence: String?  // "validated" | "demo-unreviewed"
  let evidenceId: String?
  var ready: Bool { state == "ready" }
  /// True when this speech route is backed only by the internal unreviewed demo grant.
  var isDemoUnreviewed: Bool { evidence == InterpretContract.demoEvidence }
}
enum InterpretContract {
  static let demoEvidence = "demo-unreviewed"
  static let demoGrantLabel = "internal-demo-unreviewed-2026-12"
}
struct InterpretUsage: Decodable, Sendable {
  let grantLabel: String?
  let allowed: Bool
  let reason: String?
  let policyVersion: String
  let periodEndsAt: String
  let remainingInputMs: Int
  let remainingOutputMs: Int
  let remainingTurns: Int
  let remainingSpendMicrousd: Int
}
struct InterpretCapabilities: Decodable, Sendable {
  let version: Int
  let revision: String
  let languages: [String: [String: InterpretCapability]]
  let twoPerson: InterpretCapability
  let humanHandoff: InterpretCapability
  let usage: InterpretUsage
  let limits: [String: Int]
  /// Any speech route reporting demo evidence: clients show an "Unreviewed demo" badge.
  var isDemoUnreviewed: Bool {
    languages.values.contains { $0.values.contains { $0.isDemoUnreviewed } }
  }
}
struct InterpretTrack: Codable, Sendable {
  let track: String
  let sourceLanguage: InterpretLanguage
  let targetLanguage: InterpretLanguage
  var participantId: String?
  var epoch: Int?
}
struct InterpretSession: Decodable, Sendable, Identifiable {
  let demoUnreviewed: Bool?
  let id: String
  let revision: Int
  let mode: String
  let preferredLanguage: InterpretLanguage
  let state: String
  let tracks: [InterpretTrack]
  let contextIds: [String]
  let createdAt: String
  let expiresAt: String
  let lastSeq: Int
  let agencyId: String?
  let assistance: Assistance?
  let conversationMode: String?  // additive; absent on older servers means "personal"
  struct Assistance: Decodable, Sendable { let state: String; let requestId: String? }
}
struct InterpretCreateSession: Encodable {
  var mode: String = "single"
  let preferredLanguage: InterpretLanguage
  let tracks: [InterpretTrack]
  var conversationMode: InterpretConversationMode?
}
struct InterpretFrame: Codable, Sendable {
  let fileId: String
  let atMs: Int
}
struct InterpretContextSource: Codable, Sendable {
  let kind: String
  let fileId: String
  var durationMs: Int?
  var frames: [InterpretFrame]?
  var audio: Audio?
  struct Audio: Codable, Sendable {
    let state: String
    var fileId: String?
    var startMs: Int?
    var durationMs: Int?
    var language: InterpretLanguage?
  }
}
struct InterpretContext: Decodable, Sendable, Identifiable {
  let id: String
  let source: InterpretContextSource
  let state: String
  let expiresAt: String
  let coverage: String
  let error: InterpretFailure?
}
struct InterpretInput: Codable, Sendable {
  let kind: String
  var text: String?
  var fileId: String?
  var language: InterpretLanguage?
  var durationMs: Int?
  var utteranceId: String?
}
struct InterpretCreateTurn: Codable {
  let operation: String
  var track: String = "a"
  let targetLanguage: InterpretLanguage
  let contextIds: [String]
  let input: InterpretInput?
  let parentTurnId: String?
  let speech: String
}
struct InterpretEvidence: Decodable, Sendable {
  let contextId: String
  let frameAtMs: Int?
  let pageNumber: Int?
  let startMs: Int?
  let endMs: Int?
  let quote: String?
  let uncertain: Bool
}
struct InterpretResult: Decodable, Sendable {
  let sourceText: String
  let text: String
  let language: InterpretLanguage
  let evidence: [InterpretEvidence]
  let resolvedOperation: String?
  let uncertainty: String
  let speech: Speech
  struct Speech: Decodable, Sendable {
    let state: String
    let fileId: String?
    let mime: String?
    let durationMs: Int?
    let reason: String?
  }
}
struct InterpretTurn: Decodable, Sendable, Identifiable {
  let id: String
  let sessionId: String
  let track: String
  let epoch: Int
  let status: String
  let result: InterpretResult?
  let error: InterpretFailure?
  let settlement: String
  let corrections: [InterpretHumanCorrection]?
  var terminal: Bool { ["completed", "failed", "interrupted", "outcome_unknown"].contains(status) }
}
struct InterpretPage<T: Decodable>: Decodable {
  let items: [T]
  let nextCursor: String?
}

struct InterpretConnection: Decodable, Sendable {
  let connectionId: String
  let wsUrl: String
  let ticket: String
  let expiresAt: String
  let epoch: Int
}
struct InterpretConnectionRequest: Encodable {
  let track: String
  let afterSeq: Int
  let takeOver: Bool
}
struct InterpretInvitation: Codable, Sendable {
  let inviteId: String
  let secret: String
  let expiresAt: String
  let track: String
}
struct InterpretJoin: Encodable {
  let inviteId: String
  let secret: String
}
struct InterpretEvent: Decodable, Sendable {
  let version: Int
  let sessionId: String
  let seq: Int
  let at: String
  let track: String?
  let epoch: Int?
  let durable: Bool
  let body: Body
  struct Body: Decodable, Sendable {
    let type: String
    let session: InterpretSession?
    let context: InterpretContext?
    let utteranceId: String?
    let text: String?
    let language: InterpretLanguage?
    let chunkSeq: Int?
    let turn: InterpretTurn?
    let turnId: String?
    let mime: String?
    let audio: String?
    let sampleRateHz: Int?
    let usage: InterpretUsage?
    let error: InterpretFailure?
  }
}

/// Recipient routing is independent of this participant's outgoing target.
/// A Somali→English and B English→Somali: A hears B Somali; B hears A English.
enum InterpretPlaybackPolicy {
  static func recipientTrack(mode: String, localTrack: String) -> String {
    mode == "two_person" ? (localTrack == "a" ? "b" : "a") : localTrack
  }
  static func accepts(
    mode: String, localTrack: String, emittedTrack: String,
    outputLanguage: InterpretLanguage, localSourceLanguage: InterpretLanguage
  ) -> Bool {
    emittedTrack == recipientTrack(mode: mode, localTrack: localTrack)
      && outputLanguage == localSourceLanguage
  }
}

struct InterpretHumanCorrection: Decodable, Sendable, Identifiable {
  let id: String; let turnId: String; let language: InterpretLanguage
  let text: String; let note: String; let reviewerId: String; let createdAt: String
}

// MARK: - Additive Phase 0 contract, 2026-12-10

enum InterpretDeviceClass: String, Codable, Sendable {
  case phone, tablet, desktop, kiosk, web, link, pack
}
enum InterpretAudioRoute: String, Codable, Sendable {
  case builtin, bluetooth, wired, usb, speakerphone
  case systemAudio = "system_audio"
}
/// Informational plus echo policy only; never an authorization input.
struct InterpretDeviceProfile: Codable, Sendable, Equatable {
  let deviceClass: InterpretDeviceClass
  let input: InterpretAudioRoute
  let output: InterpretAudioRoute
}
enum InterpretConversationMode: String, Codable, Sendable {
  case personal
  case faceToFace = "face_to_face"
  case twoHeadset = "two_headset"
  case kiosk, call
}
struct InterpretProfile: Codable, Sendable {
  var languages: [InterpretLanguage]
  var consentVersion: String?
  var consentAt: String?
  var onboardedAt: String?
  var deviceProfile: InterpretDeviceProfile?
  init(
    languages: [InterpretLanguage], consentVersion: String? = nil, consentAt: String? = nil,
    onboardedAt: String? = nil, deviceProfile: InterpretDeviceProfile? = nil
  ) {
    self.languages = languages
    self.consentVersion = consentVersion
    self.consentAt = consentAt
    self.onboardedAt = onboardedAt
    self.deviceProfile = deviceProfile
  }
  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: Keys.self)
    languages = try c.decodeIfPresent([InterpretLanguage].self, forKey: .languages) ?? []
    consentVersion = try c.decodeIfPresent(String.self, forKey: .consentVersion)
    consentAt = try c.decodeIfPresent(String.self, forKey: .consentAt)
    onboardedAt = try c.decodeIfPresent(String.self, forKey: .onboardedAt)
    deviceProfile = try c.decodeIfPresent(InterpretDeviceProfile.self, forKey: .deviceProfile)
  }
  /// Nullable fields are sent as explicit null, matching the contract's `string | null`.
  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Keys.self)
    try c.encode(languages, forKey: .languages)
    try c.encode(consentVersion, forKey: .consentVersion)
    try c.encode(consentAt, forKey: .consentAt)
    try c.encode(onboardedAt, forKey: .onboardedAt)
    try c.encode(deviceProfile, forKey: .deviceProfile)
  }
  private enum Keys: String, CodingKey {
    case languages, consentVersion, consentAt, onboardedAt, deviceProfile
  }
}

/// Secret appears only in the URL fragment `#g=<secret>`.
struct InterpretGuestInvite: Decodable, Sendable {
  let inviteId: String
  let url: String
  let expiresAt: String
}
struct InterpretGuestJoin: Encodable, Sendable {
  let inviteId: String
  let secret: String
  let clientNonce: String
  let consentVersion: String
  let language: InterpretLanguage
}
struct InterpretGuestJoined: Decodable, Sendable {
  let guestToken: String
  let sessionId: String
  let track: String
  let expiresAt: String
  let limits: Limits
  struct Limits: Decodable, Sendable {
    let maxTurns: Int
    let maxSeconds: Int
    let maxSpendMicrousd: Int
  }
}
/// Guest join failure codes carried in `InterpretFailure.code`.
enum InterpretGuestError: String, Sendable {
  case inviteExpired = "invite-expired"
  case inviteUsed = "invite-used"
  case guestsDisabled = "guests-disabled"
  case budgetExhausted = "budget-exhausted"
  case rateLimited = "rate-limited"
}
extension InterpretFailure {
  var guestError: InterpretGuestError? { InterpretGuestError(rawValue: code) }
}

enum InterpretSetupItem: String, CaseIterable, Sendable {
  case org, staff, languages, vocabulary, budget, desk, guests
}
struct InterpretSetupStatus: Decodable, Sendable {
  let items: [String: String]  // item -> "done" | "missing"
  func isDone(_ item: InterpretSetupItem) -> Bool { items[item.rawValue] == "done" }
  var complete: Bool { InterpretSetupItem.allCases.allSatisfy(isDone) }
}
struct InterpretStaffInviteRequest: Encodable, Sendable {
  let email: String
  let role: String  // "staff" | "admin"
}

/// Shape of docs/interpret-wizard-prompts.v1.json: promptId -> language -> entry.
struct InterpretWizardPrompt: Decodable, Sendable {
  let text: String
  let audio: String?
  let review: String  // "unreviewed" | "reviewed"
  let reviewer: String?
  var reviewed: Bool { review == "reviewed" }
}
typealias InterpretWizardPromptBank = [String: [String: InterpretWizardPrompt]]
