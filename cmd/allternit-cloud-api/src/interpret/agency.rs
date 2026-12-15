//! Tenant-bound interpreter desk. No provider keys, prices or room credentials
//! are accepted from callers. Sponsor funding remains in the existing wallet.
use super::{
    routes::{reply, Body},
    store,
    types::*,
};
use crate::{auth, ApiState};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Term {
    pub source_language: String,
    pub target_language: String,
    pub source: String,
    pub target: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub display_name: String,
    pub enabled: bool,
    pub allow_guests: bool,
    pub directory_listed: bool,
    pub retention_days: i64,
    pub monthly_cap_microusd: i64,
    pub terminology: Vec<Term>,
    /// Per-guest spend ceiling; absent means "what is left of the monthly cap".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_max_spend_microusd: Option<i64>,
    /// Languages the agency offers; absent means all six.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
}
impl Settings {
    pub fn validate(&self) -> Result<()> {
        if self.display_name.trim().is_empty()
            || self.display_name.chars().count() > 100
            || !(1..=30).contains(&self.retention_days)
            || !(0..=1_000_000_000_000i64).contains(&self.monthly_cap_microusd)
            || self.terminology.len() > 200
        {
            return Err(bad(
                "Check agency name, retention, budget and terminology limits.",
            ));
        }
        if self
            .guest_max_spend_microusd
            .is_some_and(|g| !(0..=1_000_000_000_000i64).contains(&g))
        {
            return Err(bad("Check the guest spending limit."));
        }
        if let Some(languages) = &self.languages {
            if languages.len() > LANGS.len() {
                return Err(bad("List each agency language once."));
            }
            for (i, l) in languages.iter().enumerate() {
                lang(l)?;
                if languages[..i].contains(l) {
                    return Err(bad("List each agency language once."));
                }
            }
        }
        if serde_json::to_vec(&self.terminology)?.len() > 8000 {
            return Err(bad("Keep the agency vocabulary under 8,000 UTF-8 bytes."));
        }
        for t in &self.terminology {
            lang(&t.source_language)?;
            lang(&t.target_language)?;
            if t.source.trim().is_empty()
                || t.target.trim().is_empty()
                || t.source.chars().count() > 200
                || t.target.chars().count() > 200
            {
                return Err(bad("Vocabulary terms must contain 1–200 characters."));
            }
        }
        Ok(())
    }
}
pub struct Member {
    pub user: String,
    pub org: String,
    pub role: String,
    pub admin: bool,
}
pub async fn member(db: &PgPool, h: &HeaderMap, org: &str, manage: bool) -> Result<Member> {
    let user = store::caller(db, h).await?;
    let claims = auth::resolve_user_scoped(db, h, "inference")
        .await
        .map_err(|_| missing())?;
    let staff: Option<String> = sqlx::query_scalar(
        "SELECT role FROM interpret_agency_staff WHERE org_id=$1 AND user_id=$2 AND active",
    )
    .bind(org)
    .bind(&user)
    .fetch_optional(db)
    .await?;
    let (role, admin) = membership(
        claims.organization_id.as_deref(),
        claims.org_role.as_deref(),
        claims.token_permissions.is_some(),
        org,
        staff,
        manage,
    )?;
    Ok(Member {
        user,
        org: org.into(),
        role,
        admin,
    })
}
/// The membership decision, separate from token verification so every case is
/// testable. Inputs come only from a verified Clerk session (active org and its
/// role) and the agency's own staff table; nothing the caller sends is trusted.
/// - An API token never acts for an organization, whatever its scopes.
/// - The session's active organization must be this one (switching orgs in
///   Clerk immediately ends access to the previous agency).
/// - A Clerk org admin acts as manager; anyone else needs an active staff row.
pub(super) fn membership(
    active_org: Option<&str>,
    org_role: Option<&str>,
    api_token: bool,
    org: &str,
    staff_role: Option<String>,
    manage: bool,
) -> Result<(String, bool)> {
    if api_token || active_org != Some(org) {
        return Err(missing());
    }
    let admin = matches!(org_role, Some("admin" | "org:admin"));
    let role = if admin {
        "manager".to_string()
    } else {
        staff_role.ok_or_else(missing)?
    };
    if manage && role != "manager" {
        return Err(Error::new(
            403,
            "forbidden",
            "An agency manager must approve this change.",
        ));
    }
    Ok((role, admin))
}
/// Revalidate a cached role inside the mutating transaction. Staff changes
/// take an exclusive row lock; an admitted operation cannot cross revocation.
pub async fn recheck(tx: &mut Transaction<'_, Postgres>, m: &Member, manage: bool) -> Result<()> {
    if m.admin {
        return Ok(());
    }
    let role:Option<String>=sqlx::query_scalar("SELECT role FROM interpret_agency_staff WHERE org_id=$1 AND user_id=$2 AND active FOR SHARE")
        .bind(&m.org).bind(&m.user).fetch_optional(&mut **tx).await?;
    if role.as_deref() != Some(m.role.as_str()) || (manage && role.as_deref() != Some("manager")) {
        return Err(missing());
    }
    Ok(())
}
pub async fn authorize_session(db: &PgPool, h: &HeaderMap, sid: Uuid) -> Result<String> {
    let user = store::caller(db, h).await?;
    let funding:Option<(String,String,String)>=sqlx::query_as("SELECT org_id,controller_user_id,sponsor_user_id FROM interpret_agency_sessions WHERE session_id=$1").bind(sid).fetch_optional(db).await?;
    // The sponsor pays for agency sessions and is stored as their owner, but
    // paying grants no read access: transcripts and sources reach agency staff
    // only through a consented review (shareSources). Only the controller (a
    // current member) and an invited second-track participant pass this gate.
    if let Some((org, controller, _payer)) = funding {
        if user == controller {
            member(db, h, &org, false).await?;
        } else {
            let external:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track='b' AND active)").bind(sid).bind(&user).fetch_one(db).await?;
            if !external {
                return Err(missing());
            }
        }
    }
    Ok(user)
}
pub async fn session_gate(
    State(s): State<Arc<ApiState>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    // WebSocket upgrades authenticate a first-frame, one-use ticket instead.
    // Ticket admission and its live lease also check the current staff record.
    let path = req.uri().path();
    // A guest bearer reaches only its own session's allowed routes. Off
    // session paths it falls through to handlers, whose store::caller refuses
    // it (the public guest join ignores the bearer).
    if let Some(token) = super::guest::guest_bearer(req.headers()) {
        let parts: Vec<&str> = path.split('/').collect();
        let sid = parts
            .iter()
            .position(|p| *p == "sessions")
            .and_then(|i| parts.get(i + 1))
            .map(|p| p.parse::<Uuid>());
        match sid {
            None => return next.run(req).await,
            Some(Ok(sid)) if super::guest::guest_route_allowed(req.method(), path, sid) => {
                if !path.ends_with("/stream") {
                    if let Err(e) = super::guest::authenticate_guest(&s.db, token, sid).await {
                        return e.into_response();
                    }
                }
                return next.run(req).await;
            }
            Some(_) => {
                return Error::new(
                    403,
                    "forbidden",
                    "A guest link works only inside its own conversation.",
                )
                .into_response()
            }
        }
    }
    if !path.ends_with("/stream") {
        let parts: Vec<&str> = path.split('/').collect();
        if let Some(i) = parts.iter().position(|p| *p == "sessions") {
            if parts.get(i + 1).is_some_and(|p| p.contains('%')) {
                return bad("Use an unescaped session UUID.").into_response();
            }
            if let Some(sid) = parts.get(i + 1).and_then(|p| p.parse::<Uuid>().ok()) {
                if let Err(e) = authorize_session(&s.db, req.headers(), sid).await {
                    return e.into_response();
                }
            }
        }
    }
    next.run(req).await
}
fn revision(h: &HeaderMap, current: i64) -> Result<()> {
    if h.get("if-match")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim_matches('"').parse::<i64>().ok())
        != Some(current)
    {
        return Err(Error::new(
            409,
            "revision-conflict",
            "Refresh this agency record before changing it.",
        ));
    }
    Ok(())
}
pub async fn settings(db: &PgPool, org: &str) -> Result<(String, Settings, i64)> {
    let (owner, value, rev): (String, Value, i64) = sqlx::query_as(
        "SELECT sponsor_user_id,policy,revision FROM interpret_agencies WHERE org_id=$1",
    )
    .bind(org)
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)?;
    Ok((owner, serde_json::from_value(value)?, rev))
}
async fn lock_agency(tx: &mut Transaction<'_, Postgres>, org: &str) -> Result<String> {
    let owner: String =
        sqlx::query_scalar("SELECT sponsor_user_id FROM interpret_agencies WHERE org_id=$1")
            .bind(org)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(missing)?;
    store::lock_owner(tx, &owner).await?;
    sqlx::query("SELECT org_id FROM interpret_agencies WHERE org_id=$1 FOR UPDATE")
        .bind(org)
        .execute(&mut **tx)
        .await?;
    Ok(owner)
}
pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/interpret/agencies", get(directory))
        .route(
            "/api/v1/orgs/:org/interpret",
            get(get_settings).put(put_settings),
        )
        .route(
            "/api/v1/orgs/:org/interpret/setup-status",
            get(setup_status),
        )
        .route(
            "/api/v1/orgs/:org/interpret/staff-invites",
            post(invite_staff),
        )
        .route("/api/v1/orgs/:org/interpret/staff", get(list_staff))
        .route(
            "/api/v1/orgs/:org/interpret/staff/:user",
            axum::routing::put(put_staff),
        )
        .route("/api/v1/orgs/:org/interpret/presence", post(presence))
        .route(
            "/api/v1/orgs/:org/interpret/sessions",
            post(create_session).get(list_sessions),
        )
        .route("/api/v1/orgs/:org/interpret/usage", get(usage))
        .route("/api/v1/orgs/:org/interpret/reviews", get(queue))
        .route("/api/v1/orgs/:org/interpret/reviews/:job", get(record))
        .route(
            "/api/v1/orgs/:org/interpret/reviews/:job/contexts/:cid/content",
            get(review_content),
        )
        .route(
            "/api/v1/orgs/:org/interpret/reviews/:job/assign",
            post(assign),
        )
        .route(
            "/api/v1/orgs/:org/interpret/reviews/:job/corrections",
            post(correct),
        )
        .route(
            "/api/v1/orgs/:org/interpret/reviews/:job/complete",
            post(complete),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/reviews",
            post(request_review).get(session_reviews),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/reviews/:job/cancel",
            post(cancel),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/human-room",
            post(human_room),
        )
        .layer(axum::extract::DefaultBodyLimit::max(65536))
        .layer(axum::middleware::from_fn(super::routes::no_store))
}
async fn directory(State(s): State<Arc<ApiState>>) -> Result<Response> {
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('orgId',a.org_id,'displayName',a.policy->>'displayName','acceptingRequests',EXISTS(SELECT 1 FROM interpret_agency_staff m WHERE m.org_id=a.org_id AND m.active AND m.role IN ('interpreter','reviewer') AND m.online_until>now())) FROM interpret_agencies a WHERE a.policy->>'directoryListed'='true' AND a.policy->>'enabled'='true' ORDER BY a.org_id LIMIT 50").fetch_all(&s.db).await?;
    Ok(reply(200, json!({"items":rows})))
}
async fn setup_status(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    member(&s.db, &h, &org, false).await?;
    let policy: Option<Value> =
        sqlx::query_scalar("SELECT policy FROM interpret_agencies WHERE org_id=$1")
            .bind(&org)
            .fetch_optional(&s.db)
            .await?;
    let staff: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_agency_staff WHERE org_id=$1 AND active AND role IN ('reviewer','interpreter'))")
        .bind(&org).fetch_one(&s.db).await?;
    let p = policy.unwrap_or(Value::Null);
    let state = |done: bool| if done { "done" } else { "missing" };
    Ok(reply(
        200,
        json!({"items":{
            "org":state(p.is_object()),
            "staff":state(staff),
            "languages":state(p["languages"].as_array().is_some_and(|v| !v.is_empty())),
            "vocabulary":state(p["terminology"].as_array().is_some_and(|v| !v.is_empty())),
            "budget":state(p["monthlyCapMicrousd"].as_i64().unwrap_or(0)>0),
            "desk":state(p["enabled"]==true),
            "guests":state(p["allowGuests"].is_boolean() && (p["allowGuests"]==false || p["guestMaxSpendMicrousd"].as_i64().unwrap_or(0)>0))
        }}),
    ))
}
async fn get_settings(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let (_, p, rev) = settings(&s.db, &org).await?;
    Ok(reply(
        200,
        json!({"orgId":org,"revision":rev,"policy":p,"canManage":m.role=="manager","role":m.role}),
    ))
}
async fn put_settings(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
    Body(p): Body<Settings>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, true).await?;
    p.validate()?;
    let mut tx = s.db.begin().await?;
    // One immutable payer per agency, chosen from its founding org admin.
    let existing: Option<String> =
        sqlx::query_scalar("SELECT sponsor_user_id FROM interpret_agencies WHERE org_id=$1")
            .bind(&org)
            .fetch_optional(&mut *tx)
            .await?;
    if existing.is_none() && !m.admin {
        return Err(Error::new(
            403,
            "forbidden",
            "An organization admin must create the agency.",
        ));
    }
    let owner = existing.unwrap_or_else(|| m.user.clone());
    store::lock_owner(&mut tx, &owner).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,184))")
        .bind(&org)
        .execute(&mut *tx)
        .await?;
    let scope = format!("agency-settings/{org}");
    let request = serde_json::to_value(&p)?;
    if let Some((status, value)) = store::idem(&mut tx, &m.user, &scope, &h, &request).await? {
        return Ok(reply(status, value));
    }
    let locked_owner: Option<String> =
        sqlx::query_scalar("SELECT sponsor_user_id FROM interpret_agencies WHERE org_id=$1")
            .bind(&org)
            .fetch_optional(&mut *tx)
            .await?;
    if locked_owner.as_ref().is_some_and(|p| p != &owner) {
        return Err(Error::new(
            409,
            "revision-conflict",
            "Refresh the agency funding record.",
        ));
    }
    recheck(&mut tx, &m, true).await?;
    let old: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM interpret_agencies WHERE org_id=$1 FOR UPDATE")
            .bind(&org)
            .fetch_optional(&mut *tx)
            .await?;
    revision(&h, old.unwrap_or(0))?;
    let rev = old.unwrap_or(0) + 1;
    sqlx::query("INSERT INTO interpret_agencies(org_id,sponsor_user_id,policy,revision) VALUES($1,$2,$3,$4) ON CONFLICT(org_id) DO UPDATE SET policy=EXCLUDED.policy,revision=EXCLUDED.revision")
        .bind(&org).bind(&owner).bind(&request).bind(rev).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO interpret_agency_staff(org_id,user_id,role) VALUES($1,$2,'manager') ON CONFLICT DO NOTHING").bind(&org).bind(&m.user).execute(&mut *tx).await?;
    let value = json!({"orgId":org,"revision":rev,"policy":p,"canManage":true,"role":"manager"});
    store::finish_idem(&mut tx, &m.user, &scope, &h, 200, &value).await?;
    tx.commit().await?;
    Ok(reply(200, value))
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StaffInvitation {
    email: String,
    role: String,
}

/// Clerk organization membership does not confer an Interpret staff assignment.
/// Reserve the request before contacting Clerk so a lost receipt cannot resend mail.
async fn invite_staff(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
    Body(mut b): Body<StaffInvitation>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, true).await?;
    if !m.admin {
        return Err(Error::new(
            403,
            "forbidden",
            "Only an organization admin can invite members.",
        ));
    }
    let role = match b.role.as_str() {
        "staff" => "org:member",
        "admin" => "org:admin",
        _ => return Err(bad("Select staff or admin.")),
    };
    b.email = b.email.trim().to_owned();
    if b.email.len() > 254
        || b.email.chars().any(|c| c.is_whitespace() || c.is_control())
        || !b.email.split_once('@').is_some_and(|(name, host)| {
            !name.is_empty()
                && host.contains('.')
                && !host.contains('@')
                && !host.starts_with('.')
                && !host.ends_with('.')
        })
    {
        return Err(bad("Enter a valid email address."));
    }
    let config = crate::services::user_trust::TrustConfig::from_env();
    let key = config
        .clerk_secret_key
        .as_deref()
        .filter(|v| !v.is_empty())
        .ok_or_else(unavailable)?;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|_| unavailable())?;
    let scope = format!("agency-staff-invite/{org}");
    let mut tx = s.db.begin().await?;
    let unknown = || {
        Error::new(
            409,
            "outcome-unknown",
            "Check pending organization invitations before trying again.",
        )
    };
    if let Some((status, _)) =
        store::idem(&mut tx, &m.user, &scope, &h, &serde_json::to_value(&b)?).await?
    {
        return match status {
            204 => Ok(axum::http::StatusCode::NO_CONTENT.into_response()),
            422 => Err(bad(
                "The organization invitation was declined. Check the address and role.",
            )),
            _ => Err(unknown()),
        };
    }
    store::finish_idem(&mut tx, &m.user, &scope, &h, 409, &json!({})).await?;
    tx.commit().await?;
    let response = http
        .post(format!(
            "{}/v1/organizations/{}/invitations",
            config.clerk_api_base.trim_end_matches('/'),
            urlencoding::encode(&org)
        ))
        .bearer_auth(key)
        .json(&json!({"email_address":b.email,"role":role,"inviter_user_id":m.user}))
        .send()
        .await
        .map_err(|_| unknown())?;
    let status = if response.status().is_success() {
        204
    } else if response.status().is_client_error() {
        422
    } else {
        return Err(unknown());
    };
    let mut tx = s.db.begin().await?;
    store::finish_idem(&mut tx, &m.user, &scope, &h, status, &json!({})).await?;
    tx.commit().await?;
    if status == 422 {
        return Err(bad(
            "The organization invitation was declined. Check the address and role.",
        ));
    }
    Ok(axum::http::StatusCode::NO_CONTENT.into_response())
}
async fn list_staff(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    member(&s.db, &h, &org, true).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('userId',user_id,'role',role,'active',active,'displayName',display_name,'online',COALESCE(online_until>now(),false),'languagePairs',language_pairs) FROM interpret_agency_staff WHERE org_id=$1 ORDER BY user_id LIMIT 200").bind(&org).fetch_all(&s.db).await?;
    Ok(reply(200, json!({"items":rows})))
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StaffChange {
    role: String,
    active: bool,
    display_name: String,
    language_pairs: Vec<String>,
}
async fn put_staff(
    State(s): State<Arc<ApiState>>,
    Path((org, user)): Path<(String, String)>,
    h: HeaderMap,
    Body(b): Body<StaffChange>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, true).await?;
    if !user.starts_with("user_")
        || user.len() > 128
        || !matches!(b.role.as_str(), "manager" | "reviewer" | "interpreter")
        || b.display_name.chars().count() > 100
    {
        return Err(bad("Choose a valid staff account and role."));
    }
    if b.language_pairs.len() > 36 {
        return Err(bad("At most 36 language directions are allowed."));
    }
    for pair in &b.language_pairs {
        let (source, target) = pair
            .split_once(':')
            .ok_or_else(|| bad("Use source:target language directions."))?;
        lang(source)?;
        lang(target)?;
    }
    let mut tx = s.db.begin().await?;
    lock_agency(&mut tx, &org).await?;
    recheck(&mut tx, &m, true).await?;
    let rev: i64 = sqlx::query_scalar("SELECT revision FROM interpret_agencies WHERE org_id=$1")
        .bind(&org)
        .fetch_one(&mut *tx)
        .await?;
    let scope = format!("agency-staff/{org}/{user}");
    let request = serde_json::to_value(&b)?;
    if let Some((status, value)) = store::idem(&mut tx, &m.user, &scope, &h, &request).await? {
        return Ok(reply(status, value));
    }
    revision(&h, rev)?;
    sqlx::query("INSERT INTO interpret_agency_staff(org_id,user_id,role,active,display_name,language_pairs) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(org_id,user_id) DO UPDATE SET role=EXCLUDED.role,active=EXCLUDED.active,display_name=EXCLUDED.display_name,language_pairs=EXCLUDED.language_pairs,online_until=NULL")
        .bind(&org).bind(&user).bind(&b.role).bind(b.active).bind(&b.display_name).bind(json!(b.language_pairs)).execute(&mut *tx).await?;
    sqlx::query("UPDATE interpret_agencies SET revision=revision+1 WHERE org_id=$1")
        .bind(&org)
        .execute(&mut *tx)
        .await?;
    // Room revocation runs after this transaction, under each session lock.
    // Never acquire another payer/session while holding the agency lock.
    let value = json!({"userId":user,"role":b.role,"active":b.active,"displayName":b.display_name,"online":false,"languagePairs":b.language_pairs,"revision":rev+1});
    store::finish_idem(&mut tx, &m.user, &scope, &h, 200, &value).await?;
    tx.commit().await?;
    if !b.active {
        // Revoke now rather than at the next maintenance tick: cancel the
        // removed person's open requests (each under its own session lock) and
        // close any audio room they were in. Room closing that fails stays
        // pending and is retried by maintenance; the staff change itself
        // already committed, so it is not reported as a failure here.
        privacy(&s.db).await?;
        if let Err(e) = cleanup_rooms(&s.db).await {
            tracing::warn!(
                code = e.code,
                "Interpret room cleanup pending after staff removal"
            );
        }
    }
    Ok(reply(200, value))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Presence {
    available: bool,
}
async fn presence(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
    Body(b): Body<Presence>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    sqlx::query("UPDATE interpret_agency_staff SET online_until=CASE WHEN $3 THEN now()+interval '60 seconds' ELSE NULL END WHERE org_id=$1 AND user_id=$2 AND active")
        .bind(&org).bind(&m.user).bind(b.available).execute(&s.db).await?;
    Ok(reply(
        200,
        json!({"available":b.available,"leaseSeconds":60}),
    ))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgencySession {
    session: CreateSession,
    consent_to_agency_review: bool,
}
async fn create_session(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
    Body(b): Body<AgencySession>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let (payer, p, _) = settings(&s.db, &org).await?;
    if !p.enabled {
        return Err(Error::new(
            403,
            "forbidden",
            "Agency interpretation is paused.",
        ));
    }
    let value = super::routes::create_for(
        &s,
        &h,
        b.session,
        &m.user,
        &payer,
        Some((&org, b.consent_to_agency_review, p.retention_days)),
    )
    .await?;
    Ok(reply(201, value))
}
async fn list_sessions(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let ids:Vec<Uuid>=sqlx::query_scalar("SELECT a.session_id FROM interpret_agency_sessions a JOIN interpret_sessions s ON s.id=a.session_id WHERE a.org_id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND ($2 OR a.controller_user_id=$3) ORDER BY a.created_at DESC LIMIT 50").bind(&org).bind(m.role=="manager").bind(&m.user).fetch_all(&s.db).await?;
    let mut items = Vec::new();
    for sid in ids {
        let mut tx = s.db.begin().await?;
        items.push(store::snapshot_tx(&mut tx, sid).await?);
        tx.commit().await?;
    }
    Ok(reply(200, json!({"items":items,"nextCursor":null})))
}
async fn usage(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    member(&s.db, &h, &org, true).await?;
    let (payer, p, _) = settings(&s.db, &org).await?;
    let row:(i64,i64,i64,i64)=sqlx::query_as("SELECT COALESCE(SUM(CASE WHEN r.state='reserved' THEN r.spend_micro ELSE 0 END),0)::bigint,COALESCE(SUM(r.actual_micro),0)::bigint,COALESCE(SUM(r.input_ms),0)::bigint,COALESCE(SUM(r.output_ms),0)::bigint FROM interpret_reservations r JOIN interpret_agency_sessions a ON a.session_id=r.session_id WHERE a.org_id=$1 AND r.period=$2").bind(&org).bind(store::period()).fetch_one(&s.db).await?;
    Ok(reply(
        200,
        json!({"orgId":org,"reservedMicrousd":row.0,"spentMicrousd":row.1,"inputMs":row.2,"outputMs":row.3,"monthlyCapMicrousd":p.monthly_cap_microusd,"payerUsage":store::usage(&s.db,&payer,super::policy::Policy::load().ok().as_ref()).await?}),
    ))
}
pub async fn budget(tx: &mut Transaction<'_, Postgres>, sid: Uuid, money: i64) -> Result<()> {
    let org: Option<String> =
        sqlx::query_scalar("SELECT org_id FROM interpret_agency_sessions WHERE session_id=$1")
            .bind(sid)
            .fetch_optional(&mut **tx)
            .await?;
    if let Some(org) = org {
        let p: Value =
            sqlx::query_scalar("SELECT policy FROM interpret_agencies WHERE org_id=$1 FOR UPDATE")
                .bind(&org)
                .fetch_one(&mut **tx)
                .await?;
        let used:i64=sqlx::query_scalar("SELECT COALESCE(SUM(CASE WHEN r.state='reserved' THEN r.spend_micro ELSE COALESCE(r.actual_micro,0) END),0)::bigint FROM interpret_reservations r JOIN interpret_agency_sessions a ON a.session_id=r.session_id WHERE a.org_id=$1 AND r.period=$2").bind(&org).bind(store::period()).fetch_one(&mut **tx).await?;
        if p["enabled"] != true
            || used
                .checked_add(money)
                .filter(|n| *n <= p["monthlyCapMicrousd"].as_i64().unwrap_or(0))
                .is_none()
        {
            return Err(Error::new(
                402,
                "usage-cap-reached",
                "The agency's interpretation allowance is paused or exhausted.",
            ));
        }
    }
    Ok(())
}

// Review and room endpoints are defined below. All record reads re-authorize the
// current tenant membership and staff assignment rather than trusting a job UUID.

pub async fn review_json(db: &PgPool, id: Uuid) -> Result<Value> {
    sqlx::query_scalar("SELECT jsonb_build_object('id',id,'sessionId',session_id,'orgId',org_id,'state',state,'revision',revision,'requesterId',requester_id,'assignedUserId',assigned_user_id,'shareSources',share_sources,'reason',reason,'createdAt',created_at,'expiresAt',expires_at) FROM interpret_reviews WHERE id=$1")
        .bind(id).fetch_optional(db).await?.ok_or_else(missing)
}
async fn review_for(db: &PgPool, m: &Member, id: Uuid) -> Result<Value> {
    let v = review_json(db, id).await?;
    if v["state"] == "cancelled"
        || v["orgId"] != m.org
        || (m.role != "manager" && v["assignedUserId"] != m.user)
    {
        return Err(missing());
    }
    Ok(v)
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewInput {
    org_id: String,
    reason: String,
    share_sources: bool,
}
async fn request_review(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<ReviewInput>,
) -> Result<Response> {
    let user = authorize_session(&s.db, &h, sid).await?;
    super::routes::controller(&s.db, sid, &user).await?;
    let (payer, p, _) = settings(&s.db, &b.org_id).await?;
    let (_, session) = store::access(&s.db, sid, &user).await?;
    if !p.enabled || b.reason.chars().count() > 1000 {
        return Err(bad(
            "This agency is unavailable or the request is too long.",
        ));
    }
    // A private agency is reachable only from its own explicitly bound session.
    if !p.directory_listed && session["agencyId"] != b.org_id {
        return Err(missing());
    }
    // A session funded by an agency stays inside that agency: its sources and
    // transcripts belong to the sponsoring organization, so a member must not
    // route them to a different (even publicly listed) agency.
    if session["agencyId"].is_string() && session["agencyId"] != b.org_id {
        return Err(missing());
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    // Public personal requests retain their own payer; requesting help never
    // permits a customer to spend an unrelated organization's wallet.
    let _ = payer;
    let scope = format!("review-request/{sid}");
    let request = serde_json::to_value(&b)?;
    if let Some((status, value)) = store::idem(&mut tx, &user, &scope, &h, &request).await? {
        return Ok(reply(status, value));
    }
    let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_reviews WHERE session_id=$1 AND (state IN ('queued','assigned','human') OR room_cleanup_pending))").bind(sid).fetch_one(&mut *tx).await?;
    if active {
        return Err(Error::new(
            409,
            "operation-in-progress",
            "This conversation already has an open interpreter request.",
        ));
    }
    let jid = Uuid::new_v4();
    let room = format!("interpret-{sid}-{jid}");
    sqlx::query("INSERT INTO interpret_reviews(id,session_id,org_id,requester_id,share_sources,reason,room) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(jid).bind(sid).bind(&b.org_id).bind(&user).bind(b.share_sources).bind(&b.reason).bind(room).execute(&mut *tx).await?;
    sqlx::query("UPDATE interpret_sessions SET assistance_state='requested',revision=revision+1 WHERE id=$1").bind(sid).execute(&mut *tx).await?;
    let snapshot = store::snapshot_tx(&mut tx, sid).await?;
    store::event(
        &mut tx,
        sid,
        None,
        None,
        json!({"type":"session.updated","session":snapshot}),
    )
    .await?;
    let value = json!({"id":jid,"sessionId":sid,"orgId":b.org_id,"state":"queued","revision":1,"requesterId":user,"assignedUserId":null,"shareSources":b.share_sources,"reason":b.reason,"createdAt":now(),"expiresAt":(chrono::Utc::now()+chrono::Duration::minutes(30)).to_rfc3339()});
    store::finish_idem(&mut tx, &user, &scope, &h, 201, &value).await?;
    tx.commit().await?;
    Ok(reply(201, value))
}
async fn session_reviews(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response> {
    let user = authorize_session(&s.db, &h, sid).await?;
    store::access(&s.db, sid, &user).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM interpret_reviews WHERE session_id=$1 ORDER BY created_at DESC LIMIT 20",
    )
    .bind(sid)
    .fetch_all(&s.db)
    .await?;
    let mut items = Vec::new();
    for id in ids {
        items.push(review_json(&s.db, id).await?);
    }
    Ok(reply(200, json!({"items":items})))
}
async fn queue(
    State(s): State<Arc<ApiState>>,
    Path(org): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let ids:Vec<Uuid>=sqlx::query_scalar("SELECT r.id FROM interpret_reviews r JOIN interpret_sessions s ON s.id=r.session_id WHERE r.org_id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND (r.state IN ('queued','assigned','human') OR r.created_at>now()-interval '1 day') AND ($2 OR r.assigned_user_id=$3 OR r.state='queued') ORDER BY r.created_at LIMIT 100")
        .bind(&org).bind(m.role=="manager").bind(&m.user).fetch_all(&s.db).await?;
    let mut items = Vec::new();
    for id in ids {
        items.push(review_json(&s.db, id).await?);
    }
    Ok(reply(200, json!({"items":items})))
}
async fn record(
    State(s): State<Arc<ApiState>>,
    Path((org, job)): Path<(String, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let request = review_for(&s.db, &m, job).await?;
    let sid = id(&request, "sessionId")?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    recheck(&mut tx, &m, false).await?;
    let current:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_reviews WHERE id=$1 AND state<>'cancelled' AND expires_at>now() AND (assigned_user_id=$2 OR $3))").bind(job).bind(&m.user).bind(m.role=="manager").fetch_one(&mut *tx).await?;
    if !current {
        return Err(missing());
    }
    let mut session = store::snapshot_tx(&mut tx, sid).await?;
    if request["shareSources"] != true {
        session["contextIds"] = json!([]);
        tx.commit().await?;
        return Ok(reply(
            200,
            json!({"request":request,"session":session,"turns":[],"contexts":[],"corrections":[]}),
        ));
    }
    // Hold the review row until the read completes to serialize cancellation.
    sqlx::query("SELECT id FROM interpret_reviews WHERE id=$1 FOR SHARE")
        .bind(job)
        .execute(&mut *tx)
        .await?;
    let turns: Vec<Value> = sqlx::query_scalar(
        "SELECT data FROM interpret_turns WHERE session_id=$1 ORDER BY created_at DESC LIMIT 20",
    )
    .bind(sid)
    .fetch_all(&mut *tx)
    .await?;
    let contexts: Vec<Value> = if request["shareSources"] == true {
        sqlx::query_scalar(
            "SELECT data FROM interpret_contexts WHERE session_id=$1 ORDER BY created_at LIMIT 20",
        )
        .bind(sid)
        .fetch_all(&mut *tx)
        .await?
    } else {
        Vec::new()
    };
    let corrections:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'turnId',turn_id,'language',language,'text',text,'note',note,'reviewerId',reviewer_id,'createdAt',created_at) FROM interpret_corrections WHERE review_id=$1 ORDER BY created_at").bind(job).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(reply(
        200,
        json!({"request":request,"session":session,"turns":turns,"contexts":contexts,"corrections":corrections}),
    ))
}
async fn review_content(
    State(s): State<Arc<ApiState>>,
    Path((org, job, cid)): Path<(String, Uuid, Uuid)>,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<super::routes::ContentQuery>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let request = review_for(&s.db, &m, job).await?;
    if request["shareSources"] != true {
        return Err(missing());
    }
    let sid = id(&request, "sessionId")?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    recheck(&mut tx, &m, false).await?;
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_reviews WHERE id=$1 AND share_sources AND state<>'cancelled' AND expires_at>now() AND (assigned_user_id=$2 OR $3))").bind(job).bind(&m.user).bind(m.role=="manager").fetch_one(&mut *tx).await?;
    if !allowed {
        return Err(missing());
    }
    // Keep cancellation serialized until the bounded media fetch finishes.
    let response = super::routes::content_for(&s, sid, cid, &h, q).await?;
    tx.commit().await?;
    Ok(response)
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assignment {
    user_id: String,
}
async fn assign(
    State(s): State<Arc<ApiState>>,
    Path((org, job)): Path<(String, Uuid)>,
    h: HeaderMap,
    Body(b): Body<Assignment>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    if m.role != "manager" && m.user != b.user_id {
        return Err(Error::new(
            403,
            "forbidden",
            "Only a manager can assign another interpreter.",
        ));
    }
    let value = review_json(&s.db, job).await?;
    if value["orgId"] != org {
        return Err(missing());
    }
    let sid = id(&value, "sessionId")?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    recheck(&mut tx, &m, false).await?;
    let row:Option<(String,i64)>=sqlx::query_as("SELECT state,revision FROM interpret_reviews WHERE id=$1 AND org_id=$2 AND expires_at>now() FOR UPDATE").bind(job).bind(&org).fetch_optional(&mut *tx).await?;
    let (state, rev) = row.ok_or_else(missing)?;
    let scope = format!("review-assignment/{job}");
    let request = serde_json::to_value(&b)?;
    if let Some((status, v)) = store::idem(&mut tx, &m.user, &scope, &h, &request).await? {
        return Ok(reply(status, v));
    }
    revision(&h, rev)?;
    if !matches!(state.as_str(), "queued" | "assigned") {
        return Err(Error::new(
            409,
            "operation-in-progress",
            "This request cannot be reassigned in its current state.",
        ));
    }
    let staff:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_agency_staff WHERE org_id=$1 AND user_id=$2 AND active AND role IN ('interpreter','reviewer','manager'))").bind(&org).bind(&b.user_id).fetch_one(&mut *tx).await?;
    if !staff {
        return Err(bad("Select a current agency interpreter or reviewer."));
    }
    let pairs:Value=sqlx::query_scalar("SELECT language_pairs FROM interpret_agency_staff WHERE org_id=$1 AND user_id=$2 AND active FOR SHARE").bind(&org).bind(&b.user_id).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
    let session = store::snapshot_tx(&mut tx, sid).await?;
    for direction in session["tracks"].as_array().ok_or_else(missing)? {
        let pair = format!(
            "{}:{}",
            strv(direction, "sourceLanguage")?,
            strv(direction, "targetLanguage")?
        );
        if !pairs
            .as_array()
            .map(|p| p.iter().any(|x| x.as_str() == Some(pair.as_str())))
            .unwrap_or(false)
        {
            return Err(bad(
                "The interpreter must declare every language direction in this conversation.",
            ));
        }
    }
    sqlx::query("UPDATE interpret_reviews SET assigned_user_id=$2,state='assigned',revision=revision+1 WHERE id=$1").bind(job).bind(&b.user_id).execute(&mut *tx).await?;
    let mut v = value;
    v["assignedUserId"] = json!(b.user_id);
    v["state"] = json!("assigned");
    v["revision"] = json!(rev + 1);
    store::finish_idem(&mut tx, &m.user, &scope, &h, 200, &v).await?;
    tx.commit().await?;
    Ok(reply(200, v))
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CorrectionInput {
    turn_id: Uuid,
    language: String,
    text: String,
    note: String,
}
async fn correct(
    State(s): State<Arc<ApiState>>,
    Path((org, job)): Path<(String, Uuid)>,
    h: HeaderMap,
    Body(b): Body<CorrectionInput>,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    let request = review_for(&s.db, &m, job).await?;
    lang(&b.language)?;
    if b.text.trim().is_empty() || b.text.chars().count() > 16000 || b.note.chars().count() > 1000 {
        return Err(bad(
            "Keep a correction under 16,000 characters and its note under 1,000.",
        ));
    }
    let sid = id(&request, "sessionId")?;
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    recheck(&mut tx, &m, false).await?;
    let state:Option<String>=sqlx::query_scalar("SELECT state FROM interpret_reviews WHERE id=$1 AND org_id=$2 AND share_sources AND expires_at>now() AND (assigned_user_id=$3 OR $4) FOR UPDATE").bind(job).bind(&org).bind(&m.user).bind(m.role=="manager").fetch_optional(&mut *tx).await?;
    let state = state.ok_or_else(missing)?;
    if !matches!(state.as_str(), "assigned" | "human" | "completed") {
        return Err(bad("Claim this review before correcting it."));
    }
    let scope = format!("review-correction/{job}");
    let payload = serde_json::to_value(&b)?;
    if let Some((status, v)) = store::idem(&mut tx, &m.user, &scope, &h, &payload).await? {
        return Ok(reply(status, v));
    }
    let turn: Value = sqlx::query_scalar(
        "SELECT data FROM interpret_turns WHERE id=$1 AND session_id=$2 FOR UPDATE",
    )
    .bind(b.turn_id)
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(missing)?;
    if turn["result"]["language"] != b.language || !turn["result"]["text"].is_string() {
        return Err(bad(
            "A correction must retain the original turn's target language.",
        ));
    }
    let cid = Uuid::new_v4();
    sqlx::query("INSERT INTO interpret_corrections(id,review_id,session_id,turn_id,reviewer_id,language,text,note) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(cid).bind(job).bind(sid).bind(b.turn_id).bind(&m.user).bind(&b.language).bind(&b.text).bind(&b.note).execute(&mut *tx).await?;
    let correction = json!({"id":cid,"turnId":b.turn_id,"language":b.language,"text":b.text,"note":b.note,"reviewerId":m.user,"createdAt":now()});
    let mut corrected = turn;
    if !corrected["corrections"].is_array() {
        corrected["corrections"] = json!([]);
    }
    corrected["corrections"]
        .as_array_mut()
        .ok_or_else(|| bad("Invalid correction history."))?
        .push(correction.clone());
    if corrected["corrections"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0)
        > 20
    {
        return Err(bad("This turn has reached its correction history limit."));
    }
    sqlx::query("UPDATE interpret_turns SET data=$2 WHERE id=$1")
        .bind(b.turn_id)
        .bind(&corrected)
        .execute(&mut *tx)
        .await?;
    store::event(
        &mut tx,
        sid,
        corrected["track"].as_str(),
        corrected["epoch"].as_i64(),
        json!({"type":"turn.updated","turn":corrected}),
    )
    .await?;
    store::finish_idem(&mut tx, &m.user, &scope, &h, 201, &correction).await?;
    tx.commit().await?;
    Ok(reply(201, correction))
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoomInput {
    request_id: Uuid,
    consent_to_audio: bool,
}
pub(super) fn human_configured() -> bool {
    std::env::var("ALLTERNIT_INTERPRET_HUMAN_ENABLED").as_deref() == Ok("1")
        && crate::routes::livekit_admin::LiveKitConfig::from_env().is_some()
}
fn livekit() -> Result<crate::routes::livekit_admin::LiveKitHttpAdmin> {
    // The operator must approve transport/retention costs and actual staffing.
    // Cleanup deliberately bypasses this admission flag so disabling service
    // never prevents existing rooms from being deleted.
    if !human_configured() {
        return Err(Error::new(
            503,
            "provider-unconfigured",
            "Human interpreter audio has not been enabled for this service.",
        ));
    }
    crate::routes::livekit_admin::LiveKitConfig::from_env()
        .map(crate::routes::livekit_admin::LiveKitHttpAdmin::new)
        .ok_or_else(|| {
            Error::new(
                503,
                "provider-unconfigured",
                "Human audio is not configured for this service.",
            )
        })
}
async fn human_room(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<RoomInput>,
) -> Result<Response> {
    use crate::routes::livekit_admin::LiveKitAdminClient;
    let user = store::caller(&s.db, &h).await?;
    if !b.consent_to_audio {
        return Err(bad(
            "Choose Join interpreter to allow live audio for this conversation.",
        ));
    }
    let job = review_json(&s.db, b.request_id).await?;
    if job["sessionId"] != sid.to_string() {
        return Err(missing());
    }
    let assigned = job["assignedUserId"].as_str().ok_or_else(|| {
        Error::new(
            409,
            "operation-in-progress",
            "No interpreter has accepted this request yet.",
        )
    })?;
    if user == assigned {
        member(&s.db, &h, strv(&job, "orgId")?, false).await?;
    } else {
        authorize_session(&s.db, &h, sid).await?;
        store::access(&s.db, sid, &user).await?;
    }
    let lk = livekit()?;
    let payer: String =
        sqlx::query_scalar("SELECT owner_user_id FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_optional(&s.db)
            .await?
            .ok_or_else(missing)?;
    let policy = super::policy::Policy::load()?;
    if store::usage(&s.db, &payer, Some(&policy)).await?["allowed"] != true {
        return Err(Error::new(
            402,
            "usage-cap-reached",
            "The sponsoring account needs an active interpretation allowance.",
        ));
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let room:Option<String>=sqlx::query_scalar("SELECT r.room FROM interpret_reviews r JOIN interpret_agency_staff a ON a.org_id=r.org_id AND a.user_id=r.assigned_user_id JOIN interpret_agencies org ON org.org_id=r.org_id WHERE r.id=$1 AND r.session_id=$2 AND r.state IN ('assigned','human') AND r.expires_at>now() AND NOT r.room_cleanup_pending AND a.active AND org.policy->>'enabled'='true' FOR UPDATE OF r")
        .bind(b.request_id).bind(sid).fetch_optional(&mut *tx).await?;
    let room = room.ok_or_else(missing)?;
    // Room identity is a stable opaque hash. No email/display name in tokens.
    let identity = format!("interpret-{}", hash(user.as_bytes()));
    let credentials = lk
        .participant_access_ttl(&room, &identity, true, 60)
        .map_err(|_| {
            Error::new(
                503,
                "provider-unconfigured",
                "Human audio cannot be connected right now.",
            )
        })?;
    let changed=sqlx::query("UPDATE interpret_reviews SET state='human',revision=revision+1 WHERE id=$1 AND state='assigned'").bind(b.request_id).execute(&mut *tx).await?.rows_affected();
    if changed > 0 {
        sqlx::query("UPDATE interpret_sessions SET assistance_state='human',revision=revision+1 WHERE id=$1").bind(sid).execute(&mut *tx).await?;
        sqlx::query("UPDATE interpret_participants SET epoch=epoch+1 WHERE session_id=$1")
            .bind(sid)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE interpret_connections SET active_until=now() WHERE session_id=$1")
            .bind(sid)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE interpret_turns SET interrupted=true WHERE session_id=$1 AND data->>'status' IN ('queued','running')").bind(sid).execute(&mut *tx).await?;
        let session = store::snapshot_tx(&mut tx, sid).await?;
        store::event(
            &mut tx,
            sid,
            None,
            None,
            json!({"type":"session.updated","session":session}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(reply(
        200,
        json!({"requestId":b.request_id,"url":credentials.url,"token":credentials.token,"identity":identity,"expiresAt":(chrono::Utc::now()+chrono::Duration::seconds(60)).to_rfc3339()}),
    ))
}
async fn end_request(
    db: &PgPool,
    id: Uuid,
    complete: bool,
    staff: Option<&Member>,
) -> Result<Value> {
    let job = review_json(db, id).await?;
    let sid = super::types::id(&job, "sessionId")?;
    let mut tx = db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let state: String =
        sqlx::query_scalar("SELECT state FROM interpret_reviews WHERE id=$1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if let Some(m) = staff {
        recheck(&mut tx, m, false).await?;
        let permitted:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_reviews WHERE id=$1 AND org_id=$2 AND (assigned_user_id=$3 OR $4))").bind(id).bind(&m.org).bind(&m.user).bind(m.role=="manager").fetch_one(&mut *tx).await?;
        if !permitted {
            return Err(missing());
        }
    }
    if matches!(state.as_str(), "completed" | "cancelled") {
        tx.commit().await?;
        cleanup_rooms_for(db, Some(id)).await?;
        return review_json(db, id).await;
    }
    sqlx::query("UPDATE interpret_reviews SET state=$2,revision=revision+1,room_cleanup_pending=(state='human') WHERE id=$1")
        .bind(id).bind(if complete {"completed"} else {"cancelled"}).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE interpret_sessions SET assistance_state=$2,revision=revision+1 WHERE id=$1",
    )
    .bind(sid)
    .bind(if state == "human" { "ending" } else { "ai" })
    .execute(&mut *tx)
    .await?;
    let session = store::snapshot_tx(&mut tx, sid).await?;
    store::event(
        &mut tx,
        sid,
        None,
        None,
        json!({"type":"session.updated","session":session}),
    )
    .await?;
    tx.commit().await?;
    if state == "human" {
        cleanup_rooms_for(db, Some(id)).await?;
    }
    review_json(db, id).await
}
async fn complete(
    State(s): State<Arc<ApiState>>,
    Path((org, job)): Path<(String, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let m = member(&s.db, &h, &org, false).await?;
    review_for(&s.db, &m, job).await?;
    Ok(reply(200, end_request(&s.db, job, true, Some(&m)).await?))
}
async fn cancel(
    State(s): State<Arc<ApiState>>,
    Path((sid, job)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = authorize_session(&s.db, &h, sid).await?;
    super::routes::controller(&s.db, sid, &user).await?;
    if review_json(&s.db, job).await?["sessionId"] != sid.to_string() {
        return Err(missing());
    }
    Ok(reply(200, end_request(&s.db, job, false, None).await?))
}
pub async fn cleanup_rooms(db: &PgPool) -> Result<()> {
    cleanup_rooms_for(db, None).await
}
async fn cleanup_rooms_for(db: &PgPool, only: Option<Uuid>) -> Result<()> {
    let rows:Vec<(Uuid,Uuid,String)>=sqlx::query_as("SELECT id,session_id,room FROM interpret_reviews WHERE room_cleanup_pending AND ($1::uuid IS NULL OR id=$1) ORDER BY created_at LIMIT 20").bind(only).fetch_all(db).await?;
    if rows.is_empty() {
        return Ok(());
    }
    let lk = crate::routes::livekit_admin::LiveKitConfig::from_env()
        .map(crate::routes::livekit_admin::LiveKitHttpAdmin::new)
        .ok_or_else(|| {
            Error::new(
                503,
                "provider-unconfigured",
                "Interpreter room cleanup needs its existing LiveKit configuration.",
            )
        })?;
    for (id, sid, room) in rows {
        lk.close_interpret_room(&room).await.map_err(|_| {
            Error::new(
                503,
                "provider-unavailable",
                "Interpreter audio is closing. Try again; AI remains paused until it closes.",
            )
        })?;
        let mut tx = db.begin().await?;
        store::lock_session(&mut tx, sid, false).await?;
        sqlx::query("UPDATE interpret_reviews SET room_cleanup_pending=false WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_reviews WHERE session_id=$1 AND (state IN ('queued','assigned','human') OR room_cleanup_pending))").bind(sid).fetch_one(&mut *tx).await?;
        if !active {
            sqlx::query("UPDATE interpret_sessions SET assistance_state='ai',revision=revision+1 WHERE id=$1").bind(sid).execute(&mut *tx).await?;
            let live:bool=sqlx::query_scalar("SELECT deleted_at IS NULL AND expires_at>now() FROM interpret_sessions WHERE id=$1").bind(sid).fetch_one(&mut *tx).await?;
            if live {
                let session = store::snapshot_tx(&mut tx, sid).await?;
                store::event(
                    &mut tx,
                    sid,
                    None,
                    None,
                    json!({"type":"session.updated","session":session}),
                )
                .await?;
            }
        }
        tx.commit().await?;
    }
    Ok(())
}
pub async fn privacy(db: &PgPool) -> Result<()> {
    sqlx::query("UPDATE interpret_agency_staff SET active=false,online_until=NULL WHERE user_id IN(SELECT id FROM users WHERE status='inactive')").execute(db).await?;
    // Re-evaluate each candidate under its payer/session/review locks. Taking
    // rows from multiple organizations in one UPDATE can deadlock a reviewer.
    let ids:Vec<(Uuid,Uuid)>=sqlx::query_as("SELECT r.id,r.session_id FROM interpret_reviews r JOIN interpret_sessions s ON s.id=r.session_id JOIN interpret_agencies a ON a.org_id=r.org_id WHERE r.state IN ('queued','assigned','human') AND (r.expires_at<=now() OR s.deleted_at IS NOT NULL OR s.expires_at<=now() OR a.policy->>'enabled'<>'true' OR (r.assigned_user_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM interpret_agency_staff f WHERE f.org_id=r.org_id AND f.user_id=r.assigned_user_id AND f.active))) ORDER BY r.created_at LIMIT 50").fetch_all(db).await?;
    for (job, sid) in ids {
        let mut tx = db.begin().await?;
        store::lock_session(&mut tx, sid, false).await?;
        let cancelled:Option<bool>=sqlx::query_scalar("UPDATE interpret_reviews r SET room_cleanup_pending=(r.state='human'),state='cancelled',reason='',revision=revision+1 FROM interpret_sessions s,interpret_agencies a WHERE r.id=$1 AND s.id=r.session_id AND a.org_id=r.org_id AND r.state IN ('queued','assigned','human') AND (r.expires_at<=now() OR s.deleted_at IS NOT NULL OR s.expires_at<=now() OR a.policy->>'enabled'<>'true' OR (r.assigned_user_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM interpret_agency_staff f WHERE f.org_id=r.org_id AND f.user_id=r.assigned_user_id AND f.active))) RETURNING room_cleanup_pending").bind(job).fetch_optional(&mut *tx).await?;
        if let Some(pending) = cancelled {
            sqlx::query(
                "UPDATE interpret_sessions SET assistance_state=$2,revision=revision+1 WHERE id=$1",
            )
            .bind(sid)
            .bind(if pending { "ending" } else { "ai" })
            .execute(&mut *tx)
            .await?;
            let live:bool=sqlx::query_scalar("SELECT deleted_at IS NULL AND expires_at>now() FROM interpret_sessions WHERE id=$1").bind(sid).fetch_one(&mut *tx).await?;
            if live {
                let session = store::snapshot_tx(&mut tx, sid).await?;
                store::event(
                    &mut tx,
                    sid,
                    None,
                    None,
                    json!({"type":"session.updated","session":session}),
                )
                .await?;
            }
        }
        tx.commit().await?;
    }
    sqlx::query("UPDATE interpret_reviews r SET reason='' WHERE EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=r.session_id AND (s.deleted_at IS NOT NULL OR s.expires_at<=now()))").execute(db).await?;
    sqlx::query("UPDATE interpret_corrections c SET text='',note='' WHERE EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=c.session_id AND (s.deleted_at IS NOT NULL OR s.expires_at<=now()))").execute(db).await?;
    Ok(())
}
