-- Physical cargo measurements complement (never reinterpret) dispatch size units.
ALTER TABLE dl_trucks ADD COLUMN IF NOT EXISTS rig_profile JSONB NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(rig_profile) = 'object');
ALTER TABLE dl_items ADD COLUMN IF NOT EXISTS length_in NUMERIC(8,2) CHECK (length_in > 0);
ALTER TABLE dl_items ADD COLUMN IF NOT EXISTS width_in NUMERIC(8,2) CHECK (width_in > 0);
ALTER TABLE dl_items ADD COLUMN IF NOT EXISTS height_in NUMERIC(8,2) CHECK (height_in > 0);
ALTER TABLE dl_items ADD COLUMN IF NOT EXISTS weight_lb NUMERIC(9,2) CHECK (weight_lb > 0);
ALTER TABLE dl_items ADD COLUMN IF NOT EXISTS cargo_zone TEXT CHECK (cargo_zone IN ('pickup_bed','trailer'));
