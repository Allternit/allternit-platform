//! `GET /api/factory/job-facts?dagId=`: the pull requests each job of a plan
//! opened (`docs/contracts/CONTRACT-job-facts.md`).
//!
//! The Factory engine knows the plan but not the threads that work on it, so
//! this route is allternit-api's own (static, so it wins over the
//! `/factory/*rest` proxy). It reads the caller's own threads only: a job that
//! is someone else's and a job that does not exist answer the same.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::params;
use serde::Deserialize;
use serde_json::json;

use crate::auth::AuthUser;
use crate::db::DbHandle;
use crate::factory_approvals::api_err;
use crate::thread_prs::{prs_for_thread, refresh_thread, PrRef};
use crate::AppState;

/// Mounted under `/api` next to `factory_approvals::router()`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/factory/job-facts", get(job_facts))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FactsQuery {
    dag_id: Option<String>,
}

/// (job, thread) for every thread of `user_id` that works on `dag_id`, oldest first.
fn threads_of(db: &DbHandle, user_id: &str, dag_id: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let conn = db.connect()?;
    let mut stmt = conn.prepare(
        "SELECT dag_node_id, id FROM bot_threads
         WHERE user_id = ?1 AND dag_id = ?2 AND dag_node_id IS NOT NULL AND COALESCE(incognito, 0) = 0
         ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map(params![user_id, dag_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// Jobs with at least one pull request. One opened from two threads of a job is listed once.
fn prs_by_job(db: &DbHandle, threads: &[(String, String)]) -> rusqlite::Result<BTreeMap<String, Vec<PrRef>>> {
    let conn = db.connect()?;
    let mut jobs: BTreeMap<String, Vec<PrRef>> = BTreeMap::new();
    for (node, thread) in threads {
        for pr in prs_for_thread(&conn, thread)? {
            let list = jobs.entry(node.clone()).or_default();
            if !list.iter().any(|p| p.url == pr.url) {
                list.push(pr);
            }
        }
    }
    Ok(jobs)
}

async fn job_facts(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, Query(q): Query<FactsQuery>) -> Response {
    let Some(dag_id) = q.dag_id.as_deref().map(str::trim).filter(|d| !d.is_empty()).map(str::to_string) else {
        return api_err(StatusCode::BAD_REQUEST, "usage", "dagId is required", "Pass ?dagId=<the job's plan id>.");
    };
    let (db, uid, dag) = (state.db.clone(), user.user_id.clone(), dag_id.clone());
    let read = tokio::task::spawn_blocking(move || {
        let threads = threads_of(&db, &uid, &dag)?;
        let jobs = prs_by_job(&db, &threads)?;
        Ok::<_, rusqlite::Error>((threads, jobs))
    })
    .await;
    let Ok(Ok((threads, jobs))) = read else {
        return api_err(StatusCode::INTERNAL_SERVER_ERROR, "internal", "the job's pull requests could not be read", "Try again.");
    };
    // Answer from what is stored; bring open pull requests up to date behind the
    // answer (at most once a minute each), so a board never waits on GitHub.
    let open: Vec<String> = threads
        .into_iter()
        .filter(|(node, _)| jobs.get(node).is_some_and(|prs| prs.iter().any(|p| p.state == "open")))
        .map(|(_, thread)| thread)
        .collect();
    if !open.is_empty() {
        let state = state.clone();
        tokio::spawn(async move {
            for thread in open {
                refresh_thread(&state, &thread).await;
            }
        });
    }
    let nodes: BTreeMap<String, serde_json::Value> = jobs.into_iter().map(|(node, prs)| (node, json!({ "prs": prs }))).collect();
    Json(json!({ "dagId": dag_id, "nodes": nodes })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::Value;
    use tower::ServiceExt;

    async fn read(state: &Arc<AppState>, user: &str, uri: &str) -> (StatusCode, Value) {
        let user = AuthUser { user_id: user.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None };
        // Mounted beside the proxy, as in main.rs: the static route has to win.
        let app = Router::new().nest("/api", router()).nest("/api", crate::factory_proxy::router()).with_state(state.clone());
        let resp = app.oneshot(Request::builder().uri(uri).extension(user).body(Body::empty()).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn each_job_lists_its_pull_requests_to_its_owner_only() {
        let dir = std::env::temp_dir().join(format!("allternit-job-facts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        {
            let c = state.db.connect().unwrap();
            c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1', 'user-a', 'b', 'm', 'p', 1, '{}')", []).unwrap();
            for (id, owner, node, at) in [("t1", "user-a", "n_1", "1"), ("t2", "user-a", "n_1", "2"), ("t3", "user-a", "n_2", "3"), ("t4", "user-b", "n_1", "4")] {
                c.execute(
                    "INSERT INTO bot_threads (id, user_id, bot_id, kind, title, status, dag_id, dag_node_id, last_activity_at, created_at, updated_at)
                     VALUES (?1, ?2, 'bot-1', 'task', 'x', 'review', 'dag_1', ?3, ?4, ?4, ?4)",
                    params![id, owner, node, at],
                )
                .unwrap();
            }
        }
        let opened = |thread: &str, n: i64| crate::thread_prs::record_receipts(&state.db, thread, None, &format!("Opened PR: https://github.com/acme/web/pull/{n}")).unwrap();
        opened("t1", 9);
        opened("t2", 9);
        opened("t2", 4);
        opened("t4", 77);

        let (status, body) = read(&state, "user-a", "/api/factory/job-facts?dagId=dag_1").await;
        assert_eq!((status, body["dagId"].as_str()), (StatusCode::OK, Some("dag_1")));
        let numbers: Vec<i64> = body["nodes"]["n_1"]["prs"].as_array().unwrap().iter().map(|p| p["number"].as_i64().unwrap()).collect();
        assert_eq!(numbers, [9, 4], "the first one opened is first, each once, and never another person's: {body}");
        assert!(body["nodes"].get("n_2").is_none(), "a job with no pull request is left out");

        // Someone else's job and a job that does not exist look the same.
        let (status, other) = read(&state, "user-c", "/api/factory/job-facts?dagId=dag_1").await;
        assert_eq!((status, &other["nodes"]), (StatusCode::OK, &json!({})));
        let (status, missing) = read(&state, "user-a", "/api/factory/job-facts?dagId=dag_nope").await;
        assert_eq!((status, &missing["nodes"]), (StatusCode::OK, &json!({})));

        for uri in ["/api/factory/job-facts", "/api/factory/job-facts?dagId=%20"] {
            let (status, body) = read(&state, "user-a", uri).await;
            assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("usage")));
        }
    }
}
