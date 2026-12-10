use super::types::*;
use crate::services::{
    r2::{ObjectStore, R2Client},
    user_files::BUCKET,
};
use image::GenericImageView;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

pub fn storage() -> Result<R2Client> {
    R2Client::from_env().map_err(|_| {
        Error::new(
            503,
            "storage-unavailable",
            "Private media storage is not configured.",
        )
    })
}
pub async fn file(db: &PgPool, owner: &str, id: Uuid, limit: usize) -> Result<Vec<u8>> {
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT key,bytes FROM user_files WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(db)
    .await?;
    let (key, size) = row.ok_or_else(missing)?;
    if size <= 0 || size as usize > limit {
        return Err(Error::new(
            413,
            "media-too-large",
            "Media exceeds the Interpret limit.",
        ));
    }
    let store = storage()?;
    let actual = store.head(BUCKET, &key).await.map_err(|_| {
        Error::new(
            503,
            "storage-unavailable",
            "Upload completion cannot be verified.",
        )
    })?;
    if actual != Some(size as u64) {
        return Err(Error::new(
            409,
            "media-not-ready",
            "Completed upload is missing or changed.",
        ));
    }
    let bytes = storage()?
        .get_bounded(BUCKET, &key, limit)
        .await
        .map_err(|_| {
            Error::new(
                503,
                "storage-unavailable",
                "Private media could not be read.",
            )
        })?
        .ok_or_else(missing)?;
    if bytes.len() != size as usize {
        return Err(Error::new(
            409,
            "media-not-ready",
            "Stored media size does not match its completed upload.",
        ));
    }
    Ok(bytes)
}
pub fn image_jpeg(bytes: &[u8]) -> Result<Vec<u8>> {
    let fmt = image::guess_format(bytes).map_err(|_| bad_media())?;
    if !matches!(
        fmt,
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
    ) {
        return Err(bad_media());
    }
    let reader = image::io::Reader::with_format(std::io::Cursor::new(bytes), fmt);
    let (w, h) = reader.into_dimensions().map_err(|_| bad_media())?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 24_000_000 {
        return Err(Error::new(
            413,
            "media-too-large",
            "Image decoded dimensions are too large.",
        ));
    }
    let img = image::load_from_memory_with_format(bytes, fmt).map_err(|_| bad_media())?;
    let img = match exif_orientation(bytes) {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    };
    let img = if img.width() > 2048 || img.height() > 2048 {
        img.thumbnail(2048, 2048)
    } else {
        img
    };
    let mut output = std::io::Cursor::new(Vec::new());
    img.write_to(&mut output, image::ImageOutputFormat::Jpeg(85))
        .map_err(|_| bad_media())?;
    Ok(output.into_inner())
}
fn bad_media() -> Error {
    Error::new(422, "media-invalid", "Media could not be decoded safely.")
}
/// Strict PCM WAV parser. Ignores untrusted declared duration; sample count wins.
pub fn wav(bytes: &[u8], max_ms: u64) -> Result<(Vec<u8>, u64)> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad_media());
    }
    let mut pos = 12usize;
    let mut valid = false;
    let mut pcm = None;
    while pos
        .checked_add(8)
        .map(|p| p <= bytes.len())
        .unwrap_or(false)
    {
        let n = u32::from_le_bytes(
            bytes[pos + 4..pos + 8]
                .try_into()
                .map_err(|_| bad_media())?,
        ) as usize;
        let end = pos
            .checked_add(8)
            .and_then(|p| p.checked_add(n))
            .filter(|p| *p <= bytes.len())
            .ok_or_else(bad_media)?;
        if &bytes[pos..pos + 4] == b"fmt " {
            if n < 16 {
                return Err(bad_media());
            }
            let f = &bytes[pos + 8..end];
            valid = f[0..2] == [1, 0]
                && f[2..4] == [1, 0]
                && f[4..8] == 16000u32.to_le_bytes()
                && f[14..16] == [16, 0];
        }
        if &bytes[pos..pos + 4] == b"data" {
            if pcm.is_some() {
                return Err(bad_media());
            }
            pcm = Some(bytes[pos + 8..end].to_vec());
        }
        pos = end.checked_add(n % 2).ok_or_else(bad_media)?;
    }
    let pcm = pcm
        .filter(|b| !b.is_empty() && b.len() % 2 == 0)
        .ok_or_else(bad_media)?;
    let duration = (pcm.len() as u64).saturating_mul(1000) / 32000;
    if !valid || duration == 0 || duration > max_ms {
        return Err(bad_media());
    }
    Ok((pcm, duration))
}
pub fn make_wav(pcm: &[u8]) -> Vec<u8> {
    let n = pcm.len() as u32;
    let mut b = Vec::with_capacity(pcm.len() + 44);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(n + 36).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&[1, 0, 1, 0]);
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&32000u32.to_le_bytes());
    b.extend_from_slice(&[2, 0, 16, 0]);
    b.extend_from_slice(b"data");
    b.extend_from_slice(&n.to_le_bytes());
    b.extend_from_slice(pcm);
    b
}
/// The operator supplies a sandbox runner, never a shell string. Its CLI is
/// `probe INPUT`, `frame INPUT TIMESTAMP_MS OUTPUT`, `audio INPUT OUTPUT`.
/// It must isolate ffmpeg, cap CPU/address-space/output and disable networking.
async fn sandbox(
    action: &str,
    input: &[u8],
    at: Option<u64>,
    duration: Option<u64>,
) -> Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let runner = super::policy::env("ALLTERNIT_INTERPRET_MEDIA_RUNNER")
        .filter(|p| std::path::Path::new(p).is_absolute())
        .ok_or_else(|| {
            Error::new(
                409,
                "media-not-ready",
                "A sandboxed media decoder must be configured.",
            )
        })?;
    let dir = tempfile::tempdir().map_err(|_| bad_media())?;
    let src = dir.path().join("source");
    let dest = dir.path().join("result");
    tokio::fs::write(&src, input)
        .await
        .map_err(|_| bad_media())?;
    let mut cmd = tokio::process::Command::new(runner);
    cmd.arg(action).arg(&src);
    if let Some(at) = at {
        cmd.arg(at.to_string());
    }
    if let Some(duration) = duration {
        cmd.arg(duration.to_string());
    }
    cmd.arg(&dest);
    cmd.kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| {
        Error::new(
            409,
            "media-not-ready",
            "Sandboxed media decoder is unavailable.",
        )
    })?;
    let mut stdout = child.stdout.take().ok_or_else(bad_media)?;
    let mut out = Vec::new();
    let read = async {
        stdout
            .take(65537)
            .read_to_end(&mut out)
            .await
            .map_err(|_| bad_media())?;
        let status = child.wait().await.map_err(|_| bad_media())?;
        if !status.success() || out.len() > 65536 {
            return Err(bad_media());
        }
        Ok(())
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), read)
        .await
        .map_err(|_| bad_media())??;
    if matches!(action, "probe" | "pdf-probe") {
        return Ok(out);
    }
    let meta = tokio::fs::metadata(&dest).await.map_err(|_| bad_media())?;
    if meta.len() > 8 * 1024 * 1024 {
        return Err(bad_media());
    }
    tokio::fs::read(dest).await.map_err(|_| bad_media())
}
async fn validate_context_inner(db: &PgPool, owner: &str, request: &AddContext) -> Result<Value> {
    match request {
        AddContext::Text { file_id } => {
            let bytes = file(db, owner, *file_id, 8000).await?;
            let text =
                String::from_utf8(bytes).map_err(|_| bad("The selected text must be UTF-8."))?;
            if text.trim().is_empty() || text.contains('\0') {
                return Err(bad("Select readable text before attaching it."));
            }
            Ok(json!({"images":[],"text":text,"audio":null}))
        }
        AddContext::Document { file_id } => {
            let bytes = file(db, owner, *file_id, 20 * 1024 * 1024).await?;
            if !bytes.starts_with(b"%PDF-") {
                return Err(bad_media());
            }
            let info: Value =
                serde_json::from_slice(&sandbox("pdf-probe", &bytes, None, None).await?)?;
            let count = info["pages"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= 4)
                .ok_or_else(|| {
                    bad("Choose a PDF with at most four pages. Split a longer document first.")
                })?;
            let mut images = Vec::new();
            for page in 1..=count {
                let rendered = sandbox("pdf-page", &bytes, Some(page), None).await?;
                let jpeg = image_jpeg(&rendered)?;
                images.push(json!({"atMs":null,"pageNumber":page,"jpeg":base64_encode(&jpeg)}));
            }
            Ok(json!({"images":images,"pageCount":count,"audio":null}))
        }
        AddContext::Image { file_id } => {
            let b = file(db, owner, *file_id, 10 * 1024 * 1024).await?;
            let img = image_jpeg(&b)?;
            Ok(json!({"images":[{"atMs":null,"jpeg":base64_encode(&img)}],"audio":null}))
        }
        AddContext::Video {
            file_id,
            duration_ms,
            frames,
            audio,
        } => {
            if *duration_ms == 0 || *duration_ms > 120000 || frames.is_empty() || frames.len() > 6 {
                return Err(bad_media());
            }
            let b = file(db, owner, *file_id, 100 * 1024 * 1024).await?;
            if !(b.get(4..8) == Some(b"ftyp") || b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])) {
                return Err(bad_media());
            }
            let probe: Value = serde_json::from_slice(&sandbox("probe", &b, None, None).await?)?;
            let actual = probe["durationMs"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= 120000)
                .ok_or_else(bad_media)?;
            if actual.abs_diff(*duration_ms) > 500 {
                return Err(bad_media());
            }
            let mut imgs = Vec::new();
            let mut prev = None;
            for f in frames {
                if f.at_ms >= actual || prev.map(|p| p >= f.at_ms).unwrap_or(false) {
                    return Err(bad_media());
                }
                prev = Some(f.at_ms);
                // Validate ownership of supplied derivatives, but use frames extracted from
                // the actual source to prevent forged timestamps/source associations.
                image_jpeg(&file(db, owner, f.file_id, 10 * 1024 * 1024).await?)?;
                let img = image_jpeg(&sandbox("frame", &b, Some(f.at_ms), None).await?)?;
                imgs.push(json!({"atMs":f.at_ms,"jpeg":base64_encode(&img)}));
            }
            let audio_value = match audio {
                VideoAudio::Present {
                    file_id,
                    start_ms,
                    duration_ms,
                    language,
                } => {
                    lang(language)?;
                    let supplied = file(db, owner, *file_id, 8 * 1024 * 1024).await?;
                    let (_, claimed) = wav(&supplied, 120000)?;
                    if start_ms
                        .checked_add(*duration_ms)
                        .map(|n| n > actual + 500)
                        .unwrap_or(true)
                        || claimed.abs_diff(*duration_ms) > 100
                    {
                        return Err(bad_media());
                    }
                    let extracted =
                        sandbox("audio", &b, Some(*start_ms), Some(*duration_ms)).await?;
                    let (_, ms) = wav(&extracted, 120000)?;
                    if ms.abs_diff(claimed) > 500 {
                        return Err(bad_media());
                    }
                    json!({"wav":base64_encode(&extracted),"durationMs":ms,"language":language,"startMs":start_ms})
                }
                _ => Value::Null,
            };
            Ok(json!({"images":imgs,"audio":audio_value}))
        }
    }
}
pub fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
pub fn base64_decode(s: &str, limit: usize) -> Result<Vec<u8>> {
    use base64::Engine;
    if s.len() > limit.saturating_mul(4) / 3 + 8 {
        return Err(bad_media());
    }
    let b = base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|_| bad_media())?;
    if b.len() > limit {
        return Err(bad_media());
    }
    Ok(b)
}
pub async fn save_object(
    db: &PgPool,
    sid: Uuid,
    owner: &str,
    bytes: Vec<u8>,
    mime: &str,
    clip: Option<&str>,
) -> Result<Uuid> {
    if bytes.len() > 16 * 1024 * 1024 {
        return Err(bad_media());
    }
    let id = Uuid::new_v4();
    let key = format!("interpret/{sid}/{id}");
    // Persist cleanup metadata BEFORE storage write; failures leave a collectible row.
    sqlx::query("INSERT INTO interpret_objects(id,session_id,owner_user_id,key,mime,bytes,provider_clip_id) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(id).bind(sid).bind(owner).bind(&key).bind(mime).bind(bytes.len() as i64).bind(clip).execute(db).await?;
    storage()?
        .put(BUCKET, &key, bytes, mime)
        .await
        .map_err(|_| {
            Error::new(
                503,
                "storage-unavailable",
                "Generated media could not be saved.",
            )
        })?;
    Ok(id)
}
pub async fn object(db: &PgPool, sid: Uuid, id: Uuid) -> Result<(Vec<u8>, String)> {
    let row:Option<(String,String,i64)>=sqlx::query_as("SELECT key,mime,bytes FROM interpret_objects WHERE id=$1 AND session_id=$2 AND expires_at>now()").bind(id).bind(sid).fetch_optional(db).await?;
    let (key, mime, size) =
        row.ok_or_else(|| Error::new(410, "context-expired", "This audio has expired."))?;
    if size < 0 || size > 16 * 1024 * 1024 {
        return Err(bad_media());
    }
    let b = storage()?
        .get_bounded(BUCKET, &key, 16 * 1024 * 1024)
        .await
        .map_err(|_| Error::new(503, "storage-unavailable", "Stored audio unavailable."))?
        .ok_or_else(missing)?;
    Ok((b, mime))
}

/// Bound total decoder children/time across a context and across callers.
pub async fn validate_context(db: &PgPool, owner: &str, request: &AddContext) -> Result<Value> {
    static DECODERS: std::sync::OnceLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::OnceLock::new();
    let permits = DECODERS
        .get_or_init(|| std::sync::Arc::new(tokio::sync::Semaphore::new(2)))
        .clone();
    let _permit = permits.try_acquire_owned().map_err(|_| {
        Error::new(
            429,
            "provider-rate-limited",
            "Media decoder is busy. Retry shortly.",
        )
    })?;
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        validate_context_inner(db, owner, request),
    )
    .await
    .map_err(|_| {
        Error::new(
            409,
            "media-not-ready",
            "Media validation exceeded its bounded processing time. Select a shorter clip.",
        )
    })?
}
/// Read only the bounded EXIF orientation tag; malformed EXIF is ignored.
fn exif_orientation(bytes: &[u8]) -> u16 {
    let png = bytes.windows(4).position(|w| w == b"eXIf").map(|n| n + 4);
    let exif = bytes
        .windows(6)
        .position(|w| w == b"Exif\0\0")
        .map(|n| n + 6)
        .or_else(|| bytes.windows(4).position(|w| w == b"EXIF").map(|n| n + 8));
    let start = match exif.or(png) {
        Some(s) => s,
        None => return 1,
    };
    let data = match bytes.get(start..) {
        Some(d) => d,
        None => return 1,
    };
    let little = data.get(..2) == Some(b"II");
    let u16_at = |at: usize| -> Option<u16> {
        let b: [u8; 2] = data.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Option<u32> {
        let b: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let offset = match u32_at(4) {
        Some(n) if n < 65536 => n as usize,
        _ => return 1,
    };
    let count = u16_at(offset).unwrap_or(0).min(256) as usize;
    for n in 0..count {
        let at = offset + 2 + n * 12;
        if u16_at(at) == Some(0x112) && u16_at(at + 2) == Some(3) && u32_at(at + 4) == Some(1) {
            return u16_at(at + 8).filter(|n| (1..=8).contains(n)).unwrap_or(1);
        }
    }
    1
}

/// Additive upload headers opt captures/derivatives into Interpret retention.
/// Existing uploads without these headers keep their independent Files lifecycle.
pub async fn check_upload_headers(
    db: &PgPool,
    headers: &axum::http::HeaderMap,
    user: &str,
) -> Result<Option<(Uuid, String)>> {
    let sid = headers.get("x-allternit-interpret-session");
    let role = headers.get("x-allternit-interpret-role");
    if sid.is_none() && role.is_none() {
        return Ok(None);
    }
    let sid = sid
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or_else(|| bad("Interpret upload requires a session UUID header."))?;
    let role = role
        .and_then(|v| v.to_str().ok())
        .filter(|s| matches!(*s, "capture" | "derivative"))
        .ok_or_else(|| bad("Interpret upload role must be capture or derivative."))?;
    let actor = super::agency::authorize_session(db, headers, sid).await?;
    if actor != user {
        return Err(missing());
    }
    super::store::access(db, sid, user).await?;
    Ok(Some((sid, role.to_string())))
}
pub async fn register_upload(
    db: &PgPool,
    file: Uuid,
    user: &str,
    sid: Uuid,
    role: &str,
    object_key: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO interpret_uploads(file_id,session_id,owner_user_id,role,object_key) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(file)
    .bind(sid)
    .bind(user)
    .bind(role)
    .bind(object_key)
    .execute(db)
    .await?;
    Ok(())
}
pub async fn require_capture(db: &PgPool, sid: Uuid, user: &str, file: Uuid) -> Result<()> {
    let present:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_uploads WHERE file_id=$1 AND session_id=$2 AND owner_user_id=$3 AND expires_at>now())").bind(file).bind(sid).bind(user).fetch_one(db).await?;
    if !present {
        return Err(bad("Upload this recording or derivative using the Interpret session/role headers so its retention can be enforced."));
    }
    Ok(())
}

pub async fn verify_upload_completion(db: &PgPool, file: Uuid) -> Result<()> {
    // Independent Files uploads predate this additive migration. With neither
    // table installed, Interpret could not have admitted a managed upload.
    // A partial schema is an error, never permission to bypass a tombstone.
    let (uploads,tombstones):(bool,bool)=sqlx::query_as("SELECT to_regclass('interpret_uploads') IS NOT NULL,to_regclass('interpret_upload_tombstones') IS NOT NULL").fetch_one(db).await?;
    if !uploads && !tombstones {
        return Ok(());
    }
    if !uploads || !tombstones {
        return Err(Error::new(
            503,
            "storage-unavailable",
            "Interpret retention migration is incomplete.",
        ));
    }
    let denied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_upload_tombstones WHERE file_id=$1) OR EXISTS(SELECT 1 FROM interpret_uploads u LEFT JOIN interpret_sessions s ON s.id=u.session_id WHERE u.file_id=$1 AND (u.expires_at<=now() OR s.deleted_at IS NOT NULL OR s.id IS NULL))").bind(file).fetch_one(db).await?;
    if denied {
        return Err(Error::new(
            410,
            "context-expired",
            "This Interpret upload was deleted or expired; it cannot be completed again.",
        ));
    }
    Ok(())
}
