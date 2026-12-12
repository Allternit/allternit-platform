/** Interpret wire v1. Additive design contract; no runtime registration.
 * Bounds, authorization and invariants: INTERPRET_CONTRACT_V1.md.
 * Rust uses serde camelCase; Swift/Kotlin mirror these tagged JSON unions.
 */
export type Language = 'so' | 'en' | 'am' | 'om' | 'ar' | 'es';
export type Id = string; // UUID, except opaque cursors/tickets
export type Track = 'a' | 'b';
export type Operation = 'assist' | 'read' | 'translate' | 'explain' | 'follow_up';
export type Code =
  | 'guest-turns-exhausted' | 'unauthorized' | 'forbidden' | 'not-found' | 'invalid-request'
  | 'language-unsupported' | 'provider-unconfigured' | 'capability-unverified'
  | 'provider-unavailable' | 'provider-rate-limited' | 'provider-protocol-error'
  | 'credits_required' | 'credits_exhausted' | 'usage-cap-reached'
  | 'policy-unconfigured' | 'storage-unavailable' | 'media-invalid'
  | 'media-too-large' | 'media-not-ready' | 'context-expired'
  | 'revision-conflict' | 'idempotency-conflict' | 'operation-in-progress'
  | 'outcome-unknown' | 'ticket-expired' | 'ticket-used' | 'track-in-use'
  | 'audio-sequence-gap' | 'replay-expired' | 'device-capability-required';
export interface Failure {
  code: Code; message: string; requestId: Id; retryable: boolean;
  retryAfterMs?: number; operationId?: Id; billingUrl?: string;
}
export interface Capability {
  state: 'ready' | 'unconfigured' | 'unverified' | 'unsupported' | 'degraded';
  reason?: Code; provider?: 'openrouter' | 'azure' | 'addis';
  validationId?: string; // operator-recorded evidence; never inferred from key presence
}
export interface Capabilities {
  version: 1; revision: string;
  languages: Record<Language, Record<'text' | 'vision' | 'stt' | 'tts' | 'liveStt', Capability>>;
  twoPerson: Capability; humanHandoff: Capability;
  usage: Usage; limits: { [K in keyof typeof LIMITS]: number };
}
export interface Usage {
  grantLabel?: string;
  allowed: boolean; reason?: Code; policyVersion: string;
  periodEndsAt: string; remainingInputMs: number; remainingOutputMs: number;
  remainingTurns: number; remainingSpendMicrousd: number;
}
export interface CreateSession {
  mode: 'single' | 'two_person'; preferredLanguage: Language;
  tracks: Array<{ track: Track; sourceLanguage: Language; targetLanguage: Language }>;
}
export interface Session {
  demoUnreviewed?: boolean;
  id: Id; revision: number; mode: 'single' | 'two_person';
  preferredLanguage: Language; state: 'open' | 'closed';
  tracks: Array<{ track: Track; sourceLanguage: Language; targetLanguage: Language;
    participantId: Id | null; epoch: number }>;
  agencyId?: string; assistance?: {state:'ai'|'requested'|'human'|'ending';requestId?:Id};
  contextIds: Id[]; createdAt: string; expiresAt: string; lastSeq: number;
}
export interface Frame { fileId: Id; atMs: number }
export type AddContext =
  | { kind: 'document' | 'text'; fileId: Id }
  | { kind: 'image'; fileId: Id }
  | { kind: 'video'; fileId: Id; durationMs: number; frames: Frame[];
      audio: { state: 'present'; fileId: Id; startMs: number; durationMs: number;
        language: Language } | { state: 'absent' | 'unavailable' } };
export interface Context {
  id: Id; source: AddContext; state: 'ready' | 'processing' | 'failed';
  expiresAt: string; coverage: 'image' | 'pages' | 'text' | 'sampled_frames' | 'frames_and_audio';
  error?: Failure;
}
export type TurnInput =
  | { kind: 'text'; text: string }
  | { kind: 'audio'; fileId: Id; language: Language; durationMs: number }
  | { kind: 'live'; utteranceId: Id }; // server-finalized transcript on caller's track
export interface CreateTurn {
  operation: Operation; track: Track; targetLanguage: Language;
  contextIds: Id[]; input?: TurnInput; parentTurnId?: Id;
  speech: 'required' | 'if_available' | 'off';
}
export interface Evidence {
  contextId: Id; pageNumber?: number; frameAtMs?: number; startMs?: number; endMs?: number;
  quote?: string; uncertain: boolean;
}
export interface TurnResult {
  sourceText: string; text: string; language: Language; evidence: Evidence[];
  resolvedOperation?: 'read' | 'translate' | 'explain' | 'follow_up';
  uncertainty: 'none_reported' | 'uncertain' | 'needs_better_source';
  speech: { state: 'pending' | 'ready' | 'unavailable' | 'interrupted';
    fileId?: Id; mime?: 'audio/mpeg' | 'audio/wav'; durationMs?: number; reason?: Code };
}
export interface HumanCorrection {id:Id;turnId:Id;language:Language;text:string;note:string;reviewerId:string;createdAt:string}
export interface Turn {
  corrections?: HumanCorrection[];
  id: Id; sessionId: Id; track: Track; epoch: number;
  status: 'queued' | 'running' | 'completed' | 'failed' | 'interrupted' | 'outcome_unknown';
  result?: TurnResult; error?: Failure;
  settlement: 'reserved' | 'pending' | 'settled' | 'released';
}
export interface ConnectionRequest { track: Track; afterSeq: number; takeOver: boolean }
export interface Connection {
  connectionId: Id; wsUrl: string; ticket: string; expiresAt: string; epoch: number;
}
export type ClientEvent =
  | { type: 'authenticate'; ticket: string }
  | { type: 'audio.start'; utteranceId: Id; epoch: number }
  | { type: 'audio.append'; utteranceId: Id; epoch: number; chunkSeq: number;
      captureAtMs: number; pcm16: string }
  | { type: 'audio.finish'; utteranceId: Id; epoch: number; lastChunkSeq: number }
  | { type: 'interrupt'; turnId: Id; epoch: number }
  | { type: 'ping' };
export type EventBody =
  | { type: 'session.updated'; session: Session }
  | { type: 'context.updated'; context: Context }
  | { type: 'transcript.partial'; utteranceId: Id; text: string }
  | { type: 'transcript.final'; utteranceId: Id; text: string; language: Language;
      timing: 'segment' | 'word' | 'unavailable'; startMs: number; endMs: number }
  | { type: 'audio.ack'; utteranceId: Id; chunkSeq: number }
  | { type: 'turn.updated'; turn: Turn }
  | { type: 'speech.chunk'; turnId: Id; chunkSeq: number; mime: 'audio/mpeg' | 'audio/wav';
      audio: string; sampleRateHz?: number }
  | { type: 'usage.updated'; usage: Usage }
  | { type: 'error'; error: Failure }
  | { type: 'pong' };
export interface Event {
  version: 1; sessionId: Id; seq: number; at: string;
  track?: Track; epoch?: number; durable: boolean; body: EventBody;
}
export interface Invitation { inviteId: Id; secret: string; expiresAt: string; track: 'b' }
export interface Join { inviteId: Id; secret: string }
export interface Page<T> { items: T[]; nextCursor: string | null }
export const LIMITS = {
  jsonBytes: 65536, textChars: 8000, resultChars: 16000,
  contextsPerSession: 20, contextsPerTurn: 4, framesPerVideo: 24,
  documentBytes: 20971520, documentPages: 4,
  imageBytes: 10485760, imageLongEdgePx: 2048,
  videoBytes: 104857600, videoDurationMs: 120000,
  audioBytes: 4194304, utteranceMs: 30000,
  pcmRateHz: 16000, pcmChannels: 1, pcmBits: 16,
  audioChunkMs: 100, maxAudioChunkMs: 200,
  pendingTurnsPerTrack: 2, activeSessionsPerOwner: 2,
  ticketTtlSeconds: 60, inviteTtlSeconds: 300,
  sessionRetentionDays: 30, rawAudioRetentionHours: 24,
  pageSize: 50, maxEventsPage: 200, maxSpeechChunkBytes: 65536,
} as const;
