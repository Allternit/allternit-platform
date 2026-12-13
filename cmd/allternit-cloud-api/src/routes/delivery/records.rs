//! Crew-only conversations, reusable wording and private cargo photos.
//! No scheduler or transport. Approval stays in texts.rs.
use super::{ctx, new_id, public_track, texts, Cap, Ctx, DlError, DlResult};
use crate::ApiState;
use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;
use std::sync::Arc;

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v2/delivery/crew-records", post(handle))
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Input {
    op: String,
    order_id: String,
    id: String,
    title: String,
    body: String,
    photo_kind: String,
    data_base64: String,
    offset: u32,
    place_kind: String,
    lat: Option<f64>,
    lng: Option<f64>,
}
fn seal(order: &str, id: &str, value: &str) -> DlResult<String> {
    public_track::token_cipher()?
        .encrypt(&format!("crew:{order}:{id}:{value}"))
        .map_err(|_| DlError::internal())
}
fn open(order: &str, id: &str, sealed: &str) -> DlResult<String> {
    let value = public_track::token_cipher()?
        .decrypt(sealed)
        .map_err(|_| DlError::internal())?;
    value
        .strip_prefix(&format!("crew:{order}:{id}:"))
        .map(str::to_owned)
        .ok_or_else(DlError::internal)
}
fn without_links(text: &str) -> String {
    text.split_whitespace()
        .map(|w| {
            if w.to_ascii_lowercase().contains("://") {
                "[private link]"
            } else {
                w
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
// Keep the queue's original lifecycle. Never archive a transport bearer.
pub(super) async fn approved(db: &mut PgConnection, m: &Value) -> DlResult<()> {
    let id = texts::s(m, "id");
    let order = texts::s(m, "order_id");
    let sealed = seal(order, id, &without_links(texts::s(m, "body"))).ok();
    sqlx::query("INSERT INTO dl_crew_records(id,order_id,kind,label,sealed) SELECT $1,$2,'out',$3,$4 FROM dl_orders WHERE id=$2 AND anonymized_at IS NULL FOR SHARE ON CONFLICT DO NOTHING")
 .bind(id).bind(order).bind(texts::s(m,"kind")).bind(sealed).execute(db).await?;
    Ok(())
}
async fn handle(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(b): Json<Input>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    let mut tx = state.db.begin().await?;
    if !matches!(
        b.op.as_str(),
        "inbox" | "thread" | "photos" | "photo" | "link" | "places"
    ) {
        texts::lock(&mut tx, &c.workspace_id).await?;
    }
    let result = execute(&mut tx, &c, b).await?;
    tx.commit().await?;
    Ok(Json(result))
}
async fn execute(db: &mut PgConnection, c: &Ctx, b: Input) -> DlResult<Value> {
    let ws = &c.workspace_id;
    let order = b.order_id.as_str();
    let media = matches!(b.op.as_str(), "photos" | "photo" | "attach");
    if !media {
        c.need(Cap::MasterData)?;
    }
    if !matches!(
        b.op.as_str(),
        "inbox" | "save_wording" | "delete_wording" | "places" | "place_save" | "sender_line"
    ) {
        let found:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_orders o WHERE o.workspace_id=$1 AND o.id=$2 AND o.anonymized_at IS NULL AND ($3 OR EXISTS(SELECT 1 FROM dl_stops s JOIN dl_routes r ON s.route_id=r.id WHERE s.order_id=o.id AND r.workspace_id=o.workspace_id AND $4=ANY(r.driver_ids) AND r.status='started')) FOR SHARE OF o)").bind(ws).bind(order).bind(c.is_staff()).bind(&c.user_id).fetch_one(&mut *db).await?;
        if !found {
            return Err(DlError::not_found());
        }
    }
    let offset = i64::from(b.offset);
    match b.op.as_str() {
        "places" => {
            let places:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(p) FROM dl_places p WHERE workspace_id=$1 ORDER BY kind,lower(name)").bind(ws).fetch_all(db).await?;
            Ok(json!({"places":places}))
        }
        "sender_line" => {
            c.need(Cap::OwnerOnly)?;
            if !super::is_e164(b.body.trim()) {
                return Err(DlError::bad("Use a number with country code."));
            }
            let n=sqlx::query("UPDATE dl_sender_phones SET line_number=$3 WHERE workspace_id=$1 AND id=$2 AND active AND credential_revoked_at IS NULL")
            .bind(ws).bind(&b.id).bind(b.body.trim()).execute(db).await?.rows_affected();
            if n == 0 {
                return Err(DlError::not_found());
            }
            Ok(json!({"saved":true}))
        }
        "place_save" => {
            let name = b.title.trim();
            let address = b.body.trim();
            if name.is_empty()
                || name.chars().count() > 100
                || address.is_empty()
                || address.chars().count() > 480
                || !matches!(b.place_kind.as_str(), "warehouse" | "dump")
                || b.lat.is_some() != b.lng.is_some()
                || b.lat.is_some_and(|x| x.abs() > 90.)
                || b.lng.is_some_and(|x| x.abs() > 180.)
            {
                return Err(DlError::bad("Check name, address and map pin."));
            }
            let sql = if b.id.is_empty() {
                "INSERT INTO dl_places(workspace_id,id,kind,name,address,lat,lng) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING"
            } else {
                "UPDATE dl_places SET name=$4,address=$5,lat=$6,lng=$7 WHERE workspace_id=$1 AND id=$2 AND kind=$3"
            };
            let id = if b.id.is_empty() {
                new_id("dlpl_")
            } else {
                b.id
            };
            let count = sqlx::query(sql)
                .bind(ws)
                .bind(id)
                .bind(b.place_kind)
                .bind(name)
                .bind(address)
                .bind(b.lat)
                .bind(b.lng)
                .execute(db)
                .await?
                .rows_affected();
            if count != 1 {
                return Err(DlError::bad("Check the location name and reload."));
            }
            Ok(json!({"saved":true}))
        }
        "inbox" => {
            let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',o.id,'order_no',o.order_no,'customer_name',o.customer_name,'last4',right(o.customer_phone,4),'at',x.at,'label',x.label,'status',COALESCE(m.status,'reply')) FROM dl_orders o JOIN LATERAL (SELECT id,at,label FROM dl_crew_records WHERE order_id=o.id AND kind IN ('out','reply') ORDER BY at DESC,id DESC LIMIT 1) x ON true LEFT JOIN dl_messages m ON m.id=x.id AND m.order_id=o.id WHERE o.workspace_id=$1 AND o.anonymized_at IS NULL ORDER BY x.at DESC,o.id LIMIT 100 OFFSET $2").bind(ws).bind(offset).fetch_all(&mut *db).await?;
            let wording:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'title',title,'body',body) FROM dl_wording WHERE workspace_id=$1 ORDER BY lower(title),id").bind(ws).fetch_all(&mut *db).await?;
            Ok(json!({"threads":rows,"wording":wording}))
        }
        "save_wording" => {
            let title = b.title.trim();
            let body = b.body.trim();
            if title.is_empty()
                || title.chars().count() > 80
                || body.is_empty()
                || body.chars().count() > 480
                || !texts::template_syntax_valid(body)
            {
                return Err(DlError::bad(
                    "Check the name, message length and placeholders.",
                ));
            }
            if b.id.is_empty() {
                sqlx::query(
                    "INSERT INTO dl_wording(id,workspace_id,title,body) VALUES ($1,$2,$3,$4)",
                )
                .bind(new_id("dlwrd_"))
                .bind(ws)
                .bind(title)
                .bind(body)
                .execute(db)
                .await?;
            } else {
                let result = sqlx::query(
                    "UPDATE dl_wording SET title=$3,body=$4,updated_at=now() WHERE workspace_id=$1 AND id=$2",
                ).bind(ws).bind(&b.id).bind(title).bind(body).execute(db).await?;
                if result.rows_affected() == 0 {
                    return Err(DlError::not_found());
                }
            }
            Ok(json!({"saved":true}))
        }
        "delete_wording" => {
            sqlx::query("DELETE FROM dl_wording WHERE workspace_id=$1 AND id=$2")
                .bind(ws)
                .bind(&b.id)
                .execute(db)
                .await?;
            Ok(json!({"removed":true}))
        }
        "thread" => {
            let mut rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',r.id,'at',r.at,'kind',r.kind,'label',r.label,'sealed',r.sealed,'status',m.status,'role',m.to_role,'last4',m.to_last4) FROM dl_crew_records r LEFT JOIN dl_messages m ON r.id=m.id AND m.order_id=r.order_id WHERE r.order_id=$1 AND r.kind IN ('out','reply') ORDER BY r.at DESC,r.id DESC LIMIT 100 OFFSET $2").bind(order).bind(offset).fetch_all(db).await?;
            for r in &mut rows {
                let body = r["sealed"]
                    .as_str()
                    .and_then(|v| open(order, texts::s(r, "id"), v).ok());
                r.as_object_mut().unwrap().remove("sealed");
                r["body"] = json!(body);
            }
            Ok(json!({"messages":rows}))
        }
        "delete_thread" => {
            c.need(Cap::OwnerOnly)?;
            sqlx::query(
                "DELETE FROM dl_crew_records WHERE order_id=$1 AND kind IN ('out','reply')",
            )
            .bind(order)
            .execute(db)
            .await?;
            Ok(json!({"removed":true}))
        }
        "link" => Ok(json!({"url":public_track::current_url(db,order).await?})),
        "photos" => {
            let rows:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('id',id,'kind',kind,'title',label,'at',at) FROM dl_crew_records WHERE order_id=$1 AND kind IN ('packing','removal','item') ORDER BY at DESC LIMIT 40").bind(order).fetch_all(db).await?;
            Ok(json!({"photos":rows}))
        }
        "attach" => {
            if !matches!(b.photo_kind.as_str(), "packing" | "removal" | "item")
                || b.title.chars().count() > 140
                || b.data_base64.len() > 1_400_000
            {
                return Err(DlError::bad("Use a JPEG up to 1 MB and a short label."));
            }
            let bytes = STANDARD
                .decode(&b.data_base64)
                .map_err(|_| DlError::bad("Invalid JPEG data."))?;
            if bytes.len() > 1_048_576
                || !bytes.starts_with(&[255, 216, 255])
                || !bytes.ends_with(&[255, 217])
            {
                return Err(DlError::bad("Use a JPEG up to 1 MB."));
            }
            let id = new_id("dlpic_");
            let sealed = seal(order, &id, &b.data_base64)?;
            let n=sqlx::query("INSERT INTO dl_crew_records(id,order_id,kind,label,sealed) SELECT $1,$2,$3,$4,$5 WHERE (SELECT count(*) FROM dl_crew_records WHERE order_id=$2 AND kind IN ('packing','removal','item'))<40").bind(&id).bind(order).bind(&b.photo_kind).bind(b.title.trim()).bind(sealed).execute(db).await?.rows_affected();
            if n == 0 {
                return Err(DlError::bad(
                    "Remove a photo first. Each order can hold 40.",
                ));
            }
            Ok(json!({"id":id}))
        }
        "photo" => {
            let sealed:String=sqlx::query_scalar("SELECT sealed FROM dl_crew_records WHERE order_id=$1 AND id=$2 AND kind IN ('packing','removal','item')").bind(order).bind(&b.id).fetch_optional(db).await?.ok_or_else(DlError::not_found)?;
            Ok(json!({"data_base64":open(order,&b.id,&sealed)?}))
        }
        "delete_photo" => {
            sqlx::query("DELETE FROM dl_crew_records WHERE order_id=$1 AND id=$2 AND kind IN ('packing','removal','item')").bind(order).bind(b.id).execute(db).await?;
            Ok(json!({"removed":true}))
        }
        _ => Err(DlError::bad("Unknown crew operation.")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn masks_links_and_rejects_unknown_input() {
        assert_eq!(
            super::without_links("Booked https://example.test/secret and HTTPS://example.test/pay"),
            "Booked [private link] and [private link]"
        );
        assert!(serde_json::from_str::<super::Input>(
            r#"{"op":"thread","workspace_id":"override"}"#
        )
        .is_err());
    }
}
