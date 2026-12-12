use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
pub struct Error {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub retry: bool,
    pub known_rejected: bool,
}
impl Error {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry: false,
            known_rejected: false,
        }
    }
    pub fn value(&self) -> Value {
        json!({"code":self.code,"message":self.message,"requestId":Uuid::new_v4(),"retryable":self.retry})
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(self.value()),
        )
            .into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(_: sqlx::Error) -> Self {
        Self::new(
            503,
            "storage-unavailable",
            "Interpret storage could not complete the operation.",
        )
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        bad("Invalid Interpret JSON.")
    }
}
pub fn bad(msg: impl Into<String>) -> Error {
    let mut e = Error::new(422, "invalid-request", msg);
    e.known_rejected = true;
    e
}
pub fn missing() -> Error {
    Error::new(404, "not-found", "Interpret resource not found.")
}
pub fn unavailable() -> Error {
    Error::new(
        503,
        "provider-unconfigured",
        "Managed Interpret provider is not configured.",
    )
}
pub fn hash(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
pub fn secret() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}
pub fn id(v: &Value, key: &str) -> Result<Uuid> {
    v[key]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| bad(format!("Invalid {key}.")))
}
pub fn strv<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or_else(|| bad(format!("Missing {k}.")))
}
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
pub const LANGS: [&str; 6] = ["so", "en", "am", "om", "ar", "es"];
pub fn lang(s: &str) -> Result<()> {
    if LANGS.contains(&s) {
        Ok(())
    } else {
        Err(Error::new(
            422,
            "language-unsupported",
            "Choose so, en, am, om, ar or es.",
        ))
    }
}
pub fn track(s: &str) -> Result<()> {
    if s == "a" || s == "b" {
        Ok(())
    } else {
        Err(bad("Invalid track."))
    }
}
pub fn limits() -> Value {
    json!({"jsonBytes":65536,"textChars":8000,"resultChars":16000,"contextsPerSession":20,"contextsPerTurn":4,"framesPerVideo":6,"documentBytes":20971520,"documentPages":4,"imageBytes":10485760,"imageLongEdgePx":2048,"videoBytes":104857600,"videoDurationMs":120000,"audioBytes":4194304,"utteranceMs":30000,"pcmRateHz":16000,"pcmChannels":1,"pcmBits":16,"audioChunkMs":100,"maxAudioChunkMs":200,"pendingTurnsPerTrack":2,"activeSessionsPerOwner":2,"ticketTtlSeconds":60,"inviteTtlSeconds":300,"sessionRetentionDays":30,"rawAudioRetentionHours":24,"pageSize":50,"maxEventsPage":200,"maxSpeechChunkBytes":65536})
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackSpec {
    pub track: String,
    pub source_language: String,
    pub target_language: String,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_mode: Option<String>,
    pub mode: String,
    pub preferred_language: String,
    pub tracks: Vec<TrackSpec>,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Frame {
    pub file_id: Uuid,
    pub at_ms: u64,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum VideoAudio {
    Present {
        #[serde(rename = "fileId")]
        file_id: Uuid,
        #[serde(rename = "startMs")]
        start_ms: u64,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
        language: String,
    },
    Absent,
    Unavailable,
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddContext {
    Document {
        #[serde(rename = "fileId")]
        file_id: Uuid,
    },
    Text {
        #[serde(rename = "fileId")]
        file_id: Uuid,
    },
    Image {
        #[serde(rename = "fileId")]
        file_id: Uuid,
    },
    Video {
        #[serde(rename = "fileId")]
        file_id: Uuid,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
        frames: Vec<Frame>,
        audio: VideoAudio,
    },
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurnInput {
    Text {
        text: String,
    },
    Audio {
        #[serde(rename = "fileId")]
        file_id: Uuid,
        language: String,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
    },
    Live {
        #[serde(rename = "utteranceId")]
        utterance_id: Uuid,
    },
}
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateTurn {
    pub operation: String,
    pub track: String,
    pub target_language: String,
    pub context_ids: Vec<Uuid>,
    pub input: Option<TurnInput>,
    pub parent_turn_id: Option<Uuid>,
    pub speech: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionRequest {
    pub track: String,
    pub after_seq: i64,
    pub take_over: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Join {
    pub invite_id: Uuid,
    pub secret: String,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageQuery {
    pub cursor: Option<String>,
    pub limit: Option<i64>,
    pub after_seq: Option<i64>,
}
impl PageQuery {
    pub fn limit(&self, max: i64) -> Result<i64> {
        let n = self.limit.unwrap_or(50);
        if n < 1 || n > max {
            Err(bad("Invalid page limit."))
        } else {
            Ok(n)
        }
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Interrupt {
    pub epoch: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteRequest {
    pub track: String,
}

/// Stable replay without storing bearer material. The per-deployment secret
/// stays only in server env; purpose/UUID/principal bind the derived token.
pub fn derived_ticket(purpose: &str, id: Uuid, user: &str) -> Result<String> {
    use hmac::{Hmac, Mac};
    let key = std::env::var("ALLTERNIT_INTERPRET_TICKET_SECRET")
        .ok()
        .filter(|s| s.as_bytes().len() >= 32)
        .ok_or_else(|| {
            Error::new(
                503,
                "provider-unconfigured",
                "Interpret ticket signing requires a server secret of at least 32 bytes.",
            )
        })?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| unavailable())?;
    mac.update(format!("interpret-v1:{purpose}:{id}:{user}").as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}
