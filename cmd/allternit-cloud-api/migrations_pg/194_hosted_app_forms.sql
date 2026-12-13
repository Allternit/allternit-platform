-- A public write-only surface separate from the app's private read permissions.
CREATE TABLE IF NOT EXISTS hosted_forms (
 artifact_id text PRIMARY KEY REFERENCES artifacts(id) ON DELETE CASCADE,
 handle text NOT NULL UNIQUE CHECK (handle ~ '^[a-z0-9-]{3,63}$'),
 enabled boolean NOT NULL DEFAULT false,
 spec jsonb NOT NULL,
 revision bigint NOT NULL DEFAULT 1,
 -- Provisioned bindings only. The form editor and public requests cannot set these.
 managed boolean NOT NULL DEFAULT false,
 destination jsonb,
 logo_png bytea CHECK (octet_length(logo_png)<=262144),
 cover_jpeg bytea CHECK (octet_length(cover_jpeg)<=524288)
);
CREATE TABLE IF NOT EXISTS hosted_form_receipts (
 artifact_id text NOT NULL REFERENCES hosted_forms(artifact_id) ON DELETE CASCADE,
 request_id uuid NOT NULL,
 receipt text NOT NULL UNIQUE,
 fingerprint text NOT NULL,
 form_key text NOT NULL,
 answers jsonb,
 created_at timestamptz NOT NULL DEFAULT now(),
 PRIMARY KEY (artifact_id, request_id)
);
CREATE INDEX IF NOT EXISTS hosted_form_inbox ON hosted_form_receipts(artifact_id,created_at DESC);
