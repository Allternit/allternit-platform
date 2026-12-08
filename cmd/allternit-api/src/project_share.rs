//! Share a computer-made project with the org (`PUT /projects/:project_id/visibility`,
//! contract 6.5). Stores `metadata.visibility` on the cowork project, then
//! pushes the listing to cloud-api through the signed `account_sync` caller.
//! A cloud-adopted project (metadata.accountProject) uses the cloud row's own
//! visibility route instead. The owner is told the truth: a failed cloud call
//! is never reported as shared.

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use axum::{Json, Router};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::account_sync::{AccountCloud, SignedAccountCloud};
use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::AppState;

pub fn project_share_router() -> Router<Arc<AppState>> {
    Router::new().route("/projects/:project_id/visibility", put(set_visibility))
}

#[derive(Deserialize)]
struct Body {
    visibility: Option<String>,
}

struct Project {
    title: String,
    description: Option<String>,
    instructions: Option<String>,
    metadata: Value,
}

fn load_owned(db: &DbHandle, project_id: &str, user_id: &str) -> Result<Option<Project>, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT COALESCE(title, ''), description, instructions, metadata FROM cowork_projects WHERE id = ?1 AND user_id = ?2",
        params![project_id, user_id],
        |r| {
            let meta: Option<String> = r.get(3)?;
            Ok(Project {
                title: r.get(0)?,
                description: r.get(1)?,
                instructions: r.get(2)?,
                metadata: meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(Value::Null),
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

fn store_visibility(
    db: &DbHandle,
    project_id: &str,
    user_id: &str,
    visibility: &str,
) -> Result<(), String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE cowork_projects SET metadata = json_set(CASE WHEN json_valid(metadata) THEN metadata ELSE '{}' END, '$.visibility', ?1), \
         updated_at = CURRENT_TIMESTAMP WHERE id = ?2 AND user_id = ?3",
        params![visibility, project_id, user_id],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The project's cover image URL from its look in `runtime_settings`
/// (key `appearance:["project",<mode>,<projectId>]`; the mode is not known
/// here, so any mode matches). Only an https URL is sent: the web stores the
/// image as a `data:` URL (never a remote URL), and a data URL or a local path
/// must not reach the cloud, so those give `None`.
fn cover_url(db: &DbHandle, project_id: &str, user_id: &str) -> Option<String> {
    let conn = db.connect().ok()?;
    let id_json = serde_json::to_string(project_id).ok()?;
    let pattern = format!("appearance:[\"project\",%,{id_json}]");
    let raw: String = conn
        .query_row(
            "SELECT value FROM runtime_settings WHERE user_id = ?1 AND key LIKE ?2 ORDER BY updated_at DESC LIMIT 1",
            params![user_id, pattern],
            |r| r.get(0),
        )
        .optional()
        .ok()??;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let img = v.get("image").and_then(Value::as_str)?;
    img.starts_with("https://").then(|| img.to_string())
}

/// Push one listing to cloud-api. `Ok(true)` = listed, `Err("no_org")` = the
/// account has no org, any other `Err` = the cloud could not be reached or refused.
pub async fn push_listing(
    cloud: &dyn AccountCloud,
    project_id: &str,
    visibility: &str,
    title: &str,
    description: Option<&str>,
    instructions: Option<&str>,
    cover: Option<&str>,
) -> Result<bool, String> {
    let body = json!({ "visibility": visibility, "title": title, "description": description, "instructions": instructions, "cover": cover });
    let path = format!("/api/v1/account-projects/listings/{project_id}");
    classify(
        cloud
            .send("PUT", &path, body.to_string().into_bytes())
            .await,
    )
}

fn classify(res: Result<(u16, Vec<u8>), String>) -> Result<bool, String> {
    match res {
        Ok((s, _)) if (200..300).contains(&s) => Ok(true),
        Ok((409, _)) => Err("no_org".into()),
        Ok((s, _)) => Err(format!("cloud answered {s}")),
        Err(e) => Err(e),
    }
}

/// The whole operation, with the cloud as the injected edge.
/// Returns `(status, json body)`.
pub async fn apply_visibility(
    db: &DbHandle,
    cloud: &dyn AccountCloud,
    user_id: &str,
    project_id: &str,
    visibility: &str,
) -> (u16, Value) {
    if visibility != "private" && visibility != "org" {
        return (400, json!({"error": "bad_visibility"}));
    }
    let project = match load_owned(db, project_id, user_id) {
        Ok(Some(p)) => p,
        Ok(None) => return (404, json!({"error": "project_not_found"})),
        Err(_) => return (500, json!({"error": "internal error"})),
    };
    let previous = project
        .metadata
        .get("visibility")
        .and_then(Value::as_str)
        .unwrap_or("private")
        .to_string();
    if store_visibility(db, project_id, user_id, visibility).is_err() {
        return (500, json!({"error": "internal error"}));
    }
    let result = if project.metadata.get("accountProject").is_some() {
        let body = json!({ "visibility": visibility });
        classify(
            cloud
                .send(
                    "PUT",
                    &format!("/api/v1/account-projects/{project_id}/visibility"),
                    body.to_string().into_bytes(),
                )
                .await,
        )
    } else {
        let cover = cover_url(db, project_id, user_id);
        push_listing(
            cloud,
            project_id,
            visibility,
            &project.title,
            project.description.as_deref(),
            project.instructions.as_deref(),
            cover.as_deref(),
        )
        .await
    };
    match result {
        Ok(listed) => (200, json!({"visibility": visibility, "listed": listed})),
        Err(e) if e == "no_org" => {
            let _ = store_visibility(db, project_id, user_id, &previous);
            (409, json!({"error": "no_org"}))
        }
        // Local value stays; the client must not say it is shared.
        Err(_) => (502, json!({"error": "cloud_unreachable"})),
    }
}

async fn set_visibility(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(project_id): Path<String>,
    Json(body): Json<Body>,
) -> Response {
    let Some(visibility) = body.visibility else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "bad_visibility"})),
        )
            .into_response();
    };
    let (status, out) = apply_visibility(
        &state.db,
        &SignedAccountCloud,
        &user.user_id,
        &project_id,
        &visibility,
    )
    .await;
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(out),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct Fake {
        answer: Result<(u16, Vec<u8>), String>,
        calls: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl AccountCloud for Fake {
        async fn send(
            &self,
            method: &str,
            path: &str,
            _body: Vec<u8>,
        ) -> Result<(u16, Vec<u8>), String> {
            self.calls.lock().unwrap().push(format!("{method} {path}"));
            self.answer.clone()
        }
    }

    async fn test_db() -> DbHandle {
        let dir = std::env::temp_dir().join(format!("allternit-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::test_helpers::app_state(&dir).await.db.clone();
        db.connect()
            .unwrap()
            .execute("INSERT INTO cowork_projects (id, user_id, title, metadata) VALUES ('p1', 'owner', 'Site', '{}')", [])
            .unwrap();
        db
    }

    fn meta(db: &DbHandle) -> String {
        db.connect()
            .unwrap()
            .query_row(
                "SELECT metadata FROM cowork_projects WHERE id = 'p1'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[tokio::test]
    async fn non_owner_gets_404_and_nothing_changes() {
        let db = test_db().await;
        let cloud = Fake {
            answer: Ok((200, b"{}".to_vec())),
            calls: Mutex::new(vec![]),
        };
        let (status, _) = apply_visibility(&db, &cloud, "stranger", "p1", "org").await;
        assert_eq!(status, 404);
        assert_eq!(meta(&db), "{}");
        assert!(cloud.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn owner_shares_keeps_value_when_cloud_down_and_reverts_on_no_org() {
        let db = test_db().await;
        let down = Fake {
            answer: Err("offline".into()),
            calls: Mutex::new(vec![]),
        };
        let (status, body) = apply_visibility(&db, &down, "owner", "p1", "org").await;
        assert_eq!(
            (status, body["error"].as_str()),
            (502, Some("cloud_unreachable"))
        );
        assert!(meta(&db).contains("\"org\""));
        let no_org = Fake {
            answer: Ok((409, b"{}".to_vec())),
            calls: Mutex::new(vec![]),
        };
        let (status, _) = apply_visibility(&db, &no_org, "owner", "p1", "private").await;
        assert_eq!(status, 409);
        let ok = Fake {
            answer: Ok((200, b"{}".to_vec())),
            calls: Mutex::new(vec![]),
        };
        let (status, body) = apply_visibility(&db, &ok, "owner", "p1", "org").await;
        assert_eq!((status, body["listed"].as_bool()), (200, Some(true)));
    }
}

/// After an edit of title/description/instructions/metadata: if the project is
/// shared with the org and lives on this computer, refresh its listing.
/// Fire and forget; the edit never fails because the cloud is down.
pub fn follow_edit(db: DbHandle, user_id: String, project_id: String) {
    crate::project_space::follow_edit(db.clone(), user_id.clone(), project_id.clone());
    tokio::spawn(async move {
        let Ok(Ok(Some(p))) = tokio::task::spawn_blocking({
            let (db, user_id, project_id) = (db.clone(), user_id.clone(), project_id.clone());
            move || load_owned(&db, &project_id, &user_id)
        })
        .await
        else {
            return;
        };
        if p.metadata.get("visibility").and_then(Value::as_str) != Some("org")
            || p.metadata.get("accountProject").is_some()
        {
            return;
        }
        if let Err(e) = push_listing(
            &SignedAccountCloud,
            &project_id,
            "org",
            &p.title,
            p.description.as_deref(),
            p.instructions.as_deref(),
            None,
        )
        .await
        {
            tracing::warn!("project listing refresh failed for {project_id}: {e}");
        }
    });
}
