//! A release-specific, revocable crew capability. No Clerk session or owner impersonation.
use super::*;
use sha2::{Digest, Sha256};

tokio::task_local! { static BOARD: String; }
pub(super) fn board() -> Option<String> {
    BOARD.try_with(Clone::clone).ok()
}
fn allowed(name: &str, args: &Value) -> bool {
    match name {
        "delivery_bootstrap" => matches!(
            args.get("op").and_then(Value::as_str),
            None | Some(
                "members"
                    | "geocode_search"
                    | "trucks_create"
                    | "trucks_save"
                    | "trucks_remove"
                    | "stores_create"
                    | "stores_save"
                    | "stores_remove"
                    | "reps_create"
                    | "reps_save"
                    | "reps_remove"
            )
        ),
        "delivery_today"
        | "delivery_week"
        | "delivery_truck_load"
        | "delivery_find_order"
        | "delivery_add_order_from_photo"
        | "delivery_add_order_from_text"
        | "delivery_book"
        | "delivery_orders"
        | "delivery_order_save"
        | "delivery_transition"
        | "delivery_stop_action"
        | "delivery_optimize"
        | "delivery_template_edit"
        | "delivery_texts"
        | "delivery_photo"
        | "delivery_requests"
        | "delivery_route_export" => true,
        _ => false,
    }
}
pub(super) async fn endpoint(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    body: Bytes,
) -> DlResult<Json<Value>> {
    let slug = headers
        .get("x-crew")
        .and_then(|h| h.to_str().ok())
        .ok_or_else(DlError::forbidden)?;
    let secret = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(DlError::forbidden)?;
    if secret.len() != 64 || slug.len() != 37 || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(DlError::forbidden());
    }
    let params: Value =
        serde_json::from_slice(&body).map_err(|_| DlError::bad("Invalid request."))?;
    let grant = hex::encode(Sha256::digest(format!("{slug}:{secret}").as_bytes()));
    if params["name"] == "read_private_app" {
        let html = super::super::hosted_delivery::guest(&state, slug, &grant).await?;
        return Ok(Json(json!({"html":html})));
    }
    execute(&state, slug, &grant, params).await.map(Json)
}
async fn execute(state: &Arc<ApiState>, slug: &str, grant: &str, params: Value) -> DlResult<Value> {
    let ws:String=sqlx::query_scalar("SELECT l.workspace_id FROM dl_app_links l JOIN dl_active_apps a USING(workspace_id) WHERE l.slug=$1 AND a.guest_grant_sha256=$2")
        .bind(slug).bind(grant).fetch_optional(&state.db).await?.ok_or_else(DlError::forbidden)?;
    let name = field(&params, "name")?;
    let mut args = params["arguments"].clone();
    if !allowed(name, &args)
        || args
            .get("workspace_id")
            .is_some_and(|v| v.as_str() != Some(ws.as_str()))
    {
        return Err(DlError::forbidden());
    }
    let spec = tools()
        .into_iter()
        .find(|t| t["name"] == name)
        .ok_or_else(DlError::forbidden)?;
    if !valid(&spec["inputSchema"], &args) {
        return Err(DlError::bad("Invalid delivery fields."));
    }
    args["workspace_id"] = json!(ws);
    let caller = Identity {
        user: format!("guest:{ws}"),
        client: "delivery-link".into(),
        read: true,
        write: true,
        session: false,
        profile: false,
        issuer: false,
    };
    Ok(tool_result(
        BOARD
            .scope(ws, call(state, &caller, &HeaderMap::new(), name, &args))
            .await,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn guest_is_scoped_and_revocable() {
        let state = super::super::tests::fixture().await;
        let slug = "crew-11111111111111111111111111111111";
        sqlx::query(
            "INSERT INTO dl_app_links(workspace_id,slug,created_by) VALUES ('w_a',$1,'user_owner')",
        )
        .bind(slug)
        .execute(&state.db)
        .await
        .unwrap();
        let digest = "a".repeat(64);
        sqlx::query("UPDATE dl_app_channels SET guest_grant_sha256=$1 WHERE workspace_id='w_a'")
            .bind(&digest)
            .execute(&state.db)
            .await
            .unwrap();
        assert!(
            super::super::super::hosted_delivery::guest(&state, slug, "wrong")
                .await
                .is_err()
        );
        assert!(
            super::super::super::hosted_delivery::guest(&state, slug, &digest)
                .await
                .is_ok()
        );
        let boot = json!({"name":"delivery_bootstrap","arguments":{}});
        assert!(
            endpoint(State(state.clone()), HeaderMap::new(), Bytes::new())
                .await
                .is_err()
        );
        let result = execute(&state, slug, &digest, boot.clone()).await.unwrap();
        assert_eq!(result["structuredContent"]["role"], "dispatcher");
        assert_eq!(result["structuredContent"]["workspace"]["id"], "w_a");
        assert!(board().is_none());
        for name in [
            "delivery_approve_texts",
            "delivery_square",
            "delivery_pay_link",
            "delivery_ping",
            "delivery_deny_texts",
        ] {
            assert!(!allowed(name, &json!({})));
        }
        for args in [
            json!({"workspace_id":"w_b"}),
            json!({"op":"workspace_save"}),
            json!({"op":"invite"}),
            json!({"op":"workspaces"}),
            json!({"op":"share_details"}),
            json!({"op":"logo_upload","mime":"image/png","data_base64":"iVBORw0KGgo="}),
        ] {
            assert!(execute(
                &state,
                slug,
                &digest,
                json!({"name":"delivery_bootstrap","arguments":args})
            )
            .await
            .is_err());
        }
        sqlx::query("DELETE FROM dl_app_links WHERE slug=$1")
            .bind(slug)
            .execute(&state.db)
            .await
            .unwrap();
        assert!(execute(&state, slug, &digest, boot).await.is_err());
    }
}
