//! Personal task origins live on the node, outside client-editable metadata.
//! Neither the message body nor the transcript goes into the ledger or audit log.
use super::*;
use sha2::{Digest, Sha256};

const KEY: &str = "origin_message_v1";

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Anchor {
    session_id: String,
    message_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    anchor: Anchor,
    title: String,
    // Omitted for the first task. A new UUID means explicit additional work.
    row_id: Option<uuid::Uuid>,
}

fn missing() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error":"Source unavailable"})),
    )
        .into_response()
}

fn key(owner: &str, anchor: &Anchor, row: Option<uuid::Uuid>) -> String {
    let bytes = serde_json::to_vec(&("message-v1", owner, anchor, row)).expect("plain fields");
    format!("linked-{}", hex::encode(Sha256::digest(bytes)))
}

fn check(state: &AppState, owner: &str, anchor: &Anchor) -> Result<(), Response> {
    for id in [&anchor.session_id, &anchor.message_id] {
        if !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || id.len() > 200
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        {
            return Err(missing());
        }
    }
    let conn = state.db.connect().map_err(db_error)?;
    crate::project_session_routes::owned_session(&conn, owner, &anchor.session_id)
        .map_err(|_| missing())?;
    crate::trash::ensure_session_live(&state.db, &anchor.session_id).map_err(|_| missing())?;
    let private: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ephemeral_sessions WHERE session_id=?1)
         OR EXISTS(SELECT 1 FROM bot_thread_sessions s JOIN bot_threads t ON t.id=s.thread_id
                   WHERE s.session_id=?1 AND t.incognito<>0)",
            [&anchor.session_id],
            |r| r.get(0),
        )
        .map_err(db_error)?;
    if private {
        return Err(missing());
    }
    Ok(())
}

async fn verify(
    state: &AppState,
    headers: &HeaderMap,
    owner: &str,
    anchor: &Anchor,
) -> Result<(), Response> {
    check(state, owner, anchor)?;
    match crate::agent_session_routes::has_task_anchor(
        headers,
        &anchor.session_id,
        &anchor.message_id,
    )
    .await
    {
        Ok(true) => check(state, owner, anchor),
        Ok(false) => Err(missing()),
        Err(_) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Could not verify the message. Retry."})),
        )
            .into_response()),
    }
}

pub(super) async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<Request>,
) -> Result<Response, Response> {
    let user = get_user(&headers).ok_or_else(unauthorized)?;
    let owner = &user.user_id;
    let title = body.title.trim();
    if title.is_empty() || title.chars().count() > 240 || title.chars().any(char::is_control) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"Use a single line of 1–240 characters."})),
        )
            .into_response());
    }
    verify(&state, &headers, owner, &body.anchor).await?;
    let _live = crate::trash::activity_lease(&state.db).await;
    check(&state, owner, &body.anchor)?;
    let id = key(owner, &body.anchor, body.row_id);
    let origin = serde_json::to_string(&body.anchor).map_err(db_error)?;
    let fields = TaskFields {
        title: Some(title.into()),
        status: Some("todo".into()),
        assignee_id: Some(owner.clone()),
        assignee_type: Some("human".into()),
        ..Default::default()
    };
    let result = cowork_nodes::create_with_states(
        &state.rails,
        owner,
        "",
        &id,
        &fields,
        &[(KEY, origin.clone())],
        false,
    )
    .await
    .map_err(cowork_error)?;
    let Created::Task(task, created) = result else {
        return Err(db_error("unexpected plan"));
    };
    if !created {
        let events = cowork_nodes::ledger_events(&state.rails)
            .await
            .map_err(cowork_error)?;
        let (_, node) = cowork_nodes::find(&events, owner, &id).ok_or_else(missing)?;
        if cowork_nodes::state_of(&node, KEY) != Some(origin.as_str()) {
            return Err(StatusCode::CONFLICT.into_response());
        }
    }
    let conn = state.db.connect().map_err(db_error)?;
    // Retrying a committed write must not bump updated_at and resurface a dismissed reminder.
    if created
        || cowork_nodes::legacy_row(&conn, &id)
            .map_err(db_error)?
            .is_none()
    {
        cowork_nodes::write_row(&conn, &task).map_err(db_error)?;
    }
    if created {
        if let Err(e) = write_audit_log(&conn, &id, "create", "human", owner, None) {
            error!("linked task audit: {e}");
        }
    }
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(json!({"id":id,"title":task.title,"status":task.status,"created":created})),
    )
        .into_response())
}

pub(super) async fn links(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(anchor): Query<Anchor>,
) -> Result<Response, Response> {
    let user = get_user(&headers).ok_or_else(unauthorized)?;
    verify(&state, &headers, &user.user_id, &anchor).await?;
    let events = cowork_nodes::ledger_events(&state.rails)
        .await
        .map_err(cowork_error)?;
    let origin = serde_json::to_string(&anchor).map_err(db_error)?;
    let tasks: Vec<_> = cowork_nodes::user_task_nodes(&events, &user.user_id, Some(""))
        .into_iter()
        .filter(|(_, n)| cowork_nodes::state_of(n, KEY) == Some(origin.as_str()))
        .map(|(d, n)| {
            let task = cowork_nodes::task_of(&d, &n);
            json!({"id":task.id,"title":task.title,"status":task.status})
        })
        .collect();
    Ok(Json(json!({"tasks":tasks})).into_response())
}

pub(super) async fn source(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, Response> {
    let user = get_user(&headers).ok_or_else(unauthorized)?;
    let events = cowork_nodes::ledger_events(&state.rails)
        .await
        .map_err(cowork_error)?;
    let (_, node) = cowork_nodes::find(&events, &user.user_id, &id).ok_or_else(missing)?;
    let raw = cowork_nodes::state_of(&node, KEY).ok_or_else(missing)?;
    let anchor: Anchor = serde_json::from_str(raw).map_err(|_| missing())?;
    verify(&state, &headers, &user.user_id, &anchor).await?;
    Ok(Json(anchor).into_response())
}

pub(super) async fn activity(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let user = get_user(&headers).ok_or_else(unauthorized)?;
    let conn = state.db.connect().map_err(db_error)?;
    let mut stmt = conn
        .prepare(
            "SELECT a.id,a.action,a.created_at,t.title FROM task_audit_logs a
         JOIN tasks t ON t.id=a.task_id WHERE t.user_id=?1 AND a.actor_id=?1
         ORDER BY a.created_at DESC,a.id DESC LIMIT 100",
        )
        .map_err(db_error)?;
    let events = stmt
        .query_map([&user.user_id], |r| {
            Ok(json!({
                "id":r.get::<_,String>(0)?, "action":r.get::<_,String>(1)?,
                "at":r.get::<_,String>(2)?, "title":r.get::<_,String>(3)?
            }))
        })
        .map_err(db_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_error)?;
    Ok(Json(json!({"events":events})).into_response())
}
