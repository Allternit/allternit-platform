-- AllternitOS: profile scope and trusted hosts (CONTRACT.md 4.2a; D2-15d-scope D1, D4, D5, D7).
--
-- kernel_trusted_hosts: hosts a person trusted from an approved network request, per
-- (owner_user_id, tenant), the same scope as the receipt chain. At Balanced and Hands-off an https
-- http.get / http.post to one of these hosts stops asking. Exact host match, no wildcards; at most
-- MAX_TRUSTED_HOSTS (200) rows per scope, enforced in code. Every row points at the consent receipt
-- written in the same transaction (no receipt, no row). presence_proof is 'verified' or 'absent'
-- (an invalid presence proof is refused before anything is written).
--
-- kernel_run_scopes: the scope root a run's native file.write may change without asking, resolved
-- on the server on the first write check and frozen with INSERT OR IGNORE. run_key is the
-- session_id, else the run_id. source 'project' = the gizzi session's project directory;
-- 'run_folder' = the per-run folder under the data dir.
--
-- Additive only.
CREATE TABLE IF NOT EXISTS kernel_trusted_hosts (
    owner_user_id      TEXT NOT NULL,
    tenant             TEXT NOT NULL,
    host               TEXT NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
    from_request_id    TEXT NOT NULL,
    consent_receipt_id TEXT NOT NULL,
    presence_proof     TEXT NOT NULL DEFAULT 'absent' CHECK (presence_proof IN ('verified', 'absent')),
    added_at           TEXT NOT NULL,
    PRIMARY KEY (owner_user_id, tenant, host)
);

CREATE TABLE IF NOT EXISTS kernel_run_scopes (
    owner_user_id TEXT NOT NULL,
    tenant        TEXT NOT NULL,
    run_key       TEXT NOT NULL,
    root          TEXT NOT NULL,
    source        TEXT NOT NULL CHECK (source IN ('project', 'run_folder')),
    project_id    TEXT,
    created_at    TEXT NOT NULL,
    PRIMARY KEY (owner_user_id, tenant, run_key)
);
