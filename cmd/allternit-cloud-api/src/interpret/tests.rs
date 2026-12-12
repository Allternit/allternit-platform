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
    sqlx::raw_sql(include_str!(
        "../../migrations_pg/188_interpret_profiles_guests.sql"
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
    let app = super::routes(state.clone()).with_state(state.clone());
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

/// Named reconnect regression: the initial snapshot previously acknowledged a
/// higher sequence, causing clients to discard all replayed durable turns.
#[test]
fn initial_confirmation_does_not_acknowledge_unseen_history() {
    let event =
        super::transport::confirmation(uuid::Uuid::new_v4(), "a", 2, 5, json!({"lastSeq":17}));
    let mut cursor = 5i64;
    cursor = cursor.max(event["seq"].as_i64().unwrap());
    let mut observed = Vec::new();
    for seq in [6, 9, 17] {
        if seq > cursor {
            observed.push(seq);
            cursor = seq;
        }
    }
    assert_eq!(observed, vec![6, 9, 17]);
    assert_eq!(event["body"]["session"]["lastSeq"], 17);
}

async fn audit_fixture() -> (std::sync::Arc<crate::ApiState>, axum::Router) {
    use crate::routes::test_support::{test_state, MockGateway};
    let state = test_state(std::sync::Arc::new(MockGateway::new(None, vec![]))).await;
    sqlx::raw_sql("CREATE TABLE users(id text PRIMARY KEY,status text); CREATE TABLE user_credits(user_id text PRIMARY KEY,balance_usd double precision); CREATE TABLE credit_transactions(id text PRIMARY KEY,user_id text,amount_usd double precision,transaction_id text UNIQUE,source text,created_at timestamptz)").execute(&state.db).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../migrations_pg/183_interpret_managed_contract.sql"
    ))
    .execute(&state.db)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../migrations_pg/188_interpret_profiles_guests.sql"
    ))
    .execute(&state.db)
    .await
    .unwrap();
    for user in ["owner", "b", "replacement"] {
        let token = format!("allternit_interpret_audit_{user}");
        sqlx::query("INSERT INTO api_tokens(id,token_hash,name,user_id,permissions) VALUES($1,$2,'audit',$1,'[\"inference\"]')").bind(user).bind(hash(token.as_bytes())).execute(&state.db).await.unwrap();
    }
    let app = super::routes(state.clone()).with_state(state.clone());
    (state, app)
}
async fn audit_request(
    app: axum::Router,
    user: &str,
    method: &str,
    path: String,
    key: uuid::Uuid,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    use tower::ServiceExt;
    let response = app
        .oneshot(
            axum::http::Request::builder()
                .method(method)
                .uri(path)
                .header(
                    "authorization",
                    format!("Bearer allternit_interpret_audit_{user}"),
                )
                .header("idempotency-key", key.to_string())
                .header("content-type", "application/json")
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    (
        status,
        if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}
async fn audit_session(app: axum::Router) -> serde_json::Value {
    let(status,v)=audit_request(app,"owner","POST","/api/v1/interpret/sessions".into(),uuid::Uuid::new_v4(),json!({"mode":"two_person","preferredLanguage":"so","tracks":[{"track":"a","sourceLanguage":"so","targetLanguage":"en"},{"track":"b","sourceLanguage":"en","targetLanguage":"so"}]})).await;
    assert_eq!(status, 201);
    v
}
async fn audit_invite(db: &sqlx::PgPool, sid: uuid::Uuid) -> (uuid::Uuid, String) {
    let id = uuid::Uuid::new_v4();
    let secret = "fixture-invitation-not-a-credential".repeat(2);
    let secret = secret[..64].to_string();
    sqlx::query("INSERT INTO interpret_invites(id,session_id,secret_hash,expires_at) VALUES($1,$2,$3,now()+interval '5 minutes')").bind(id).bind(sid).bind(hash(secret.as_bytes())).execute(db).await.unwrap();
    (id, secret)
}
/// Peer-audit regressions 3/4/5/8: connected B replacement, current snapshots,
/// committed join replay after invite expiry, removal revocation and A safety.
#[tokio::test]
async fn b_replacement_and_expired_join_replay_preserve_authorization() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app.clone()).await;
    let sid = id(&session, "id").unwrap();
    let aid = id(&session["tracks"][0], "participantId").unwrap();
    sqlx::query("UPDATE interpret_participants SET epoch=4 WHERE id=$1")
        .bind(aid)
        .execute(&state.db)
        .await
        .unwrap();
    let cid = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO interpret_contexts(id,session_id,data) VALUES($1,$2,'{}')")
        .bind(cid)
        .bind(sid)
        .execute(&state.db)
        .await
        .unwrap();
    let (iid, secret) = audit_invite(&state.db, sid).await;
    let key = uuid::Uuid::new_v4();
    let (status, joined) = audit_request(
        app.clone(),
        "b",
        "POST",
        "/api/v1/interpret/join".into(),
        key,
        json!({"inviteId":iid,"secret":secret}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(joined["tracks"][0]["epoch"], 4);
    assert_eq!(joined["contextIds"], json!([cid]));
    let old = id(&joined["tracks"][1], "participantId").unwrap();
    let connection = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO interpret_connections(id,session_id,participant_id,user_id,track,epoch,ticket_hash,after_seq,expires_at) VALUES($1,$2,$3,'b','b',0,'retired-hash',0,now())").bind(connection).bind(sid).bind(old).execute(&state.db).await.unwrap();
    let (status, _) = audit_request(
        app.clone(),
        "owner",
        "DELETE",
        format!("/api/v1/interpret/sessions/{sid}/participants/{aid}"),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = audit_request(
        app.clone(),
        "owner",
        "DELETE",
        format!("/api/v1/interpret/sessions/{sid}/participants/{old}"),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert_eq!(status, 204);
    let (next, secret) = audit_invite(&state.db, sid).await;
    let replay = uuid::Uuid::new_v4();
    let request = json!({"inviteId":next,"secret":secret});
    let (status, replacement) = audit_request(
        app.clone(),
        "replacement",
        "POST",
        "/api/v1/interpret/join".into(),
        replay,
        request.clone(),
    )
    .await;
    assert_eq!(status, 200);
    assert_ne!(replacement["tracks"][1]["participantId"], json!(old));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM interpret_connections WHERE id=$1")
        .bind(connection)
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    sqlx::query("UPDATE interpret_invites SET expires_at=now()-interval '1 hour' WHERE id=$1")
        .bind(next)
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(
        audit_request(
            app.clone(),
            "replacement",
            "POST",
            "/api/v1/interpret/join".into(),
            replay,
            request.clone()
        )
        .await
        .0,
        200
    );
    let pid = id(&replacement["tracks"][1], "participantId").unwrap();
    audit_request(
        app.clone(),
        "owner",
        "DELETE",
        format!("/api/v1/interpret/sessions/{sid}/participants/{pid}"),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert_eq!(
        audit_request(
            app,
            "replacement",
            "POST",
            "/api/v1/interpret/join".into(),
            replay,
            request
        )
        .await
        .0,
        404
    );
}
/// Peer-audit regression 1: a stale cancellation selection cannot refund a
/// dispatcher that already won. Assert real wallet/usage/receipt rows.
#[tokio::test]
async fn cancellation_after_dispatch_does_not_refund_accepted_work() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app).await;
    let sid = id(&session, "id").unwrap();
    sqlx::query("INSERT INTO user_credits VALUES('owner',0.999)")
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO interpret_usage(owner_user_id,period) VALUES('owner',$1)")
        .bind(store::period())
        .execute(&state.db)
        .await
        .unwrap();
    let rid = uuid::Uuid::new_v4();
    let job = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO interpret_reservations(id,owner_user_id,session_id,period,input_ms,output_ms,turns,spend_micro) VALUES($1,'owner',$2,$3,0,0,1,1000)").bind(rid).bind(sid).bind(store::period()).execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO interpret_provider_jobs(id,session_id,owner_user_id,track,epoch,kind,provider,request,reservation_id) VALUES($1,$2,'owner','a',0,'text','openrouter','{}',$3)").bind(job).bind(sid).bind(rid).execute(&state.db).await.unwrap();
    assert!(super::worker::dispatch(&state.db, job)
        .await
        .unwrap()
        .is_none());
    super::worker::cancel_prepared(&state.db, job)
        .await
        .unwrap();
    let held: String = sqlx::query_scalar("SELECT state FROM interpret_reservations WHERE id=$1")
        .bind(rid)
        .fetch_one(&state.db)
        .await
        .unwrap();
    assert_eq!(held, "reserved");
    super::worker::complete(
        &state.db,
        job,
        super::providers::Billed {
            result: json!({"text":"done"}),
            cost: 500,
            input_ms: 0,
            output_ms: 0,
        },
    )
    .await
    .unwrap();
    let actual: i64 =
        sqlx::query_scalar("SELECT actual_micro FROM interpret_reservations WHERE id=$1")
            .bind(rid)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(actual, 500);
    let spent: i64 =
        sqlx::query_scalar("SELECT spend_micro FROM interpret_usage WHERE owner_user_id='owner'")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(spent, 500);
    let balance: f64 =
        sqlx::query_scalar("SELECT balance_usd FROM user_credits WHERE user_id='owner'")
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert!((balance - 0.9995).abs() < 0.0000001);
}
/// Peer-audit regression 6: a revoked socket cannot mutate a current turn in
/// the interval before its periodic lease poll.
#[tokio::test]
async fn stale_socket_cannot_interrupt_a_new_epoch_turn() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app).await;
    let sid = id(&session, "id").unwrap();
    let pid = id(&session["tracks"][0], "participantId").unwrap();
    let tid = uuid::Uuid::new_v4();
    let cid = uuid::Uuid::new_v4();
    sqlx::query("UPDATE interpret_participants SET epoch=2 WHERE id=$1")
        .bind(pid)
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO interpret_turns(id,session_id,actor_id,track,epoch,request,data) VALUES($1,$2,'owner','a',2,'{}','{}')").bind(tid).bind(sid).execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO interpret_connections(id,session_id,participant_id,user_id,track,epoch,ticket_hash,after_seq,expires_at,active_until) VALUES($1,$2,$3,'owner','a',1,'stale-hash',0,now(),now()+interval '1 minute')").bind(cid).bind(sid).bind(pid).execute(&state.db).await.unwrap();
    let error = super::transport::interrupt_frame(&state.db, sid, cid, "owner", "a", 1, tid)
        .await
        .unwrap_err();
    assert_eq!(error.code, "forbidden");
    let interrupted: bool =
        sqlx::query_scalar("SELECT interrupted FROM interpret_turns WHERE id=$1")
            .bind(tid)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert!(!interrupted);
}

/// Peer-audit regression 2: catch-up cannot jump over post-boundary audio
/// merely because a newer durable turn update is already in the event store.
#[tokio::test]
async fn fixed_catchup_boundary_preserves_new_live_audio() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app).await;
    let sid = id(&session, "id").unwrap();
    for (seq, durable) in [(1, true), (2, true), (3, false), (4, true)] {
        let event = json!({"version":1,"sessionId":sid,"seq":seq,"at":now(),"durable":durable,"body":{"type":if durable{"turn.updated"}else{"speech.chunk"}}});
        sqlx::query("INSERT INTO interpret_events(session_id,seq,data) VALUES($1,$2,$3)")
            .bind(sid)
            .bind(seq as i64)
            .bind(event)
            .execute(&state.db)
            .await
            .unwrap();
    }
    let replay = super::transport::catchup_rows(&state.db, sid, 0, 2)
        .await
        .unwrap();
    assert_eq!(
        replay
            .iter()
            .map(|v| v["seq"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    let live: Vec<i64> = sqlx::query_scalar(
        "SELECT seq FROM interpret_events WHERE session_id=$1 AND seq>2 ORDER BY seq",
    )
    .bind(sid)
    .fetch_all(&state.db)
    .await
    .unwrap();
    assert_eq!(live, vec![3, 4]);
}

/// Agency regression: a stored role and caller-supplied org must never turn an
/// inference API key into a verified active organization session.
#[tokio::test]
async fn inference_key_cannot_assert_agency_membership() {
    let (state, app) = audit_fixture().await;
    sqlx::query("INSERT INTO interpret_agencies(org_id,sponsor_user_id,policy) VALUES('org_fixture','owner','{}')").execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO interpret_agency_staff(org_id,user_id,role) VALUES('org_fixture','owner','manager')").execute(&state.db).await.unwrap();
    let (status, _) = audit_request(
        app,
        "owner",
        "GET",
        "/api/v1/orgs/org_fixture/interpret".into(),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert!(status == 403 || status == 404);
}

/// Queueing help neither changes the personal payer nor fabricates assignment.
#[tokio::test]
async fn review_request_preserves_personal_funding_and_idempotency() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app.clone()).await;
    let sid = id(&session, "id").unwrap();
    sqlx::query("INSERT INTO interpret_agencies(org_id,sponsor_user_id,policy) VALUES('org_fixture','agency-sponsor',$1)")
        .bind(json!({"displayName":"Fixture only","enabled":true,"allowGuests":false,"directoryListed":true,"retentionDays":7,"monthlyCapMicrousd":0,"terminology":[]})).execute(&state.db).await.unwrap();
    let key = uuid::Uuid::new_v4();
    let body = json!({"orgId":"org_fixture","reason":"TEST ONLY","shareSources":false});
    let path = format!("/api/v1/interpret/sessions/{sid}/reviews");
    let (status, first) = audit_request(
        app.clone(),
        "owner",
        "POST",
        path.clone(),
        key,
        body.clone(),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(first["state"], "queued");
    assert!(first["assignedUserId"].is_null());
    let (again, second) = audit_request(app.clone(), "owner", "POST", path, key, body).await;
    assert_eq!(again, 201);
    assert_eq!(first["id"], second["id"]);
    let payer: String =
        sqlx::query_scalar("SELECT owner_user_id FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert_eq!(payer, "owner");
    let review = id(&first, "id").unwrap();
    let (cancelled, _) = audit_request(
        app,
        "owner",
        "POST",
        format!("/api/v1/interpret/sessions/{sid}/reviews/{review}/cancel"),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert_eq!(cancelled, 200);
    let pending: bool =
        sqlx::query_scalar("SELECT room_cleanup_pending FROM interpret_reviews WHERE id=$1")
            .bind(review)
            .fetch_one(&state.db)
            .await
            .unwrap();
    assert!(
        !pending,
        "A queued review never issued a room grant; it must cancel without LiveKit."
    );
}

#[test]
fn pdf_evidence_must_reference_a_real_page_and_not_a_null_frame_time() {
    let context = uuid::Uuid::new_v4();
    let source = json!({"id":context,"images":[{"pageNumber":1,"atMs":null}]});
    let mut result = json!({"sourceText":"TEST","text":"TEST","language":"en","uncertainty":"none_reported","evidence":[{"contextId":context,"pageNumber":1,"uncertain":false}]});
    assert!(providers::validate_result(&result, "en", &[source.clone()]).is_ok());
    result["evidence"][0]["pageNumber"] = json!(2);
    assert!(providers::validate_result(&result, "en", &[source.clone()]).is_err());
    result["evidence"][0] = json!({"contextId":context,"frameAtMs":null,"uncertain":false});
    assert!(providers::validate_result(&result, "en", &[source]).is_err());
}

/// Agency membership decision, positive and negative cases. Token verification
/// itself is Clerk's; these are the inputs a verified session can carry.
#[test]
fn agency_membership_follows_active_org_role_and_staff_record() {
    use super::agency::membership;
    // Org admin of the active org acts as manager without a staff row.
    let (role, admin) =
        membership(Some("org_a"), Some("org:admin"), false, "org_a", None, true).unwrap();
    assert_eq!((role.as_str(), admin), ("manager", true));
    // A plain member with an active staff row gets that role, read-only.
    let (role, admin) = membership(
        Some("org_a"),
        Some("org:member"),
        false,
        "org_a",
        Some("interpreter".into()),
        false,
    )
    .unwrap();
    assert_eq!((role.as_str(), admin), ("interpreter", false));
    // ...but cannot manage.
    let e = membership(
        Some("org_a"),
        Some("org:member"),
        false,
        "org_a",
        Some("interpreter".into()),
        true,
    )
    .unwrap_err();
    assert_eq!(e.status, 403);
    // A member without (or with a removed) staff row has no access.
    assert_eq!(
        membership(
            Some("org_a"),
            Some("org:member"),
            false,
            "org_a",
            None,
            false
        )
        .unwrap_err()
        .status,
        404
    );
    // Admin of a different active org (org switched in Clerk): no access.
    assert_eq!(
        membership(
            Some("org_b"),
            Some("org:admin"),
            false,
            "org_a",
            Some("manager".into()),
            false
        )
        .unwrap_err()
        .status,
        404
    );
    // No active org at all: no access, even with a stored manager row.
    assert!(membership(None, None, false, "org_a", Some("manager".into()), false).is_err());
    // An API token never acts for an organization.
    assert!(membership(
        Some("org_a"),
        Some("org:admin"),
        true,
        "org_a",
        Some("manager".into()),
        false
    )
    .is_err());
}

/// Regression: the agency sponsor is stored as the session owner (payer) but
/// must not read customer transcripts or sources through the session routes.
#[tokio::test]
async fn agency_sponsor_cannot_read_sessions_it_only_pays_for() {
    let (state, app) = audit_fixture().await;
    let session = audit_session(app.clone()).await;
    let sid = id(&session, "id").unwrap();
    sqlx::query("INSERT INTO interpret_agency_sessions(session_id,org_id,controller_user_id,sponsor_user_id,review_consent) VALUES($1,'org_fixture','controller-member','owner',false)")
        .bind(sid).execute(&state.db).await.unwrap();
    for path in [
        format!("/api/v1/interpret/sessions/{sid}"),
        format!("/api/v1/interpret/sessions/{sid}/turns"),
        format!("/api/v1/interpret/sessions/{sid}/events"),
    ] {
        let (status, _) = audit_request(
            app.clone(),
            "owner",
            "GET",
            path.clone(),
            uuid::Uuid::new_v4(),
            json!({}),
        )
        .await;
        assert!(status == 403 || status == 404, "{path} returned {status}");
    }
    let (status, list) = audit_request(
        app,
        "owner",
        "GET",
        "/api/v1/interpret/sessions".into(),
        uuid::Uuid::new_v4(),
        json!({}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["id"] != sid.to_string()));
}

/// Regression: agency-sponsored sessions must not use up the sponsor's
/// personal two-session limit (and so cap the whole agency at two).
#[tokio::test]
async fn agency_sessions_do_not_consume_the_sponsors_personal_limit() {
    let (state, app) = audit_fixture().await;
    let first = audit_session(app.clone()).await;
    let _second = audit_session(app.clone()).await;
    sqlx::query("INSERT INTO interpret_agency_sessions(session_id,org_id,controller_user_id,sponsor_user_id,review_consent) VALUES($1,'org_fixture','controller-member','owner',false)")
        .bind(id(&first, "id").unwrap()).execute(&state.db).await.unwrap();
    // Before the fix this third personal session was refused with 402.
    let _third = audit_session(app.clone()).await;
    let (status, v) = audit_request(app,"owner","POST","/api/v1/interpret/sessions".into(),uuid::Uuid::new_v4(),json!({"mode":"two_person","preferredLanguage":"so","tracks":[{"track":"a","sourceLanguage":"so","targetLanguage":"en"},{"track":"b","sourceLanguage":"en","targetLanguage":"so"}]})).await;
    assert_eq!(status, 402, "the personal limit still applies: {v}");
}
