//! Human-reviewed delivery texts. No transport or automatic approval lives here.
use super::{ctx, fire, is_e164, last4, log_event, new_id, Cap, Ctx, DlError, DlResult, Emit};
use crate::ApiState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Timelike, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};
use std::{collections::BTreeMap, sync::Arc};

const FOOTER: &str = "Reply STOP to opt out.";
pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/api/v2/delivery/templates/:kind/preview", post(preview))
        .route("/api/v2/delivery/orders/:id/texts", post(manual))
        .route("/api/v2/delivery/messages", get(list))
        .route(
            "/api/v2/delivery/messages/:id",
            get(detail).patch(edit_route),
        )
        .route("/api/v2/delivery/messages/approve", post(approve_route))
        .route("/api/v2/delivery/messages/deny", post(deny))
}
#[derive(Clone, Debug)]
pub struct HoldRequest<'a> {
    pub workspace_id: &'a str,
    pub order_id: &'a str,
    pub on: &'a str,
    pub actor: &'a str,
    pub track_url: Option<&'a str>,
    pub dry_run: bool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub message_id: String,
    pub body_hash: String,
}
pub(super) fn err(code: &'static str) -> DlError {
    DlError::new(
        if code == "daily_cap" {
            StatusCode::TOO_MANY_REQUESTS
        } else if matches!(code, "template_invalid" | "missing_fields") {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::CONFLICT
        },
        code,
        "Reload the delivery review and check this text.",
    )
}
pub(super) fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
pub(super) fn hash(order: &str, kind: &str, to: &str, body: &str) -> String {
    hex::encode(Sha256::digest(
        format!("delivery.sms/v1\0{order}\0{kind}\0{to}\0{body}").as_bytes(),
    ))
}
fn suffix(v: &str) -> String {
    v.chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}
fn first(v: &str) -> String {
    v.split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect()
}
fn local(v: &Value, tz: chrono_tz::Tz, fmt: &str) -> String {
    v.as_str()
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|v| v.with_timezone(&tz).format(fmt).to_string())
        .unwrap_or_default()
}
fn local_time(v: &Value, tz: chrono_tz::Tz) -> String {
    let minute = v
        .as_str()
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|v| v.with_timezone(&tz).minute());
    local(
        v,
        tz,
        if minute == Some(0) {
            "%-I %p"
        } else {
            "%-I:%M %p"
        },
    )
}
/// S3's save route uses this as well as its structured unknown-vars report.
pub fn template_syntax_valid(body: &str) -> bool {
    let mut rest = body;
    while let Some(start) = rest.find("{{") {
        if rest[..start].contains("}}") {
            return false;
        }
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return false;
        };
        if !super::crew::TEMPLATE_VARS.contains(&after[..end].trim()) {
            return false;
        }
        rest = &after[end + 2..];
    }
    !rest.contains("}}")
}
fn render(template: &str, vars: &BTreeMap<&str, String>, footer: bool) -> DlResult<String> {
    if !template_syntax_valid(template) {
        return Err(err("template_invalid"));
    }
    let without_pay_line =
        if template.contains('\n') && vars.get("pay_url").is_some_and(String::is_empty) {
            template
                .lines()
                .filter(|line| {
                    !super::crew::template_vars(line)
                        .iter()
                        .any(|v| v == "pay_url")
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            template.to_string()
        };
    let mut output = String::new();
    let mut rest = without_pay_line.as_str();
    while let Some(at) = rest.find("{{") {
        output.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let end = after.find("}}").ok_or_else(|| err("template_invalid"))?;
        let key = after[..end].trim();
        let value = vars.get(key).ok_or_else(|| err("template_invalid"))?;
        if value.is_empty() && key != "pay_url" {
            return Err(err("missing_fields"));
        }
        output.push_str(value);
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    if output.contains("{{") || output.contains("}}") {
        return Err(err("template_invalid"));
    }
    let mut output = output.trim().to_string();
    if footer && !output.ends_with(FOOTER) {
        output.push_str("\n");
        output.push_str(FOOTER);
    }
    if output.is_empty()
        || output.chars().count() > 480
        || output
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(err("template_invalid"));
    }
    Ok(output)
}
pub(super) async fn lock(conn: &mut PgConnection, ws: &str) -> DlResult<()> {
    sqlx::query("SELECT id FROM dl_workspaces WHERE id=$1 AND deleted_at IS NULL FOR UPDATE")
        .bind(ws)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(DlError::not_found)?;
    Ok(())
}
/// Called only in a transaction; all text writers serialize on the workspace row.
pub(super) async fn sweep(conn: &mut PgConnection, ws: &str) -> DlResult<Vec<Emit>> {
    let rows:Vec<Value> = sqlx::query_scalar("UPDATE dl_messages SET status=CASE WHEN status='sending' THEN 'unknown' ELSE 'expired' END, body=NULL,to_e164=NULL, outcome=jsonb_build_object('code',CASE WHEN status='sending' THEN 'result_timeout' ELSE 'expired' END,'at',now()),updated_at=now() WHERE workspace_id=$1 AND ((status IN ('held','queued') AND expires_at<=now()) OR (status='sending' AND claimed_at<=now()-interval '10 minutes')) RETURNING jsonb_build_object('message_id',id,'order_id',order_id,'kind',kind,'status',status)").bind(ws).fetch_all(&mut *conn).await?;
    let mut emits = Vec::new();
    for row in rows {
        let id = log_event(
            conn,
            ws,
            Some(s(&row, "order_id")),
            None,
            "system",
            "text.updated",
            row.clone(),
            false,
        )
        .await?;
        let mut data = row;
        data["workspace_id"] = json!(ws);
        emits.push(Emit {
            name: "delivery.text.updated",
            row_id: id.to_string(),
            drivers: None,
            data,
        });
    }
    Ok(emits)
}

pub async fn maintain(db: &PgPool) -> Result<u64, sqlx::Error> {
    let workspaces:Vec<String>=sqlx::query_scalar("SELECT DISTINCT workspace_id FROM dl_messages WHERE (status IN ('held','queued') AND expires_at<=now()) OR (status='sending' AND claimed_at<=now()-interval '10 minutes')").fetch_all(db).await?;
    let mut count = 0;
    for ws in workspaces {
        let mut tx = db.begin().await?;
        lock(&mut tx, &ws)
            .await
            .map_err(|_| sqlx::Error::Protocol("delivery maintenance lock failed".into()))?;
        let emits = sweep(&mut tx, &ws)
            .await
            .map_err(|_| sqlx::Error::Protocol("delivery maintenance sweep failed".into()))?;
        count += emits.len() as u64;
        tx.commit().await?;
        fire(db, &ws, emits);
    }
    Ok(count)
}
async fn inputs(
    conn: &mut PgConnection,
    ws: &str,
    order: &str,
    kind: &str,
    track: Option<&str>,
    footer: bool,
) -> DlResult<(Value, Value, String, String)> {
    let o: Value = sqlx::query_scalar("SELECT to_jsonb(o)||jsonb_build_object('rep_phone',rp.phone,'rep_name',rp.name,'store_name',st.name,'triggers',ot.triggers,'tz',w.tz,'brand_name',w.brand_name,'reply_phone',w.reply_phone,'eta',coalesce((SELECT min(sp.eta) FROM dl_stops sp WHERE sp.order_id=o.id AND sp.status IN ('pending','en_route','arrived')),o.window_start),'driver_name',(SELECT m.display_name FROM dl_stops sp JOIN dl_routes r ON r.id=sp.route_id JOIN dl_members m ON m.workspace_id=r.workspace_id AND m.user_id=ANY(r.driver_ids) WHERE sp.order_id=o.id ORDER BY sp.seq,m.user_id LIMIT 1),'item_count',(SELECT coalesce(sum(qty),0) FROM dl_items WHERE order_id=o.id),'pay_url',(SELECT url FROM dl_payment_links WHERE order_id=o.id AND status='open' ORDER BY created_at DESC LIMIT 1)) FROM dl_orders o JOIN dl_workspaces w ON w.id=o.workspace_id JOIN dl_order_types ot ON ot.id=o.type_id AND ot.workspace_id=o.workspace_id LEFT JOIN dl_reps rp ON rp.id=o.rep_id AND rp.workspace_id=o.workspace_id LEFT JOIN dl_stores st ON st.id=o.store_id AND st.workspace_id=o.workspace_id WHERE o.id=$1 AND o.workspace_id=$2").bind(order).bind(ws).fetch_optional(&mut *conn).await?.ok_or_else(DlError::not_found)?;
    let t: Value = sqlx::query_scalar("SELECT to_jsonb(t) FROM dl_templates t WHERE workspace_id=$1 AND kind=$2 ORDER BY version DESC LIMIT 1").bind(ws).bind(kind).fetch_optional(&mut *conn).await?.ok_or_else(|| err("missing_fields"))?;
    if t["enabled"] != true || o["anonymized_at"].is_string() || o["status"] == "cancelled" {
        return Err(err("changed"));
    }
    let to = s(
        &o,
        if kind == "rep_confirm" {
            "rep_phone"
        } else {
            "customer_phone"
        },
    )
    .to_string();
    if !is_e164(&to) {
        return Err(err("missing_fields"));
    }
    let tz = s(&o, "tz")
        .parse::<chrono_tz::Tz>()
        .map_err(|_| err("missing_fields"))?;
    let url = if !super::crew::template_vars(s(&t, "body"))
        .iter()
        .any(|v| v == "track_url")
    {
        None
    } else {
        match track {
            Some(v) => Some(v.to_string()),
            None => super::public_track::current_url(conn, order)
                .await
                .map_err(|_| err("missing_fields"))?,
        }
    };
    let vars = BTreeMap::from([
        ("customer_first_name", first(s(&o, "customer_name"))),
        ("brand_name", s(&o, "brand_name").into()),
        ("order_no", suffix(s(&o, "order_no"))),
        ("window_date", local(&o["window_start"], tz, "%a %b %-d")),
        (
            "window_time",
            if o["window_start"].is_string() && o["window_end"].is_string() {
                format!(
                    "{} to {}",
                    local_time(&o["window_start"], tz),
                    local_time(&o["window_end"], tz)
                )
            } else {
                String::new()
            },
        ),
        ("eta_time", local(&o["eta"], tz, "%-I:%M %p")),
        ("track_url", url.unwrap_or_default()),
        ("pay_url", s(&o, "pay_url").into()),
        ("reply_phone", s(&o, "reply_phone").into()),
        ("driver_first_name", first(s(&o, "driver_name"))),
        ("rep_first_name", {
            let name = first(s(&o, "rep_name"));
            if name.is_empty() {
                "Rep".into()
            } else {
                name
            }
        }),
        ("store_name", s(&o, "store_name").into()),
        (
            "item_count",
            o["item_count"].as_i64().unwrap_or(0).to_string(),
        ),
    ]);
    let body = render(s(&t, "body"), &vars, footer)?;
    Ok((o, t, to, body))
}
fn quiet(minute: u32, start: u32, end: u32) -> bool {
    if start == end {
        false
    } else if start < end {
        minute >= start && minute < end
    } else {
        minute >= start || minute < end
    }
}
pub(super) async fn blocked(
    conn: &mut PgConnection,
    ws: &str,
    to: &str,
    cap: bool,
) -> DlResult<Option<&'static str>> {
    let w: Value = sqlx::query_scalar("SELECT to_jsonb(w) FROM dl_workspaces w WHERE id=$1")
        .bind(ws)
        .fetch_one(&mut *conn)
        .await?;
    if std::env::var("DELIVERY_SMS_DISABLED").as_deref() == Ok("1") || w["sms_enabled"] != true {
        return Ok(Some("sms_disabled"));
    }
    let opt: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_optouts WHERE workspace_id=$1 AND phone_e164=$2 AND cleared_at IS NULL)").bind(ws).bind(to).fetch_one(&mut *conn).await?;
    if opt {
        return Ok(Some("opted_out"));
    }
    let tz = s(&w, "tz")
        .parse::<chrono_tz::Tz>()
        .map_err(|_| err("missing_fields"))?;
    let now = Utc::now().with_timezone(&tz);
    if quiet(
        now.hour() * 60 + now.minute(),
        w["quiet_start_min"].as_u64().unwrap_or(0) as u32,
        w["quiet_end_min"].as_u64().unwrap_or(0) as u32,
    ) {
        return Ok(Some("quiet_hours"));
    }
    if cap {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_messages WHERE workspace_id=$1 AND (approved_at AT TIME ZONE $2)::date=(now() AT TIME ZONE $2)::date").bind(ws).bind(s(&w,"tz")).fetch_one(&mut *conn).await?;
        if count >= w["max_texts_per_day"].as_i64().unwrap_or(60) {
            return Ok(Some("daily_cap"));
        }
    }
    Ok(None)
}
async fn allowed(conn: &mut PgConnection, c: &Ctx, m: &Value) -> DlResult<()> {
    // Re-read membership under the workspace lock rather than trusting the
    // context resolved before a concurrent demotion/removal completed.
    let role: Option<String> =
        sqlx::query_scalar("SELECT role FROM dl_members WHERE workspace_id=$1 AND user_id=$2")
            .bind(&c.workspace_id)
            .bind(&c.user_id)
            .fetch_optional(&mut *conn)
            .await?;
    if matches!(role.as_deref(), Some("owner" | "dispatcher")) {
        return Ok(());
    }
    if role.as_deref() != Some("driver") || m["outcome"]["trigger"] == "manual" {
        return Err(DlError::forbidden());
    }
    let ok:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_stops sp JOIN dl_routes r ON r.id=sp.route_id WHERE sp.order_id=$1 AND r.workspace_id=$2 AND $3=ANY(r.driver_ids) AND r.status IN ('published','started') AND $4 IN ('picked_up','on_the_way','delivered'))").bind(s(m,"order_id")).bind(&c.workspace_id).bind(&c.user_id).bind(s(m,"kind")).fetch_one(conn).await?;
    if ok {
        Ok(())
    } else {
        Err(DlError::forbidden())
    }
}

pub(super) async fn message(conn: &mut PgConnection, ws: &str, id: &str) -> DlResult<Value> {
    sqlx::query_scalar(
        "SELECT to_jsonb(m) FROM dl_messages m WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(ws)
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(DlError::not_found)
}
pub(super) async fn hold_view(conn: &mut PgConnection, m: &Value) -> DlResult<Value> {
    let o: Value = sqlx::query_scalar("SELECT jsonb_build_object('order_no',o.order_no,'rep_name',rp.name) FROM dl_orders o LEFT JOIN dl_reps rp ON rp.id=o.rep_id AND rp.workspace_id=o.workspace_id WHERE o.id=$1").bind(s(m,"order_id")).fetch_one(&mut *conn).await?;
    let mut v = json!({"id":m["id"],"order_id":m["order_id"],"order_no":o["order_no"],"kind":m["kind"],"to_role":m["to_role"],"to_last4":m["to_last4"],"recipient_label":if m["to_role"]=="rep" {let n=first(s(&o,"rep_name"));if n.is_empty(){"Rep".into()}else{n}} else {"Customer".into()},"body_hash":m["body_hash"],"expires_at":m["expires_at"],"status":m["status"]});
    if matches!(s(m, "status"), "held" | "queued") {
        v["body"] = m["body"].clone();
        v["recipient_e164"] = m["to_e164"].clone();
        let connected:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM dl_sender_phones p JOIN dl_members member ON member.workspace_id=p.workspace_id AND member.user_id=p.user_id AND member.role='owner' JOIN registered_phones rp ON rp.id::text=p.device_id AND rp.account_id=p.user_id JOIN runtime_devices rd ON rd.id=rp.runtime_id AND rd.user_id=p.user_id AND rd.revoked_at IS NULL AND rd.status<>'revoked' WHERE p.workspace_id=$1 AND p.active AND p.credential_hash IS NOT NULL AND p.credential_revoked_at IS NULL)").bind(s(m,"workspace_id")).fetch_one(&mut *conn).await?;
        if !connected {
            v["sender_phone_required"] = json!(true);
            v["sender_notice"] = json!("Connect your business phone");
        }
    }
    if m["outcome"]["preview"] == true {
        v["preview"] = json!(true);
        v["blocked"] = json!("preview_only");
    }
    if m["status"] == "held" && m["outcome"]["preview"] != true {
        let reason = if let Some(code) = m["outcome"]["blocked"].as_str() {
            Some(code.to_string())
        } else if validate(conn, m).await.is_err() {
            Some("changed".into())
        } else {
            blocked(conn, s(m, "workspace_id"), s(m, "to_e164"), true)
                .await?
                .map(str::to_string)
        };
        if let Some(reason) = reason {
            v["blocked"] = json!(reason);
        }
    }
    Ok(v)
}
pub(super) async fn validate(conn: &mut PgConnection, m: &Value) -> DlResult<()> {
    if m["outcome"]["preview"] == true {
        return Err(err("review_required"));
    }
    if let Some(code) = m["outcome"]["blocked"].as_str() {
        return Err(err(match code {
            "missing_fields" => "missing_fields",
            "template_invalid" => "template_invalid",
            _ => "changed",
        }));
    }
    let (o, t, to, body) = inputs(
        conn,
        s(m, "workspace_id"),
        s(m, "order_id"),
        s(m, "kind"),
        None,
        m["outcome"]["footer"] == true,
    )
    .await?;
    if m["outcome"]["trigger"] != "manual"
        && !o["triggers"].as_array().into_iter().flatten().any(|t| {
            t["enabled"] == true
                && t["on"] == m["outcome"]["trigger"]
                && t["text"] == m["kind"]
                && t["to"] == m["to_role"]
        })
    {
        return Err(err("changed"));
    }
    if (m["outcome"]["custom"] == true && o["revision"] != m["outcome"]["order_revision"])
        || t["version"] != m["template_version"]
        || hash(
            s(m, "order_id"),
            s(m, "kind"),
            &to,
            if m["outcome"]["custom"] == true {
                s(m, "body")
            } else {
                &body
            },
        ) != s(m, "body_hash")
        || (m["outcome"]["custom"] != true && body != s(m, "body"))
        || to != s(m, "to_e164")
    {
        return Err(err("changed"));
    }
    Ok(())
}
async fn make(conn: &mut PgConnection, req: &HoldRequest<'_>, kind: &str) -> DlResult<Value> {
    let owns: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dl_orders WHERE id=$1 AND workspace_id=$2)",
    )
    .bind(req.order_id)
    .bind(req.workspace_id)
    .fetch_one(&mut *conn)
    .await?;
    if !owns {
        return Err(DlError::not_found());
    }

    let mut existing: Option<Value> = sqlx::query_scalar("SELECT to_jsonb(m) FROM dl_messages m WHERE order_id=$1 AND kind=$2 AND status IN ('held','queued','sending','submitted','unknown') ORDER BY created_at DESC LIMIT 1").bind(req.order_id).bind(kind).fetch_optional(&mut *conn).await?;
    // A speculative action must not reserve a stale/unrenderable hold that
    // poisons the real transition. Retire it and return a fresh reviewed id;
    // never transfer approval to different text or a new order revision.
    if !req.dry_run {
        if let Some(m) = existing.as_ref() {
            if m["status"] == "held"
                && (m["outcome"]["preview"] == true || validate(conn, m).await.is_err())
            {
                sqlx::query("UPDATE dl_messages SET status='cancelled',body=NULL,to_e164=NULL,updated_at=now() WHERE id=$1 AND status='held'")
                    .bind(s(m,"id")).execute(&mut *conn).await?;
                existing = None;
            }
        }
    }
    if kind != "update" {
        if let Some(m) = existing.as_ref() {
            let mut v = hold_view(conn, m).await?;
            if !matches!(s(&m, "status"), "held" | "queued") {
                v["blocked"] = json!("already_sent");
            }
            return Ok(v);
        }
    }
    let count: i64=sqlx::query_scalar("SELECT count(*) FROM dl_messages WHERE order_id=$1 AND kind='update' AND status IN ('held','queued','sending','submitted','unknown')").bind(req.order_id).fetch_one(&mut *conn).await?;
    if kind == "update" && count >= 3 {
        let m = existing.as_ref().ok_or_else(DlError::internal)?;
        let mut v = hold_view(conn, m).await?;
        v["blocked"] = json!("already_sent");
        return Ok(v);
    }
    // Terminal rows deliberately forget recipient PII. Always include the optout
    // footer, including reissues: never infer recipient history from last4 or
    // mutable order/rep records. This conservatively guarantees the first text.
    let prior = false;
    let rendered = inputs(
        conn,
        req.workspace_id,
        req.order_id,
        kind,
        req.track_url,
        !prior,
    )
    .await;
    let (o, t, to, body, reason) = match rendered {
        Ok((o, t, to, body)) => (o, t, to, Some(body), None),
        Err(e) if matches!(e.code, "missing_fields" | "template_invalid" | "changed") => {
            let o: Value = sqlx::query_scalar(
                "SELECT to_jsonb(o) FROM dl_orders o WHERE id=$1 AND workspace_id=$2",
            )
            .bind(req.order_id)
            .bind(req.workspace_id)
            .fetch_one(&mut *conn)
            .await?;
            (o, json!({"version":0}), String::new(), None, Some(e.code))
        }
        Err(e) => return Err(e),
    };
    let id = new_id("dlm_");
    let m = json!({"id":id,"workspace_id":req.workspace_id,"order_id":req.order_id,"kind":kind,"to_role":if kind=="rep_confirm" {"rep"} else {"customer"},"to_e164":to,"to_last4":last4(&to),"template_version":t["version"],"body":body,"body_hash":hash(req.order_id,kind,&to,body.as_deref().unwrap_or("")),"status":"held","expires_at":(Utc::now()+chrono::Duration::minutes(30)).to_rfc3339(),"outcome":{"footer":!prior,"order_revision":o["revision"],"trigger":req.on,"preview":req.dry_run,"blocked":reason}});
    {
        sqlx::query("INSERT INTO dl_messages(id,workspace_id,order_id,kind,to_role,to_e164,to_last4,template_version,body,body_hash,expires_at,created_by,outcome) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)").bind(&id).bind(req.workspace_id).bind(req.order_id).bind(kind).bind(s(&m,"to_role")).bind(if to.is_empty(){None}else{Some(to)}).bind(s(&m,"to_last4")).bind(t["version"].as_i64().unwrap_or(0) as i32).bind(body).bind(s(&m,"body_hash")).bind(Utc::now()+chrono::Duration::minutes(30)).bind(req.actor).bind(&m["outcome"]).execute(&mut *conn).await?;
        log_event(
            conn,
            req.workspace_id,
            Some(req.order_id),
            None,
            req.actor,
            "text.held",
            json!({"message_id":id,"kind":kind}),
            false,
        )
        .await?;
    }
    hold_view(conn, &m).await
}
pub async fn create_hold(conn: &mut PgConnection, req: &HoldRequest<'_>) -> DlResult<Vec<Value>> {
    lock(conn, req.workspace_id).await?;
    let _ = sweep(conn, req.workspace_id).await?;
    let triggers: Value=sqlx::query_scalar("SELECT ot.triggers FROM dl_orders o JOIN dl_order_types ot ON ot.id=o.type_id AND ot.workspace_id=o.workspace_id WHERE o.id=$1 AND o.workspace_id=$2").bind(req.order_id).bind(req.workspace_id).fetch_one(&mut *conn).await?;
    let mut out = Vec::new();
    for t in triggers.as_array().into_iter().flatten() {
        if t["enabled"] == true
            && s(t, "on") == req.on
            && super::crew::TEMPLATE_KINDS.contains(&s(t, "text"))
            && s(t, "to")
                == if t["text"] == "rep_confirm" {
                    "rep"
                } else {
                    "customer"
                }
        {
            let enabled:Option<bool>=sqlx::query_scalar("SELECT enabled FROM dl_templates WHERE workspace_id=$1 AND kind=$2 ORDER BY version DESC LIMIT 1").bind(req.workspace_id).bind(s(t,"text")).fetch_optional(&mut *conn).await?;
            if enabled == Some(false) {
                continue;
            }
            out.push(make(conn, req, s(t, "text")).await?);
        }
    }
    Ok(out)
}
fn review(surface: Option<&str>) -> bool {
    matches!(
        surface,
        Some(
            "delivery_app"
                | "ios_sheet"
                | "android_sheet"
                | "desktop_inbox"
                | "web_inbox"
                | "gizzi"
        )
    )
}
pub async fn approve(
    db: &PgPool,
    ctx: &Ctx,
    surface: Option<&str>,
    approvals: &[Approval],
) -> DlResult<Vec<Value>> {
    if approvals.len() > 100 {
        return Err(DlError::bad("At most 100 approvals."));
    }
    let mut out = Vec::new();
    for a in approvals {
        let result=async {
            if !review(surface) {return Err(err("review_required"));}
            let mut tx=db.begin().await?; lock(&mut tx,&ctx.workspace_id).await?; let mut swept = sweep(&mut tx,&ctx.workspace_id).await?;
            let m=message(&mut tx,&ctx.workspace_id,&a.message_id).await?;
            if m["status"]!="held" {let code=if m["status"]=="expired" {"expired"}else{"already_decided"};tx.commit().await?;fire(db,&ctx.workspace_id,swept);return Err(err(code));}
            if a.body_hash!=s(&m,"body_hash") {return Err(err("changed"));}
            validate(&mut tx,&m).await?;
            if let Some(code)=blocked(&mut tx,&ctx.workspace_id,s(&m,"to_e164"),true).await? {return Err(err(code));}
            allowed(&mut tx,ctx,&m).await?;
            super::records::approved(&mut tx,&m).await?;
            sqlx::query("UPDATE dl_messages SET status='queued',approved_by=$2,approved_at=now(),surface=$3,updated_at=now() WHERE id=$1").bind(&a.message_id).bind(ctx.actor()).bind(surface).execute(&mut *tx).await?;
            let event=log_event(&mut tx,&ctx.workspace_id,Some(s(&m,"order_id")),None,&ctx.actor(),"text.approved",json!({"message_id":a.message_id}),false).await?;
            let users: Vec<String>=sqlx::query_scalar("SELECT user_id FROM dl_sender_phones WHERE workspace_id=$1 AND active").bind(&ctx.workspace_id).fetch_all(&mut *tx).await?;
            tx.commit().await?;
            swept.push(Emit{name:"delivery.text.updated",row_id:event.to_string(),drivers:None,data:json!({"workspace_id":ctx.workspace_id,"message_id":a.message_id,"order_id":m["order_id"],"kind":m["kind"],"status":"queued"})});
            fire(db,&ctx.workspace_id,swept);
            super::notify::spawn_crew_push(db.clone(),ctx.workspace_id.clone(),users,"A text you approved is ready to send. Open the Allternit app on your phone.".into(),format!("delivery:{}",a.message_id));
            Ok::<_,DlError>(())
        }.await;
        out.push(match result {
            Ok(()) => json!({"message_id":a.message_id,"status":"queued"}),
            Err(e) => json!({"message_id":a.message_id,"status":"error","code":e.code}),
        });
    }
    Ok(out)
}
pub async fn cancel_live_holds(conn: &mut PgConnection, order_id: &str) -> DlResult<u64> {
    Ok(sqlx::query("UPDATE dl_messages SET status='cancelled',body=NULL,to_e164=NULL,outcome=NULL,updated_at=now() WHERE order_id=$1 AND status IN ('held','queued')").bind(order_id).execute(conn).await?.rows_affected())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproveBody {
    surface: Option<String>,
    approvals: Vec<Approval>,
}
async fn approve_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(b): Json<ApproveBody>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    Ok(Json(
        json!({"results":approve(&state.db,&c,b.surface.as_deref(),&b.approvals).await?}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DenyBody {
    message_ids: Vec<String>,
}
async fn deny(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(b): Json<DenyBody>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    if b.message_ids.len() > 100 {
        return Err(DlError::bad("At most 100 messages."));
    }
    let mut results = Vec::new();
    for id in b.message_ids {
        let result=async {
            let mut tx=state.db.begin().await?;lock(&mut tx,&c.workspace_id).await?;
            let mut emits=sweep(&mut tx,&c.workspace_id).await?;
            let m=message(&mut tx,&c.workspace_id,&id).await?;
            allowed(&mut tx,&c,&m).await?;
            if m["status"]!="held" {tx.commit().await?;fire(&state.db,&c.workspace_id,emits);return Err(err("already_decided"));}
            sqlx::query("UPDATE dl_messages SET status='denied',body=NULL,to_e164=NULL,outcome=NULL,updated_at=now() WHERE id=$1").bind(&id).execute(&mut *tx).await?;
            let event=log_event(&mut tx,&c.workspace_id,Some(s(&m,"order_id")),None,&c.actor(),"text.denied",json!({"message_id":id,"status":"denied"}),false).await?;
            emits.push(Emit{name:"delivery.text.updated",row_id:event.to_string(),drivers:None,data:json!({"workspace_id":c.workspace_id,"message_id":id,"order_id":m["order_id"],"kind":m["kind"],"status":"denied"})});
            tx.commit().await?;fire(&state.db,&c.workspace_id,emits);Ok::<(),DlError>(())
        }.await;
        results.push(match result {
            Ok(()) => json!({"message_id":id,"status":"denied"}),
            Err(e) => json!({"message_id":id,"status":"error","code":e.code}),
        });
    }
    Ok(Json(json!({"results":results})))
}

#[derive(Deserialize)]
struct Filter {
    status: Option<String>,
}
async fn list(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Query(q): Query<Filter>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::MasterData)?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, &c.workspace_id).await?;
    let swept = sweep(&mut tx, &c.workspace_id).await?;
    let rows:Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(m) FROM dl_messages m WHERE workspace_id=$1 AND ($2::text IS NULL OR status=$2) ORDER BY created_at DESC LIMIT 200").bind(&c.workspace_id).bind(q.status).fetch_all(&mut *tx).await?;
    let mut values = vec![];
    for m in rows {
        values.push(hold_view(&mut tx, &m).await?);
    }
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    Ok(Json(json!({"messages":values})))
}
async fn detail(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::MasterData)?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, &c.workspace_id).await?;
    let swept = sweep(&mut tx, &c.workspace_id).await?;
    let m = message(&mut tx, &c.workspace_id, &id).await?;
    let v = hold_view(&mut tx, &m).await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    Ok(Json(v))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    order_id: String,
}
async fn preview(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(kind): Path<String>,
    Json(b): Json<Preview>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::MasterData)?;
    let mut tx = state.db.begin().await?;
    let (_, _, to, body) = inputs(&mut tx, &c.workspace_id, &b.order_id, &kind, None, true).await?;
    Ok(Json(
        json!({"body_hash":hash(&b.order_id,&kind,&to,&body),"length":body.chars().count(),"body":body}),
    ))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manual {
    kind: String,
    body: Option<String>,
    surface: Option<String>,
    #[serde(default)]
    approve: Vec<Approval>,
}
async fn manual(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Manual>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OrdersWrite)?;
    if !super::crew::TEMPLATE_KINDS.contains(&b.kind.as_str()) {
        return Err(DlError::bad("Unknown text kind."));
    }
    let mut tx = state.db.begin().await?;
    lock(&mut tx, &c.workspace_id).await?;
    let swept = sweep(&mut tx, &c.workspace_id).await?;
    let req = HoldRequest {
        workspace_id: &c.workspace_id,
        order_id: &id,
        on: "manual",
        actor: &c.actor(),
        track_url: None,
        dry_run: false,
    };
    let mut v = make(&mut tx, &req, &b.kind).await?;
    if let Some(body) = b.body.as_deref() {
        v = edit_hold(&mut tx, &c, s(&v, "id"), s(&v, "body_hash"), body).await?;
    }
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    fire_holds(&state.db, &c.workspace_id, std::slice::from_ref(&v));
    Ok(Json(
        json!({"pending_texts":[v],"approved":approve(&state.db,&c,b.surface.as_deref(),&b.approve).await?}),
    ))
}

/// Shared today/native hold serializer. Reads also expire unclaimed jobs and
/// convert ten-minute ambiguous claims to unknown without adding a scheduler.
pub async fn pending(db: &PgPool, c: &Ctx) -> DlResult<Value> {
    let mut tx = db.begin().await?;
    lock(&mut tx, &c.workspace_id).await?;
    let swept = sweep(&mut tx, &c.workspace_id).await?;
    let driver = if c.is_staff() {
        None
    } else {
        Some(c.user_id.as_str())
    };
    let rows:Vec<Value>=sqlx::query_scalar(&format!("SELECT to_jsonb(m) FROM dl_messages m JOIN dl_orders o ON o.id=m.order_id WHERE m.workspace_id=$1 AND m.status='held' AND ($2::text IS NULL OR {}) ORDER BY m.created_at LIMIT 200",super::orders::driver_clause(2))).bind(&c.workspace_id).bind(driver).fetch_all(&mut *tx).await?;
    let mut out = Vec::new();
    for m in rows {
        out.push(hold_view(&mut tx, &m).await?);
    }
    tx.commit().await?;
    fire(db, &c.workspace_id, swept);
    Ok(json!(out))
}
/// Call only after the transaction containing create_hold committed. Stable
/// source ids suppress duplicate fanout when a live hold is returned again.
pub fn fire_holds(db: &PgPool, ws: &str, holds: &[Value]) {
    fire(db,ws,holds.iter().filter(|h|h["status"]=="held").map(|h|Emit{name:"delivery.text.held",row_id:s(h,"id").into(),drivers:None,data:json!({"workspace_id":ws,"message_id":h["id"],"order_id":h["order_id"],"kind":h["kind"],"expires_at":h["expires_at"]})}).collect());
    // create_hold's fixed S3 signature cannot return maintenance events. Replay
    // its recent durable sweep events only after commit; backbone source_ids
    // make this idempotent with read and hourly fanout.
    let db = db.clone();
    let ws = ws.to_owned();
    tokio::spawn(async move {
        let rows:Vec<(i64,Value)>=match sqlx::query_as("SELECT id,payload FROM dl_events WHERE workspace_id=$1 AND kind='text.updated' AND at>=now()-interval '1 hour' ORDER BY id").bind(&ws).fetch_all(&db).await {Ok(rows)=>rows,Err(_)=>return};
        fire(
            &db,
            &ws,
            rows.into_iter()
                .map(|(id, mut data)| {
                    data["workspace_id"] = json!(ws);
                    Emit {
                        name: "delivery.text.updated",
                        row_id: id.to_string(),
                        drivers: None,
                        data,
                    }
                })
                .collect(),
        );
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditBody {
    body: String,
    body_hash: String,
}
async fn edit_hold(
    conn: &mut PgConnection,
    c: &Ctx,
    id: &str,
    shown_hash: &str,
    body: &str,
) -> DlResult<Value> {
    let m = message(conn, &c.workspace_id, id).await?;
    if m["status"] != "held" {
        return Err(err("already_decided"));
    }
    if m["kind"] != "update" {
        return Err(DlError::bad("Only update holds have custom wording."));
    }
    if shown_hash != s(&m, "body_hash") {
        return Err(err("changed"));
    }
    validate(conn, &m).await?;
    if body.contains("{{") || body.contains("}}") {
        return Err(err("template_invalid"));
    }
    let body = render(body, &BTreeMap::new(), true)?;
    let digest = hash(s(&m, "order_id"), s(&m, "kind"), s(&m, "to_e164"), &body);
    sqlx::query("UPDATE dl_messages SET body=$2,body_hash=$3,outcome=outcome||jsonb_build_object('custom',true),updated_at=now() WHERE id=$1").bind(id).bind(body).bind(digest).execute(&mut *conn).await?;
    let updated = message(conn, &c.workspace_id, id).await?;
    hold_view(conn, &updated).await
}
async fn edit_route(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<EditBody>,
) -> DlResult<Json<Value>> {
    let c = ctx(&state, &headers).await?;
    c.need(Cap::OrdersWrite)?;
    let mut tx = state.db.begin().await?;
    lock(&mut tx, &c.workspace_id).await?;
    let swept = sweep(&mut tx, &c.workspace_id).await?;
    let v = edit_hold(&mut tx, &c, &id, &b.body_hash, &b.body).await?;
    tx.commit().await?;
    fire(&state.db, &c.workspace_id, swept);
    Ok(Json(v))
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    #[test]
    fn hash_binds_recipient_order_kind_and_exact_body() {
        let base = hash("o", "booked", "+16125550100", "hello");
        for args in [
            ("x", "booked", "+16125550100", "hello"),
            ("o", "update", "+16125550100", "hello"),
            ("o", "booked", "+16125550101", "hello"),
            ("o", "booked", "+16125550100", "hello "),
        ] {
            assert_ne!(base, hash(args.0, args.1, args.2, args.3));
        }
    }
    #[test]
    fn approvals_require_full_review() {
        assert!(!review(None));
        assert!(!review(Some("notification")));
        assert!(review(Some("android_sheet")));
    }
    #[test]
    fn rendering_rejects_unknown_missing_and_overflow() {
        let v = BTreeMap::from([("brand_name", "Crew".into()), ("pay_url", String::new())]);
        assert!(render("{{customer_first_name}}", &v, false).is_err());
        assert!(render("{{bad}}", &v, false).is_err());
        assert!(render(&"a".repeat(480), &v, true).is_err());
        assert_eq!(
            render("{{brand_name}} {{pay_url}}", &v, true).unwrap(),
            format!("Crew\n{FOOTER}")
        );
    }
    #[test]
    fn local_dates_and_partial_hours_use_workspace_timezone() {
        let tz = "America/Chicago".parse().unwrap();
        assert_eq!(
            local(&json!("2026-12-16T01:30:00Z"), tz, "%a %b %-d"),
            "Tue Dec 15"
        );
        assert_eq!(local_time(&json!("2026-12-16T16:30:00Z"), tz), "10:30 AM");
        assert!(!template_syntax_valid("hello {{unfinished"));
        assert!(!template_syntax_valid("{{address}}"));
    }
    #[test]
    fn quiet_hours_wrap_and_equal_disables() {
        assert!(quiet(60, 1200, 480));
        assert!(!quiet(480, 1200, 480));
        assert!(quiet(1200, 1200, 480));
        assert!(!quiet(60, 0, 0));
    }
}

#[cfg(test)]
pub(super) mod integration_tests {
    use super::*;
    use crate::routes::test_support::{test_state, MockGateway};
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    pub(in crate::routes::delivery) const PHONE: &str = "00000000-0000-0000-0000-000000000001";
    pub(in crate::routes::delivery) async fn fixture() -> Arc<ApiState> {
        let state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        let mut migration = state.db.acquire().await.unwrap();
        sqlx::query("SELECT set_config('search_path',current_schema() || ',public',false)")
            .execute(&mut *migration).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/184_delivery.sql"))
            .execute(&mut *migration).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/190_delivery_crew_records.sql")).execute(&mut *migration).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/185_delivery_equipment.sql"))
            .execute(&mut *migration).await.unwrap();
        sqlx::query("SELECT set_config('search_path',current_schema(),false)")
            .execute(&mut *migration).await.unwrap();
        drop(migration);
        // Registry schema comes from existing migration 093 + its runtime binding
        // migration. No production handler creates or alters any table.
        sqlx::raw_sql("CREATE TABLE registered_phones(id uuid PRIMARY KEY,account_id text NOT NULL,serial text,runtime_id text,name text,model text); INSERT INTO runtime_devices(id,user_id,name,status,credential_expires_at) VALUES('runtime','owner','Linked runtime','online',now()+interval '1 day'); INSERT INTO registered_phones(id,account_id,serial,runtime_id) VALUES('00000000-0000-0000-0000-000000000001','owner','android-serial','runtime'); INSERT INTO dl_workspaces(id,name,brand_name,created_by,sms_enabled,quiet_start_min,quiet_end_min,max_texts_per_day) VALUES('w','Crew','Crew','owner',true,0,0,1),('other','Other','Other','outsider',true,0,0,60); INSERT INTO dl_members(workspace_id,user_id,role) VALUES('w','owner','owner'),('w','driver','driver'),('w','dispatcher','dispatcher'); INSERT INTO dl_order_types(id,workspace_id,key,label,flow,triggers) VALUES('type','w','delivery','Delivery','{}','[{\"on\":\"received\",\"text\":\"received\",\"to\":\"customer\",\"enabled\":true},{\"on\":\"picked_up\",\"text\":\"picked_up\",\"to\":\"customer\",\"enabled\":false}]'),('other-type','other','delivery','Delivery','{}','[]'); INSERT INTO dl_orders(id,workspace_id,type_id,order_no,status,customer_name,customer_phone,created_by) VALUES('order','w','type','A4412','received','Sam Lee','+16125550100','owner'),('order2','w','type','A4413','received','Pat Lee','+16125550101','owner'),('other-order','other','other-type','A4414','received','Private','+16125550999','outsider'); INSERT INTO dl_templates(id,workspace_id,kind,version,body,approved_by) VALUES('t1','w','received',1,'Hello {{customer_first_name}}, order {{order_no}} from {{brand_name}}.','owner'),('t2','w','update',1,'{{brand_name}}: updated order {{order_no}}.','owner'),('t3','w','picked_up',1,'{{brand_name}}: loaded order {{order_no}}.','owner');").execute(&state.db).await.unwrap();
        state
    }
    pub(in crate::routes::delivery) fn app(state: Arc<ApiState>) -> Router {
        routes()
            .merge(super::super::outbox::routes())
            .with_state(state)
    }
    pub(in crate::routes::delivery) async fn request(
        app: Router,
        method: &str,
        path: &str,
        user: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-test-session-user", user)
            .header("x-delivery-workspace", "w");
        if let Some(token) = token {
            req = req
                .header("x-delivery-sender-token", token)
                .header("x-delivery-device-id", PHONE);
        }
        let response = app
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes)
                    .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
            },
        )
    }
    pub(in crate::routes::delivery) async fn held(app: Router, order: &str, kind: &str) -> Value {
        let (status, b) = request(
            app,
            "POST",
            &format!("/api/v2/delivery/orders/{order}/texts"),
            "owner",
            None,
            json!({"kind":kind}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{b}");
        b["pending_texts"][0].clone()
    }
    pub(in crate::routes::delivery) async fn approval(app: Router, h: &Value, surface: &str) -> Value {
        request(app,"POST","/api/v2/delivery/messages/approve","owner",None,json!({"surface":surface,"approvals":[{"message_id":h["id"],"body_hash":h["body_hash"]}]})).await.1["results"][0].clone()
    }
    #[tokio::test]
    async fn hash_review_expiry_optout_and_template_changes_gate_approval() {
        let state = fixture().await;
        let app = app(state.clone());
        let h = held(app.clone(), "order", "received").await;
        assert_eq!(h["recipient_label"], "Customer");
        assert_eq!(h["recipient_e164"], "+16125550100");
        assert_eq!(h["sender_notice"], "Connect your business phone");
        assert_eq!(h["order_no"], "A4412");
        assert!(s(&h, "body").ends_with(FOOTER));
        assert_eq!(
            approval(app.clone(), &h, "notification").await["code"],
            "review_required"
        );
        let mut changed = h.clone();
        changed["body_hash"] = json!("bad");
        assert_eq!(
            approval(app.clone(), &changed, "delivery_app").await["code"],
            "changed"
        );
        sqlx::query("INSERT INTO dl_optouts(workspace_id,phone_e164,source) VALUES('w','+16125550100','manual')").execute(&state.db).await.unwrap();
        assert_eq!(
            approval(app.clone(), &h, "delivery_app").await["code"],
            "opted_out"
        );
        sqlx::query("UPDATE dl_optouts SET cleared_at=now()")
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO dl_templates(id,workspace_id,kind,version,body,approved_by) VALUES('t4','w','received',2,'Different wording','owner')").execute(&state.db).await.unwrap();
        assert_eq!(
            approval(app.clone(), &h, "delivery_app").await["code"],
            "changed"
        );
        sqlx::query("UPDATE dl_messages SET expires_at=now()-interval '1 second'")
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(approval(app, &h, "delivery_app").await["code"], "expired");
        let row: (String, Option<String>, Option<String>) =
            sqlx::query_as("SELECT status,body,to_e164 FROM dl_messages WHERE id=$1")
                .bind(s(&h, "id"))
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(row, ("expired".into(), None, None));
        let (_, terminal) = request(
            super::integration_tests::app(state.clone()),
            "GET",
            &format!("/api/v2/delivery/messages/{}", s(&h, "id")),
            "owner",
            None,
            Value::Null,
        )
        .await;
        assert!(terminal.get("recipient_e164").is_none());
        assert!(terminal.get("body").is_none());
    }
    #[tokio::test]
    async fn cap_and_tenant_boundaries_and_duplicate_approvals() {
        let state = fixture().await;
        let app = app(state.clone());
        let a = held(app.clone(), "order", "received").await;
        let b = held(app.clone(), "order2", "received").await;
        assert_eq!(
            approval(app.clone(), &a, "delivery_app").await["status"],
            "queued"
        );
        assert_eq!(
            approval(app.clone(), &a, "delivery_app").await["code"],
            "already_decided"
        );
        assert_eq!(
            approval(app.clone(), &b, "delivery_app").await["code"],
            "daily_cap"
        );
        let (status, _) = request(
            app,
            "POST",
            "/api/v2/delivery/orders/other-order/texts",
            "owner",
            None,
            json!({"kind":"received"}),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let queued: i64 =
            sqlx::query_scalar("SELECT count(*) FROM dl_messages WHERE status='queued'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(queued, 1);
    }
    #[tokio::test]
    async fn dry_run_creates_holds_and_disabled_triggers_do_not() {
        let state = fixture().await;
        let mut tx = state.db.begin().await.unwrap();
        let req = HoldRequest {
            workspace_id: "w",
            order_id: "order",
            on: "received",
            actor: "user:owner",
            track_url: None,
            dry_run: true,
        };
        let h = create_hold(&mut tx, &req).await.unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0]["preview"], true);
        assert_eq!(h[0]["blocked"], "preview_only");
        assert!(create_hold(
            &mut tx,
            &HoldRequest {
                on: "picked_up",
                ..req
            }
        )
        .await
        .unwrap()
        .is_empty());
        tx.commit().await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM dl_messages WHERE status='held'")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 1);
        let mut tx = state.db.begin().await.unwrap();
        sqlx::query("UPDATE dl_orders SET revision=revision+1 WHERE id='order'")
            .execute(&mut *tx)
            .await
            .unwrap();
        let live = create_hold(
            &mut tx,
            &HoldRequest {
                workspace_id: "w",
                order_id: "order",
                on: "received",
                actor: "user:owner",
                track_url: None,
                dry_run: false,
            },
        )
        .await
        .unwrap();
        assert_ne!(live[0]["id"], h[0]["id"]);
        assert_ne!(live[0]["preview"], true);
        let fresh = message(&mut tx, "w", s(&live[0], "id")).await.unwrap();
        validate(&mut tx, &fresh).await.unwrap();
        // A normal status/notes revision cannot invalidate identical approved
        // template content, while an actual recipient change must do so.
        sqlx::query("UPDATE dl_orders SET revision=revision+1,notes='Crew note' WHERE id='order'")
            .execute(&mut *tx)
            .await
            .unwrap();
        validate(&mut tx, &fresh).await.unwrap();
        sqlx::query("UPDATE dl_orders SET customer_phone='+16125550111',revision=revision+1 WHERE id='order'").execute(&mut *tx).await.unwrap();
        assert_eq!(validate(&mut tx, &fresh).await.unwrap_err().code, "changed");
        let old = message(&mut tx, "w", s(&h[0], "id")).await.unwrap();
        assert_eq!(old["status"], "cancelled");
        assert!(old["body"].is_null());
        assert!(old["to_e164"].is_null());
        tx.commit().await.unwrap();
    }
    #[tokio::test]
    async fn custom_update_changes_hash_and_deny_scrubs() {
        let state = fixture().await;
        let app = app(state.clone());
        let h = held(app.clone(), "order", "update").await;
        let (status, edited) = request(
            app.clone(),
            "PATCH",
            &format!("/api/v2/delivery/messages/{}", s(&h, "id")),
            "owner",
            None,
            json!({"body":"Crew: call us about your window.","body_hash":h["body_hash"]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(h["body_hash"], edited["body_hash"]);
        assert_eq!(
            approval(app.clone(), &h, "delivery_app").await["code"],
            "changed"
        );
        let (status, _) = request(
            app,
            "POST",
            "/api/v2/delivery/messages/deny",
            "owner",
            None,
            json!({"message_ids":[h["id"]]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let v: (String, Option<String>, Option<String>) =
            sqlx::query_as("SELECT status,body,to_e164 FROM dl_messages WHERE id=$1")
                .bind(s(&h, "id"))
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(v, ("denied".into(), None, None));
    }
}

#[cfg(test)]
mod concurrent_tests {
    use super::integration_tests::{app, fixture, held};
    use super::*;
    #[tokio::test]
    async fn workspace_lock_serializes_parallel_daily_cap_approvals() {
        let state = fixture().await;
        let app = app(state.clone());
        let a = held(app.clone(), "order", "received").await;
        let b = held(app, "order2", "received").await;
        // Multiple actual DB connections: this test cannot pass just because
        // test_support's ordinary one-connection fixture serializes requests.
        let schema: String = sqlx::query_scalar("SELECT current_schema()")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .after_connect(move |conn, _| {
                let schema = schema.clone();
                Box::pin(async move {
                    sqlx::query(&format!("SET search_path TO {schema},public"))
                        .execute(conn)
                        .await?;
                    Ok(())
                })
            })
            .connect_with(state.db.connect_options().as_ref().clone())
            .await
            .unwrap();
        let c = Ctx {
            user_id: "owner".into(),
            workspace_id: "w".into(),
            role: super::super::Role::Owner,
            tz: "America/Chicago".into(),
        };
        let aa = [Approval {
            message_id: s(&a, "id").into(),
            body_hash: s(&a, "body_hash").into(),
        }];
        let bb = [Approval {
            message_id: s(&b, "id").into(),
            body_hash: s(&b, "body_hash").into(),
        }];
        let (a, b) = tokio::join!(
            approve(&pool, &c, Some("delivery_app"), &aa),
            approve(&pool, &c, Some("delivery_app"), &bb)
        );
        let rows = [a.unwrap().remove(0), b.unwrap().remove(0)];
        assert_eq!(rows.iter().filter(|v| v["status"] == "queued").count(), 1);
        assert_eq!(rows.iter().filter(|v| v["code"] == "daily_cap").count(), 1);
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM dl_messages WHERE status='queued'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 1);
        pool.close().await;
    }
}

#[cfg(test)]
mod role_tests {
    use super::integration_tests::{app, fixture, held, request};
    use super::*;
    #[tokio::test]
    async fn driver_approval_requires_own_route_and_stop_action_and_current_membership() {
        let state = fixture().await;
        sqlx::query("UPDATE dl_order_types SET triggers='[{\"on\":\"picked_up\",\"text\":\"picked_up\",\"to\":\"customer\",\"enabled\":true}]' WHERE id='type'").execute(&state.db).await.unwrap();
        let mut tx = state.db.begin().await.unwrap();
        let h = create_hold(
            &mut tx,
            &HoldRequest {
                workspace_id: "w",
                order_id: "order",
                on: "picked_up",
                actor: "user:driver",
                track_url: None,
                dry_run: false,
            },
        )
        .await
        .unwrap()
        .remove(0);
        tx.commit().await.unwrap();
        let app = app(state.clone());
        let args = json!({"surface":"android_sheet","approvals":[{"message_id":h["id"],"body_hash":h["body_hash"]}]});
        assert_eq!(
            request(
                app.clone(),
                "POST",
                "/api/v2/delivery/messages/approve",
                "driver",
                None,
                args.clone()
            )
            .await
            .1["results"][0]["code"],
            "forbidden"
        );
        sqlx::raw_sql("INSERT INTO dl_trucks(id,workspace_id,name) VALUES('truck','w','Truck'); INSERT INTO dl_routes(id,workspace_id,date,truck_id,driver_ids,status,created_by) VALUES('route','w',current_date,'truck',ARRAY['driver'],'started','owner'); INSERT INTO dl_stops(id,route_id,order_id,kind,status) VALUES('stop','route','order','pickup','done');").execute(&state.db).await.unwrap();
        let manual = held(app.clone(), "order2", "picked_up").await;
        assert_eq!(request(app.clone(),"POST","/api/v2/delivery/messages/approve","driver",None,json!({"surface":"android_sheet","approvals":[{"message_id":manual["id"],"body_hash":manual["body_hash"]}]})).await.1["results"][0]["code"],"forbidden");
        assert_eq!(
            request(
                app,
                "POST",
                "/api/v2/delivery/messages/approve",
                "driver",
                None,
                args
            )
            .await
            .1["results"][0]["status"],
            "queued"
        );
        // The public approval function must not trust a formerly-valid context.
        sqlx::query("UPDATE dl_workspaces SET max_texts_per_day=60 WHERE id='w'")
            .execute(&state.db)
            .await
            .unwrap();
        let stale = Ctx {
            user_id: "owner".into(),
            workspace_id: "w".into(),
            role: super::super::Role::Owner,
            tz: "America/Chicago".into(),
        };
        sqlx::query("DELETE FROM dl_members WHERE workspace_id='w' AND user_id='owner'")
            .execute(&state.db)
            .await
            .unwrap();
        let result = approve(
            &state.db,
            &stale,
            Some("delivery_app"),
            &[Approval {
                message_id: s(&manual, "id").into(),
                body_hash: s(&manual, "body_hash").into(),
            }],
        )
        .await
        .unwrap();
        assert_eq!(result[0]["code"], "forbidden");
    }
}
