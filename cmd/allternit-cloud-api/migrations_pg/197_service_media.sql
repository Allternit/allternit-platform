-- Private by default. A submitted request keeps its draft uploads without copying bytes.
CREATE TABLE svc_media (
    id text PRIMARY KEY,
    artifact_id text NOT NULL REFERENCES svc_config(artifact_id) ON DELETE CASCADE,
    request_id text REFERENCES svc_requests(id) ON DELETE CASCADE,
    order_id text REFERENCES dl_orders(id) ON DELETE CASCADE,
    uploader_role text NOT NULL CHECK (uploader_role IN ('customer','rep','owner','dispatcher','driver')),
    actor text NOT NULL,
    kind text NOT NULL CHECK (kind IN
        ('item','route','room','ticket','gallery','video','agreement','completion','testimonial','logo')),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 160),
    mime text NOT NULL CHECK (mime IN
        ('image/jpeg','image/png','image/webp','video/mp4','video/quicktime','application/pdf')),
    size bigint NOT NULL CHECK (size BETWEEN 1 AND 67108864),
    item text CHECK (length(item) BETWEEN 1 AND 160),
    angle text CHECK (angle IN ('front','side','back','top','bottom')),
    batch text CHECK (length(batch) BETWEEN 1 AND 96),
    state text NOT NULL DEFAULT 'uploading' CHECK (state IN ('uploading','failed','ready')),
    received bigint NOT NULL DEFAULT 0 CHECK (received BETWEEN 0 AND size),
    data bytea,
    consent boolean NOT NULL DEFAULT false,
    approved boolean NOT NULL DEFAULT false,
    reviewed_by text,
    reviewed_at timestamptz,
    public boolean GENERATED ALWAYS AS (consent AND approved) STORED,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((state='ready') = (data IS NOT NULL)),
    CHECK (data IS NULL OR (received=size AND octet_length(data)=size)),
    CHECK (kind <> 'item' OR (item IS NOT NULL AND angle IS NOT NULL)),
    CHECK (uploader_role NOT IN ('customer','rep') OR
           (request_id IS NOT NULL AND kind IN ('item','route','room','ticket'))),
    CHECK (NOT approved OR (state='ready' AND consent AND reviewed_by IS NOT NULL
           AND reviewed_at IS NOT NULL AND uploader_role IN ('owner','dispatcher')
           AND kind IN ('gallery','video','testimonial','logo')
           AND request_id IS NULL AND order_id IS NULL AND mime <> 'application/pdf'))
);
-- Keep range reads cheap even for large clips. Compact temporary chunks at finish.
ALTER TABLE svc_media ALTER COLUMN data SET STORAGE EXTERNAL;
CREATE INDEX svc_media_request ON svc_media(request_id);
CREATE INDEX svc_media_order ON svc_media(order_id);
CREATE INDEX svc_media_library ON svc_media(artifact_id,created_at DESC);
CREATE TABLE svc_media_chunks (
    media_id text NOT NULL REFERENCES svc_media(id) ON DELETE CASCADE,
    pos bigint NOT NULL CHECK (pos >= 0),
    data bytea NOT NULL CHECK (octet_length(data) BETWEEN 1 AND 524288),
    PRIMARY KEY (media_id,pos)
);
