-- Crew history is distinct from the short-lived transport queue. No raw addresses,
-- phone numbers, tracking URLs or payment links in the history index.
CREATE TABLE IF NOT EXISTS dl_wording (
 id text PRIMARY KEY, workspace_id text NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
 title text NOT NULL CHECK (length(title) BETWEEN 1 AND 80),
 body text NOT NULL CHECK (length(body) BETWEEN 1 AND 480),
 updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS dl_crew_records (
 id text PRIMARY KEY,
 order_id text NOT NULL REFERENCES dl_orders(id) ON DELETE CASCADE,
 kind text NOT NULL CHECK (kind IN ('out','reply','packing','removal','item')),
 label text NOT NULL DEFAULT '', sealed text,
 at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS dl_crew_records_by_order ON dl_crew_records(order_id,at DESC);
-- Erase private content, leaving only non-content event metadata in the same transaction as order anonymization.
CREATE OR REPLACE FUNCTION dl_purge_crew_records() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 UPDATE dl_crew_records SET label='',sealed=NULL WHERE order_id=NEW.id;
 RETURN NEW;
END;
$$;
DO $$ BEGIN
 IF NOT EXISTS (SELECT FROM pg_trigger WHERE tgname='dl_order_purge_records' AND tgrelid='dl_orders'::regclass) THEN
 CREATE TRIGGER dl_order_purge_records AFTER UPDATE OF anonymized_at ON dl_orders
 FOR EACH ROW WHEN (NEW.anonymized_at IS NOT NULL) EXECUTE FUNCTION dl_purge_crew_records();
 END IF;
END $$;

ALTER TABLE dl_reps ADD COLUMN IF NOT EXISTS email text;
ALTER TABLE dl_reps ADD COLUMN IF NOT EXISTS branch_role text;
ALTER TABLE dl_reps ADD COLUMN IF NOT EXISTS contact_notes text;
ALTER TABLE dl_sender_phones ADD COLUMN IF NOT EXISTS line_number text;
CREATE TABLE IF NOT EXISTS dl_places (
 id text PRIMARY KEY, workspace_id text NOT NULL REFERENCES dl_workspaces(id) ON DELETE CASCADE,
 kind text NOT NULL CHECK (kind IN ('warehouse','dump')), name text NOT NULL,
 address text NOT NULL, lat double precision, lng double precision,
 UNIQUE(workspace_id,kind,name)
);
