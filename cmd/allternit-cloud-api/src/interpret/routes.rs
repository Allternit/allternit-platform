use super::{media, policy::Policy, store, transport, types::*};
use crate::ApiState;
use axum::{
    async_trait,
    extract::{DefaultBodyLimit, FromRequest, Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use std::sync::Arc;
use uuid::Uuid;

/// Bounded typed JSON rejection uses the frozen coded error envelope too.
pub struct Body<T>(pub T);
#[async_trait]
impl<S, T> FromRequest<S> for Body<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = Error;
    async fn from_request(req: Request, _state: &S) -> Result<Self> {
        let bytes = axum::body::to_bytes(req.into_body(), 65536)
            .await
            .map_err(|_| bad("Request exceeds 64 KiB."))?;
        serde_json::from_slice(&bytes)
            .map(Body)
            .map_err(|_| bad("Invalid Interpret request shape."))
    }
}
pub fn wire(mut v: Value) -> Value {
    omit_nulls(&mut v);
    v
}
pub fn omit_nulls(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, v| {
                !v.is_null() || k == "participantId" || k == "nextCursor" || k == "assignedUserId"
            });
            for v in o.values_mut() {
                omit_nulls(v)
            }
        }
        Value::Array(a) => {
            for v in a {
                omit_nulls(v)
            }
        }
        _ => {}
    }
}
pub(super) fn reply(status: u16, v: Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
        Json(wire(v)),
    )
        .into_response()
}
pub fn routes(state: Arc<ApiState>) -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v1/interpret/capabilities", get(capabilities))
        .route(
            "/api/v1/interpret/profile",
            get(super::profile::get).put(super::profile::put),
        )
        .route("/api/v1/interpret/usage", get(usage))
        .route(
            "/api/v1/interpret/sessions",
            get(list_sessions).post(create_session),
        )
        .route(
            "/api/v1/interpret/sessions/:sid",
            get(get_session).delete(delete_session),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/contexts",
            post(add_context),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/contexts/:cid",
            get(get_context),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/contexts/:cid/content",
            get(context_content),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/turns",
            get(list_turns).post(create_turn),
        )
        .route("/api/v1/interpret/sessions/:sid/turns/:tid", get(get_turn))
        .route(
            "/api/v1/interpret/sessions/:sid/turns/:tid/audio",
            get(turn_audio),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/turns/:tid/interrupt",
            post(interrupt),
        )
        .route("/api/v1/interpret/sessions/:sid/events", get(events))
        .route(
            "/api/v1/interpret/sessions/:sid/connections",
            post(transport::connection),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/stream",
            get(transport::upgrade),
        )
        .route("/api/v1/interpret/sessions/:sid/invites", post(invite))
        .route("/api/v1/interpret/join", post(join))
        .route(
            "/api/v1/interpret/sessions/:sid/guest-invites",
            post(super::guest::create_invite),
        )
        .route("/api/v1/interpret/guest/join", post(super::guest::join))
        .route(
            "/api/v1/interpret/sessions/:sid/guests/:gid",
            axum::routing::delete(super::guest::revoke),
        )
        .route(
            "/api/v1/interpret/sessions/:sid/participants/:pid",
            axum::routing::delete(remove_participant),
        )
        .layer(axum::middleware::from_fn_with_state(
            state,
            super::agency::session_gate,
        ))
        .layer(DefaultBodyLimit::max(65536))
        .layer(axum::middleware::from_fn(no_store))
}
pub(super) async fn no_store(req: Request, next: axum::middleware::Next) -> Response {
    let mut r = next.run(req).await;
    let json = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("application/json"))
        .unwrap_or(false);
    if r.status().is_client_error() && !json {
        r = Error::new(
            r.status().as_u16(),
            if r.status().as_u16() == 404 {
                "not-found"
            } else {
                "invalid-request"
            },
            "Invalid Interpret request URL, query or body.",
        )
        .into_response();
    }

    r.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    r
}
async fn capabilities(State(s): State<Arc<ApiState>>, h: HeaderMap) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    let p = Policy::load().ok().map(|p| p.scoped(&user));
    let mut languages = serde_json::Map::new();
    for l in LANGS {
        let mut ops = serde_json::Map::new();
        for op in ["text", "vision", "stt", "tts", "liveStt"] {
            ops.insert(
                op.into(),
                p.as_ref().map(|p| p.capability(l, op)).unwrap_or_else(
                    || json!({"state":"unconfigured","reason":"provider-unconfigured"}),
                ),
            );
        }
        languages.insert(l.into(), Value::Object(ops));
    }
    let two_person = p
        .as_ref()
        .and_then(|p| {
            p.validation
                .get("twoPerson")
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .map(|id| (p, id))
        })
        .map(|(p, id)| {
            let pairs = LANGS
                .iter()
                .filter(|l| {
                    p.capability(l, "stt")["state"] == "ready"
                        && p.capability(l, "tts")["state"] == "ready"
                })
                .count();
            if pairs >= 2 {
                json!({"state":"ready","validationId":id})
            } else {
                json!({"state":"unconfigured","reason":"provider-unconfigured"})
            }
        })
        .unwrap_or_else(|| json!({"state":"unverified","reason":"device-capability-required"}));
    Ok(reply(
        200,
        json!({"version":1,"speech":{"name":crate::speech::catalog().name,"catalogVersion":crate::speech::catalog().version,"mode":"translation"},"revision":p.as_ref().map(|p|p.version.as_str()).unwrap_or("unconfigured"),"languages":languages,"twoPerson":two_person,"humanHandoff":{"state":if super::agency::human_configured() {"unverified"} else {"unconfigured"},"reason":"provider-unconfigured"},"usage":store::usage(&s.db,&user,p.as_ref()).await?,"limits":limits()}),
    ))
}
async fn usage(State(s): State<Arc<ApiState>>, h: HeaderMap) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    Ok(reply(
        200,
        store::usage(&s.db, &user, Policy::load().ok().as_ref()).await?,
    ))
}
async fn create_session(
    State(s): State<Arc<ApiState>>,
    h: HeaderMap,
    Body(b): Body<CreateSession>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    Ok(reply(201, create_for(&s, &h, b, &user, &user, None).await?))
}
pub(super) async fn create_for(
    s: &ApiState,
    h: &HeaderMap,
    b: CreateSession,
    user: &str,
    payer: &str,
    agency: Option<(&str, bool, i64)>,
) -> Result<Value> {
    lang(&b.preferred_language)?;
    let conversation = b.conversation_mode.as_deref().unwrap_or("personal");
    let local_pair = matches!(conversation, "face_to_face" | "two_headset" | "call");
    if !matches!(
        conversation,
        "personal" | "face_to_face" | "two_headset" | "kiosk" | "call"
    ) || (local_pair && b.mode != "two_person")
    {
        return Err(bad("Check the conversation mode and tracks."));
    }
    if !matches!(b.mode.as_str(), "single" | "two_person")
        || b.tracks.len() != if b.mode == "single" { 1 } else { 2 }
    {
        return Err(bad("Invalid session tracks."));
    }
    for (i, t) in b.tracks.iter().enumerate() {
        if t.track != if i == 0 { "a" } else { "b" } {
            return Err(bad("Tracks must be ordered a, b."));
        }
        lang(&t.source_language)?;
        lang(&t.target_language)?;
    }
    if b.mode == "two_person"
        && (b.tracks[0].source_language != b.tracks[1].target_language
            || b.tracks[0].target_language != b.tracks[1].source_language)
    {
        return Err(bad("Two-person directions must be reversed."));
    }
    let mut tx = s.db.begin().await?;
    store::lock_owner(&mut tx, payer).await?;
    let scope = agency
        .map(|(org, _, _)| format!("agency-sessions/{org}"))
        .unwrap_or_else(|| "sessions".into());
    let request = json!({"session":b,"agency":agency.map(|(org,consent,days)|json!({"orgId":org,"consent":consent,"retentionDays":days}))});
    if let Some((_, v)) = store::idem(&mut tx, user, &scope, h, &request).await? {
        return Ok(v);
    }
    if let Some((org, _, _)) = agency {
        let m = super::agency::member(&s.db, h, org, false).await?;
        super::agency::recheck(&mut tx, &m, false).await?;
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_agencies WHERE org_id=$1 AND sponsor_user_id=$2 AND policy->>'enabled'='true')").bind(org).bind(payer).fetch_one(&mut *tx).await?;
        if !allowed {
            return Err(missing());
        }
    }
    // Concurrency is limited per person, not per wallet: every agency session
    // is paid by the agency's sponsor, so counting by payer would cap a whole
    // agency at two conversations. The agency's spend is bounded separately by
    // its monthly cap (agency::budget). Personal sessions keep the per-payer
    // limit and never count a person's agency-sponsored work against it.
    let count: i64 = match agency {
        Some((org, _, _)) => sqlx::query_scalar("SELECT count(*) FROM interpret_sessions s JOIN interpret_agency_sessions a ON a.session_id=s.id WHERE a.org_id=$1 AND a.controller_user_id=$2 AND s.deleted_at IS NULL AND s.expires_at>now()").bind(org).bind(user).fetch_one(&mut *tx).await?,
        None => sqlx::query_scalar("SELECT count(*) FROM interpret_sessions s WHERE s.owner_user_id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND NOT EXISTS(SELECT 1 FROM interpret_agency_sessions a WHERE a.session_id=s.id)").bind(payer).fetch_one(&mut *tx).await?,
    };
    if count >= 2 {
        return Err(Error::new(
            402,
            "usage-cap-reached",
            "Close an active Interpret session before starting another.",
        ));
    }
    let sid = Uuid::new_v4();
    let pid = Uuid::new_v4();
    let expires = (chrono::Utc::now()
        + chrono::Duration::days(agency.map(|(_, _, days)| days).unwrap_or(30)))
    .to_rfc3339();
    let tracks:Vec<Value>=b.tracks.iter().enumerate().map(|(i,t)|json!({"track":t.track,"sourceLanguage":t.source_language,"targetLanguage":t.target_language,"participantId":if i==0{Some(pid)}else{None},"epoch":0})).collect();
    let mut v = json!({"id":sid,"revision":1,"mode":b.mode,"preferredLanguage":b.preferred_language,"state":"open","tracks":tracks,"contextIds":[],"createdAt":now(),"expiresAt":expires,"lastSeq":0});
    v["conversationMode"] = json!(conversation);
    let second = local_pair.then(Uuid::new_v4);
    if let Some(id) = second {
        v["tracks"][1]["participantId"] = json!(id);
    }
    if Policy::load().is_ok_and(|p| p.is_demo(payer)) {
        v["demoUnreviewed"] = json!(true);
    }
    if let Some((org, _, _)) = agency {
        v["agencyId"] = json!(org);
    }
    v["assistance"] = json!({"state":"ai"});
    sqlx::query("INSERT INTO interpret_sessions(id,owner_user_id,data,expires_at,conversation_mode) VALUES($1,$2,$3,$4::timestamptz,$5)")
        .bind(sid)
        .bind(payer)
        .bind(&v)
        .bind(&expires)
        .bind(conversation)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO interpret_participants(id,session_id,user_id,track) VALUES($1,$2,$3,'a')",
    )
    .bind(pid)
    .bind(sid)
    .bind(&user)
    .execute(&mut *tx)
    .await?;
    if let Some(id) = second {
        sqlx::query(
            "INSERT INTO interpret_participants(id,session_id,user_id,track) VALUES($1,$2,$3,'b')",
        )
        .bind(id)
        .bind(sid)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    }
    if let Some((org, consent, _)) = agency {
        sqlx::query("INSERT INTO interpret_agency_sessions(session_id,org_id,controller_user_id,sponsor_user_id,review_consent) VALUES($1,$2,$3,$4,$5)").bind(sid).bind(org).bind(user).bind(payer).bind(consent).execute(&mut *tx).await?;
    }
    store::finish_idem(&mut tx, user, &scope, h, 201, &v).await?;
    tx.commit().await?;
    Ok(v)
}
async fn get_session(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller_in(&s.db, &h, sid).await?;
    let v = store::session(&s.db, sid, &user).await?;
    let etag = v["revision"].to_string();
    let mut r = reply(200, v);
    r.headers_mut()
        .insert("etag", etag.parse().map_err(|_| bad("Invalid revision."))?);
    Ok(r)
}
async fn list_sessions(
    State(s): State<Arc<ApiState>>,
    h: HeaderMap,
    Query(q): Query<PageQuery>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    let limit = q.limit(50)?;
    let cursor = cursor(&q)?;
    let ids:Vec<Uuid>=sqlx::query_scalar("SELECT s.id FROM interpret_sessions s WHERE s.deleted_at IS NULL AND s.expires_at>now() AND (s.owner_user_id=$1 OR EXISTS(SELECT 1 FROM interpret_participants p WHERE p.session_id=s.id AND p.user_id=$1 AND p.active)) AND ($2::uuid IS NULL OR (s.created_at,s.id)<(SELECT created_at,id FROM interpret_sessions WHERE id=$2)) ORDER BY s.created_at DESC,s.id DESC LIMIT $3").bind(&user).bind(cursor).bind(limit+1).fetch_all(&s.db).await?;
    let more = ids.len() > limit as usize;
    let mut items = Vec::new();
    for sid in ids.iter().take(limit as usize) {
        if let Err(e) = super::agency::authorize_session(&s.db, &h, *sid).await {
            if e.status == 403 || e.status == 404 {
                continue;
            } else {
                return Err(e);
            }
        }
        items.push(store::session(&s.db, *sid, &user).await?)
    }
    // Page by the last row scanned, not the last row shown: rows filtered out
    // above (for example a sponsor's agency sessions) must not end paging early.
    let next = if more {
        ids.get(limit as usize - 1).map(|id| id.to_string())
    } else {
        None
    };
    Ok(reply(200, json!({"items":items,"nextCursor":next})))
}
fn cursor(q: &PageQuery) -> Result<Option<Uuid>> {
    q.cursor
        .as_deref()
        .map(|s| s.parse().map_err(|_| bad("Invalid cursor.")))
        .transpose()
}
pub(super) async fn controller(db: &PgPool, sid: Uuid, user: &str) -> Result<()> {
    let (o, _) = store::access(db, sid, user).await?;
    let a:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track='a' AND active)").bind(sid).bind(user).fetch_one(db).await?;
    if o != user && !a {
        return Err(Error::new(
            403,
            "forbidden",
            "Only the conversation controller can do this.",
        ));
    }
    Ok(())
}
async fn lock_session(tx: &mut Transaction<'_, Postgres>, sid: Uuid) -> Result<()> {
    sqlx::query("SELECT id FROM interpret_sessions WHERE id=$1 AND deleted_at IS NULL AND expires_at>now() FOR UPDATE")
        .bind(sid)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?;
    Ok(())
}
async fn delete_session(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    let found: Option<String> =
        sqlx::query_scalar("SELECT owner_user_id FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_optional(&s.db)
            .await?;
    let agency_controller:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_agency_sessions WHERE session_id=$1 AND controller_user_id=$2)").bind(sid).bind(&user).fetch_one(&s.db).await?;
    if found.as_deref() != Some(&user) && !agency_controller {
        return Err(missing());
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, false).await?;
    sqlx::query("UPDATE interpret_sessions SET deleted_at=COALESCE(deleted_at,now()) WHERE id=$1")
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE interpret_participants SET active=false,epoch=epoch+1 WHERE session_id=$1")
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE interpret_turns SET interrupted=true WHERE session_id=$1")
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
async fn add_context(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<AddContext>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    controller(&s.db, sid, &user).await?;
    // Fast replay and revision checks precede decoding or derived-object writes.
    let scope = format!("contexts/{sid}");
    let mut retry = s.db.begin().await?;
    if let Some((status, v)) =
        store::idem(&mut retry, &user, &scope, &h, &serde_json::to_value(&b)?).await?
    {
        return Ok(reply(status, v));
    }
    retry.rollback().await?;
    let (revision,count):(i64,i64)=sqlx::query_as("SELECT revision,(SELECT count(*) FROM interpret_contexts WHERE session_id=$1) FROM interpret_sessions WHERE id=$1").bind(sid).fetch_one(&s.db).await?;
    if h.get("if-match")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim_matches('"').parse::<i64>().ok())
        != Some(revision)
    {
        return Err(Error::new(
            409,
            "revision-conflict",
            "Refresh the session before attaching this source.",
        ));
    }
    if count >= 20 {
        return Err(bad("A session can hold at most 20 sources."));
    }
    if let AddContext::Video { frames, audio, .. } = &b {
        for f in frames {
            media::require_capture(&s.db, sid, &user, f.file_id).await?;
        }
        if let VideoAudio::Present { file_id, .. } = audio {
            media::require_capture(&s.db, sid, &user, *file_id).await?;
        }
    }
    let mut extracted = media::validate_context(&s.db, &user, &b).await?;
    if serde_json::to_vec(&extracted)?.len() > 16 * 1024 * 1024 {
        return Err(Error::new(
            413,
            "media-too-large",
            "Select a smaller clip or fewer frames.",
        ));
    }
    let cid = Uuid::new_v4();
    if let Some(wav) = extracted["audio"]["wav"].as_str() {
        let raw = media::base64_decode(wav, 8 * 1024 * 1024)?;
        let object = media::save_object(&s.db, sid, &user, raw, "audio/wav", None).await?;
        if let AddContext::Video {
            audio: VideoAudio::Present { file_id, .. },
            ..
        } = &b
        {
            sqlx::query("UPDATE interpret_objects SET expires_at=LEAST(expires_at,(SELECT expires_at FROM interpret_uploads WHERE file_id=$2 AND session_id=$3)) WHERE id=$1").bind(object).bind(file_id).bind(sid).execute(&s.db).await?;
        }
        if let Some(o) = extracted["audio"].as_object_mut() {
            o.remove("wav");
            o.insert("fileId".into(), json!(object));
        }
    }

    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let scope = format!("contexts/{sid}");
    if let Some((status, v)) =
        store::idem(&mut tx, &user, &scope, &h, &serde_json::to_value(&b)?).await?
    {
        return Ok(reply(status, v));
    }
    let revision: i64 = sqlx::query_scalar("SELECT revision FROM interpret_sessions WHERE id=$1")
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
    if h.get("if-match")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim_matches('"').parse().ok())
        != Some(revision)
    {
        return Err(Error::new(
            409,
            "revision-conflict",
            "Refresh the session before attaching this source.",
        ));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM interpret_contexts WHERE session_id=$1")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    if count >= 20 {
        return Err(bad("A session can hold at most 20 sources."));
    }
    let mut expires: String =
        sqlx::query_scalar("SELECT data->>'expiresAt' FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    let source_id = match &b {
        AddContext::Image { file_id }
        | AddContext::Video { file_id, .. }
        | AddContext::Document { file_id }
        | AddContext::Text { file_id } => *file_id,
    };
    let capture_expiry: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT expires_at FROM interpret_uploads WHERE file_id=$1 AND session_id=$2",
    )
    .bind(source_id)
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(deadline) = capture_expiry {
        expires = deadline.to_rfc3339();
    }
    let coverage = match &b {
        AddContext::Image { .. } => "image",
        AddContext::Document { .. } => "pages",
        AddContext::Text { .. } => "text",
        AddContext::Video {
            audio: VideoAudio::Present { .. },
            ..
        } => "frames_and_audio",
        _ => "sampled_frames",
    };
    let v = json!({"id":cid,"pageCount":extracted["pageCount"],"source":b,"state":if extracted["audio"].is_null(){"ready"}else{"processing"},"expiresAt":expires,"coverage":coverage});
    sqlx::query("INSERT INTO interpret_contexts(id,session_id,data,extracted,source_owner_id) VALUES($1,$2,$3,$4,$5)")
        .bind(cid)
        .bind(sid)
        .bind(&v)
        .bind(extracted)
        .bind(&user)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE interpret_sessions SET revision=revision+1 WHERE id=$1")
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    store::event(
        &mut tx,
        sid,
        None,
        None,
        json!({"type":"context.updated","context":v}),
    )
    .await?;
    store::finish_idem(&mut tx, &user, &scope, &h, 201, &v).await?;
    tx.commit().await?;
    Ok(reply(201, v))
}
async fn get_context(
    State(s): State<Arc<ApiState>>,
    Path((sid, cid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    let v = context(&s.db, sid, cid).await?;
    Ok(reply(200, v))
}
async fn context(db: &PgPool, sid: Uuid, cid: Uuid) -> Result<Value> {
    sqlx::query_scalar("SELECT data FROM interpret_contexts WHERE session_id=$1 AND id=$2")
        .bind(sid)
        .bind(cid)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)
}
pub fn validate_turn(b: &CreateTurn) -> Result<()> {
    if !matches!(
        b.operation.as_str(),
        "assist" | "read" | "translate" | "explain" | "follow_up"
    ) {
        return Err(bad("Invalid Interpret operation."));
    }
    track(&b.track)?;
    lang(&b.target_language)?;
    if b.context_ids.len() > 4
        || b.context_ids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != b.context_ids.len()
    {
        return Err(bad("Select up to four unique sources."));
    }
    if !matches!(b.speech.as_str(), "required" | "if_available" | "off") {
        return Err(bad("Invalid speech preference."));
    }
    if b.operation == "follow_up" && b.parent_turn_id.is_none() {
        return Err(bad("Follow-up requires its parent turn."));
    }
    match &b.input {
        Some(TurnInput::Text { text }) => {
            if text.chars().count() > 8000 || text.trim().is_empty() {
                return Err(bad("Enter a bounded nonempty question."));
            }
        }
        Some(TurnInput::Audio {
            language,
            duration_ms,
            ..
        }) => {
            lang(language)?;
            if *duration_ms == 0 || *duration_ms > 30000 {
                return Err(bad("Audio must be at most 30 seconds."));
            }
        }
        None if b.context_ids.is_empty() => return Err(bad("Speak, type or attach a source.")),
        _ => {}
    }
    Ok(())
}
async fn create_turn(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<CreateTurn>,
) -> Result<Response> {
    let user = store::caller_in(&s.db, &h, sid).await?;
    let (owner, _) = store::access(&s.db, sid, &user).await?;
    let (_, epoch) = store::participant(&s.db, sid, &user, &b.track).await?;
    validate_turn(&b)?;
    if user.starts_with(super::guest::GUEST_PRINCIPAL_PREFIX)
        && (!b.context_ids.is_empty() || b.parent_turn_id.is_some())
    {
        return Err(Error::new(
            403,
            "forbidden",
            "Guest turns cannot reference saved material.",
        ));
    }
    let (_, session) = store::access(&s.db, sid, &user).await?;
    if session["mode"] == "two_person" {
        let configured = session["tracks"]
            .as_array()
            .and_then(|a| a.iter().find(|t| t["track"] == b.track))
            .ok_or_else(|| bad("Track direction is missing."))?;
        if configured["targetLanguage"] != b.target_language {
            return Err(bad("Use this track's configured target language."));
        }
        if let Some(TurnInput::Audio { language, .. }) = &b.input {
            if configured["sourceLanguage"] != *language {
                return Err(bad(
                    "Audio language must match this track's source language.",
                ));
            }
        }
    }

    let mut tx = s.db.begin().await?;
    store::lock_owner(&mut tx, &owner).await?;
    lock_session(&mut tx, sid).await?;
    let scope = format!("turns/{sid}");
    let request = serde_json::to_value(&b)?;
    if let Some((status, v)) = store::idem(&mut tx, &user, &scope, &h, &request).await? {
        return Ok(reply(status, v));
    }
    // A guest's turn counts against its invite; a replay above counts nothing
    // and a refused turn rolls the count back with this transaction.
    // Live audio was already counted at STT reservation. The completed
    // job and single-use utterance checks below bind it to this track/epoch.
    if !matches!(&b.input, Some(TurnInput::Live { .. })) {
        super::guest::admit_turn(&mut tx, sid, &user).await?;
    }
    let p = Policy::load()?.scoped(&owner);
    p.grant(&s.db, &owner).await?;
    p.require(&b.target_language, "text")?;
    if b.speech == "required" {
        p.require(&b.target_language, "tts")?;
    }
    let u = store::usage(&s.db, &owner, Some(&p)).await?;
    if u["allowed"] != true {
        return Err(Error::new(
            402,
            match u["reason"].as_str() {
                Some("credits_required") => "credits_required",
                Some("credits_exhausted") => "credits_exhausted",
                _ => "usage-cap-reached",
            },
            "Interpret allowance or credits are exhausted.",
        ));
    }
    let pending:i64=sqlx::query_scalar("SELECT count(*) FROM interpret_turns WHERE session_id=$1 AND track=$2 AND data->>'status' IN ('queued','running')").bind(sid).bind(&b.track).fetch_one(&mut *tx).await?;
    if pending >= 2 {
        return Err(Error::new(
            409,
            "operation-in-progress",
            "This track has two pending turns.",
        ));
    }
    let mut contexts = Vec::new();
    for cid in &b.context_ids {
        let mut v: Value = sqlx::query_scalar(
            "SELECT extracted FROM interpret_contexts WHERE id=$1 AND session_id=$2 AND data->>'state'='ready' AND (data->>'expiresAt')::timestamptz>now()",
        )
        .bind(cid)
        .bind(sid)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(missing)?;
        v["id"] = json!(cid);
        contexts.push(v);
    }
    for cid in &b.context_ids {
        let source: Value = sqlx::query_scalar(
            "SELECT data->'source' FROM interpret_contexts WHERE id=$1 AND session_id=$2",
        )
        .bind(cid)
        .bind(sid)
        .fetch_one(&mut *tx)
        .await?;
        let fid = id(&source, "fileId")?;
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM user_files f JOIN interpret_contexts c ON c.id=$3 AND c.session_id=$4 WHERE f.id=$1 AND f.user_id=COALESCE(NULLIF(c.source_owner_id,''),$2) AND f.deleted_at IS NULL)").bind(fid).bind(&owner).bind(cid).bind(sid).fetch_one(&mut *tx).await?;
        if !exists {
            return Err(Error::new(
                410,
                "context-expired",
                "This source file was deleted. Attach it again.",
            ));
        }
    }
    if !contexts.is_empty() {
        p.require(&b.target_language, "vision")?;
    }
    if serde_json::to_vec(&contexts)?.len() > 16 * 1024 * 1024 {
        return Err(bad("Select fewer source frames."));
    }
    let mut history = Vec::new();
    if let Some(parent) = b.parent_turn_id {
        let v: Value =
            sqlx::query_scalar("SELECT data FROM interpret_turns WHERE id=$1 AND session_id=$2")
                .bind(parent)
                .bind(sid)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(missing)?;
        if v["status"] != "completed" {
            return Err(bad("Parent turn must be completed."));
        }
        history.push(json!({"role":"assistant","content":v["result"]["text"]}));
    }
    if let Some(TurnInput::Audio {
        file_id,
        language,
        duration_ms,
    }) = &b.input
    {
        p.require(language, "stt")?;
        media::require_capture(&s.db, sid, &user, *file_id).await?;
        let data = media::file(&s.db, &user, *file_id, 4 * 1024 * 1024).await?;
        let (_, actual) = media::wav(&data, 30000)?;
        if actual.abs_diff(*duration_ms) > 100 {
            return Err(Error::new(422, "media-invalid", "Audio duration mismatch."));
        }
    }
    if let Some(TurnInput::Live { utterance_id }) = &b.input {
        let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_provider_jobs WHERE session_id=$1 AND track=$2 AND epoch=$3 AND request->>'utteranceId'=$4 AND state='completed')").bind(sid).bind(&b.track).bind(epoch).bind(utterance_id.to_string()).fetch_one(&mut *tx).await?;
        if !exists {
            return Err(Error::new(
                409,
                "media-not-ready",
                "Wait for the final transcript.",
            ));
        }
        let used:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_turns WHERE session_id=$1 AND request->'input'->>'utteranceId'=$2)").bind(sid).bind(utterance_id.to_string()).fetch_one(&mut *tx).await?;
        if used {
            return Err(Error::new(
                409,
                "idempotency-conflict",
                "This utterance was already submitted.",
            ));
        }
    }
    let terms:Option<Value>=sqlx::query_scalar("SELECT a.policy->'terminology' FROM interpret_agencies a JOIN interpret_agency_sessions s ON s.org_id=a.org_id WHERE s.session_id=$1").bind(sid).fetch_optional(&mut *tx).await?;
    let terms = terms.unwrap_or_else(|| json!([]));
    let mut preflight = request.clone();
    preflight["terminology"] = terms.clone();
    if let Some(TurnInput::Live { utterance_id }) = &b.input {
        let v:Value=sqlx::query_scalar("SELECT result FROM interpret_provider_jobs WHERE session_id=$1 AND request->>'utteranceId'=$2 AND track=$3 AND epoch=$4 AND state='completed'").bind(sid).bind(utterance_id.to_string()).bind(&b.track).bind(epoch).fetch_one(&mut *tx).await?;
        preflight["input"] = json!({"kind":"text","text":v["text"]});
    }
    if matches!(&b.input, Some(TurnInput::Audio { .. })) {
        // At most four UTF-8 bytes per admitted Unicode scalar. No recording is
        // sent to ASR if its maximum transcript cannot fit selected sources.
        preflight["input"] = json!({"kind":"text","text":"x".repeat((p.max_asr_chars_per_utterance as usize).min(8000)*4)});
    }
    providers_preflight(&preflight, &history, &contexts)?;
    let tid = Uuid::new_v4();
    let v = json!({"id":tid,"sessionId":sid,"track":b.track,"epoch":epoch,"status":"queued","settlement":"reserved"});
    let mut saved = request;
    saved["_terminology"] = terms;
    saved["_policy"] = serde_json::to_value(p)?;
    saved["_contexts"] = json!(b.context_ids);
    saved["_history"] = json!(history);
    saved["_inputOwner"] = json!(user);
    sqlx::query("INSERT INTO interpret_turns(id,session_id,actor_id,track,epoch,request,data) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(tid).bind(sid).bind(&user).bind(&b.track).bind(epoch).bind(saved).bind(&v).execute(&mut *tx).await?;
    store::event(
        &mut tx,
        sid,
        Some(&b.track),
        Some(epoch),
        json!({"type":"turn.updated","turn":v}),
    )
    .await?;
    store::finish_idem(&mut tx, &user, &scope, &h, 202, &v).await?;
    tx.commit().await?;
    Ok(reply(202, v))
}
async fn get_turn(
    State(s): State<Arc<ApiState>>,
    Path((sid, tid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    Ok(reply(200, turn(&s.db, sid, tid).await?))
}
async fn turn(db: &PgPool, sid: Uuid, tid: Uuid) -> Result<Value> {
    sqlx::query_scalar("SELECT data FROM interpret_turns WHERE session_id=$1 AND id=$2")
        .bind(sid)
        .bind(tid)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)
}
async fn list_turns(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Query(q): Query<PageQuery>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    let limit = q.limit(50)?;
    let rows:Vec<(Uuid,Value)>=sqlx::query_as("SELECT id,data FROM interpret_turns WHERE session_id=$1 AND ($2::uuid IS NULL OR (created_at,id)<(SELECT created_at,id FROM interpret_turns WHERE id=$2 AND session_id=$1)) ORDER BY created_at DESC,id DESC LIMIT $3").bind(sid).bind(cursor(&q)?).bind(limit+1).fetch_all(&s.db).await?;
    let next = if rows.len() > limit as usize {
        rows.get(limit as usize - 1).map(|r| r.0.to_string())
    } else {
        None
    };
    Ok(reply(
        200,
        json!({"items":rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<_>>(),"nextCursor":next}),
    ))
}
async fn events(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Query(q): Query<PageQuery>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    Ok(reply(
        200,
        event_page(
            &s.db,
            sid,
            q.after_seq
                .or_else(|| q.cursor.as_deref().and_then(|s| s.parse().ok()))
                .unwrap_or(0),
            q.limit(200)?,
        )
        .await?,
    ))
}
pub async fn event_page(db: &PgPool, sid: Uuid, after: i64, limit: i64) -> Result<Value> {
    if after < 0 {
        return Err(bad("Invalid event cursor."));
    }
    let rows:Vec<(i64,Value)>=sqlx::query_as("SELECT seq,data FROM interpret_events WHERE session_id=$1 AND seq>$2 AND data->>'durable'='true' ORDER BY seq LIMIT $3").bind(sid).bind(after).bind(limit+1).fetch_all(db).await?;
    let next = if rows.len() > limit as usize {
        rows.get(limit as usize - 1).map(|r| r.0.to_string())
    } else {
        None
    };
    Ok(
        json!({"items":rows.into_iter().take(limit as usize).map(|r|r.1).collect::<Vec<_>>(),"nextCursor":next}),
    )
}
async fn interrupt(
    State(s): State<Arc<ApiState>>,
    Path((sid, tid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
    Body(b): Body<Interrupt>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    let v = turn(&s.db, sid, tid).await?;
    let track = strv(&v, "track")?.to_string();
    let (_, epoch) = store::participant(&s.db, sid, &user, &track).await?;
    if b.epoch != epoch {
        return Err(Error::new(
            409,
            "revision-conflict",
            "This track epoch has changed.",
        ));
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let current:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track=$3 AND epoch=$4 AND active)").bind(sid).bind(&user).bind(&track).bind(b.epoch).fetch_one(&mut *tx).await?;
    if !current {
        return Err(Error::new(
            403,
            "forbidden",
            "This track was replaced or removed.",
        ));
    }

    let scope = format!("interrupt/{tid}");
    if let Some((status, v)) =
        store::idem(&mut tx, &user, &scope, &h, &json!({"epoch":b.epoch})).await?
    {
        return Ok(reply(status, v));
    }
    sqlx::query("UPDATE interpret_turns SET interrupted=true WHERE id=$1 AND session_id=$2")
        .bind(tid)
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    let mut v: Value =
        sqlx::query_scalar("SELECT data FROM interpret_turns WHERE id=$1 AND session_id=$2")
            .bind(tid)
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    v["status"] = json!("interrupted");
    if v.get("result").is_some() {
        v["result"]["speech"] = json!({"state":"interrupted"});
    }
    sqlx::query("UPDATE interpret_turns SET data=$2 WHERE id=$1")
        .bind(tid)
        .bind(&v)
        .execute(&mut *tx)
        .await?;
    store::event(
        &mut tx,
        sid,
        Some(&track),
        Some(epoch),
        json!({"type":"turn.updated","turn":v}),
    )
    .await?;
    store::finish_idem(&mut tx, &user, &scope, &h, 200, &v).await?;
    tx.commit().await?;
    Ok(reply(200, v))
}
async fn invite(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<InviteRequest>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    controller(&s.db, sid, &user).await?;
    let (_, session) = store::access(&s.db, sid, &user).await?;
    if b.track != "b" || session["mode"] != "two_person" {
        return Err(bad("Invite requires two-person track b."));
    }
    let mut tx = s.db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let scope = format!("invite/{sid}");
    if let Some((status, v)) =
        store::idem(&mut tx, &user, &scope, &h, &json!({"track":b.track})).await?
    {
        return Ok(reply(status, v));
    }
    let iid = Uuid::new_v4();
    let secret = derived_ticket("invitation", iid, &user)?;
    let expiry = chrono::Utc::now() + chrono::Duration::minutes(5);
    sqlx::query(
        "INSERT INTO interpret_invites(id,session_id,secret_hash,expires_at) VALUES($1,$2,$3,$4)",
    )
    .bind(iid)
    .bind(sid)
    .bind(hash(secret.as_bytes()))
    .bind(expiry)
    .execute(&mut *tx)
    .await?;
    let v = json!({"inviteId":iid,"secret":secret,"expiresAt":expiry.to_rfc3339(),"track":"b"});
    store::finish_idem(&mut tx, &user, &scope, &h, 201, &v).await?;
    tx.commit().await?;
    Ok(reply(201, v))
}
async fn join(
    State(s): State<Arc<ApiState>>,
    h: HeaderMap,
    Body(b): Body<Join>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    if b.secret.len() != 64 {
        return Err(missing());
    }
    let request = json!({"inviteId":b.invite_id,"secret":b.secret});
    // Recovery of a committed admission precedes the invitation's five-minute
    // admission window, but never bypasses current membership authorization.
    if let Some((_status, saved)) = store::replay(&s.db, &user, "join", &h, &request).await? {
        let sid = id(&saved, "id")?;
        let mut tx = s.db.begin().await?;
        store::lock_session(&mut tx, sid, true).await?;
        let member:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track='b' AND active)").bind(sid).bind(&user).fetch_one(&mut *tx).await?;
        if !member {
            return Err(missing());
        }
        let session = store::snapshot_tx(&mut tx, sid).await?;
        tx.commit().await?;
        return Ok(reply(200, session));
    }
    let sid:Uuid=sqlx::query_scalar("SELECT session_id FROM interpret_invites WHERE id=$1 AND secret_hash=$2 AND expires_at>now()").bind(b.invite_id).bind(hash(b.secret.as_bytes())).fetch_optional(&s.db).await?.ok_or_else(missing)?;
    let mut tx = s.db.begin().await?;
    let owner = store::lock_session(&mut tx, sid, true).await?;
    if owner == user {
        return Err(bad("The owner already controls track a."));
    }
    if let Some((_status, _saved)) = store::idem(&mut tx, &user, "join", &h, &request).await? {
        let member:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track='b' AND active)").bind(sid).bind(&user).fetch_one(&mut *tx).await?;
        if !member {
            return Err(missing());
        }
        let session = store::snapshot_tx(&mut tx, sid).await?;
        tx.commit().await?;
        return Ok(reply(200, session));
    }
    let changed=sqlx::query("UPDATE interpret_invites SET used_by=$2 WHERE id=$1 AND used_by IS NULL AND expires_at>now()").bind(b.invite_id).bind(&user).execute(&mut *tx).await?.rows_affected();
    if changed == 0 {
        return Err(Error::new(
            409,
            "ticket-used",
            "This invitation was already used.",
        ));
    }
    let seat: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT id,active FROM interpret_participants WHERE session_id=$1 AND track='b' FOR UPDATE",
    )
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((old, active)) = seat {
        if active {
            return Err(Error::new(
                409,
                "track-in-use",
                "The second seat is already occupied.",
            ));
        }
        // Retire all FK dependants before replacing the seat's identity. Old tickets
        // and participant URLs cannot name the new person.
        sqlx::query("DELETE FROM interpret_connections WHERE participant_id=$1")
            .bind(old)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO interpret_participants(id,session_id,user_id,track) VALUES($1,$2,$3,'b') ON CONFLICT(session_id,track) DO UPDATE SET id=EXCLUDED.id,user_id=EXCLUDED.user_id,active=true,epoch=interpret_participants.epoch+1").bind(Uuid::new_v4()).bind(sid).bind(&user).execute(&mut *tx).await?;
    sqlx::query("UPDATE interpret_sessions SET revision=revision+1 WHERE id=$1")
        .bind(sid)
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
    store::finish_idem(&mut tx, &user, "join", &h, 200, &session).await?;
    tx.commit().await?;
    Ok(reply(200, session))
}
async fn remove_participant(
    State(s): State<Arc<ApiState>>,
    Path((sid, pid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller_in(&s.db, &h, sid).await?;
    let mut tx = s.db.begin().await?;
    let owner = store::lock_session(&mut tx, sid, true).await?;
    let target:Option<String>=sqlx::query_scalar("SELECT user_id FROM interpret_participants WHERE id=$1 AND session_id=$2 AND track='b' FOR UPDATE").bind(pid).bind(sid).fetch_optional(&mut *tx).await?;
    let target = target.ok_or_else(missing)?;
    if user != owner && user != target {
        return Err(missing());
    }
    sqlx::query("UPDATE interpret_participants SET active=false,epoch=CASE WHEN active THEN epoch+1 ELSE epoch END WHERE id=$1 AND session_id=$2 AND track='b'").bind(pid).bind(sid).execute(&mut *tx).await?;
    sqlx::query(
        "UPDATE interpret_connections SET active_until=now(),consumed=true WHERE participant_id=$1",
    )
    .bind(pid)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE interpret_sessions SET revision=revision+1 WHERE id=$1")
        .bind(sid)
        .execute(&mut *tx)
        .await?;
    let snapshot = store::snapshot_tx(&mut tx, sid).await?;
    store::event(
        &mut tx,
        sid,
        None,
        None,
        json!({"type":"session.updated","session":snapshot}),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ContentQuery {
    part: String,
    at_ms: Option<u64>,
    page_number: Option<u64>,
}
async fn context_content(
    State(s): State<Arc<ApiState>>,
    Path((sid, cid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
    Query(q): Query<ContentQuery>,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    content_for(&s, sid, cid, &h, q).await
}
pub(super) async fn content_for(
    s: &ApiState,
    sid: Uuid,
    cid: Uuid,
    h: &HeaderMap,
    q: ContentQuery,
) -> Result<Response> {
    let owner:String=sqlx::query_scalar("SELECT owner_user_id FROM interpret_sessions WHERE id=$1 AND deleted_at IS NULL AND expires_at>now()").bind(sid).fetch_optional(&s.db).await?.ok_or_else(missing)?;
    let c = context(&s.db, sid, cid).await?;
    if c["state"] != "ready"
        || chrono::DateTime::parse_from_rfc3339(strv(&c, "expiresAt")?)
            .map(|d| d.timestamp() <= chrono::Utc::now().timestamp())
            .unwrap_or(true)
    {
        return Err(missing());
    }
    if q.part == "frame" || q.part == "page" {
        let x: Value = sqlx::query_scalar(
            "SELECT extracted FROM interpret_contexts WHERE id=$1 AND session_id=$2 AND data->>'state'='ready' AND (data->>'expiresAt')::timestamptz>now()",
        )
        .bind(cid)
        .bind(sid)
        .fetch_one(&s.db)
        .await?;
        let frame = x["images"]
            .as_array()
            .and_then(|a| {
                a.iter().find(|v| {
                    if q.part == "page" {
                        q.page_number.is_some() && v["pageNumber"].as_u64() == q.page_number
                    } else {
                        q.at_ms.is_some() && v["atMs"].as_u64() == q.at_ms
                    }
                })
            })
            .ok_or_else(missing)?;
        return media_response(
            media::base64_decode(strv(frame, "jpeg")?, 10 * 1024 * 1024)?,
            "image/jpeg",
            &h,
        );
    }
    let (file_id, limit, mime) = if q.part == "audio" {
        (
            id(&c["source"]["audio"], "fileId")?,
            8 * 1024 * 1024,
            "audio/wav",
        )
    } else if q.part == "source" {
        let kind = strv(&c["source"], "kind")?;
        (
            id(&c["source"], "fileId")?,
            if kind == "video" {
                100 * 1024 * 1024
            } else if kind == "document" {
                20 * 1024 * 1024
            } else if kind == "text" {
                8000
            } else {
                10 * 1024 * 1024
            },
            match kind {
                "video" => "video/mp4",
                "document" => "application/pdf",
                "text" => "text/plain; charset=utf-8",
                _ => "image/jpeg",
            },
        )
    } else {
        return Err(bad("Invalid media part."));
    };
    let source_owner: String = sqlx::query_scalar("SELECT COALESCE(NULLIF(source_owner_id,''),$3) FROM interpret_contexts WHERE id=$1 AND session_id=$2").bind(cid).bind(sid).bind(&owner).fetch_one(&s.db).await?;
    let bytes = media::file(&s.db, &source_owner, file_id, limit).await?;
    let actual_mime = if mime == "image/jpeg" {
        match image::guess_format(&bytes).ok() {
            Some(image::ImageFormat::Png) => "image/png",
            Some(image::ImageFormat::WebP) => "image/webp",
            _ => mime,
        }
    } else if mime == "video/mp4" && bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        "video/webm"
    } else {
        mime
    };
    media_response(bytes, actual_mime, &h)
}
async fn turn_audio(
    State(s): State<Arc<ApiState>>,
    Path((sid, tid)): Path<(Uuid, Uuid)>,
    h: HeaderMap,
) -> Result<Response> {
    let user = store::caller(&s.db, &h).await?;
    store::access(&s.db, sid, &user).await?;
    let v = turn(&s.db, sid, tid).await?;
    if v["result"]["speech"]["state"] != "ready" {
        return Err(Error::new(
            409,
            "media-not-ready",
            "Speech is not available for playback.",
        ));
    }
    let (b, m) = media::object(&s.db, sid, id(&v["result"]["speech"], "fileId")?).await?;
    media_response(b, &m, &h)
}
fn media_response(bytes: Vec<u8>, mime: &str, h: &HeaderMap) -> Result<Response> {
    let total = bytes.len();
    if total == 0 {
        return Err(missing());
    }
    let range = h.get("range").and_then(|v| v.to_str().ok());
    let (start, end, status) = if let Some(range) = range {
        let value = range
            .strip_prefix("bytes=")
            .filter(|s| !s.contains(','))
            .ok_or_else(|| bad("Invalid media range."))?;
        let (a, b) = value
            .split_once('-')
            .ok_or_else(|| bad("Invalid media range."))?;
        let a: usize = a.parse().map_err(|_| bad("Invalid media range."))?;
        let b = if b.is_empty() {
            total - 1
        } else {
            b.parse().map_err(|_| bad("Invalid media range."))?
        };
        if a >= total || b < a {
            return Err(bad("Media range is out of bounds."));
        }
        (a, b.min(total - 1), StatusCode::PARTIAL_CONTENT)
    } else {
        (0, total - 1, StatusCode::OK)
    };
    let mut r = (status, bytes[start..=end].to_vec()).into_response();
    r.headers_mut().insert(
        "content-type",
        mime.parse().map_err(|_| bad("Invalid media type."))?,
    );
    r.headers_mut().insert(
        "accept-ranges",
        "bytes".parse().map_err(|_| bad("Invalid range header."))?,
    );
    r.headers_mut().insert(
        "x-content-type-options",
        "nosniff".parse().map_err(|_| bad("Invalid header."))?,
    );
    if status == StatusCode::PARTIAL_CONTENT {
        r.headers_mut().insert(
            "content-range",
            format!("bytes {start}-{end}/{total}")
                .parse()
                .map_err(|_| bad("Invalid range."))?,
        );
    }
    Ok(r)
}

fn providers_preflight(request: &Value, history: &[Value], contexts: &[Value]) -> Result<()> {
    super::providers::preflight_text(request, history.to_vec(), contexts)
}
