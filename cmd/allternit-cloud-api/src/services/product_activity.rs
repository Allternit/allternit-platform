//! Product activity: the allow-list of client events, value checks, storage,
//! the per-user rate limit, the usage prefs and the email unsubscribe token.
//!
//! Contract: handoffs/admin-console-split-2026-12-04/CONTRACT.md (workspace),
//! sections 1-4 and 6. Events carry names, counts and fixed ids only: any
//! event name or prop key outside [`allowed_props`] is dropped, and so is any
//! value that is not a short lowercase id, an integer or a boolean.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::Sha256;
use sqlx::PgPool;

use crate::middleware::rate_limit::{RateLimitConfig, RateLimiter};

/// Most events one request may carry.
pub const MAX_BATCH: usize = 50;
/// Most events stored per user per hour (contract §2).
pub const EVENTS_PER_HOUR: u32 = 600;
/// Longest string prop value.
pub const MAX_VALUE_LEN: usize = 64;
/// Longest stored `app_version`.
pub const MAX_APP_VERSION_LEN: usize = 32;
/// Secret behind the unsubscribe token (contract §6).
pub const UNSUBSCRIBE_SECRET_ENV: &str = "ALLTERNIT_EMAIL_UNSUBSCRIBE_SECRET";

/// Every client surface (contract §2).
pub const SURFACES: &[&str] = &["desktop", "web", "phone_web", "pwa", "ios", "android", "gizzi"];

/// The event catalog (contract §3): event name → allowed prop keys.
pub fn allowed_props(event: &str) -> Option<&'static [&'static str]> {
    Some(match event {
        "signed_in" | "app.opened" | "phone.linked" | "meeting.joined" => &[],
        "onboarding.step" | "onboarding.skipped" => &["step"],
        "chat.sent" => &["model_id", "count"],
        "model.switched" => &["model_id"],
        "attachment.added" | "computer.started" | "artifact.created" => &["kind"],
        "bot.created" | "routine.created" => &["template_id"],
        "bot.run" => &["template_id", "count"],
        "approval.answered" => &["decision"],
        "code.session_started" => &["harness"],
        "gizzi.command" => &["command"],
        "aci.task_run" | "voice.session" => &["count"],
        "connector.connected" => &["connector_id"],
        "connector.failed" => &["connector_id", "error_code"],
        "plan.viewed" | "checkout.started" => &["plan_id"],
        "limit.reached" => &["limit_id"],
        "error.shown" => &["error_code"],
        "deeplink.opened" => &["link", "target_id"],
        _ => return None,
    })
}

/// Props an event is dropped without (contract §3, "required").
fn required_props(event: &str) -> &'static [&'static str] {
    match event {
        "onboarding.step" => &["step"],
        "error.shown" => &["error_code"],
        _ => &[],
    }
}

/// A short lowercase id: 1-64 chars of `[a-z0-9._:-]` (contract §1).
pub fn is_short_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_VALUE_LEN
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// A prop value we keep: a short id, an integer or a boolean. Anything else
/// (free text, floats, arrays, objects, null) is dropped.
fn clean_value(value: &Value) -> Option<Value> {
    match value {
        Value::Bool(_) => Some(value.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(value.clone()),
        Value::String(s) if is_short_id(s) => Some(value.clone()),
        _ => None,
    }
}

/// The request body of `POST /api/v1/activity`.
#[derive(Debug, Deserialize)]
pub struct ActivityBatch {
    pub surface: String,
    #[serde(default)]
    pub app_version: Option<String>,
    pub events: Vec<Value>,
}

/// One event that passed the allow-list, ready to store.
#[derive(Debug, Clone, PartialEq)]
pub struct CleanEvent {
    pub event: String,
    pub props: Map<String, Value>,
    pub occurred_at: DateTime<Utc>,
}

/// Why a batch is refused with 400 (the body shape, never one event).
#[derive(Debug, PartialEq)]
pub enum BatchError {
    UnknownSurface,
    TooMany,
}

impl std::fmt::Display for BatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BatchError::UnknownSurface => write!(f, "surface must be one of {}", SURFACES.join(", ")),
            BatchError::TooMany => write!(f, "at most {MAX_BATCH} events per request"),
        }
    }
}

/// The checked batch: surface, app version and the events that are kept.
#[derive(Debug)]
pub struct CleanBatch {
    pub surface: String,
    pub app_version: Option<String>,
    pub events: Vec<CleanEvent>,
}

/// Applies the allow-list. Unknown events, malformed events and events
/// missing a required prop are dropped; unknown prop keys and bad values are
/// dropped from the events that stay. `at` in the future (over 5 min) or
/// missing becomes `now`; an `at` that does not parse drops the event.
pub fn clean_batch(batch: ActivityBatch, now: DateTime<Utc>) -> Result<CleanBatch, BatchError> {
    if !SURFACES.contains(&batch.surface.as_str()) {
        return Err(BatchError::UnknownSurface);
    }
    if batch.events.len() > MAX_BATCH {
        return Err(BatchError::TooMany);
    }
    let app_version = batch.app_version.and_then(|v| {
        let v = v.trim().to_string();
        let ok = !v.is_empty()
            && v.len() <= MAX_APP_VERSION_LEN
            && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'));
        ok.then_some(v)
    });
    let events = batch.events.iter().filter_map(|raw| clean_event(raw, now)).collect();
    Ok(CleanBatch { surface: batch.surface, app_version, events })
}

fn clean_event(raw: &Value, now: DateTime<Utc>) -> Option<CleanEvent> {
    let event = raw.get("event")?.as_str()?;
    let keys = allowed_props(event)?;
    let occurred_at = match raw.get("at") {
        None | Some(Value::Null) => now,
        Some(Value::String(at)) => DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc),
        Some(_) => return None,
    };
    let occurred_at = if occurred_at > now + Duration::minutes(5) { now } else { occurred_at };
    let mut props = Map::new();
    if let Some(Value::Object(given)) = raw.get("props") {
        for (key, value) in given {
            if keys.contains(&key.as_str()) {
                if let Some(value) = clean_value(value) {
                    props.insert(key.clone(), value);
                }
            }
        }
    }
    if required_props(event).iter().any(|key| !props.contains_key(*key)) {
        return None;
    }
    Some(CleanEvent { event: event.to_string(), props, occurred_at })
}

/// One fixed one-hour window per user (key `activity:<user id>`), counted per
/// stored event. Process-wide like the open-lane limiter.
fn limiter() -> &'static RateLimiter {
    static LIMITER: std::sync::OnceLock<RateLimiter> = std::sync::OnceLock::new();
    LIMITER.get_or_init(|| {
        RateLimiter::new(RateLimitConfig {
            requests_per_minute: EVENTS_PER_HOUR,
            window: std::time::Duration::from_secs(3600),
        })
    })
}

/// Counts `events` against the user's hourly allowance. `Err(seconds)` = over
/// the limit, retry after that many seconds; nothing should be stored.
pub async fn take_allowance(user_id: &str, events: usize) -> Result<(), u64> {
    let limiter = limiter();
    let key = format!("activity:{user_id}");
    for _ in 0..events {
        if let Err(info) = limiter.check_with_limit(&key, EVENTS_PER_HOUR).await {
            return Err(info.reset_after.as_secs().max(1));
        }
    }
    Ok(())
}

/// Stores the events and moves the user's `last_active_at` / `last_surface`
/// forward. Returns how many rows were written.
pub async fn insert_events(db: &PgPool, user_id: &str, batch: &CleanBatch) -> Result<u64, sqlx::Error> {
    if batch.events.is_empty() {
        return Ok(0);
    }
    let names: Vec<String> = batch.events.iter().map(|e| e.event.clone()).collect();
    let props: Vec<String> = batch.events.iter().map(|e| Value::Object(e.props.clone()).to_string()).collect();
    let times: Vec<DateTime<Utc>> = batch.events.iter().map(|e| e.occurred_at).collect();
    let mut tx = db.begin().await?;
    let written = sqlx::query(
        "INSERT INTO product_activity (user_id, event, surface, app_version, props, occurred_at) \
         SELECT $1, t.event, $2, $3, t.props::jsonb, t.occurred_at \
         FROM UNNEST($4::text[], $5::text[], $6::timestamptz[]) AS t(event, props, occurred_at)",
    )
    .bind(user_id)
    .bind(&batch.surface)
    .bind(&batch.app_version)
    .bind(&names)
    .bind(&props)
    .bind(&times)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let latest = times.iter().max().copied().unwrap_or_else(Utc::now);
    sqlx::query(
        "INSERT INTO user_activity_rollup (user_id, last_active_at, last_surface, updated_at) \
         VALUES ($1, $2, $3, now()) \
         ON CONFLICT (user_id) DO UPDATE SET \
           last_surface = CASE WHEN user_activity_rollup.last_active_at IS NULL \
                                 OR EXCLUDED.last_active_at >= user_activity_rollup.last_active_at \
                               THEN EXCLUDED.last_surface ELSE user_activity_rollup.last_surface END, \
           last_active_at = GREATEST(user_activity_rollup.last_active_at, EXCLUDED.last_active_at), \
           updated_at = now()",
    )
    .bind(user_id)
    .bind(latest)
    .bind(&batch.surface)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(written)
}

/// The two switches (contract §4). No row = both on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct UsagePrefs {
    pub share_usage: bool,
    pub tips_email: bool,
}

impl Default for UsagePrefs {
    fn default() -> Self {
        Self { share_usage: true, tips_email: true }
    }
}

pub async fn get_prefs(db: &PgPool, user_id: &str) -> Result<UsagePrefs, sqlx::Error> {
    let row: Option<(bool, bool)> =
        sqlx::query_as("SELECT share_usage, tips_email FROM user_usage_prefs WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(share_usage, tips_email)| UsagePrefs { share_usage, tips_email }).unwrap_or_default())
}

/// Sets either switch or both; a `None` keeps the stored (or default) value.
pub async fn set_prefs(
    db: &PgPool,
    user_id: &str,
    share_usage: Option<bool>,
    tips_email: Option<bool>,
) -> Result<UsagePrefs, sqlx::Error> {
    let (share_usage, tips_email): (bool, bool) = sqlx::query_as(
        "INSERT INTO user_usage_prefs (user_id, share_usage, tips_email, updated_at) \
         VALUES ($1, COALESCE($2, true), COALESCE($3, true), now()) \
         ON CONFLICT (user_id) DO UPDATE SET \
           share_usage = COALESCE($2, user_usage_prefs.share_usage), \
           tips_email = COALESCE($3, user_usage_prefs.tips_email), \
           updated_at = now() \
         RETURNING share_usage, tips_email",
    )
    .bind(user_id)
    .bind(share_usage)
    .bind(tips_email)
    .fetch_one(db)
    .await?;
    Ok(UsagePrefs { share_usage, tips_email })
}

type HmacSha256 = Hmac<Sha256>;

fn email_mac(secret: &str, payload: &str) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac takes any key length");
    mac.update(payload.as_bytes());
    mac
}

/// The configured secret behind every email link token, when set and non-empty.
pub fn unsubscribe_secret() -> Option<String> {
    std::env::var(UNSUBSCRIBE_SECRET_ENV).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// An email link token over any payload (contract §6):
/// `base64url(payload) + "." + base64url(HMAC-SHA256(payload, secret))`.
pub fn sign_email_token(secret: &str, payload: &str) -> String {
    let sig = email_mac(secret, payload).finalize().into_bytes();
    format!("{}.{}", URL_SAFE_NO_PAD.encode(payload), URL_SAFE_NO_PAD.encode(sig))
}

/// The payload a token was signed over, or `None` when it is malformed or the
/// signature does not match (constant-time compare).
pub fn verify_email_token(secret: &str, token: &str) -> Option<String> {
    let (payload_part, sig_part) = token.trim().split_once('.')?;
    let payload = String::from_utf8(URL_SAFE_NO_PAD.decode(payload_part).ok()?).ok()?;
    if payload.is_empty() {
        return None;
    }
    let sig = URL_SAFE_NO_PAD.decode(sig_part).ok()?;
    email_mac(secret, &payload).verify_slice(&sig).ok()?;
    Some(payload)
}

// The three kinds sign different payload shapes, so one kind's token never
// works as another's: unsubscribe = the bare user id (Clerk ids hold no ':'),
// newsletter = `newsletter:<user id>`, survey = `<user id>:<survey id>`.

/// Unsubscribe link token (contract §6): payload = the user id.
pub fn unsubscribe_token(secret: &str, user_id: &str) -> String {
    sign_email_token(secret, user_id)
}

/// The user an unsubscribe token names.
pub fn verify_unsubscribe_token(secret: &str, token: &str) -> Option<String> {
    verify_email_token(secret, token).filter(|user_id| !user_id.contains(':'))
}

const NEWSLETTER_PREFIX: &str = "newsletter:";

/// Newsletter opt-in link token (contract §10): payload = `newsletter:<user id>`.
pub fn newsletter_token(secret: &str, user_id: &str) -> String {
    sign_email_token(secret, &format!("{NEWSLETTER_PREFIX}{user_id}"))
}

/// The user a newsletter opt-in token names.
pub fn verify_newsletter_token(secret: &str, token: &str) -> Option<String> {
    let payload = verify_email_token(secret, token)?;
    let user_id = payload.strip_prefix(NEWSLETTER_PREFIX)?;
    (!user_id.is_empty() && !user_id.contains(':')).then(|| user_id.to_string())
}

/// Survey link token (contract §10): payload = `<user id>:<survey id>`.
pub fn survey_token(secret: &str, user_id: &str, survey_id: &str) -> String {
    sign_email_token(secret, &format!("{user_id}:{survey_id}"))
}

/// `(user id, survey id)` a survey token names.
pub fn verify_survey_token(secret: &str, token: &str) -> Option<(String, String)> {
    let payload = verify_email_token(secret, token)?;
    let (user_id, survey_id) = payload.split_once(':')?;
    if user_id.is_empty() || survey_id.is_empty() || user_id == NEWSLETTER_PREFIX.trim_end_matches(':') {
        return None;
    }
    Some((user_id.to_string(), survey_id.to_string()))
}

/// Unsubscribe (contract §6, §10): tips email and the newsletter both off.
pub async fn unsubscribe_marketing(db: &PgPool, user_id: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO user_usage_prefs (user_id, tips_email, newsletter, updated_at) VALUES ($1, false, false, now()) \
         ON CONFLICT (user_id) DO UPDATE SET tips_email = false, newsletter = false, updated_at = now()",
    )
    .bind(user_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Newsletter opt-in (contract §10). The first opt-in time is kept.
pub async fn opt_in_newsletter(db: &PgPool, user_id: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO user_usage_prefs (user_id, newsletter, newsletter_opted_in_at, updated_at) \
         VALUES ($1, true, now(), now()) \
         ON CONFLICT (user_id) DO UPDATE SET newsletter = true, \
           newsletter_opted_in_at = COALESCE(user_usage_prefs.newsletter_opted_in_at, now()), updated_at = now()",
    )
    .bind(user_id)
    .execute(db)
    .await?;
    Ok(())
}

/// Whether the person opted in to the newsletter (no row = no).
pub async fn newsletter_on(db: &PgPool, user_id: &str) -> Result<bool, sqlx::Error> {
    let row: Option<(bool,)> = sqlx::query_as("SELECT newsletter FROM user_usage_prefs WHERE user_id = $1")
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    Ok(row.is_some_and(|(on,)| on))
}

/// `{event, count}` (admin customers and segments).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventCount {
    pub event: String,
    pub count: i64,
}

/// The `n` biggest entries of a `counts_7d` object (`{"<event>": <count>}`),
/// highest first, ties by name. Non-integer values are skipped.
pub fn top_events(counts: &Value, n: usize) -> Vec<EventCount> {
    let mut list: Vec<EventCount> = counts
        .as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(event, count)| Some(EventCount { event: event.clone(), count: count.as_i64()? }))
                .filter(|e| e.count > 0)
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.event.cmp(&b.event)));
    list.truncate(n);
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unsubscribe_token_round_trips_and_rejects_tampering() {
        let token = unsubscribe_token("s3cret", "user_2abc");
        assert_eq!(verify_unsubscribe_token("s3cret", &token).as_deref(), Some("user_2abc"));

        // Another user's id with this signature, a changed signature, the
        // wrong secret and junk are all refused.
        let (_, sig) = token.split_once('.').unwrap();
        let swapped = format!("{}.{sig}", URL_SAFE_NO_PAD.encode("user_other"));
        assert_eq!(verify_unsubscribe_token("s3cret", &swapped), None);
        let mut bad_sig = token.clone();
        let last = bad_sig.pop().unwrap();
        bad_sig.push(if last == 'A' { 'B' } else { 'A' });
        assert_eq!(verify_unsubscribe_token("s3cret", &bad_sig), None);
        assert_eq!(verify_unsubscribe_token("other", &token), None);
        assert_eq!(verify_unsubscribe_token("s3cret", "no-dot"), None);
        assert_eq!(verify_unsubscribe_token("s3cret", ".abc"), None);
    }

    #[test]
    fn one_token_kind_never_works_as_another() {
        let news = newsletter_token("k", "user_2abc");
        let survey = survey_token("k", "user_2abc", "thanks-2026-12");
        let unsub = unsubscribe_token("k", "user_2abc");
        assert_eq!(verify_newsletter_token("k", &news).as_deref(), Some("user_2abc"));
        assert_eq!(
            verify_survey_token("k", &survey),
            Some(("user_2abc".to_string(), "thanks-2026-12".to_string()))
        );
        assert_eq!(verify_unsubscribe_token("k", &news), None);
        assert_eq!(verify_unsubscribe_token("k", &survey), None);
        assert_eq!(verify_newsletter_token("k", &unsub), None);
        assert_eq!(verify_newsletter_token("k", &survey), None);
        assert_eq!(verify_survey_token("k", &unsub), None);
        assert_eq!(verify_survey_token("k", &news), None);
    }

    #[test]
    fn batch_keeps_only_catalog_events_and_prop_keys() {
        let now = Utc::now();
        let batch: ActivityBatch = serde_json::from_value(json!({
            "surface": "ios",
            "app_version": "1.0.7",
            "events": [
                { "event": "chat.sent", "at": "2026-12-04T17:01:02Z",
                  "props": { "model_id": "claude-sonnet-5-5", "count": 1, "message": "hello there" } },
                { "event": "secret.unknown", "props": { "count": 1 } },
                { "event": "attachment.added", "props": { "kind": "My Taxes.pdf" } },
                { "event": "onboarding.step", "props": {} },
                { "event": "error.shown", "props": { "error_code": "e429", "count": 1.5 } },
                "not an object",
                { "event": "app.opened", "at": "yesterday" }
            ]
        }))
        .unwrap();
        let clean = clean_batch(batch, now).unwrap();
        let kept: Vec<(&str, Value)> =
            clean.events.iter().map(|e| (e.event.as_str(), Value::Object(e.props.clone()))).collect();
        assert_eq!(
            kept,
            vec![
                ("chat.sent", json!({ "model_id": "claude-sonnet-5-5", "count": 1 })),
                // A file name is not a short id: the value goes, the event stays.
                ("attachment.added", json!({})),
                ("error.shown", json!({ "error_code": "e429" })),
            ]
        );
        assert_eq!(clean.app_version.as_deref(), Some("1.0.7"));

        let bad_surface: ActivityBatch = serde_json::from_value(json!({ "surface": "fridge", "events": [] })).unwrap();
        assert_eq!(clean_batch(bad_surface, now).unwrap_err(), BatchError::UnknownSurface);
        let too_many: ActivityBatch = serde_json::from_value(json!({
            "surface": "web", "events": vec![json!({ "event": "app.opened" }); MAX_BATCH + 1]
        }))
        .unwrap();
        assert_eq!(clean_batch(too_many, now).unwrap_err(), BatchError::TooMany);
    }

    #[test]
    fn top_events_takes_the_biggest_three() {
        let counts = json!({ "chat.sent": 40, "bot.run": 3, "app.opened": 12, "model.switched": 3, "x": "nope" });
        assert_eq!(
            top_events(&counts, 3),
            vec![
                EventCount { event: "chat.sent".into(), count: 40 },
                EventCount { event: "app.opened".into(), count: 12 },
                EventCount { event: "bot.run".into(), count: 3 },
            ]
        );
        assert!(top_events(&Value::Null, 3).is_empty());
    }
}
