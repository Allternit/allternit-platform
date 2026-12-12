-- Delivery crew: the workspace brand logo is stored in dl_photos as kind 'logo'
-- and served publicly at /api/v2/public/delivery/brand/<workspace>/logo/<photo>.
-- Additive: only widens the kind CHECK. Retention skips 'logo' rows (mod.rs).
ALTER TABLE dl_photos DROP CONSTRAINT IF EXISTS dl_photos_kind_check;
ALTER TABLE dl_photos ADD CONSTRAINT dl_photos_kind_check
    CHECK (kind IN ('intake', 'proof', 'signature', 'logo'));
