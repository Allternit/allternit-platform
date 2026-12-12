/** Additive Interpret agency/guest/review contract. v1 audio and media remain unchanged. */
import type { CreateSession, Language, Session, Turn } from './INTERPRET_CONTRACT_V1';
export type StaffRole = 'manager' | 'reviewer' | 'interpreter';
export type ReviewState = 'queued' | 'assigned' | 'human' | 'completed' | 'cancelled';
export interface VocabularyTerm { sourceLanguage: Language; targetLanguage: Language; source: string; target: string }
export interface AgencyPolicy {
  displayName: string; enabled: boolean; allowGuests: boolean; guestMaxSpendMicrousd?: number; languages?: Language[]; /* additive; allowGuests default false */ directoryListed: boolean;
  retentionDays: number; monthlyCapMicrousd: number; terminology: VocabularyTerm[];
}
export interface Agency {
  orgId: string; revision: number; policy: AgencyPolicy; canManage: boolean;
  role: StaffRole | null;
}
export interface AgencyStaff { userId: string; role: StaffRole; active: boolean; displayName: string; online: boolean; languagePairs: string[] }
export interface ReviewRequest {
  id: string; sessionId: string; orgId: string; state: ReviewState; revision: number;
  requesterId: string; assignedUserId: string | null; shareSources: boolean;
  reason: string; createdAt: string; expiresAt: string;
}
export interface Correction {
  id: string; turnId: string; language: Language; text: string; note: string;
  reviewerId: string; createdAt: string;
}
export interface ReviewRecord { request: ReviewRequest; session: Session; turns: Turn[]; corrections: Correction[]; contexts: unknown[] }
export interface HumanRoom {
  requestId: string; url: string; token: string; expiresAt: string; identity: string;
}
export interface GuestInvitation { inviteId: string; secret: string; expiresAt: string; url: string }
export interface GuestAdmission { sessionId: string; participantId: string; track: 'b'; token: string; expiresAt: string }
export type SetupItem = 'org' | 'staff' | 'languages' | 'vocabulary' | 'budget' | 'desk' | 'guests';
/** GET /orgs/:org/interpret/setup-status */
export interface SetupStatus { items: Record<SetupItem, 'done' | 'missing'> }
/** POST /orgs/:org/interpret/staff-invites (admin) */
export interface StaffInviteRequest { email: string; role: 'staff' | 'admin' }
export interface AgencySessionRequest { session: CreateSession; consentToAgencyReview: boolean }
/** All /orgs/:org/interpret endpoints require a verified active org session.
 * GET/PUT settings (admin), GET/PUT staff/:user (admin/manager), POST presence,
 * POST sessions (staff), GET reviews, GET reviews/:id, POST assignment,
 * POST corrections, POST complete. Each mutation takes Idempotency-Key;
 * configuration and assignment changes take If-Match. Presence, completion and
 * room connection are state-based operations; completion is repeatable and room
 * credentials are freshly minted, never cached in idempotency/event records. No caller can choose billing owner.
 * Personal /sessions/:sid/reviews requests consented review in a configured agency.
 * /sessions/:sid/human-room returns short-lived credentials only after assignment
 * and explicit audio consent. No room token appears in events or records.
 * Guest endpoints (contract 2026-12-10; guest types in INTERPRET_CONTRACT_V1.ts):
 * DELETE /interpret/sessions/:sid/guests/:gid revokes a guest. Controller-only, no transcript read for sponsor/agency unless shared.
 * Earlier note: POST /sessions/:sid/guest-invites requires controller and agency guest policy.
 * Public POST /interpret/guest/join exchanges one-use invite+client nonce+consent.
 * Guest bearer permits only the bound B track/session, with 30min/20turn ceiling.
 */
