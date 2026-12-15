//! Guest signing is scoped to a single approved quote and a reviewed document.
//! It cannot impersonate a signed-in Office account.
use super::*;
fn document(s: &Scope) -> Option<Value> {
    let a = &s.config["agreement"];
    if !matches!(s.role.as_str(), "customer" | "owner" | "dispatcher")
        || s.order_id.is_empty()
        || a["approved"] != true
        || s.estimate["approved_cents"].as_i64()? <= 0
    {
        return None;
    }
    let text = string(a, "text");
    let version = string(a, "version");
    if text.trim().is_empty() || text.len() > 32768 || version.is_empty() {
        return None;
    }
    Some(json!({"version":version,"text":text,"hash":digest(&a.to_string())}))
}
pub(super) async fn view(state: &ApiState, s: &Scope) -> Result<Value> {
    let Some(mut doc) = document(s) else {
        return Ok(Value::Null);
    };
    let signed:Option<Value>=sqlx::query_scalar("SELECT jsonb_build_object('signed_at',signed_at,'method',method,'version',document->>'version','text',document->>'text') FROM svc_signatures WHERE request_id=$1 AND estimate=$2 AND (revision=$3 OR EXISTS(SELECT 1 FROM svc_requests s JOIN dl_orders o ON o.id=s.order_id WHERE s.id=$1 AND o.status<>'draft')) ORDER BY revision DESC LIMIT 1").bind(&s.request_id).bind(&s.estimate).bind(s.revision).fetch_optional(&state.db).await?;
    if let Some(v) = signed {
        if v["version"] == doc["version"] && v["text"] == doc["text"] {
            doc["signed_at"] = v["signed_at"].clone()
        }
    }
    Ok(doc)
}
pub(super) async fn sign(conn: &mut PgConnection, s: &Scope, v: &Value) -> Result<Value> {
    if s.role != "customer" {
        return Err(denied());
    }
    let doc = document(s).ok_or_else(denied)?;
    let name = string(v, "signer").trim();
    if v["consent"] != true
        || v["hash"] != doc["hash"]
        || v["revision"] != s.revision
        || name.is_empty()
        || name.len() > 160
    {
        return Err(bad());
    }
    let method = string(v, "method");
    let png = match method {
        "typed" => None,
        "drawn" => Some(
            crate::routes::sign_requests::decode_signature_png(string(v, "png"))
                .map_err(|_| bad())?,
        ),
        _ => return Err(bad()),
    };
    let result:Value=sqlx::query_scalar("INSERT INTO svc_signatures(request_id,revision,document,estimate,signer,method,signature_png) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING RETURNING jsonb_build_object('signed_at',signed_at)").bind(&s.request_id).bind(s.revision).bind(&s.config["agreement"]).bind(&s.estimate).bind(name).bind(method).bind(png).fetch_optional(conn).await?.ok_or_else(stale)?;
    Ok(result)
}
