use super::*;
use crate::routes::test_support::{test_state, MockGateway};

#[tokio::test]
async fn submitted_request_links_private_evidence_and_invalidates_stale_revision() {
    check_submission(false).await;
}

#[tokio::test]
async fn no_trucks_accepts_requested_date_without_creating_a_hold_or_booking() {
    check_submission(true).await;
}

async fn check_submission(request_only: bool) {
    let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
    let mut db = state.db.acquire().await.unwrap();
    for sql in [
 include_str!("../../../migrations_pg/085_artifacts_v2.sql"),
 include_str!("../../../migrations_pg/109_artifact_library_archive.sql"),
 include_str!("../../../migrations_pg/161_apps_mcp_2026.sql"),
 "SELECT set_config('search_path',current_schema() || ',public',false)",
 include_str!("../../../migrations_pg/184_delivery.sql"),
 "SELECT set_config('search_path',current_schema(),false)",
 include_str!("../../../migrations_pg/194_hosted_app_forms.sql"),
 include_str!("../../../migrations_pg/195_service_requests.sql"),
 include_str!("../../../migrations_pg/196_service_slots.sql"),
 include_str!("../../../migrations_pg/197_service_media.sql"),
 include_str!("../../../migrations_pg/198_service_brain.sql"),
 include_str!("../../../migrations_pg/199_service_journey.sql"),
 include_str!("../../../migrations_pg/200_hosted_sites.sql"),
 "INSERT INTO artifacts(id,owner_id,kind,title) VALUES('app','owner','app','Test');
 INSERT INTO dl_workspaces(id,name,brand_name,created_by) VALUES('ws','Test','Test','owner');
 INSERT INTO dl_members(workspace_id,user_id,role) VALUES('ws','owner','owner');
 INSERT INTO dl_trucks(id,workspace_id,name) VALUES('truck','ws','Truck');
 INSERT INTO dl_order_types(id,workspace_id,key,label,flow,steps) VALUES('type','ws','delivery','Delivery','{}','[]');
 INSERT INTO hosted_forms(artifact_id,handle,spec,enabled) VALUES('app','test','{}',true);
 INSERT INTO svc_config(artifact_id,workspace_id,enabled,config) VALUES('app','ws',true,'{\"schedule\":{}}');
 INSERT INTO svc_requests(id,artifact_id,form_key,customer_hash,secrets,receipt)
 VALUES('q','app','customer','hash','sealed','receipt');
 INSERT INTO svc_media(id,artifact_id,request_id,uploader_role,actor,kind,name,mime,size,state,received,data,item)
 VALUES ('photo','app','q','customer','','room','test','image/png',1,'ready',1,decode('00','hex'),'0'),
 ('route','app','q','customer','','route','test','image/png',1,'ready',1,decode('00','hex'),NULL);"
 ]{sqlx::raw_sql(sql).execute(&mut *db).await.unwrap();}
    drop(db);
    let scope = Scope {
        artifact_id: "app".into(),
        request_id: "q".into(),
        workspace: "ws".into(),
        role: "customer".into(),
        config: json!({"schedule":{},"pricing":{"reference_minutes":20,"reference_cents":100,"threshold_cents":500,"room_low_cents":10,"room_high_cents":20}}),
        ..Default::default()
    };
    if request_only {
        sqlx::query("DELETE FROM dl_trucks WHERE workspace_id='ws'")
            .execute(&state.db)
            .await
            .unwrap();
    }
    let times = slots::call(&state, &scope, &json!({"op":"availability","days":10}))
        .await
        .unwrap();
    let available = times["days"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["slots"].as_array().unwrap())
        .find(|x| x["available"] == true);
    let slot = if request_only {
        assert!(available.is_none());
        json!({"request_only":true})
    } else {
        available.unwrap().clone()
    };
    let fields: Vec<_> = ["customer_name", "customer_phone", "items", "service"]
        .iter()
        .map(|k| json!({"key":k,"kind":"text","label":k,"required":true}))
        .collect();
    let spec = json!({"title":"Test","intro":"Request","forms":[{"key":"customer","label":"Request","fields":fields}]});
    let dest = json!({"kind":"delivery.draft","owner":"owner","workspace":"ws","types":{"Drop":"delivery"}});
    let request = json!({"op":"estimate","revision":1,"slot":slot,"answers":{"customer_name":"Test","customer_phone":"6125550100","items":"1 Table","service":"Drop"},"details":{"rooms":1,"access":["stairs"],"minutes":35,"store":"","goods_cents":0,"items":[{"name":"Table","qty":1}]}});
    let call = |s: Scope, v: Value| {
        let (spec, dest, state) = (spec.clone(), dest.clone(), state.clone());
        async move { dispatch(&state, s, &v, spec, dest).await }
    };
    let estimate = call(scope.clone(), request).await.unwrap();
    assert_eq!(estimate["estimate"]["low_cents"], 100);
    let submit = json!({"op":"submit","revision":2});
    assert_eq!(
        call(scope.clone(), submit.clone()).await.unwrap()["status"],
        "requested"
    );
    assert!(call(scope.clone(), submit).await.is_err());
    let mut crew = scope.clone();
    crew.role = "owner".into();
    crew.actor = "owner".into();
    let approve = json!({"op":"approve_quote","revision":3,"amount_cents":180});
    assert!(call(scope.clone(), approve.clone()).await.is_err());
    call(crew.clone(), approve).await.unwrap();
    let summary = call(crew, json!({"op":"service_summary"})).await.unwrap();
    assert_eq!(
        summary["journey"]["notification_drafts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    if request_only {
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM svc_slot_holds")
                .fetch_one(&state.db)
                .await
                .unwrap(),
            0
        );
        assert!(call(scope.clone(), json!({"op":"book_slot","revision":4}))
            .await
            .is_err());
    }
    let status = call(scope, json!({"op":"status"})).await.unwrap();
    assert!(status["journey"].get("notification_drafts").is_none());
    assert_eq!(status["media"].as_array().unwrap().len(), 2);
    assert_eq!(status["estimate"]["approved_cents"], 180);
    assert!(status["slot"].get("truck_id").is_none());
    if request_only {
        assert_eq!(status["slot"], json!({"request_only":true}));
        assert_eq!(status["status"], "requested");
    }
    sqlx::query("UPDATE dl_orders SET anonymized_at=now()")
        .execute(&state.db)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM svc_media")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        0
    );
}
