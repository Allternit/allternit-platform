//! "I understand, use my plan": which plan vendors the person accepted (section 7).

use std::sync::Arc;

use axum::{
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{answer, bytes, caller, parse, person, rfc3339, Answer, Body, Refusal};
use crate::ApiState;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    vendor: String,
    accepted: bool,
}

async fn all(state: &ApiState, user: &str) -> Result<Value, Refusal> {
    let rows: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT vendor, accepted_at FROM automation_plan_consents WHERE user_id = $1 ORDER BY vendor",
    )
    .bind(user)
    .fetch_all(&state.db)
    .await?;
    let consents: Vec<Value> = rows
        .into_iter()
        .map(|(vendor, at)| json!({ "vendor": vendor, "acceptedAt": rfc3339(at) }))
        .collect();
    Ok(json!({ "consents": consents }))
}

pub(super) async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    method: Method,
    uri: Uri,
) -> Answer {
    let who = caller(&state, &headers, &method, &uri, b"").await?;
    Ok(answer(StatusCode::OK, all(&state, &who.user).await?))
}

/// Only the person accepts, never their computer.
pub(super) async fn set(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Body,
) -> Answer {
    let user = person(&state, &headers).await?;
    let ask: Consent = parse(&bytes(body)?)?;
    let known = (1..=64).contains(&ask.vendor.len())
        && ask
            .vendor
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
    if !known {
        return Err(Refusal::usage("vendor must be a short lowercase id"));
    }
    let sql = if ask.accepted {
        "INSERT INTO automation_plan_consents (user_id, vendor) VALUES ($1, $2) \
         ON CONFLICT (user_id, vendor) DO NOTHING"
    } else {
        "DELETE FROM automation_plan_consents WHERE user_id = $1 AND vendor = $2"
    };
    sqlx::query(sql)
        .bind(&user)
        .bind(&ask.vendor)
        .execute(&state.db)
        .await?;
    Ok(answer(StatusCode::OK, all(&state, &user).await?))
}
