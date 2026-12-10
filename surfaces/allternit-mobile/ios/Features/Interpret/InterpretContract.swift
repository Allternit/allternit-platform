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
  var ready: Bool { state == "ready" }
}
struct InterpretUsage: Decodable, Sendable {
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
}
struct InterpretTrack: Codable, Sendable {
  let track: String
  let sourceLanguage: InterpretLanguage
  let targetLanguage: InterpretLanguage
  var participantId: String?
  var epoch: Int?
}
struct InterpretSession: Decodable, Sendable, Identifiable {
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
  struct Assistance: Decodable, Sendable { let state: String; let requestId: String? }
}
struct InterpretCreateSession: Encodable {
  var mode: String = "single"
  let preferredLanguage: InterpretLanguage
  let tracks: [InterpretTrack]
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
