//! Regression coverage through REST + real Postgres, with only the upstream
//! connector mocked. These tests are written for the train, not run by S7.
use super::super::square_webhook;
use super::*;
use crate::routes::test_support::{test_state, MockGateway};
use axum::{body::Body, extract::Path as AxumPath, http::Request, response::IntoResponse};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use http_body_util::BodyExt;
use std::{collections::HashMap, sync::Mutex};
use tower::ServiceExt;

#[derive(Default)]
struct Upstream {
    creates: usize,
    keys: Vec<String>,
    refund: bool,
    wrong_amount: bool,
    lose_create_response: bool,
}

async fn setup() -> (
    Router,
    Arc<ApiState>,
    Arc<Mutex<Upstream>>,
    tokio::task::JoinHandle<()>,
    HashMap<&'static str, String>,
) {
    let mut state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    // The shared test fixture has a one-connection pool. This lane deliberately
    // commits request identities while holding an order transaction, requiring two.
    let schema: String = sqlx::query_scalar("SELECT current_schema()")
        .fetch_one(&state.db)
        .await
        .unwrap();
    let pool_schema = schema.clone();
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(6)
        .after_connect(move |conn, _| {
            let schema = pool_schema.clone();
            Box::pin(async move {
                sqlx::query(&format!("SET search_path TO {schema}"))
                    .execute(conn)
                    .await?;
                Ok(())
            })
        })
        .connect_with(state.db.connect_options().as_ref().clone())
        .await
        .unwrap();
    Arc::get_mut(&mut state).unwrap().db = db;
    // pg_trgm lives in public. Expose it only while installing the schema;
    // route queries must never fall through to another schema's tables.
    let mut migration_connection = state.db.acquire().await.unwrap();
    sqlx::query(&format!("SET search_path TO {schema}, public"))
        .execute(&mut *migration_connection).await.unwrap();
    sqlx::raw_sql(include_str!("../../../migrations_pg/184_delivery.sql"))
        .execute(&mut *migration_connection)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/185_delivery_equipment.sql"))
        .execute(&mut *migration_connection)
        .await
        .unwrap();
    sqlx::query(&format!("SET search_path TO {schema}"))
        .execute(&mut *migration_connection).await.unwrap();
    drop(migration_connection);
    sqlx::raw_sql("INSERT INTO dl_workspaces(id,name,brand_name,created_by,square_connection_alias,square_merchant_id,square_location_id) VALUES ('dlw_test','Test','Test','test','dlw_test','merchant','location'),('dlw_other','Other','Other','test','dlw_other','merchant','other_location'); \
        INSERT INTO dl_members(workspace_id,user_id,role) VALUES ('dlw_test','owner','owner'),('dlw_test','dispatch','dispatcher'),('dlw_test','driver','driver'); \
        INSERT INTO dl_order_types(id,workspace_id,key,label,flow) VALUES ('type','dlw_test','delivery','Delivery','{}'),('other_type','dlw_other','delivery','Delivery','{}'); \
        INSERT INTO dl_orders(id,workspace_id,type_id,order_no,price_cents,created_by) VALUES ('dlo_test','dlw_test','type','TEST',12900,'test'),('dlo_other','dlw_other','other_type','OTHER',100,'test')")
        .execute(&state.db).await.unwrap();
    let upstream = Arc::new(Mutex::new(Upstream::default()));
    let stub = Router::new()
        .route("/v1/actions/:action", post(stub_action))
        .with_state(upstream.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, stub).await.unwrap();
    });
    let config = HashMap::from([
        ("OPEN_CONNECTOR_URL", origin),
        ("OPEN_CONNECTOR_TOKEN", "test-runtime".into()),
        ("OPEN_CONNECTOR_ADMIN_TOKEN", "test-admin".into()),
        ("SQUARE_WEBHOOK_SIGNATURE_KEY", "test-signature".into()),
        (
            "SQUARE_WEBHOOK_URL",
            "https://api.example.test/api/v2/delivery/webhooks/square".into(),
        ),
    ]);
    let app = routes()
        .merge(square_webhook::routes())
        .with_state(state.clone());
    (app, state, upstream, server, config)
}

async fn stub_action(
    State(stub): State<Arc<Mutex<Upstream>>>,
    AxumPath(action): AxumPath<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    assert_eq!(headers["x-oo-connector-alias"], "dlw_test");
    assert_eq!(headers["authorization"], "Bearer test-runtime");
    let mut s = stub.lock().unwrap();
    let data = match action.as_str() {
        "square.list_locations" => {
            json!({"locations":[{"id":"location","merchant_id":"merchant","name":"Shop","status":"ACTIVE","currency":"USD"}]})
        }
        "square.create_payment_link" => {
            s.creates += 1;
            s.keys
                .push(body["input"]["idempotency_key"].as_str().unwrap().into());
            assert_eq!(body["input"]["amount_cents"], 12900);
            if s.lose_create_response {
                s.lose_create_response = false;
                return StatusCode::BAD_GATEWAY.into_response();
            }
            json!({"id":"square_link","url":"https://square.link/u/test","order_id":"square_order"})
        }
        "square.retrieve_payment_link" => {
            json!({"id":"square_link","url":"https://square.link/u/test","order_id":"square_order"})
        }
        "square.get_payment" => {
            json!({"payment":{"id":"payment","order_id":"square_order","location_id":"location","status":"COMPLETED","amount_money":{"amount":if s.wrong_amount {1} else {12900},"currency":"USD"},"refunded_money":{"amount":if s.refund {100} else {0},"currency":"USD"}}})
        }
        _ => panic!("Forbidden delivery action: {action}"),
    };
    Json(json!({"success":true,"data":data})).into_response()
}

async fn send(app: &Router, user: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(path)
        .header("x-test-session-user", user)
        .header("x-delivery-workspace", "dlw_test")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn notify(app: &Router, event: &str, merchant: &str, valid: bool) -> StatusCode {
    let body=json!({"type":"payment.updated","event_id":event,"merchant_id":merchant,"data":{"object":{"payment":{"id":"payment","order_id":"square_order"}}}}).to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-signature").unwrap();
    mac.update(b"https://api.example.test/api/v2/delivery/webhooks/square");
    mac.update(body.as_bytes());
    let signature = if valid {
        STANDARD.encode(mac.finalize().into_bytes())
    } else {
        "bad".into()
    };
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v2/delivery/webhooks/square")
                .header("x-square-hmacsha256-signature", signature)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn links_enforce_roles_tenancy_price_and_one_link() {
    let (app, state, stub, server, config) = setup().await;
    TEST_CONFIG
        .scope(config, async {
            let path = "/api/v2/delivery/orders/dlo_test/pay-link";
            for endpoint in ["connect", "location", "disconnect"] {
                assert_eq!(
                    send(
                        &app,
                        "dispatch",
                        &format!("/api/v2/delivery/square/{endpoint}"),
                        json!({})
                    )
                    .await
                    .0,
                    StatusCode::FORBIDDEN
                );
            }
            assert_eq!(
                send(
                    &app,
                    "owner",
                    "/api/v2/delivery/square/location",
                    json!({"location_id":"unowned-location"})
                )
                .await
                .0,
                StatusCode::BAD_REQUEST
            );

            assert_eq!(
                send(&app, "driver", path, json!({})).await.0,
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                send(
                    &app,
                    "owner",
                    "/api/v2/delivery/orders/dlo_other/pay-link",
                    json!({})
                )
                .await
                .0,
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                send(&app, "owner", path, json!({"amount_cents":1})).await.0,
                StatusCode::BAD_REQUEST
            );
            let (a, b) = tokio::join!(
                send(&app, "dispatch", path, json!({})),
                send(&app, "owner", path, json!({}))
            );
            assert_eq!(a.0, StatusCode::CREATED);
            assert_eq!(b.0, StatusCode::CREATED);
            assert_eq!(a.1, b.1);
            assert_eq!(stub.lock().unwrap().creates, 1);
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_payment_links")
                .fetch_one(&state.db)
                .await
                .unwrap();
            assert_eq!(count, 1);
        })
        .await;
    server.abort();
}

#[tokio::test]
async fn lost_response_reuses_original_key_after_revision_change() {
    let (app, state, stub, server, config) = setup().await;
    TEST_CONFIG
        .scope(config, async {
            stub.lock().unwrap().lose_create_response = true;
            let path = "/api/v2/delivery/orders/dlo_test/pay-link";
            assert_eq!(
                send(&app, "owner", path, json!({})).await.0,
                StatusCode::SERVICE_UNAVAILABLE
            );
            sqlx::query("UPDATE dl_orders SET revision=revision+1 WHERE id='dlo_test'")
                .execute(&state.db)
                .await
                .unwrap();
            assert_eq!(
                send(&app, "owner", path, json!({})).await.0,
                StatusCode::CREATED
            );
            assert_eq!(
                stub.lock().unwrap().keys,
                vec!["dlo_test:1:12900", "dlo_test:1:12900"]
            );
        })
        .await;
    server.abort();
}

#[tokio::test]
async fn signed_webhooks_dedup_bind_money_and_never_regress_refunds() {
    let (app, state, stub, server, config) = setup().await;
    TEST_CONFIG.scope(config,async {
        assert_eq!(send(&app,"owner","/api/v2/delivery/orders/dlo_test/pay-link",json!({})).await.0,StatusCode::CREATED);
        assert_eq!(notify(&app,"bad","merchant",false).await,StatusCode::UNAUTHORIZED);
        assert_eq!(notify(&app,"wrong-merchant","other",true).await,StatusCode::OK);
        let mut cursor=0;
        stub.lock().unwrap().wrong_amount=true;
        assert_eq!(notify(&app,"wrong-money","merchant",true).await,StatusCode::OK);
        square_webhook::reconcile_pending(&state.db,&mut cursor).await.unwrap();
        let status:String=sqlx::query_scalar("SELECT payment_status FROM dl_orders WHERE id='dlo_test'").fetch_one(&state.db).await.unwrap(); assert_eq!(status,"link_sent");
        stub.lock().unwrap().wrong_amount=false;
        for _ in 0..2 { assert_eq!(notify(&app,"paid","merchant",true).await,StatusCode::OK); }
        square_webhook::reconcile_pending(&state.db,&mut cursor).await.unwrap();
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM dl_events WHERE kind='delivery.payment.updated' AND payload->>'payment_status'='paid'").fetch_one(&state.db).await.unwrap(); assert_eq!(count,1);
        stub.lock().unwrap().refund=true;
        assert_eq!(notify(&app,"refund","merchant",true).await,StatusCode::OK);
        square_webhook::reconcile_pending(&state.db,&mut cursor).await.unwrap();
        stub.lock().unwrap().refund=false;
        assert_eq!(notify(&app,"old-paid","merchant",true).await,StatusCode::OK);
        square_webhook::reconcile_pending(&state.db,&mut cursor).await.unwrap();
        let status:String=sqlx::query_scalar("SELECT payment_status FROM dl_orders WHERE id='dlo_test'").fetch_one(&state.db).await.unwrap(); assert_eq!(status,"refunded");
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM dl_events WHERE kind='square.payment.pending' AND payload->>'event_id'='paid'").fetch_one(&state.db).await.unwrap(); assert_eq!(count,1);
    }).await;
    server.abort();
}

#[tokio::test]
async fn failed_durable_acceptance_is_retryable_and_multi_workspace_merchant_routes_by_link() {
    let (app, state, _stub, server, config) = setup().await;
    TEST_CONFIG.scope(config,async {
        assert_eq!(send(&app,"owner","/api/v2/delivery/orders/dlo_test/pay-link",json!({})).await.0,StatusCode::CREATED);
        sqlx::query("ALTER TABLE dl_events RENAME TO unavailable_dl_events").execute(&state.db).await.unwrap();
        assert_eq!(notify(&app,"retry-me","merchant",true).await,StatusCode::SERVICE_UNAVAILABLE);
        sqlx::query("ALTER TABLE unavailable_dl_events RENAME TO dl_events").execute(&state.db).await.unwrap();
        assert_eq!(notify(&app,"retry-me","merchant",true).await,StatusCode::OK);
        let workspace:String=sqlx::query_scalar("SELECT workspace_id FROM dl_events WHERE kind='square.payment.pending' AND payload->>'event_id'='retry-me'").fetch_one(&state.db).await.unwrap();
        assert_eq!(workspace,"square:inbox");
        let mut cursor=0;
        square_webhook::reconcile_pending(&state.db,&mut cursor).await.unwrap();
        let status:String=sqlx::query_scalar("SELECT payment_status FROM dl_orders WHERE id='dlo_test'").fetch_one(&state.db).await.unwrap(); assert_eq!(status,"paid");
        let other:String=sqlx::query_scalar("SELECT payment_status FROM dl_orders WHERE id='dlo_other'").fetch_one(&state.db).await.unwrap(); assert_eq!(other,"none");
    }).await;
    server.abort();
}

#[tokio::test]
async fn missing_configuration_is_actionable_and_never_connected() {
    let (app, _state, _stub, server, _config) = setup().await;
    TEST_CONFIG
        .scope(HashMap::new(), async {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/api/v2/delivery/square/status")
                        .header("x-test-session-user", "owner")
                        .header("x-delivery-workspace", "dlw_test")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["connected"], false);
            assert_eq!(body["error"], "square_not_connected");
            assert!(body["message"]
                .as_str()
                .unwrap()
                .contains("OPEN_CONNECTOR_URL"));
            assert_eq!(
                send(&app, "owner", "/api/v2/delivery/square/connect", json!({}))
                    .await
                    .0,
                StatusCode::SERVICE_UNAVAILABLE
            );
        })
        .await;
    server.abort();
}
