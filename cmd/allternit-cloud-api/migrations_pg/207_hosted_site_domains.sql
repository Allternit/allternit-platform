-- Pending proofs must not reserve a name. One verified tenant per exact hostname.
CREATE TABLE hosted_site_domains (
    id uuid PRIMARY KEY,
    artifact_id text NOT NULL REFERENCES hosted_sites(artifact_id) ON DELETE CASCADE,
    hostname text NOT NULL CHECK (hostname = lower(hostname) AND length(hostname) BETWEEN 4 AND 230),
    proof uuid NOT NULL,
    phase text NOT NULL DEFAULT 'dns' CHECK (phase IN ('dns','conflict','certificate','active','paused','error')),
    claimed boolean NOT NULL DEFAULT false,
    provider_id text,
    valid_until timestamptz,
    checked_at timestamptz,
    UNIQUE (artifact_id,hostname),
    CHECK (phase <> 'active' OR (claimed AND provider_id IS NOT NULL AND valid_until IS NOT NULL))
);
CREATE UNIQUE INDEX hosted_site_domain_claim ON hosted_site_domains(hostname) WHERE claimed;
-- Disconnect takes effect in the same transaction, including account erasure.
-- Retain only opaque provider IDs for retryable certificate cleanup.
CREATE TABLE hosted_domain_cleanup (provider_id text PRIMARY KEY);
CREATE FUNCTION hosted_domain_retire() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.provider_id IS NOT NULL THEN
        INSERT INTO hosted_domain_cleanup VALUES(OLD.provider_id) ON CONFLICT DO NOTHING;
    END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER hosted_domain_removed AFTER DELETE ON hosted_site_domains
FOR EACH ROW EXECUTE FUNCTION hosted_domain_retire();

-- A new artifact owner must verify domains again.
CREATE FUNCTION hosted_domain_transfer() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM hosted_site_domains WHERE artifact_id=OLD.id;
    RETURN NEW;
END $$;
CREATE TRIGGER hosted_domain_owner_changed AFTER UPDATE OF owner_id ON artifacts
FOR EACH ROW WHEN (OLD.owner_id IS DISTINCT FROM NEW.owner_id)
EXECUTE FUNCTION hosted_domain_transfer();

-- One rolling UTC day per site. No visitor, IP, path, token or referrer.
CREATE TABLE hosted_site_reads (
    artifact_id text PRIMARY KEY REFERENCES hosted_sites(artifact_id) ON DELETE CASCADE,
    day date NOT NULL,
    reads bigint NOT NULL
);
