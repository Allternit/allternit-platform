-- Interpret Phase 0 (2026-12-10): profile, guest limits and conversation mode.
-- Additive and idempotent: production applies this by hand, so every statement
-- can run again. One column per ALTER line so account_erase's migration parser
-- sees each column. Agency guest settings (allowGuests, guestMaxSpendMicrousd)
-- live in interpret_agencies.policy jsonb, so no agency column is added here.

-- GET|PUT /api/v1/interpret/profile. Erased with the account (account_erase ERASE).
CREATE TABLE IF NOT EXISTS interpret_profiles (
 user_id text PRIMARY KEY,
 languages jsonb NOT NULL DEFAULT '[]',
 consent_version text,
 consent_at timestamptz,
 onboarded_at timestamptz,
 device_profile jsonb,
 updated_at timestamptz NOT NULL DEFAULT now()
);

-- Guest invites: funding agency, who made it, per-guest limits, consent text shown.
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS agency_id text REFERENCES interpret_agencies(org_id) ON DELETE SET NULL;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS created_by text;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS max_turns integer NOT NULL DEFAULT 20;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS max_seconds integer NOT NULL DEFAULT 1800;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS max_spend_microusd bigint;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS consent_version text;
ALTER TABLE interpret_guest_invites ADD COLUMN IF NOT EXISTS used_at timestamptz;

-- Guests: usage against the invite limits, consent and spoken language.
ALTER TABLE interpret_guests ADD COLUMN IF NOT EXISTS turns_used integer NOT NULL DEFAULT 0;
ALTER TABLE interpret_guests ADD COLUMN IF NOT EXISTS spend_microusd bigint NOT NULL DEFAULT 0;
ALTER TABLE interpret_guests ADD COLUMN IF NOT EXISTS consent_version text;
ALTER TABLE interpret_guests ADD COLUMN IF NOT EXISTS consent_at timestamptz;
ALTER TABLE interpret_guests ADD COLUMN IF NOT EXISTS language text;

-- Sessions: ConversationMode (default personal) and the informational DeviceProfile.
ALTER TABLE interpret_sessions ADD COLUMN IF NOT EXISTS conversation_mode text NOT NULL DEFAULT 'personal' CHECK (conversation_mode IN ('personal','face_to_face','two_headset','kiosk','call'));
ALTER TABLE interpret_sessions ADD COLUMN IF NOT EXISTS device_profile jsonb;

-- Lookups: invites and guests by session, live guests by session, invites by agency
-- (budget headroom and the ON DELETE SET NULL above), invites by creator (erase).
CREATE INDEX IF NOT EXISTS interpret_guest_invites_session ON interpret_guest_invites(session_id, expires_at);
CREATE INDEX IF NOT EXISTS interpret_guest_invites_agency ON interpret_guest_invites(agency_id) WHERE agency_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS interpret_guest_invites_creator ON interpret_guest_invites(created_by) WHERE created_by IS NOT NULL;
CREATE INDEX IF NOT EXISTS interpret_guests_session ON interpret_guests(session_id, created_at);
CREATE INDEX IF NOT EXISTS interpret_guests_live ON interpret_guests(session_id, expires_at) WHERE revoked_at IS NULL;
