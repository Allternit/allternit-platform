//! Regression tests for admission arithmetic, nullable wire fields, natural
//! intent, timestamp evidence and hostile PCM input. Run only in the build train.
use super::{media, providers, routes, store, types::*};
use serde_json::json;

#[test]
fn concurrent_holds_cannot_exceed_any_period_cap() {
    assert!(!store::fits(
        [0, 0, 0, 20],
        [0, 0, 0, 70],
        [0, 0, 1, 20],
        [100, 100, 10, 100]
    ));
    assert!(store::fits(
        [0, 0, 0, 20],
        [0, 0, 0, 60],
        [0, 0, 1, 20],
        [100, 100, 10, 100]
    ));
    assert!(!store::fits(
        [i64::MAX, 0, 0, 0],
        [1, 0, 0, 0],
        [1, 0, 0, 0],
        [i64::MAX, 1, 1, 1]
    ));
}
#[test]
fn absent_optional_wire_members_are_omitted() {
    let v = routes::wire(
        json!({"reason":null,"track":null,"epoch":null,"participantId":null,"nextCursor":null,"result":{"speech":{"reason":null}}}),
    );
    assert!(v.get("reason").is_none());
    assert!(v.get("track").is_none());
    assert!(v.get("epoch").is_none());
    assert_eq!(v["participantId"], serde_json::Value::Null);
    assert!(v.get("nextCursor").is_some());
}
#[test]
fn assist_accepts_first_turn_without_parent_but_follow_up_does_not() {
    let mut b:CreateTurn=serde_json::from_value(json!({"operation":"assist","track":"a","targetLanguage":"om","contextIds":[],"input":{"kind":"text","text":"Read this appointment"},"speech":"required"})).unwrap();
    assert!(routes::validate_turn(&b).is_ok());
    b.operation = "follow_up".into();
    assert!(routes::validate_turn(&b).is_err());
}
#[test]
fn audio_duration_is_derived_from_samples_and_rejects_truncation() {
    let b = media::make_wav(&vec![0u8; 32000]);
    assert_eq!(media::wav(&b, 30000).unwrap().1, 1000);
    assert!(media::wav(&b[..b.len() - 1], 30000).is_err());
    assert!(media::wav(&b, 500).is_err());
}
#[test]
fn multimodal_budget_counts_transcripts_and_all_selected_images() {
    let a = json!({"role":"user","content":[{"type":"text","text":"x".repeat(25000)},{"type":"image_url","image_url":{"detail":"high"}}]});
    assert!(providers::prompt_bound(&[a]).unwrap() > 24000);
    assert!(providers::prompt_bound(&[
        json!({"content":[{"type":"image_url","image_url":{"detail":"auto"}}]})
    ])
    .is_err());
}
#[test]
fn evidence_cannot_invent_timing_or_source() {
    let id = uuid::Uuid::new_v4();
    let context = json!({"id":id,"transcript":[{"startMs":1000,"endMs":2000}]});
    let mut result = json!({"sourceText":"source","text":"answer","language":"en","uncertainty":"none_reported","evidence":[{"contextId":id,"startMs":1000,"endMs":2000,"uncertain":false}]});
    assert!(providers::validate_result(&result, "en", &[context.clone()]).is_ok());
    result["evidence"][0]["endMs"] = json!(3000);
    assert!(providers::validate_result(&result, "en", &[context]).is_err());
}

#[tokio::test]
async fn session_routes_reject_foreign_owners_and_dedupe_creation() {
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::{body::Body, http::Request};
    use std::sync::Arc;
    use tower::ServiceExt;
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    sqlx::raw_sql("CREATE TABLE users(id text PRIMARY KEY,status text)")
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../migrations_pg/183_interpret_managed_contract.sql"
    ))
    .execute(&state.db)
    .await
    .unwrap();
    for (user, token) in [
        ("owner", "allternit_interpret_owner_regression"),
        ("other", "allternit_interpret_other_regression"),
    ] {
        sqlx::query("INSERT INTO api_tokens(id,token_hash,name,user_id,permissions) VALUES($1,$2,'regression',$1,'[\"inference\"]')").bind(user).bind(hash(token.as_bytes())).execute(&state.db).await.unwrap();
    }
    let app = super::routes().with_state(state.clone());
    let key = uuid::Uuid::new_v4();
    let create = || {
        Request::builder().method("POST").uri("/api/v1/interpret/sessions").header("authorization","Bearer allternit_interpret_owner_regression").header("idempotency-key",key.to_string()).header("content-type","application/json").body(Body::from(r#"{"mode":"single","preferredLanguage":"en","tracks":[{"track":"a","sourceLanguage":"en","targetLanguage":"om"}]}"#)).unwrap()
    };
    let first = app.clone().oneshot(create()).await.unwrap();
    assert_eq!(first.status(), 201);
    let bytes = axum::body::to_bytes(first.into_body(), 65536)
        .await
        .unwrap();
    let one: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let repeated = app.clone().oneshot(create()).await.unwrap();
    assert_eq!(repeated.status(), 201);
    let two: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(repeated.into_body(), 65536)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(one["id"], two["id"]);
    let foreign = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/interpret/sessions/{}",
                    one["id"].as_str().unwrap()
                ))
                .header(
                    "authorization",
                    "Bearer allternit_interpret_other_regression",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
}
