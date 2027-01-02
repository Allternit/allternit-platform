//! State-only account widgets. No user-provided code, network or job execution.
use super::{caller, load_with_access, parse_json, ApiState, ArtifactError, Result};
use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/widgets", get(list).post(create))
        .route("/api/v1/widgets/tokens", post(mint))
        .route("/api/v1/widgets/:id/tokens", axum::routing::delete(revoke))
        .route(
            "/api/v1/widgets/:id",
            axum::routing::delete(remove).put(edit),
        )
        .route("/api/v1/widgets/:id/snapshot", get(snapshot))
        .route("/api/v1/widgets/:id/actions/:name", post(change))
        .layer(DefaultBodyLimit::max(16384))
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Layout {
    lines: Vec<String>,
    metric: Option<String>,
    sources: Vec<String>,
    #[serde(default)]
    timeline: Vec<TimedLabel>,
    button: String,
    goal: Option<i64>,
    step: Option<i64>,
    on: String,
    off: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TimedLabel {
    at: String,
    text: String,
}
impl Layout {
    fn validate(&self, kind: &str) -> Result<()> {
        if self.timeline.len() > 24
            || self.timeline.iter().any(|item| {
                chrono::DateTime::parse_from_rfc3339(&item.at).is_err()
                    || item.text.is_empty()
                    || item.text.chars().count() > 80
                    || item.text.chars().any(char::is_control)
            })
        {
            return Err(invalid());
        }
        let names = self
            .metric
            .iter()
            .chain(self.sources.iter())
            .collect::<Vec<_>>();
        if self.sources.len() > 3
            || names.iter().collect::<std::collections::HashSet<_>>().len() != names.len()
            || names.iter().any(|s| {
                s.is_empty()
                    || s.len() > 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return Err(invalid());
        }
        if self.lines.len() > 4
            || self
                .lines
                .iter()
                .any(|s| s.chars().count() > 80 || s.chars().any(char::is_control))
            || [&self.button, &self.on, &self.off]
                .iter()
                .any(|s| s.chars().count() > 24 || s.chars().any(char::is_control))
            || self
                .goal
                .is_some_and(|n| kind != "counter" || !(1..=1000000).contains(&n))
            || self
                .step
                .is_some_and(|n| kind != "counter" || !(1..=10000).contains(&n))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Widget {
    id: String,
    app_artifact_id: String,
    name: String,
    family: String,
    kind: String,
    slug: String,
    value: Value,
    state_version: i64,
    #[serde(default)]
    last: Option<String>,
    #[serde(default)]
    layout: Layout,
}
impl Widget {
    fn summary(&self) -> Value {
        let status = match self.value.as_bool() {
            Some(true) if !self.layout.on.is_empty() => self.layout.on.clone(),
            Some(false) if !self.layout.off.is_empty() => self.layout.off.clone(),
            Some(true) => "On".into(),
            Some(false) => "Off".into(),
            None if self.value.is_null() => String::new(),
            None => self.value.to_string(),
        };
        let goal = self.layout.goal.map(|n| n.to_string()).unwrap_or_default();
        let lines: Vec<_> = self
            .layout
            .lines
            .iter()
            .map(|s| s.replace("{goal}", &goal).replace("{value}", &status))
            .collect();
        let button = if !self.layout.button.is_empty() {
            self.layout.button.clone()
        } else if self.kind == "counter" {
            format!("Add {}", self.layout.step.unwrap_or(1))
        } else if self.value == true {
            "Turn off".into()
        } else {
            "Turn on".into()
        };
        let mut lines = lines;
        let now = chrono::Utc::now();
        if let Some((_, text)) = self
            .layout
            .timeline
            .iter()
            .filter_map(|t| {
                Some((
                    chrono::DateTime::parse_from_rfc3339(&t.at)
                        .ok()?
                        .with_timezone(&chrono::Utc),
                    &t.text,
                ))
            })
            .filter(|(at, _)| *at <= now)
            .max_by_key(|(at, _)| *at)
        {
            lines.insert(0, text.clone());
        }
        let progress = self
            .layout
            .goal
            .map(|n| (self.value.as_i64().unwrap_or_default() as f64 / n as f64).clamp(0.0, 1.0));
        json!({"id":self.id,"app_artifact_id":self.app_artifact_id,"name":self.name,"family":self.family,
 "kind":self.kind,"slug":self.slug,"layout":self.layout,"lines":lines,"button":button,"progress":progress,"status":status,"value":self.value,"state_version":self.state_version})
    }
    fn snapshot(&self) -> Value {
        let label = json!({"t":"text","s":self.name});
        let summary = self.summary();
        let mut children = vec![label];
        if self.kind != "shortcut" {
            children.push(json!({"t":"text","s":summary["status"]}));
        }
        for line in summary["lines"].as_array().into_iter().flatten() {
            children.push(json!({"t":"text","s":line}));
        }
        if let Some(progress) = summary["progress"].as_f64() {
            children.push(json!({"t":"bar","p":{"pct":progress}}));
        }
        if self.kind != "shortcut" {
            children.push(json!({"t":"btn","p":{"action":"change","label":summary["button"]},"c":[{"t":"text","s":summary["button"]}]}));
        }
        let tree = json!({"t":"v","c":children});
        let now = chrono::Utc::now().to_rfc3339();
        json!({"widget_id":self.id,"summary":self.summary(),"name":self.name,"etag":format!("{}-{}",self.id,self.state_version),
 "state_version":self.state_version,"loaded_at":now,"generated_at":now,"refresh_min":60,"stale":false,
 "error":null,"signed_out":false,"families":{(self.family.clone()):tree},"timeline":[],"relevance":0,
 "privacy":{"lock_screen":"hide_all"},"default_route":format!("allternit://apps/{}",self.slug)})
    }
    fn apply(&mut self, version: i64, nonce: &str) -> Result<bool> {
        if self.last.as_deref() == Some(nonce) {
            return Ok(false);
        }
        if version != self.state_version {
            return Err(ArtifactError::coded(
                StatusCode::CONFLICT,
                "stale_version",
                "Refresh this widget before changing it.",
            ));
        }
        self.value = match self.kind.as_str() {
            "toggle" => json!(!self.value.as_bool().ok_or_else(invalid)?),
            "counter" => json!(self
                .value
                .as_i64()
                .and_then(|v| v.checked_add(self.layout.step.unwrap_or(1)))
                .ok_or_else(invalid)?),
            _ => return Err(invalid()),
        };
        self.state_version += 1;
        self.last = Some(nonce.to_owned());
        Ok(true)
    }
}
fn invalid() -> ArtifactError {
    ArtifactError::unprocessable(
        "manifest_invalid",
        "Choose a shortcut, counter or toggle with a supported size.",
    )
}
fn key(id: &str) -> String {
    format!("app-widget:{id}")
}
fn decode(value: Value) -> Result<Widget> {
    serde_json::from_value(value).map_err(|_| invalid())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    app_artifact_id: String,
    spec: Value,
}
fn parse_widget(input: Create, slug: String) -> Result<Widget> {
    let spec = input.spec;
    let name = spec["name"].as_str().ok_or_else(invalid)?.trim();
    let family = spec["families"][0].as_str().ok_or_else(invalid)?;
    if spec["schema"] != "allternit-widget/1"
        || name.is_empty()
        || name.chars().count() > 60
        || name.chars().any(char::is_control)
        || !matches!(family, "small" | "medium" | "large")
        || spec["families"] != json!([family])
        || spec["render"].get(family).is_none()
    {
        return Err(invalid());
    }
    let (kind, value) = match spec.get("actions") {
        None => ("shortcut", Value::Null),
        Some(a) if a == &json!({"change":{"type":"state","ops":[{"toggle":"value"}]}}) => {
            ("toggle", json!(false))
        }
        Some(a) if a == &json!({"change":{"type":"state","ops":[{"inc":"value","by":1}]}}) => {
            ("counter", json!(0))
        }
        _ => return Err(invalid()),
    };
    let mut layout: Layout = match spec.get("layout") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| invalid())?,
        None => Layout::default(),
    };
    if let Some(items) = spec.get("sources") {
        if spec["layout"].get("sources").is_some() {
            return Err(invalid());
        }
        layout.sources = serde_json::from_value(items.clone()).map_err(|_| invalid())?;
    }
    if let Some(items) = spec.get("timeline") {
        if spec["layout"].get("timeline").is_some() {
            return Err(invalid());
        }
        layout.timeline = serde_json::from_value(items.clone()).map_err(|_| invalid())?;
    }
    layout.validate(kind)?;
    Ok(Widget {
        layout,
        id: format!("wid_{}", hex::encode(rand::random::<[u8; 16]>())),
        app_artifact_id: input.app_artifact_id,
        name: name.to_owned(),
        family: family.to_owned(),
        kind: kind.into(),
        value,
        state_version: 1,
        last: None,
        slug,
    })
}
// Serialize per-account creation, device replacement and revocation.
async fn widget_lock(
    db: &sqlx::PgPool,
    user: &str,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("app-widgets:{user}"))
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn create(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>)> {
    let user = caller(&state, &headers).await?;
    let input: Create = parse_json(&body)?;
    load_with_access(&state.db, &input.app_artifact_id, &user).await?;
    let slug: String =
        sqlx::query_scalar("SELECT app_slug FROM artifacts WHERE id=$1 AND app_slug IS NOT NULL")
            .bind(&input.app_artifact_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(ArtifactError::not_found)?;
    let w = parse_widget(input, slug)?;
    let mut tx = widget_lock(&state.db, &user.id).await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget:%'",
    )
    .bind(&user.id)
    .fetch_one(&mut *tx)
    .await?;
    if count >= 100 {
        return Err(ArtifactError::bad_request(
            "Remove a widget before adding another. The account limit is 100.",
        ));
    }
    sqlx::query("INSERT INTO account_prefs(user_id,key,value) VALUES ($1,$2,$3)")
        .bind(user.id)
        .bind(key(&w.id))
        .bind(json!(w))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(w.summary())))
}
async fn list(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT value FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget:%' ORDER BY updated_at DESC LIMIT 100").bind(user.id).fetch_all(&state.db).await?;
    let items: Vec<_> = rows
        .into_iter()
        .filter_map(|v| decode(v).ok())
        .map(|w| w.summary())
        .collect();
    Ok(Json(json!({"items":items})))
}
async fn snapshot(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let owner = widget_owner(&state, &headers, &id).await?;
    let row: Value =
        sqlx::query_scalar("SELECT value FROM account_prefs WHERE user_id=$1 AND key=$2")
            .bind(&owner)
            .bind(key(&id))
            .fetch_optional(&state.db)
            .await?
            .ok_or_else(ArtifactError::not_found)?;
    let widget = decode(row)?;
    let mut snapshot = widget.snapshot();
    snapshot["summary"]["readings"] = json!({});
    for metric in widget
        .layout
        .metric
        .iter()
        .chain(widget.layout.sources.iter())
    {
        let value = metric_value(&state.db, &widget.app_artifact_id, &owner, metric).await?;
        snapshot["summary"]["readings"][metric.as_str()] = value.clone();
        if widget.layout.metric.as_ref() == Some(metric) {
            snapshot["summary"]["metric"] = value.clone();
        }
        // Legacy WidgetKit and Glance clients already show summary lines.
        // Keep the first metric in its own slot and project the others here.
        if widget.layout.metric.as_ref() != Some(metric) {
            if let Some(lines) = snapshot["summary"]["lines"].as_array_mut() {
                let display = value["display"].as_str().unwrap_or("Unavailable");
                let chart = value["chart"].as_str().unwrap_or("");
                lines.push(json!(format!("{metric} · {display} {chart}").trim_end()));
            }
        }
        if let Some(children) = snapshot["families"][widget.family.as_str()]["c"].as_array_mut() {
            if let Some(display) = value["display"].as_str() {
                let text = if widget.layout.sources.is_empty() {
                    display.to_owned()
                } else {
                    format!("{metric} · {display}")
                };
                children.push(json!({"t":"text","s":text}));
            }
            if value["points"].is_array() {
                children.push(json!({"t":"spark","p":{"values":value["points"]}}));
            }
        }
    }
    Ok(Json(snapshot))
}
#[derive(Deserialize)]
struct Action {
    state_version: i64,
}
async fn change(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
    body: Bytes,
) -> Result<Json<Value>> {
    let owner = widget_owner(&state, &headers, &id).await?;
    if name != "change" {
        return Err(ArtifactError::not_found());
    }
    let nonce = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| ArtifactError::bad_request("Supply an Idempotency-Key."))?;
    let action: Action = parse_json(&body)?;
    let mut tx = state.db.begin().await?;
    let row: Value = sqlx::query_scalar(
        "SELECT value FROM account_prefs WHERE user_id=$1 AND key=$2 FOR UPDATE",
    )
    .bind(&owner)
    .bind(key(&id))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    let mut widget = decode(row)?;
    if widget.apply(action.state_version, nonce)? {
        sqlx::query(
            "UPDATE account_prefs SET value=$3,updated_at=now() WHERE user_id=$1 AND key=$2",
        )
        .bind(&owner)
        .bind(key(&id))
        .bind(json!(widget))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(
        json!({"snapshot":widget.snapshot(),"result":{"status":"ok"}}),
    ))
}
async fn remove(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let mut tx = widget_lock(&state.db, &user.id).await?;
    let removed = sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key=$2")
        .bind(&user.id)
        .bind(key(&id))
        .execute(&mut *tx)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(ArtifactError::not_found());
    }
    sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget-token:%' AND value->>'widget'=$2")
        .bind(user.id).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"deleted":true})))
}

// A phone receives a revocable, single-widget credential. Store only a digest
// on the server. Other routes continue requiring a workspace session.
#[derive(Deserialize)]
struct Mint {
    app_artifact_id: String,
    device: String,
    widget_id: Option<String>,
}
fn fingerprint(raw: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(raw.as_bytes()))
}
async fn mint(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let input: Mint = parse_json(&body)?;
    if input.device.len() != 36
        || !input
            .device
            .chars()
            .all(|v| v.is_ascii_hexdigit() || v == '-')
    {
        return Err(invalid());
    }
    load_with_access(&state.db, &input.app_artifact_id, &user).await?;
    let mut tx = widget_lock(&state.db, &user.id).await?;
    let row:Value=sqlx::query_scalar("SELECT value FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget:%' AND value->>'app_artifact_id'=$2 AND ($3::text IS NULL OR value->>'id'=$3) ORDER BY updated_at DESC LIMIT 1")
 .bind(&user.id).bind(input.app_artifact_id).bind(input.widget_id).fetch_optional(&mut *tx).await?.ok_or_else(ArtifactError::not_found)?;
    let widget = decode(row)?;
    let token = format!("wgt_{}", hex::encode(rand::random::<[u8; 32]>()));
    let grant = json!({"widget":widget.id,"digest":fingerprint(&token)});
    sqlx::query("INSERT INTO account_prefs(user_id,key,value) VALUES($1,$2,$3) ON CONFLICT(user_id,key) DO UPDATE SET value=excluded.value,updated_at=now()")
 .bind(&user.id).bind(format!("app-widget-token:{}",input.device)).bind(grant).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget-token:%' AND updated_at<=now()-interval '30 days'")
        .bind(&user.id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(
        json!({"token":token,"id":widget.id,"name":widget.name}),
    ))
}
async fn widget_owner(state: &ApiState, headers: &HeaderMap, id: &str) -> Result<String> {
    super::app_handoff::refuse_app_origin(headers)?;
    if let Some(token) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| s.starts_with("wgt_"))
    {
        let device = headers
            .get("x-widget-device")
            .and_then(|v| v.to_str().ok())
            .filter(|s| s.len() == 36)
            .ok_or_else(ArtifactError::not_found)?;
        return sqlx::query_scalar("SELECT user_id FROM account_prefs WHERE key=$1 AND value->>'digest'=$2 AND value->>'widget'=$3 AND updated_at>now()-interval '30 days'")
 .bind(format!("app-widget-token:{device}")).bind(fingerprint(token)).bind(id).fetch_optional(&state.db).await?.ok_or_else(ArtifactError::not_found);
    }
    Ok(caller(state, headers).await?.id)
}
async fn revoke(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let mut tx = widget_lock(&state.db, &user.id).await?;
    sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget-token:%' AND value->>'widget'=$2")
 .bind(user.id).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"revoked":true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    spec: Value,
    expected_version: i64,
}

async fn edit(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<Value>> {
    let user = caller(&state, &headers).await?;
    let input: Edit = parse_json(&body)?;
    let mut tx = state.db.begin().await?;
    let row: Value = sqlx::query_scalar(
        "SELECT value FROM account_prefs WHERE user_id=$1 AND key=$2 FOR UPDATE",
    )
    .bind(&user.id)
    .bind(key(&id))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    let old = decode(row)?;
    if input.expected_version != old.state_version {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "stale_version",
            "Reload before editing this widget.",
        ));
    }
    let mut updated = parse_widget(
        Create {
            app_artifact_id: old.app_artifact_id,
            spec: input.spec,
        },
        old.slug,
    )?;
    if old.layout.metric != updated.layout.metric || old.layout.sources != updated.layout.sources {
        // Existing phone grants never silently gain another record.
        sqlx::query("DELETE FROM account_prefs WHERE user_id=$1 AND key LIKE 'app-widget-token:%' AND value->>'widget'=$2")
            .bind(&user.id).bind(&id).execute(&mut *tx).await?;
    }
    if updated.kind != old.kind {
        return Err(ArtifactError::bad_request(
            "Create a new widget to change behavior.",
        ));
    }
    updated.id = id.clone();
    updated.value = old.value;
    updated.state_version = old.state_version + 1;
    sqlx::query("UPDATE account_prefs SET value=$3,updated_at=now() WHERE user_id=$1 AND key=$2")
        .bind(&user.id)
        .bind(key(&id))
        .bind(json!(updated))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(updated.summary()))
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn bounded_custom_labels_and_progress() {
        let layout = Layout {
            lines: vec!["{value} of {goal}".into()],
            step: Some(3),
            goal: Some(10),
            ..Default::default()
        };
        assert!(layout.validate("toggle").is_err());
        assert!(layout.validate("counter").is_ok());
        let mut layout = layout;
        layout.lines.push("x".repeat(81));
        assert!(layout.validate("counter").is_err());
    }
}

// A grant can only select a named record in the dedicated widget namespace.
// While a newer version waits, only the approved snapshot (below) decides.
// App inboxes, arbitrary keys, shared records and raw object payloads are excluded.
async fn metric_value(db: &sqlx::PgPool, app: &str, user: &str, metric: &str) -> Result<Value> {
    if crate::routes::share_links::subject_killed(db, Some(app), None).await? {
        return Err(ArtifactError::not_found());
    }
    let row = sqlx::query_as::<_, (Option<String>, Option<Value>)>(
        "SELECT s.value,a.app_capability_snapshot FROM artifacts a
         LEFT JOIN org_artifact_settings o ON a.org_id=o.org_id
         LEFT JOIN artifact_storage s ON s.artifact_id=a.id AND s.scope='personal' AND s.user_id=$2
             AND s.key=$3 AND s.bytes<=4096
         WHERE a.id=$1 AND a.owner_id=$2 AND a.kind='page' AND a.runtime_version<>1
             AND a.app_permission_tier IN ('app','full') AND a.app_slug IS NOT NULL
             AND (a.app_pinned_version<>a.current_version OR a.capabilities->'storage'='true'::jsonb) AND COALESCE(o.enabled,true)",
    )
    .bind(app)
    .bind(user)
    .bind(format!("widget.{metric}"))
    .fetch_optional(db)
    .await?;
    let Some((raw, Some(caps))) = row else {
        return Ok(Value::Null);
    };
    if !super::artifact_runtime::widget_storage_enabled(&caps) {
        return Ok(Value::Null);
    }
    Ok(raw
        .as_deref()
        .and_then(display_metric)
        .unwrap_or(Value::Null))
}

fn display_metric(raw: &str) -> Option<Value> {
    let value = serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!(raw));
    match value {
        Value::String(text)
            if !text.is_empty()
                && text.chars().count() <= 100
                && !text.chars().any(char::is_control) =>
        {
            Some(json!({"display":text}))
        }
        Value::Number(_) | Value::Bool(_) => Some(json!({"display":value.to_string()})),
        Value::Array(items) if !items.is_empty() && items.len() <= 24 => {
            let data = items
                .iter()
                .map(Value::as_f64)
                .collect::<Option<Vec<_>>>()?;
            let min = data.iter().copied().fold(f64::INFINITY, f64::min);
            let max = data.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if !(max - min).is_finite() {
                return None;
            }
            let bars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            let spark: String = data
                .iter()
                .map(|x| {
                    bars[if max > min {
                        (((x - min) / (max - min)) * 7.).round() as usize
                    } else {
                        3
                    }]
                })
                .collect();
            Some(json!({"display":items.last()?.to_string(),"chart":spark,"points":items}))
        }
        _ => None,
    }
}
#[cfg(test)]
mod metric_tests {
    #[test]
    fn widget_sources_are_named_and_bounded() {
        let mut layout = super::Layout {
            metric: Some("main".into()),
            sources: vec!["alt".into()],
            ..Default::default()
        };
        assert!(layout.validate("shortcut").is_ok());
        layout.sources.push("main".into());
        assert!(layout.validate("shortcut").is_err());
        layout.sources = vec!["https://example.com".into()];
        assert!(layout.validate("shortcut").is_err());
        layout.sources.clear();
        layout.timeline.push(super::TimedLabel {
            at: "later".into(),
            text: "new".into(),
        });
        assert!(layout.validate("shortcut").is_err());
    }
    #[test]
    fn bounded_metrics() {
        assert_eq!(super::display_metric("[0,2,7]").unwrap()["chart"], "▁▃█");
        assert!(super::display_metric("[1,null]").is_none());
        assert!(super::display_metric(r#"{"private":true}"#).is_none());
        assert!(super::display_metric(&"x".repeat(101)).is_none());
    }
}
