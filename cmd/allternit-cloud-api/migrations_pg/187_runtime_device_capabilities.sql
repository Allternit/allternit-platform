-- 187_runtime_device_capabilities.sql
-- Native Mac host (CONTRACT-device-mac-2026-12-11, step 10): the capability
-- states Desktop reports for a Mac (`mac:<uuid>`) or Windows (`win:<uuid>`)
-- device, plus a "turn off" requested from another surface that Desktop
-- picks up on its next report. Additive only; never touches registered_phones
-- (a Mac row must not show up in the phone list).
CREATE TABLE IF NOT EXISTS public.device_capabilities (
    account_id text NOT NULL,
    serial text NOT NULL,
    platform text NOT NULL,
    name text,
    runtime_id text,
    device_capabilities jsonb NOT NULL DEFAULT '{}'::jsonb,
    pending_narrowing jsonb NOT NULL DEFAULT '[]'::jsonb,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, serial)
);
