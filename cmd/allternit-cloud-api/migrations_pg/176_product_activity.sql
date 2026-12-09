-- 176_product_activity.sql
--
-- Product activity (admin split, Wave 0.1; contract:
-- handoffs/admin-console-split-2026-12-04/CONTRACT.md in the workspace).
--
-- * product_activity: one row per allow-listed client event (POST
--   /api/v1/activity). Names, fixed prop keys and short values only; never
--   message text, file names, contacts or URLs (the server drops anything
--   outside the allow-list in services/product_activity.rs).
-- * user_activity_rollup: one row per user. last_active_at / last_surface are
--   kept current on ingest; counts_7d ({"<event>": <count>, ...} over the
--   last 7 days) and segments are written by the nightly segment job.
-- * user_usage_prefs: the "Share usage" and "Tips by email" switches (no row
--   means both on) and the opt-in monthly newsletter (off until the person
--   confirms on the POST /api/v1/email/newsletter page).
-- * surveys / survey_responses / newsletter_issues: storage for the thank-you
--   survey and the monthly newsletter (contract §10). One response per person
--   per survey; a second answer updates it.
-- * customer_emails.kind gains the gift email kinds, weekly_recap,
--   thanks_survey and newsletter.
--
-- Additive only, idempotent (safe to apply twice). No DO blocks (the test
-- harness splits on ';').

CREATE TABLE IF NOT EXISTS public.product_activity (
    id           bigserial PRIMARY KEY,
    user_id      text NOT NULL,
    event        text NOT NULL,
    surface      text NOT NULL,
    app_version  text,
    props        jsonb NOT NULL DEFAULT '{}'::jsonb,
    occurred_at  timestamptz NOT NULL,
    received_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_product_activity_user_occurred
    ON public.product_activity (user_id, occurred_at);
CREATE INDEX IF NOT EXISTS idx_product_activity_event_occurred
    ON public.product_activity (event, occurred_at);

CREATE TABLE IF NOT EXISTS public.user_activity_rollup (
    user_id         text PRIMARY KEY,
    last_active_at  timestamptz,
    last_surface    text,
    counts_7d       jsonb NOT NULL DEFAULT '{}'::jsonb,
    segments        text[] NOT NULL DEFAULT '{}',
    updated_at      timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS public.user_usage_prefs (
    user_id      text PRIMARY KEY,
    share_usage  boolean NOT NULL DEFAULT true,
    tips_email   boolean NOT NULL DEFAULT true,
    newsletter   boolean NOT NULL DEFAULT false,
    newsletter_opted_in_at timestamptz,
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS public.surveys (
    id          text PRIMARY KEY,
    title       text NOT NULL,
    questions   jsonb NOT NULL DEFAULT '[]'::jsonb,
    status      text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'open', 'closed')),
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS public.survey_responses (
    id          bigserial PRIMARY KEY,
    survey_id   text NOT NULL REFERENCES public.surveys(id),
    user_id     text NOT NULL,
    answers     jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (survey_id, user_id)
);

CREATE TABLE IF NOT EXISTS public.newsletter_issues (
    id          bigserial PRIMARY KEY,
    ref         text NOT NULL UNIQUE,
    subject     text NOT NULL,
    body_md     text NOT NULL DEFAULT '',
    status      text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'approved', 'sent')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    sent_at     timestamptz
);

ALTER TABLE public.customer_emails DROP CONSTRAINT IF EXISTS customer_emails_kind_check;
ALTER TABLE public.customer_emails ADD CONSTRAINT customer_emails_kind_check
    CHECK (kind IN ('welcome', 'plan_started', 'computer_ready', 'auto_topup_failed', 'meeting_recap',
                    'credit_low_24h', 'credit_low_2h', 'credit_stopped', 'credit_delete_warning',
                    'plan_hours_stopped',
                    'gift_first_bot', 'gift_code_reviewer', 'gift_connect_inbox', 'gift_idle_computer',
                    'weekly_recap', 'thanks_survey', 'newsletter'));
