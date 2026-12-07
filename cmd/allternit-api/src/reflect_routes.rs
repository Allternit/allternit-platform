//! Reflect (`/api/v1/reflect`): "your time with Gizzi" stats for Settings ›
//! Memory › Reflect. Stats are computed here from the signed-in user's own
//! rows in `llm_usage_events` (no migration); the narrative is written and
//! stored by the user's engine (gizzi-code `/reflect`, under the memory
//! drive's `reflections/` folder) and only forwarded through this API.
//!
//! Scope: a conversation is one `gizzi_session_id` with at least one metered
//! or reported model call (Allternit Cloud chats and every gizzi-code chat
//! that reports into the ledger). A "message" is one such call. Chats that
//! never reach the ledger are not counted.
//!
//! Time spent (estimate): within one conversation, sort the call timestamps;
//! every gap of at most [`IDLE_GAP_SECS`] counts in full (the user was still
//! in the chat), a longer gap counts as zero (they left), and each
//! conversation adds [`TAIL_SECS`] for the last reply being read. It is an
//! estimate from timestamps, not a stopwatch.
//!
//! ENGINE CONTRACT (built in gizzi-code, step 2C8). All calls go to
//! `{TERMINAL_SERVER_URL}/reflect*`:
//!   GET    /reflect?period=30d            -> {"reflection": null | {"period","text","topics":[{"label","percent"}],"generated_at"}}
//!   POST   /reflect/generate  {period, tz_offset_minutes, stats, series, inputs:{by_bot[],by_surface[]}}
//!                                         -> {"reflection": {...as above}}
//!   DELETE /reflect                       -> {"deleted": <count>}
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Extension, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{Datelike, Duration as Dur, NaiveDate, NaiveDateTime, Timelike, Utc};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::AppState;

/// Gaps longer than this inside a conversation count as zero time.
pub const IDLE_GAP_SECS: i64 = 10 * 60;
/// Credit for the last reply of each conversation.
pub const TAIL_SECS: i64 = 30;

pub fn reflect_router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/reflect", get(get_reflect).delete(delete_reflect))
        .route("/reflect/generate", axum::routing::post(generate_reflect))
}

#[derive(Debug, Deserialize)]
struct ReflectQuery {
    period: Option<String>,
    tz_offset_minutes: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct GenerateBody {
    period: Option<String>,
    tz_offset_minutes: Option<i32>,
}

fn parse_period(raw: Option<&str>) -> Result<i64, Response> {
    match raw.unwrap_or("30d") {
        "30d" => Ok(30),
        "90d" => Ok(90),
        "365d" => Ok(365),
        _ => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_period", "message": "period is one of 30d, 90d, 365d."})),
        )
            .into_response()),
    }
}

fn parse_ts(raw: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
        .ok()
        .or_else(|| chrono::DateTime::parse_from_rfc3339(raw).ok().map(|d| d.naive_utc()))
        .or_else(|| NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f").ok())
}

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Pure stats from `(session_id, created_at UTC)` rows. `today` is the
/// viewer's local date; `tz_offset_minutes` shifts the UTC stamps to local.
pub fn compute(rows: &[(String, String)], today: NaiveDate, days: i64, tz_offset_minutes: i32) -> Value {
    let first = today - Dur::days(days - 1);
    let day_list: Vec<NaiveDate> = (0..days).map(|i| first + Dur::days(i)).collect();
    // session -> sorted local timestamps inside the period
    let mut sessions: BTreeMap<&str, Vec<NaiveDateTime>> = BTreeMap::new();
    for (sid, at) in rows {
        let Some(utc) = parse_ts(at) else { continue };
        let local = utc + Dur::minutes(tz_offset_minutes as i64);
        if local.date() < first || local.date() > today {
            continue;
        }
        sessions.entry(sid.as_str()).or_default().push(local);
    }
    let mut conv_per_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    let mut msgs_per_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    let mut secs_per_day: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    let mut hour_calls = [0i64; 24];
    let mut weekday_convs = [0i64; 7];
    let mut active: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut total_secs = 0i64;
    for stamps in sessions.values_mut() {
        stamps.sort();
        let start_day = stamps[0].date();
        *conv_per_day.entry(start_day).or_default() += 1;
        weekday_convs[start_day.weekday().num_days_from_monday() as usize] += 1;
        for t in stamps.iter() {
            *msgs_per_day.entry(t.date()).or_default() += 1;
            hour_calls[t.hour() as usize] += 1;
            active.insert(t.date());
        }
        for w in stamps.windows(2) {
            let gap = (w[1] - w[0]).num_seconds();
            if gap <= IDLE_GAP_SECS {
                *secs_per_day.entry(w[0].date()).or_default() += gap;
                total_secs += gap;
            }
        }
        let last_day = stamps[stamps.len() - 1].date();
        *secs_per_day.entry(last_day).or_default() += TAIL_SECS;
        total_secs += TAIL_SECS;
    }
    let conversations = sessions.len() as i64;
    let most_active_day = if conversations == 0 {
        Value::Null
    } else {
        let (i, _) = weekday_convs.iter().enumerate().max_by_key(|(i, c)| (**c, std::cmp::Reverse(*i))).unwrap();
        json!(WEEKDAYS[i])
    };
    let peak_hour = if conversations == 0 {
        Value::Null
    } else {
        let (h, _) = hour_calls.iter().enumerate().max_by_key(|(h, c)| (**c, std::cmp::Reverse(*h))).unwrap();
        json!(h)
    };
    let series = |f: &dyn Fn(NaiveDate) -> f64| -> Vec<Value> {
        day_list.iter().map(|d| json!({"day": d.to_string(), "value": f(*d)})).collect()
    };
    json!({
        "stats": {
            "most_active_day": most_active_day,
            "peak_hour": peak_hour,
            "conversations": conversations,
            "days_active": active.len(),
            "days_in_period": days,
            "time_spent_estimate_minutes": (total_secs as f64 / 60.0).round() as i64,
        },
        "series": {
            "conversations_per_day": series(&|d| *conv_per_day.get(&d).unwrap_or(&0) as f64),
            "messages_per_conversation": series(&|d| {
                let c = *conv_per_day.get(&d).unwrap_or(&0);
                if c == 0 { 0.0 } else { ((*msgs_per_day.get(&d).unwrap_or(&0) as f64 / c as f64) * 10.0).round() / 10.0 }
            }),
            "time_spent_per_day": series(&|d| (*secs_per_day.get(&d).unwrap_or(&0) as f64 / 60.0).round()),
        },
    })
}

struct Loaded {
    stats: Value,
    by_bot: Value,
    by_surface: Value,
}

async fn load(state: &Arc<AppState>, user_id: String, days: i64, tz: i32) -> Result<Loaded, Response> {
    let db = state.db.clone();
    let tz = tz.clamp(-14 * 60, 14 * 60);
    let res = tokio::task::spawn_blocking(move || -> rusqlite::Result<Loaded> {
        let conn = db.connect()?;
        let today = (Utc::now().naive_utc() + Dur::minutes(tz as i64)).date();
        // Pad one day each side in UTC; compute() trims to the local calendar.
        let start = (today - Dur::days(days)).format("%Y-%m-%d").to_string();
        let end = (today + Dur::days(2)).format("%Y-%m-%d").to_string();
        let mut stmt = conn.prepare(
            "SELECT gizzi_session_id, created_at FROM llm_usage_events
             WHERE user_id = ?1 AND gizzi_session_id IS NOT NULL AND gizzi_session_id != ''
               AND status != 'in_progress' AND created_at >= ?2 AND created_at < ?3",
        )?;
        let rows = stmt
            .query_map(params![user_id, start, end], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = compute(&rows, today, days, tz);
        let group = |dim: &str| -> rusqlite::Result<Value> {
            let sql = match dim {
                "bot" => "COALESCE((SELECT json_extract(m.metadata, '$.agentId') FROM session_metadata m WHERE m.session_id = e.gizzi_session_id), '')",
                _ => "COALESCE(e.surface, 'api')",
            };
            let mut s = conn.prepare(&format!(
                "SELECT {sql} AS k, COUNT(DISTINCT e.gizzi_session_id) FROM llm_usage_events e
                 WHERE e.user_id = ?1 AND e.gizzi_session_id IS NOT NULL AND e.gizzi_session_id != ''
                   AND e.status != 'in_progress' AND e.created_at >= ?2 AND e.created_at < ?3
                 GROUP BY k ORDER BY 2 DESC LIMIT 12"
            ))?;
            let v = s
                .query_map(params![user_id, start, end], |r| Ok(json!({"key": r.get::<_, String>(0)?, "conversations": r.get::<_, i64>(1)?})))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Value::Array(v))
        };
        let by_bot = group("bot")?;
        let by_surface = group("surface")?;
        let stats = std::mem::take(&mut out);
        Ok(Loaded { stats, by_bot, by_surface })
    })
    .await;
    match res {
        Ok(Ok(l)) => Ok(l),
        Ok(Err(e)) => {
            tracing::warn!("reflect db error: {e}");
            Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "db_error", "message": "Reflect is unavailable. Retry later."}))).into_response())
        }
        Err(_) => Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "task_join_error"}))).into_response()),
    }
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized", "message": "Sign in to see your Reflect."}))).into_response()
}

fn no_engine() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"error": "no_engine", "message": "Connect Gizzi on a computer to write your reflection."})),
    )
        .into_response()
}

/// Call the user's engine. `Err(response)` is 503 no_engine when it cannot be
/// reached or answers 503, 502 when it answers with any other error.
async fn engine(headers: &HeaderMap, method: reqwest::Method, path: &str, body: Option<Value>, secs: u64) -> Result<Value, Response> {
    let client = crate::agent_session_routes::gizzi_client(headers);
    let mut req = client
        .request(method, format!("{}{path}", crate::v1_routes::gizzi_base()))
        .timeout(Duration::from_secs(secs));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.map_err(|_| no_engine())?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    // The engine answers 503 {error:"no_engine"} when it has no model to write
    // with; pass that through so clients show "connect Gizzi", not a 502.
    if status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
        return Err(no_engine());
    }
    if !status.is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({"error": "engine_error", "message": "The engine could not complete that.", "status": status.as_u16()})),
        )
            .into_response());
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn get_reflect(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Query(q): Query<ReflectQuery>,
) -> Response {
    if user.user_id.is_empty() {
        return unauthorized();
    }
    let period = q.period.clone().unwrap_or_else(|| "30d".into());
    let days = match parse_period(Some(&period)) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let loaded = match load(&state, user.user_id, days, q.tz_offset_minutes.unwrap_or(0)).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    // The narrative is optional: no engine just means none stored/readable.
    let reflection = engine(&headers, reqwest::Method::GET, &format!("/reflect?period={period}"), None, 5)
        .await
        .ok()
        .and_then(|v| v.get("reflection").cloned())
        .filter(|v| !v.is_null())
        .unwrap_or(Value::Null);
    let mut body = loaded.stats;
    body["reflection"] = reflection;
    body["period"] = json!(period);
    body["generated_at"] = json!(Utc::now().to_rfc3339());
    Json(body).into_response()
}

async fn generate_reflect(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    headers: HeaderMap,
    Json(b): Json<GenerateBody>,
) -> Response {
    if user.user_id.is_empty() {
        return unauthorized();
    }
    let period = b.period.clone().unwrap_or_else(|| "30d".into());
    let days = match parse_period(Some(&period)) {
        Ok(d) => d,
        Err(r) => return r,
    };
    let tz = b.tz_offset_minutes.unwrap_or(0);
    let loaded = match load(&state, user.user_id, days, tz).await {
        Ok(l) => l,
        Err(r) => return r,
    };
    let payload = json!({
        "period": period,
        "tz_offset_minutes": tz,
        "stats": loaded.stats["stats"],
        "series": loaded.stats["series"],
        "inputs": {"by_bot": loaded.by_bot, "by_surface": loaded.by_surface},
    });
    match engine(&headers, reqwest::Method::POST, "/reflect/generate", Some(payload), 120).await {
        Ok(v) => {
            let mut body = loaded.stats;
            body["reflection"] = v.get("reflection").cloned().unwrap_or(Value::Null);
            body["period"] = json!(period);
            body["generated_at"] = json!(Utc::now().to_rfc3339());
            Json(body).into_response()
        }
        Err(r) => r,
    }
}

async fn delete_reflect(Extension(user): Extension<AuthUser>, headers: HeaderMap) -> Response {
    if user.user_id.is_empty() {
        return unauthorized();
    }
    match engine(&headers, reqwest::Method::DELETE, "/reflect", None, 15).await {
        Ok(v) => Json(json!({"deleted": v.get("deleted").cloned().unwrap_or(json!(0))})).into_response(),
        Err(r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn zero_sessions_give_zeros_and_a_full_empty_series() {
        let v = compute(&[], d("2026-12-05"), 30, 0);
        assert_eq!(v["stats"]["conversations"], 0);
        assert_eq!(v["stats"]["time_spent_estimate_minutes"], 0);
        assert!(v["stats"]["peak_hour"].is_null() && v["stats"]["most_active_day"].is_null());
        assert_eq!(v["stats"]["days_in_period"], 30);
        assert_eq!(v["series"]["conversations_per_day"].as_array().unwrap().len(), 30);
        assert_eq!(v["series"]["time_spent_per_day"][29]["day"], "2026-12-05");
    }

    #[test]
    fn stats_count_conversations_hours_days_and_idle_gaps() {
        // 2026-12-04 is a Friday; 2026-12-05 a Saturday.
        let rows: Vec<(String, String)> = [
            ("a", "2026-12-04 15:00:00"),
            ("a", "2026-12-04 15:04:00"), // 4 min counted
            ("a", "2026-12-04 16:30:00"), // 86 min gap: zero
            ("b", "2026-12-05 15:10:00"),
            ("old", "2026-01-01 10:00:00"), // outside 30 days
        ]
        .iter()
        .map(|(s, t)| (s.to_string(), t.to_string()))
        .collect();
        let v = compute(&rows, d("2026-12-05"), 30, 0);
        let s = &v["stats"];
        assert_eq!(s["conversations"], 2);
        assert_eq!(s["days_active"], 2);
        assert_eq!(s["peak_hour"], 15);
        assert_eq!(s["most_active_day"], "Friday"); // tie on 1 each: earliest weekday wins
        // 4 min + 2 tails of 30 s = 5 min
        assert_eq!(s["time_spent_estimate_minutes"], 5);
        assert_eq!(v["series"]["conversations_per_day"][28]["value"], 1.0);
        assert_eq!(v["series"]["messages_per_conversation"][28]["value"], 3.0);
    }

    #[test]
    fn offset_moves_late_utc_calls_into_the_local_day() {
        let rows = vec![("a".to_string(), "2026-12-05 02:00:00".to_string())];
        let v = compute(&rows, d("2026-12-04"), 30, -300); // 21:00 on the 4th
        assert_eq!(v["stats"]["conversations"], 1);
        assert_eq!(v["stats"]["peak_hour"], 21);
        assert_eq!(v["series"]["conversations_per_day"][29]["day"], "2026-12-04");
    }

    #[test]
    fn period_parsing_accepts_only_known_windows() {
        assert_eq!(parse_period(None).ok(), Some(30));
        assert_eq!(parse_period(Some("365d")).ok(), Some(365));
        assert!(parse_period(Some("7d")).is_err());
    }
}
