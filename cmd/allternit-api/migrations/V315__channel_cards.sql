-- V315: channel cards (OpenUI channels step 6, src/channel_cards.rs).
-- Contract: handoffs/openui-channels-2026-12-01/CONTRACT.md §9.
--
-- One row per answer card posted to a channel (Slack, Teams, Discord, Telegram,
-- WhatsApp) as a native card instead of plain text. A button press carries
-- `ca:<cardId8>:<token>` (§5); the press handler finds the row by
-- (binding_id, conversation_id, message_id), checks that card_id starts with
-- cardId8, and re-renders from `envelope` + `state`.
--
-- card_id          uuid v4, simple form (32 lowercase hex chars)
-- binding_id       channel_conversation_bindings.id
-- provider         slack | teams | discord | telegram | whatsapp
-- conversation_id  the binding's external conversation key (e.g. slack:<channel>:<root ts>)
-- message_id       the platform message id; NULL until the platform returns it
-- envelope         answer envelope v1 (JSON)
-- state            the card's $state (JSON), incl. $ca_pending / $ca_stage / $ca_note
-- lang_source      the OpenUI Lang source the compiler produced
--
-- Additive only: a new table, nothing existing changes.
CREATE TABLE IF NOT EXISTS channel_cards (
    card_id         TEXT PRIMARY KEY,
    binding_id      TEXT NOT NULL,
    provider        TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    message_id      TEXT,
    envelope        TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT '{}',
    lang_source     TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_channel_cards_message
    ON channel_cards (binding_id, conversation_id, message_id);
