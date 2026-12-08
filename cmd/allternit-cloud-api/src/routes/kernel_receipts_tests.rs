//! D2-16k: a person's own cloud kernel receipts. Real Postgres (schema-per-test,
//! `routes::test_support`) with migration 171; receipts written by the real `kernel::append`.

use super::*;
use crate::kernel::tests::{receipts_schema, test_key};
use crate::kernel::{self, ReceiptIn};
use crate::routes::test_support::{test_state, MockGateway};
use axum::http::HeaderValue;

const OWNER: &str = "user_rcpt_owner";
const OTHER: &str = "user_rcpt_other";

async fn setup() -> Arc<ApiState> {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    receipts_schema(&state.db).await;
    state
}

async fn put(db: &PgPool, principal: &str, kind: &str, schema_id: &str, payload: Value) {
    kernel::append(db, &test_key(), ReceiptIn { run_id: "run_1", principal, kind, schema_id, decision: "allow", payload, idempotency_key: None })
        .await
        .unwrap();
}

fn session(user: &'static str) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("x-test-session-user", HeaderValue::from_static(user));
    h
}

async fn read(resp: Response) -> (StatusCode, Value) {
    let code = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    (code, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn lists_only_the_callers_own_rows_newest_first_with_action() {
    let state = setup().await;
    put(&state.db, OWNER, "check", "allternit.os.PolicyCheck", json!({ "tool": "send_invoice", "action_class": "money" })).await;
    put(&state.db, OTHER, "check", "allternit.os.PolicyCheck", json!({ "tool": "other_persons_tool" })).await;
    put(&state.db, OWNER, "relay_received", "allternit.os.ApprovalRelay", json!({ "request_id": "apr_1", "runtime_id": "rt" })).await;
    put(&state.db, OWNER, "approval", "allternit.os.AutonomyConsentV1", json!({ "subject": "autonomy_level", "from": "ask_first", "to": "auto_low" })).await;
    put(&state.db, OWNER, "hold_resolved", "allternit.os.ApprovalHold", json!({ "hold": "phone_hold", "approval_id": "h1", "effect": "pay" })).await;

    let (code, v) = read(list_for(&state, &session(OWNER), ListQuery::default()).await).await;
    assert_eq!(code, StatusCode::OK);
    let rows = v["body"]["receipts"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "only the owner's chain");
    assert!(!v.to_string().contains("other_persons_tool"));
    let idx: Vec<i64> = rows.iter().map(|r| r["idx"].as_i64().unwrap()).collect();
    assert_eq!(idx, vec![3, 2, 1, 0]);
    let actions: Vec<Value> = rows.iter().map(|r| r["action"].clone()).collect();
    assert_eq!(actions, vec![json!("pay"), json!("autonomy_level: ask_first → auto_low"), Value::Null, json!("send_invoice")]);
    // The allternit-api row shape.
    let r = &rows[3];
    for k in ["receipt_id", "run_id", "kind", "decision", "schema_id", "payload", "payload_hash", "prev_hash", "hash", "signature", "key_id", "created_at"] {
        assert!(!r[k].is_null(), "{k} present");
    }
    assert_eq!(r["prev_hash"], kernel::GENESIS_HASH);
    assert_eq!(r["payload"]["tool"], "send_invoice");
    assert!(v["body"]["next_before"].is_null(), "one page holds everything");
}

#[tokio::test]
async fn limit_and_before_page_newest_first() {
    let state = setup().await;
    for n in 0..5 {
        put(&state.db, OWNER, "check", "allternit.os.PolicyCheck", json!({ "tool": format!("t{n}") })).await;
    }
    let page = |limit, before| ListQuery { limit: Some(limit), before };
    let (_, v) = read(list_for(&state, &session(OWNER), page(2, None)).await).await;
    let idx: Vec<i64> = v["body"]["receipts"].as_array().unwrap().iter().map(|r| r["idx"].as_i64().unwrap()).collect();
    assert_eq!(idx, vec![4, 3]);
    assert_eq!(v["body"]["next_before"], 3);
    let (_, v) = read(list_for(&state, &session(OWNER), page(2, Some(3))).await).await;
    let idx: Vec<i64> = v["body"]["receipts"].as_array().unwrap().iter().map(|r| r["idx"].as_i64().unwrap()).collect();
    assert_eq!(idx, vec![2, 1]);
    let (_, v) = read(list_for(&state, &session(OWNER), page(2, Some(1))).await).await;
    assert_eq!(v["body"]["receipts"].as_array().unwrap().len(), 1);
    assert!(v["body"]["next_before"].is_null());
    // Out-of-range limits are clamped to 1..=200.
    let (_, v) = read(list_for(&state, &session(OWNER), page(0, None)).await).await;
    assert_eq!(v["body"]["receipts"].as_array().unwrap().len(), 1);
    let (_, v) = read(list_for(&state, &session(OWNER), page(10_000, None)).await).await;
    assert_eq!(v["body"]["receipts"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn machine_callers_get_403_and_no_sign_in_gets_401() {
    let state = setup().await;
    put(&state.db, OWNER, "check", "allternit.os.PolicyCheck", json!({ "tool": "x" })).await;
    for h in ["x-allternit-run-id", "x-allternit-agent-id", "x-allternit-internal-token", "x-allternit-mcp-client", "x-allternit-runtime-id", "x-allternit-runtime-sig"] {
        let mut headers = session(OWNER);
        headers.insert(h, HeaderValue::from_static("m"));
        let (code, v) = read(list_for(&state, &headers, ListQuery::default()).await).await;
        assert_eq!((code, v["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("person_required")), "{h}");
        let (code, _) = read(verify_for(&state, &headers).await).await;
        assert_eq!(code, StatusCode::FORBIDDEN, "{h} on verify");
    }
    let (code, _) = read(list_for(&state, &HeaderMap::new(), ListQuery::default()).await).await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn verify_passes_a_clean_chain_and_names_the_first_edited_row() {
    let state = setup().await;
    for n in 0..3 {
        put(&state.db, OWNER, "check", "allternit.os.PolicyCheck", json!({ "tool": format!("t{n}") })).await;
    }
    let kid = test_key().kid().to_string();
    let clean = verify_chain(&state.db, OWNER, Some(&kid)).await.unwrap();
    assert_eq!((clean["ok"].as_bool(), clean["rows"].as_u64(), clean["signed_by_previous_key"].as_u64()), (Some(true), Some(3), Some(0)));
    assert!(clean["first_bad"].is_null());
    // Another current key: still valid, counted as previous-key rows, not tampering.
    let rotated = verify_chain(&state.db, OWNER, Some("another_kid")).await.unwrap();
    assert_eq!((rotated["ok"].as_bool(), rotated["signed_by_previous_key"].as_u64()), (Some(true), Some(3)));
    // Edit row 1's decision column behind the append-only trigger: the hashed payload disagrees.
    sqlx::query("ALTER TABLE kernel_receipts DISABLE TRIGGER USER").execute(&state.db).await.unwrap();
    sqlx::query("UPDATE kernel_receipts SET decision = 'deny' WHERE principal = $1 AND idx = 1").bind(OWNER).execute(&state.db).await.unwrap();
    let bad = verify_chain(&state.db, OWNER, Some(&kid)).await.unwrap();
    assert_eq!(bad["ok"], false);
    assert_eq!((bad["first_bad"]["idx"].as_i64(), bad["first_bad"]["reason"].as_str()), (Some(1), Some("hash_mismatch")));
    // A payload edit that keeps kind/decision also fails the row hash.
    sqlx::query("UPDATE kernel_receipts SET decision = 'allow' WHERE principal = $1 AND idx = 1").bind(OWNER).execute(&state.db).await.unwrap();
    sqlx::query("UPDATE kernel_receipts SET payload = replace(payload, '\"t0\"', '\"tX\"') WHERE principal = $1 AND idx = 0").bind(OWNER).execute(&state.db).await.unwrap();
    let bad = verify_chain(&state.db, OWNER, Some(&kid)).await.unwrap();
    assert_eq!((bad["first_bad"]["idx"].as_i64(), bad["first_bad"]["reason"].as_str()), (Some(0), Some("hash_mismatch")));
    // The route answers in the allternit-api envelope.
    let (code, v) = read(verify_for(&state, &session(OWNER)).await).await;
    assert_eq!((code, v["ok"].as_bool(), v["body"]["ok"].as_bool()), (StatusCode::OK, Some(true), Some(false)));
}

#[test]
fn action_is_null_when_the_payload_names_none() {
    assert_eq!(action_of("allternit.os.ApprovalResolve", &json!({ "request_id": "apr_1", "store": "platform_approvals" })), None);
    assert_eq!(action_of("allternit.os.ApprovalRelay", &json!({ "request_id": "apr_1", "tool": "  " })), None);
    assert_eq!(action_of("allternit.os.PolicyCheck", &json!({ "tool": "web_search" })).as_deref(), Some("web_search"));
}

#[tokio::test]
async fn relay_receipts_take_the_action_summary_from_the_owners_relay_row() {
    let state = setup().await;
    let relay = |req: &'static str, owner: &'static str, summary: &'static str| {
        let db = state.db.clone();
        async move {
            sqlx::query("INSERT INTO kernel_approval_relay (request_id, runtime_id, owner_user_id, kernel, deadline) VALUES ($1, 'rt', $2, $3, now() + interval '1 hour')")
                .bind(req)
                .bind(owner)
                .bind(json!({ "requestId": req, "actionSummary": summary }))
                .execute(&db)
                .await
                .unwrap();
        }
    };
    relay("apr_1", OWNER, "Send invoice in_1 for $40.00").await;
    relay("apr_3", OTHER, "Someone else's summary").await;
    put(&state.db, OWNER, "relay_received", "allternit.os.ApprovalRelay", json!({ "request_id": "apr_1", "runtime_id": "rt" })).await;
    put(&state.db, OWNER, "resolve", "allternit.os.ApprovalResolve", json!({ "request_id": "apr_1", "store": "platform_approvals" })).await;
    put(&state.db, OWNER, "relay_received", "allternit.os.ApprovalRelay", json!({ "request_id": "apr_2", "runtime_id": "rt" })).await;
    put(&state.db, OWNER, "resolve", "allternit.os.ApprovalResolve", json!({ "request_id": "apr_3" })).await;
    let (_, v) = read(list_for(&state, &session(OWNER), ListQuery::default()).await).await;
    let actions: Vec<Value> = v["body"]["receipts"].as_array().unwrap().iter().map(|r| r["action"].clone()).collect();
    // newest first: apr_3 (another owner's row: null), apr_2 (no row: null), apr_1 x2 (summary).
    assert_eq!(actions, vec![Value::Null, Value::Null, json!("Send invoice in_1 for $40.00"), json!("Send invoice in_1 for $40.00")]);
    assert!(!v.to_string().contains("Someone else's summary"));
}
