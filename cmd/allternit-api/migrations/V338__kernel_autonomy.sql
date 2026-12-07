-- AllternitOS: the stored kernel autonomy level per account (CONTRACT.md 4.2, 4.4; D2-15d).
-- One row per (owner_user_id, tenant), the same scope as the receipt chain. No row = ask_first.
-- Every row points at the consent receipt written in the same transaction (no receipt, no row).
-- Human-only classes (money, client_message, deploy, secret_new_host, irreversible) ignore this
-- level entirely. Separate from V233 autonomy_policies (per bot x channel x person send levels).
-- Additive only.
CREATE TABLE IF NOT EXISTS kernel_autonomy (
    owner_user_id      TEXT NOT NULL,
    tenant             TEXT NOT NULL,
    level              TEXT NOT NULL CHECK (level IN ('ask_first', 'ask_risky', 'full')),
    consent_receipt_id TEXT NOT NULL,
    presence_proof     INTEGER NOT NULL DEFAULT 0,
    set_at             TEXT NOT NULL,
    PRIMARY KEY (owner_user_id, tenant)
);
