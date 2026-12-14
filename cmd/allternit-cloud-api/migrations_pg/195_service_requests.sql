-- Disabled until the app owner provisions a destination and a reviewed configuration.
CREATE TABLE IF NOT EXISTS svc_config (
 artifact_id text PRIMARY KEY REFERENCES hosted_forms(artifact_id) ON DELETE CASCADE,
 workspace_id text UNIQUE NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
 enabled boolean NOT NULL DEFAULT false,
 config jsonb NOT NULL DEFAULT '{}',
 catalog bytea CHECK(octet_length(catalog)<=524288),
 removal bytea CHECK(octet_length(removal)<=524288)
);
CREATE TABLE IF NOT EXISTS svc_requests (
 id text PRIMARY KEY, artifact_id text NOT NULL REFERENCES svc_config ON DELETE CASCADE,
 form_key text NOT NULL CHECK(form_key IN ('customer','rep')),
 order_id text UNIQUE REFERENCES dl_orders(id) ON DELETE CASCADE,
 customer_hash text UNIQUE NOT NULL, rep_hash text UNIQUE,
 secrets text NOT NULL, access_secret text, receipt text UNIQUE NOT NULL,
 revision bigint NOT NULL DEFAULT 1, answers jsonb NOT NULL DEFAULT '{}',
 details jsonb NOT NULL DEFAULT '{}', estimate jsonb NOT NULL DEFAULT '{}', slot jsonb NOT NULL DEFAULT '{}',
 created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
 expires_at timestamptz NOT NULL DEFAULT now()+interval '24 hours'
);
CREATE INDEX IF NOT EXISTS svc_requests_expiry ON svc_requests(expires_at);
CREATE TABLE IF NOT EXISTS svc_events (
 id bigserial PRIMARY KEY, request_id text NOT NULL REFERENCES svc_requests ON DELETE CASCADE,
 kind text NOT NULL, actor text NOT NULL, payload jsonb NOT NULL DEFAULT '{}', at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS svc_events_request ON svc_events(request_id,at);
ALTER TABLE svc_requests ADD COLUMN IF NOT EXISTS pending jsonb;
ALTER TABLE svc_requests ADD COLUMN IF NOT EXISTS order_revision integer;
CREATE TABLE IF NOT EXISTS svc_signatures (
 request_id text NOT NULL REFERENCES svc_requests ON DELETE CASCADE,
 revision bigint NOT NULL, document jsonb NOT NULL, estimate jsonb NOT NULL,
 signer text NOT NULL, method text NOT NULL CHECK(method IN ('typed','drawn')),
 signature_png bytea, signed_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY(request_id,revision)
);
CREATE OR REPLACE FUNCTION svc_forget_order() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 DELETE FROM svc_requests WHERE order_id=NEW.id;
 RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS svc_order_erased ON dl_orders;
CREATE TRIGGER svc_order_erased AFTER UPDATE OF anonymized_at ON dl_orders
 FOR EACH ROW WHEN (NEW.anonymized_at IS NOT NULL) EXECUTE FUNCTION svc_forget_order();
-- Provider credentials are referenced by deployment secret name only.
CREATE TABLE IF NOT EXISTS svc_google_locations(
 artifact_id text PRIMARY KEY REFERENCES artifacts(id) ON DELETE CASCADE,
 owner_id text NOT NULL,account_id text NOT NULL CHECK(account_id ~ '^[0-9]{1,32}$'),
 location_id text NOT NULL CHECK(location_id ~ '^[0-9]{1,32}$'),
 grant_id uuid NOT NULL UNIQUE
);
ALTER TABLE svc_requests ADD COLUMN IF NOT EXISTS rep_verified boolean NOT NULL DEFAULT false;
