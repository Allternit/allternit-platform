//! Resumable service media. The parent resolves the handle, session and crew
//! assignment. Never infer authority from a batch label, order number or media ID.
use super::{Result, Scope};
use crate::{artifacts::error::ArtifactError as Error, ApiState};
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::io::Cursor;

const MIB: i64 = 1024 * 1024;
const CHUNK: usize = 512 * 1024;
static DECODERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

fn field<'a>(v: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    v[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max && !s.contains(char::is_control))
        .ok_or_else(|| Error::bad_request(format!("Invalid {key}")))
}

fn offset(v: &Value) -> Result<i64> {
    v["offset"]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or_else(|| Error::bad_request("Invalid offset"))
}

fn staff(s: &Scope) -> bool {
    !s.actor.is_empty() && matches!(s.role.as_str(), "owner" | "dispatcher")
}

fn guest(s: &Scope) -> bool {
    !s.request_id.is_empty() && matches!(s.role.as_str(), "customer" | "rep")
}

fn driver(s: &Scope) -> bool {
    s.role == "driver" && !s.actor.is_empty() && !s.order_id.is_empty()
}

fn library(kind: &str) -> bool {
    matches!(kind, "gallery" | "video" | "testimonial" | "logo")
}

fn limit(kind: &str, mime: &str) -> Result<i64> {
    match (kind, mime) {
        ("ticket" | "agreement", "application/pdf") => Ok(16 * MIB),
        ("video" | "testimonial" | "completion" | "gallery", "video/mp4" | "video/quicktime") => {
            Ok(64 * MIB)
        }
        (
            "item" | "route" | "room" | "ticket" | "gallery" | "agreement" | "completion"
            | "testimonial" | "logo",
            "image/jpeg" | "image/png" | "image/webp",
        ) => Ok(8 * MIB),
        _ => Err(Error::bad_request(
            "Unsupported media type for this purpose",
        )),
    }
}

fn label(v: &Value) -> Result<Option<String>> {
    if v["item"].is_null() {
        return Ok(None);
    }
    if let Some(i) = v["item"].as_u64() {
        return Ok(Some(i.to_string()));
    }
    Ok(Some(field(v, "item", 160)?.to_owned()))
}

async fn begin(state: &ApiState, s: &Scope, v: &Value) -> Result<Value> {
    let name = field(v, "name", 160)?;
    let kind = match field(v, "kind", 24)? {
        "photo" | "removal" => "item",
        "access" => "route",
        "proof" => "completion",
        k => k,
    };
    let mime = field(v, "mime", 48)?;
    let job = !s.request_id.is_empty() || !s.order_id.is_empty();
    let intake = matches!(kind, "item" | "route" | "room" | "ticket");
    if !(staff(s) || (guest(s) && intake) || (driver(s) && kind == "completion"))
        || (!job && !library(kind) && kind != "ticket" && kind != "agreement")
        || (kind == "completion" && s.order_id.is_empty())
    {
        return Err(Error::forbidden("Media purpose unavailable"));
    }
    let max = limit(kind, mime)?;
    let size = v["size"]
        .as_i64()
        .filter(|n| *n > 0)
        .ok_or_else(|| Error::bad_request("Invalid size"))?;
    if size > max {
        return Err(Error::coded(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "File exceeds media limit",
        ));
    }
    let item = if matches!(kind, "item" | "room") {
        label(v)?
    } else {
        None
    };
    let angle = if v["angle"].is_null() {
        None
    } else {
        Some(field(v, "angle", 12)?)
    };
    if (kind == "item"
        && (item.is_none() || !matches!(angle, Some("front" | "side" | "back" | "top" | "bottom"))))
        || (kind != "item" && angle.is_some())
    {
        return Err(Error::bad_request("Invalid item or photo angle"));
    }
    let batch = if v["batch"].is_null() {
        None
    } else {
        Some(field(v, "batch", 96)?)
    };
    if matches!(kind, "item" | "room")
        && !item
            .as_deref()
            .is_some_and(|i| i.parse::<u32>().is_ok_and(|n| n.to_string() == i))
    {
        return Err(Error::bad_request("Expected zero-based item index"));
    }
    let mut tx = state.db.begin().await?;
    // Serialize reservations, including partially uploaded files, across sessions.
    sqlx::query(
        "SELECT artifact_id FROM svc_config WHERE artifact_id=$1 AND workspace_id=$2 FOR UPDATE",
    )
    .bind(&s.artifact_id)
    .bind(&s.workspace)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Error::not_found)?;
    sqlx::query("DELETE FROM svc_media WHERE artifact_id=$1 AND state<>'ready' AND updated_at<now()-interval '48 hours'")
        .bind(&s.artifact_id).execute(&mut *tx).await?;
    let (count,total,files,reserved): (i64,i64,i64,i64) = sqlx::query_as(
        "SELECT count(*),coalesce(sum(size),0)::bigint,
         count(*) FILTER (WHERE request_id=$2),coalesce(sum(size) FILTER (WHERE request_id=$2),0)::bigint
         FROM svc_media WHERE artifact_id=$1")
        .bind(&s.artifact_id).bind(&s.request_id).fetch_one(&mut *tx).await?;
    if count >= 4096
        || total + size > 4096 * MIB
        || (guest(s) && (files >= 96 || reserved + size > 128 * MIB))
    {
        return Err(Error::bad_request("Media storage limit reached"));
    }
    let id = format!("sm_{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO svc_media(id,artifact_id,request_id,order_id,uploader_role,actor,kind,name,mime,size,item,angle,batch)
        VALUES ($1,$2,nullif($3,''),nullif($4,''),$5,$6,$7,$8,$9,$10,$11,$12,$13)")
        .bind(&id).bind(&s.artifact_id).bind(&s.request_id).bind(&s.order_id).bind(&s.role).bind(&s.actor)
        .bind(kind).bind(name).bind(mime).bind(size).bind(item).bind(angle).bind(batch).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(json!({"upload_id":id,"offset":0,"chunk_size":CHUNK}))
}

#[derive(sqlx::FromRow)]
struct Media {
    id: String,
    request_id: Option<String>,
    order_id: Option<String>,
    uploader_role: String,
    actor: String,
    kind: String,
    name: String,
    mime: String,
    size: i64,
    state: String,
    received: i64,
    item: Option<String>,
    angle: Option<String>,
    batch: Option<String>,
    public: bool,
}

impl Media {
    fn own(&self, s: &Scope) -> bool {
        self.uploader_role == s.role && self.actor == s.actor
    }

    fn visible(&self, s: &Scope) -> bool {
        // SQL has already restricted artifact and request/order, including drafts.
        staff(s)
            || (guest(s) && self.own(s))
            || (driver(s) && matches!(self.kind.as_str(), "item" | "room" | "route" | "completion"))
    }

    fn metadata(&self, s: &Scope) -> Value {
        let own = self.own(s);
        json!({"id":self.id,"name":if own {&self.name} else {&self.kind},"kind":self.kind,
            "mime":self.mime,"size":self.size,"state":self.state,"offset":self.received,
            "item":self.item,"angle":self.angle,"public":self.public,"batch":own.then_some(&self.batch)})
    }
}

// Empty request/order means only unbound library assets, never every job.
// A public read is a separate capability and never applies to engine or writes.
#[derive(Clone, Copy)]
enum Access {
    List,
    Engine,
    Write,
    Read { proof: bool },
}

async fn rows(
    conn: &mut PgConnection,
    s: &Scope,
    id: Option<&str>,
    access: Access,
) -> Result<Vec<Media>> {
    let lock = if matches!(access, Access::Write) {
        " FOR UPDATE"
    } else if id.is_some() {
        " FOR SHARE"
    } else {
        ""
    };
    let sql = format!("SELECT id,request_id,order_id,uploader_role,actor,kind,name,mime,size,state,
        received,item,angle,batch,public FROM svc_media WHERE artifact_id=$1 AND ($2::text IS NULL OR id=$2)
        AND (($3<>'' AND request_id=$3 AND (order_id IS NULL OR order_id=$4))
          OR ($4<>'' AND order_id=$4 AND request_id IS NULL)
          OR ($3='' AND $4='' AND request_id IS NULL AND order_id IS NULL)
          OR ($5 AND public))
        ORDER BY created_at DESC,id{lock}");
    let rows: Vec<Media> = sqlx::query_as(&sql)
        .bind(&s.artifact_id)
        .bind(id)
        .bind(&s.request_id)
        .bind(&s.order_id)
        .bind(matches!(access, Access::Read { .. }))
        .fetch_all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .filter(|m| {
            m.visible(s)
                || match access {
                    Access::Read { proof } => {
                        m.public
                            || (proof
                                && m.kind == "completion"
                                && m.order_id.as_deref() == Some(s.order_id.as_str()))
                    }
                    _ => false,
                }
        })
        .collect())
}

async fn one(conn: &mut PgConnection, s: &Scope, id: &str, access: Access) -> Result<Media> {
    rows(conn, s, Some(id), access)
        .await?
        .pop()
        .ok_or_else(Error::not_found)
}

pub(super) async fn bytes(state: &ApiState, s: &Scope, id: &str) -> Result<(String, Vec<u8>)> {
    let mut tx = state.db.begin().await?;
    let m = one(&mut tx, s, id, Access::Engine).await?;
    if m.state != "ready"
        || driver(s)
        || !matches!(
            m.kind.as_str(),
            "ticket" | "item" | "route" | "room" | "gallery" | "video"
        )
    {
        return Err(Error::not_found());
    }
    let data = sqlx::query_scalar("SELECT data FROM svc_media WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((m.mime, data))
}

// Migration 199 stores the exact approved set. Journey's "reviewed"
// response flag concerns customer feedback, not approval to read proof.
// Hold the approval row through the range read so revocation serializes.
async fn approved_proof(conn: &mut PgConnection, s: &Scope, id: &str) -> Result<bool> {
    if s.request_id.is_empty() || s.order_id.is_empty() {
        return Ok(false);
    }
    Ok(sqlx::query(
        "SELECT j.request_id FROM svc_journeys j
        JOIN svc_requests r ON r.id=j.request_id
        JOIN dl_orders o ON o.id=r.order_id
        WHERE j.request_id=$1 AND r.artifact_id=$2 AND r.order_id=$3
          AND o.workspace_id=$4 AND o.anonymized_at IS NULL
          AND j.proof_at IS NOT NULL AND j.proof_by IS NOT NULL AND $5=ANY(j.proof_ids)
        FOR SHARE OF j",
    )
    .bind(&s.request_id)
    .bind(&s.artifact_id)
    .bind(&s.order_id)
    .bind(&s.workspace)
    .bind(id)
    .fetch_optional(conn)
    .await?
    .is_some())
}

async fn read(state: &ApiState, s: &Scope, v: &Value) -> Result<Value> {
    let id = field(v, "id", 64)?;
    let start = offset(v)?;
    let mut tx = state.db.begin().await?;
    let allowed = s.role == "customer"
        || (s.role == "rep"
            && sqlx::query_scalar::<_, bool>(
                "SELECT rep_verified FROM svc_requests WHERE id=$1 FOR SHARE",
            )
            .bind(&s.request_id)
            .fetch_one(&mut *tx)
            .await?);
    let proof = allowed && approved_proof(&mut tx, s, id).await?;
    let m = one(&mut tx, s, id, Access::Read { proof }).await?;
    if m.state != "ready" {
        return Err(Error::not_found());
    }
    if start >= m.size {
        return Err(Error::bad_request("Invalid offset"));
    }
    let data: Vec<u8> =
        sqlx::query_scalar("SELECT substring(data FROM $2 FOR $3) FROM svc_media WHERE id=$1")
            .bind(id)
            .bind(start as i32 + 1)
            .bind(CHUNK as i32)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(
        json!({"data_base64":STANDARD.encode(&data),"offset":start+data.len() as i64,"total":m.size,"mime":m.mime}),
    )
}

// ISO BMFF boxes. Require a real video track, not just an ftyp prefix or audio.
fn boxes(mut data: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        if out.len() >= 4096 {
            return None;
        }
        let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?);
        let kind = data.get(4..8)?;
        let (header, len) = match size {
            0 => (8, data.len()),
            1 => (
                16,
                usize::try_from(u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)).ok()?,
            ),
            n => (8, n as usize),
        };
        out.push((kind, data.get(header..len)?));
        data = &data[len..];
    }
    Some(out)
}

fn child<'a>(data: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    boxes(data)?
        .into_iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

fn video(data: &[u8], mime: &str) -> Option<()> {
    let top = boxes(data)?;
    let (kind, ftyp) = top.first()?;
    if *kind != b"ftyp"
        || ftyp.len() < 8
        || !top.iter().any(|(k, v)| *k == b"mdat" && !v.is_empty())
    {
        return None;
    }
    match (&ftyp[..4], mime) {
        (b"qt  ", "video/quicktime")
        | (
            b"isom" | b"iso2" | b"iso4" | b"iso5" | b"iso6" | b"mp41" | b"mp42" | b"avc1" | b"M4V ",
            "video/mp4",
        ) => {}
        _ => return None,
    }
    let movie = top.iter().find(|(k, _)| *k == b"moov")?.1;
    for (_, track) in boxes(movie)?.into_iter().filter(|(k, _)| *k == b"trak") {
        let mdia = child(track, b"mdia")?;
        if child(mdia, b"hdlr")?.get(8..12)? != b"vide" {
            continue;
        }
        let table = child(child(mdia, b"minf")?, b"stbl")?;
        let desc = child(table, b"stsd")?;
        let entries = boxes(desc.get(8..)?)?;
        let (codec, sample) = entries.first()?;
        if matches!(
            *codec,
            b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"vp09" | b"av01" | b"mp4v"
        ) && sample.len() >= 78
            && sample[24..26] != [0, 0]
            && sample[26..28] != [0, 0]
        {
            return Some(());
        }
    }
    None
}

// Structural admission for private documents. Never render them as gallery assets.
fn pdf(data: &[u8]) -> Option<()> {
    let data = data.trim_ascii_end();
    if !matches!(data.get(..7)?, b"%PDF-1." | b"%PDF-2.") || !data[7..].first()?.is_ascii_digit() {
        return None;
    }
    let end = data.strip_suffix(b"%%EOF")?.trim_ascii_end();
    let pos = end.windows(9).rposition(|w| w == b"startxref")?;
    let n = std::str::from_utf8(end[pos + 9..].trim_ascii())
        .ok()?
        .parse::<usize>()
        .ok()?;
    let xref = end.get(n..pos)?;
    if !(xref.starts_with(b"xref") || xref.windows(5).any(|w| w == b"/XRef"))
        || !end.windows(6).any(|w| w == b"endobj")
    {
        return None;
    }
    Some(())
}

fn checked(data: Vec<u8>, mime: &str, strip_metadata: bool) -> Option<Vec<u8>> {
    match mime {
        "application/pdf" => {
            pdf(&data)?;
            return Some(data);
        }
        "video/mp4" | "video/quicktime" => {
            video(&data, mime)?;
            // Never offer a location-tagged clip for publication.
            if strip_metadata
                && (data.windows(4).any(|w| w == b"\xa9xyz" || w == b"loci")
                    || data.windows(8).any(|w| w == b"location"))
            {
                return None;
            }
            return Some(data);
        }
        _ => {}
    }
    let format = image::guess_format(&data).ok()?;
    if format.to_mime_type() != mime {
        return None;
    }
    let (width, height) = image::io::Reader::with_format(Cursor::new(&data), format)
        .into_dimensions()
        .ok()?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 20_000_000 {
        return None;
    }
    let mut reader = image::io::Reader::with_format(Cursor::new(&data), format);
    let mut limits = image::io::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    if !strip_metadata {
        return Some(data);
    }
    // Publish only decoded pixels. Don't carry EXIF, GPS or trailing data across.
    let mut out = Cursor::new(Vec::new());
    match format {
        image::ImageFormat::Jpeg => decoded
            .write_to(&mut out, image::ImageOutputFormat::Jpeg(90))
            .ok()?,
        image::ImageFormat::Png => decoded
            .write_to(&mut out, image::ImageOutputFormat::Png)
            .ok()?,
        image::ImageFormat::WebP => {
            let pixels = decoded.to_rgba8();
            image::codecs::webp::WebPEncoder::new_lossless(&mut out)
                .encode(
                    &pixels,
                    pixels.width(),
                    pixels.height(),
                    image::ColorType::Rgba8,
                )
                .ok()?;
        }
        _ => return None,
    }
    let bytes = out.into_inner();
    (bytes.len() <= 8 * MIB as usize).then_some(bytes)
}

fn conflict(m: &Media) -> Error {
    Error::coded(
        StatusCode::CONFLICT,
        "media_offset",
        "Resume at the stored offset",
    )
    .with("offset", json!(m.received))
}

fn chunk(m: &Media, v: &Value) -> Result<(Vec<u8>, i64)> {
    if m.state != "uploading" || offset(v)? != m.received {
        return Err(conflict(m));
    }
    let encoded = field(v, "data_base64", CHUNK.div_ceil(3) * 4)?;
    let data = STANDARD
        .decode(encoded)
        .map_err(|_| Error::bad_request("Invalid base64"))?;
    let next = m.received + data.len() as i64;
    if data.is_empty() || data.len() > CHUNK || next > m.size {
        return Err(Error::bad_request("Chunk exceeds upload bounds"));
    }
    Ok((data, next))
}

async fn append(conn: &mut PgConnection, m: &Media, v: &Value) -> Result<Value> {
    let (data, next) = chunk(m, v)?;
    let stored = sqlx::query(
        "INSERT INTO svc_media_chunks(media_id,pos,data)
        SELECT $1,$2,$3 WHERE (SELECT count(*) FROM svc_media_chunks WHERE media_id=$1)<4096",
    )
    .bind(&m.id)
    .bind(m.received)
    .bind(data)
    .execute(&mut *conn)
    .await?;
    if stored.rows_affected() != 1 {
        return Err(Error::bad_request("Too many chunks"));
    }
    sqlx::query("UPDATE svc_media SET received=$2,updated_at=now() WHERE id=$1")
        .bind(&m.id)
        .bind(next)
        .execute(conn)
        .await?;
    Ok(json!({"offset":next}))
}

async fn finish(conn: &mut PgConnection, m: &Media) -> Result<Value> {
    if m.state != "uploading" {
        return Ok(json!({"id":m.id,"state":m.state}));
    }
    if m.received != m.size {
        return Err(conflict(m));
    }
    let permit = DECODERS.try_acquire().map_err(|_| {
        Error::coded(
            StatusCode::TOO_MANY_REQUESTS,
            "media_busy",
            "Retry finish shortly",
        )
    })?;
    let data: Vec<u8> = sqlx::query_scalar(
        "SELECT string_agg(data,''::bytea ORDER BY pos) FROM svc_media_chunks WHERE media_id=$1",
    )
    .bind(&m.id)
    .fetch_one(&mut *conn)
    .await?;
    let mime = m.mime.clone();
    let strip = library(&m.kind) && m.request_id.is_none() && m.order_id.is_none();
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        checked(data, &mime, strip)
    })
    .await
    .map_err(|_| Error::bad_request("Media processing failed"))?;
    let state = if bytes.is_some() { "ready" } else { "failed" };
    let len = bytes.as_ref().map_or(m.size, |b| b.len() as i64);
    sqlx::query(
        "UPDATE svc_media SET data=$2,size=$3,received=$3,state=$4,updated_at=now() WHERE id=$1",
    )
    .bind(&m.id)
    .bind(bytes)
    .bind(len)
    .bind(state)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM svc_media_chunks WHERE media_id=$1")
        .bind(&m.id)
        .execute(conn)
        .await?;
    Ok(json!({"id":m.id,"state":state}))
}

fn publication(is_staff: bool, m: &Media, v: &Value) -> Result<(bool, bool)> {
    if !is_staff
        || !library(&m.kind)
        || m.request_id.is_some()
        || m.order_id.is_some()
        || m.state != "ready"
    {
        return Err(Error::forbidden("Publication unavailable"));
    }
    let (Some(consent), Some(approved)) = (v["consent"].as_bool(), v["approved"].as_bool()) else {
        return Err(Error::bad_request("Consent and review decisions required"));
    };
    Ok((consent, consent && approved))
}

async fn publish(conn: &mut PgConnection, s: &Scope, m: &Media, v: &Value) -> Result<Value> {
    let (consent, public) = publication(staff(s), m, v)?;
    sqlx::query("UPDATE svc_media SET consent=$2,approved=$3,reviewed_by=$4,reviewed_at=now(),updated_at=now() WHERE id=$1")
        .bind(&m.id).bind(consent).bind(public).bind(&s.actor).execute(conn).await?;
    Ok(json!({"id":m.id,"public":public}))
}

async fn change(state: &ApiState, s: &Scope, v: &Value, op: &str) -> Result<Value> {
    let id = field(
        v,
        if matches!(op, "media_chunk" | "media_finish") {
            "upload_id"
        } else {
            "id"
        },
        64,
    )?;
    let mut tx = state.db.begin().await?;
    // Take locks in the same order as submit. A stale pre-submit session
    // cannot remove evidence after the request has acquired an order.
    if op == "media_delete" && !s.request_id.is_empty() {
        let order: Option<String> = sqlx::query_scalar(
            "SELECT order_id FROM svc_requests WHERE id=$1 AND artifact_id=$2 FOR UPDATE",
        )
        .bind(&s.request_id)
        .bind(&s.artifact_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(Error::not_found)?;
        if order.is_some() && !staff(s) && s.order_id.is_empty() {
            return Err(Error::forbidden("Request submitted"));
        }
    }
    if op == "media_delete" && approved_proof(&mut tx, s, id).await? {
        return Err(Error::forbidden("Approved proof is locked"));
    }
    let m = one(&mut tx, s, id, Access::Write).await?;
    let result = match op {
        "media_publish" => publish(&mut tx, s, &m, v).await?,
        "media_delete" => {
            if !(staff(s)
                || (m.own(s) && (m.state != "ready" || (guest(s) && s.order_id.is_empty()))))
            {
                return Err(Error::forbidden("Evidence is locked"));
            }
            sqlx::query("DELETE FROM svc_media WHERE id=$1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            json!({"id":id,"deleted":true})
        }
        _ if !m.own(s) => return Err(Error::not_found()),
        "media_chunk" => append(&mut tx, &m, v).await?,
        "media_finish" => finish(&mut tx, &m).await?,
        "media_retry" => {
            let mut pos = m.received;
            if m.state == "failed" {
                sqlx::query("UPDATE svc_media SET state='uploading',received=0,updated_at=now() WHERE id=$1")
                    .bind(id).execute(&mut *tx).await?;
                pos = 0;
            }
            json!({"id":id,"upload_id":id,"offset":pos,"state":if m.state=="ready" {"ready"} else {"uploading"}})
        }
        _ => return Err(Error::bad_request("Unknown media operation")),
    };
    tx.commit().await?;
    Ok(result)
}

pub(super) async fn call(state: &ApiState, s: &Scope, v: &Value) -> Result<Value> {
    match field(v, "op", 32)? {
        "gallery" => {
            let media:Vec<Value>=sqlx::query_scalar(
                "SELECT jsonb_build_object('id',id,'mime',mime,'caption','') FROM svc_media
                 WHERE artifact_id=$1 AND public AND state='ready' AND kind IN ('gallery','video','testimonial')
                 ORDER BY reviewed_at DESC,id LIMIT 100")
                .bind(&s.artifact_id).fetch_all(&state.db).await?;
            Ok(json!({"media":media}))
        }
        "media_read" => read(state, s, v).await,
        _ if !(guest(s) || staff(s) || driver(s)) => Err(Error::not_found()),
        "media_list" => {
            let mut conn = state.db.acquire().await?;
            let media: Vec<_> = rows(&mut conn, s, None, Access::List)
                .await?
                .iter()
                .map(|m| m.metadata(s))
                .collect();
            Ok(json!({"media":media}))
        }
        "media_begin" => begin(state, s, v).await,
        op
        @ ("media_chunk" | "media_finish" | "media_publish" | "media_retry" | "media_delete") => {
            change(state, s, v, op).await
        }
        _ => Err(Error::bad_request("Unknown media operation")),
    }
}

type Evidence = (String, Option<String>, Option<String>);

fn required(details: &Value, evidence: &[Evidence]) -> Result<()> {
    let items = details["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    for (index, item) in items
        .iter()
        .enumerate()
        .filter(|(_, item)| item["removal"] == true)
    {
        let key = index.to_string();
        let angles: &[&str] = if item["bunk"] == true {
            &["front", "side", "back", "top", "bottom"]
        } else {
            &["front", "side", "back"]
        };
        for &angle in angles {
            if !evidence.iter().any(|(kind, i, a)| {
                kind == "item" && i.as_deref() == Some(key.as_str()) && a.as_deref() == Some(angle)
            }) {
                return Err(Error::unprocessable(
                    "item_photos_required",
                    format!("Add a {angle} photo for removal item {}", index + 1),
                ));
            }
        }
    }
    if details["access"].as_array().is_some_and(|a| !a.is_empty())
        && !evidence.iter().any(|e| e.0 == "route")
    {
        return Err(Error::unprocessable(
            "route_photo_required",
            "Add a photo of the access route",
        ));
    }
    let rooms = details["rooms"].as_u64().unwrap_or(0);
    let covered: std::collections::HashSet<u64> = evidence
        .iter()
        .filter(|e| e.0 == "room")
        .filter_map(|e| e.1.as_deref()?.parse().ok())
        .filter(|&index| index < rooms)
        .collect();
    if (covered.len() as u64) < rooms {
        return Err(Error::unprocessable(
            "room_photos_required",
            "Add a photo for each room",
        ));
    }
    Ok(())
}

/// Parent holds the request lock through order creation. Only completed
/// photos on this request can count, never a gallery asset or another job.
pub(super) async fn validate(conn: &mut PgConnection, s: &Scope) -> Result<()> {
    if s.request_id.is_empty() || !(guest(s) || staff(s)) {
        return Err(Error::not_found());
    }
    let evidence: Vec<Evidence> = sqlx::query_as(
        "SELECT kind,item,angle FROM svc_media WHERE artifact_id=$1 AND request_id=$2
        AND (order_id IS NULL OR order_id=$3) AND state='ready' AND mime LIKE 'image/%'
        AND kind IN ('item','route','room') FOR SHARE",
    )
    .bind(&s.artifact_id)
    .bind(&s.request_id)
    .bind(&s.order_id)
    .fetch_all(conn)
    .await?;
    required(&s.details, &evidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(kind: &str) -> Media {
        Media {
            id: "sample".into(),
            request_id: None,
            order_id: None,
            uploader_role: "owner".into(),
            actor: "staff".into(),
            kind: kind.into(),
            name: "sample".into(),
            mime: "image/png".into(),
            size: 5,
            state: "ready".into(),
            received: 5,
            item: None,
            angle: None,
            batch: None,
            public: false,
        }
    }

    #[test]
    fn public_review_cannot_convert_job_evidence_into_gallery_assets() {
        let yes = json!({"consent":true,"approved":true});
        for kind in ["agreement", "ticket", "route", "room", "item", "completion"] {
            assert!(publication(true, &asset(kind), &yes).is_err());
        }
        let mut m = asset("gallery");
        assert_eq!(publication(true, &m, &yes).unwrap(), (true, true));
        assert!(publication(false, &m, &yes).is_err());
        assert!(publication(true, &m, &json!({"approved":true})).is_err());
        for v in [
            json!({"consent":false,"approved":true}),
            json!({"consent":true,"approved":false}),
        ] {
            assert!(!publication(true, &m, &v).unwrap().1);
        }
        m.order_id = Some("job".into());
        assert!(publication(true, &m, &yes).is_err());
        m.order_id = None;
        m.request_id = Some("draft".into());
        assert!(publication(true, &m, &yes).is_err());
    }

    #[test]
    fn same_request_does_not_share_a_ticket_with_another_role() {
        let mut m = asset("ticket");
        m.actor.clear();
        m.uploader_role = "rep".into();
        m.request_id = Some("request".into());
        let mut scope = Scope {
            request_id: "request".into(),
            role: "customer".into(),
            ..Default::default()
        };
        assert!(!m.visible(&scope));
        scope.role = "rep".into();
        assert!(m.visible(&scope));
        scope.role = "driver".into();
        scope.actor = "driver-id".into();
        scope.order_id = "order".into();
        assert!(!m.visible(&scope));
        m.kind = "route".into();
        assert!(m.visible(&scope));
        assert_eq!(m.metadata(&scope)["name"], "route");
        scope.role = "dispatcher".into();
        assert!(m.visible(&scope));
        assert!(!m.own(&scope));
    }

    #[test]
    fn media_limits_depend_on_purpose() {
        assert_eq!(limit("ticket", "application/pdf").unwrap(), 16 * MIB);
        assert_eq!(limit("completion", "video/mp4").unwrap(), 64 * MIB);
        assert!(limit("room", "video/mp4").is_err());
        assert!(limit("gallery", "application/pdf").is_err());
        assert!(limit("logo", "image/svg+xml").is_err());
    }

    #[test]
    fn resume_rejects_overlap_gaps_and_overrun() {
        let mut m = asset("ticket");
        m.state = "uploading".into();
        m.received = 2;
        for pos in [0, 1, 3, 5] {
            assert!(
                matches!(chunk(&m,&json!({"offset":pos,"data_base64":"YWJj"})),
                Err(Error::Coded{status:StatusCode::CONFLICT,extra,..}) if extra["offset"]==2)
            );
        }
        assert!(chunk(&m, &json!({"offset":2,"data_base64":"YWJjZA=="})).is_err());
        assert_eq!(
            chunk(&m, &json!({"offset":2,"data_base64":"YWJj"})).unwrap(),
            (b"abc".to_vec(), 5)
        );
    }

    #[test]
    fn rejects_spoofed_content_and_strips_trailing_private_data() {
        assert!(checked(b"%PDF-1.7\n%%EOF".to_vec(), "application/pdf", false).is_none());
        assert!(checked(b"\0\0\0\x10ftypisom0000".to_vec(), "video/mp4", false).is_none());
        assert!(checked(b"\x89PNG\r\n\x1a\n".to_vec(), "image/png", false).is_none());
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut png, image::ImageOutputFormat::Png)
            .unwrap();
        let mut bytes = png.into_inner();
        bytes.extend_from_slice(b"private");
        assert!(checked(bytes.clone(), "image/jpeg", true).is_none());
        assert!(!checked(bytes, "image/png", true)
            .unwrap()
            .ends_with(b"private"));
    }

    #[test]
    fn duplicate_room_photos_and_missing_bunk_views_do_not_pass() {
        let mut details = json!({"items":[{"removal":true,"bunk":true}],"rooms":2});
        let mut evidence: Vec<Evidence> = ["front", "side", "back"]
            .into_iter()
            .map(|angle| ("item".into(), Some("0".into()), Some(angle.into())))
            .collect();
        evidence.extend(vec![("room".into(), Some("0".into()), None); 2]);
        assert!(matches!(
            required(&details, &evidence),
            Err(Error::Coded {
                code: "item_photos_required",
                ..
            })
        ));
        details["items"][0]["bunk"] = json!(false);
        assert!(matches!(
            required(&details, &evidence),
            Err(Error::Coded {
                code: "room_photos_required",
                ..
            })
        ));
        evidence.push(("room".into(), Some("1".into()), None));
        assert!(required(&details, &evidence).is_ok());
    }

    #[test]
    fn removal_angles_are_per_item_and_do_not_replace_room_or_access_photos() {
        let details =
            json!({"items":[{"removal":true},{"removal":true}],"rooms":1,"access":["stairs"]});
        let mut evidence = vec![];
        for index in ["0", "1"] {
            for angle in ["front", "side", "top", "bottom", "back"] {
                assert!(required(&details, &evidence).is_err());
                evidence.push(("item".into(), Some(index.into()), Some(angle.into())));
            }
        }
        assert!(matches!(
            required(&details, &evidence),
            Err(Error::Coded {
                code: "route_photo_required",
                ..
            })
        ));
        evidence.push(("route".into(), None, None));
        assert!(matches!(
            required(&details, &evidence),
            Err(Error::Coded {
                code: "room_photos_required",
                ..
            })
        ));
        evidence.push(("room".into(), Some("0".into()), None));
        assert!(required(&details, &evidence).is_ok());
        evidence.retain(|(_, _, a)| a.as_deref() != Some("side"));
        assert!(matches!(
            required(&details, &evidence),
            Err(Error::Coded {
                code: "item_photos_required",
                ..
            })
        ));
    }
}
