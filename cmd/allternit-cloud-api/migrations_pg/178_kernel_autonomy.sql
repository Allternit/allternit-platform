-- 178_kernel_autonomy.sql
--
-- AllternitOS: the stored kernel autonomy level per account for the cloud
-- kernel (CONTRACT.md 4.2, 4.4; Shell IA step D2-15d-cloud). The same contract
-- as allternit-api's V338 kernel_autonomy on the Desktop runtime: one row per
-- (owner_user_id, tenant), the scope of the cloud receipt chain (tenant is
-- always 'default' on cloud-api today). No row = ask_first.
--
-- Every row points at the consent receipt (kernel_receipts, migration 171)
-- written in the same transaction: no receipt, no row. The five human-only
-- classes (money, client_message, deploy, secret_new_host, irreversible)
-- ignore this level entirely; src/kernel.rs reads it per check and a read
-- error is ask_first.
--
-- The Desktop runtime keeps its own level in its own store; this row governs
-- only the tools cloud-api runs itself (chats with no computer, MCP edge,
-- meetings).
--
-- Additive and idempotent. Applied before the binary swap by
-- deploy-contabo.sh through the ops_applied_migrations ledger; never edit
-- after it ships.

CREATE TABLE IF NOT EXISTS kernel_autonomy (
    owner_user_id      TEXT NOT NULL,
    tenant             TEXT NOT NULL DEFAULT 'default',
    level              TEXT NOT NULL CHECK (level IN ('ask_first', 'ask_risky', 'full')),
    consent_receipt_id TEXT NOT NULL REFERENCES kernel_receipts (receipt_id),
    -- Whether an x-allternit-presence-proof header came with the PUT (recorded, not required).
    presence_proof     BOOLEAN NOT NULL DEFAULT FALSE,
    set_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (owner_user_id, tenant)
);
