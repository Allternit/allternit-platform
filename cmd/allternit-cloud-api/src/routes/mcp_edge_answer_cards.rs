//! MCP edge: Allternit answer cards inside other MCP hosts (OpenUI channels, step 14).
//!
//! (`mcp_edge_cards.rs` is the SEP-2127 Server Card, a different thing.)
//!
//! An answer card (`answer_contract` envelope: title, fields, table, answer line,
//! actions, optional app region) opens in Claude and ChatGPT as one MCP App
//! resource, `ui://allternit/answer-card`, served by `resources/read` with the
//! same empty CSP as the exported apps (`mcp_edge_apps`): the page is
//! self-contained and its only way out is the host's postMessage bridge.
//!
//! Tools (agents server, OAuth callers only, like the exported apps):
//!
//! * `list_answer_cards`: the caller's ready cards (id, title, answer line).
//! * `show_answer_card(cardId)`: the card's envelope in `structuredContent`,
//!   `_meta.ui.resourceUri` = the resource above. Read only.
//! * `run_card_action(cardId, actionId, contentHash)`: hidden from the model
//!   (`_meta.ui.visibility = ["app"]`); the page calls it after the person
//!   presses Allow (a `mutation`) or `later` / `dismiss` (an `inbox` action).
//!   `reply` actions never reach the server: the page sends `ui/message`.
//!
//! **How a write is authorized.** The caller is the OAuth token's user. The card
//! is read from that user's own runtime inbox (relayed with a data-plane token
//! minted for that user), so a card id that is not theirs is simply not found.
//! A `mutation` also needs the `contentHash` the person saw: the server takes the
//! card's current hash from the runtime, refuses (`card_changed`) when it differs
//! from the page's hash or from the hash staged on the action, and only then calls
//! the inbox approve path with that hash (which checks it a second time).

use std::sync::Arc;

use serde_json::{json, Value};

use super::mcp_edge_apps::MCP_APP_MIME;
use crate::answer_contract::{AnswerAction, AnswerActionKind, AnswerActionRole, EnvelopeExtras};
use crate::ApiState;

pub const CARD_URI: &str = "ui://allternit/answer-card";
pub const SHOW_TOOL: &str = "show_answer_card";
pub const LIST_TOOL: &str = "list_answer_cards";
pub const RUN_TOOL: &str = "run_card_action";
/// The tool-result code `mcp_edge::serve` turns into an HTTP 403 step-up (`scope="connectors:use"`).
pub const INSUFFICIENT_SCOPE: &str = "insufficient_scope";
pub const CARD_TOOLS: [&str; 3] = [SHOW_TOOL, LIST_TOOL, RUN_TOOL];
/// Ready cards listed at once.
const MAX_LISTED: usize = 25;
const DEFAULT_WEB_URL: &str = "https://ai.allternit.com";

/// What the edge asks of the owner's inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardOp {
    Approve { content_hash: String },
    Snooze,
    Dismiss,
}

/// Where the edge reads the caller's cards and runs card actions. Every call is
/// scoped to `user_id`: another user's card is never returned or acted on.
#[async_trait::async_trait]
pub trait AnswerCardStore: Send + Sync {
    /// The caller's open ready items (each with `id`, `title`, `card`, `contentHash`).
    async fn items(&self, user_id: &str) -> Result<Vec<Value>, String>;
    /// Runs `op` on one of the caller's items; `(status, body)` is the runtime's answer.
    async fn act(&self, user_id: &str, item_id: &str, op: CardOp) -> Result<(u16, Value), String>;
}

// ─── listings ────────────────────────────────────────────────────────────────

fn resource_entry() -> Value {
    json!({ "uri": CARD_URI, "name": "Allternit answer card", "mimeType": MCP_APP_MIME })
}

fn card_tools() -> Vec<Value> {
    let id = json!({ "type": "string", "description": "The card id from list_answer_cards" });
    vec![
        json!({
            "name": LIST_TOOL,
            "title": "List Allternit cards",
            "description": "List the answer cards waiting for you in Allternit.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": SHOW_TOOL,
            "title": "Show an Allternit card",
            "description": "Show one Allternit answer card (its fields, table, chart and buttons).",
            "inputSchema": { "type": "object", "properties": { "cardId": id }, "required": ["cardId"] },
            "annotations": { "readOnlyHint": true },
            "_meta": { "ui": { "resourceUri": CARD_URI } },
        }),
        json!({
            "name": RUN_TOOL,
            "title": "Run a card action",
            "description": "Runs a button on an Allternit card after the person pressed Allow. Called by the card, not the model.",
            "inputSchema": {
                "type": "object",
                "properties": { "cardId": id, "actionId": { "type": "string" }, "contentHash": { "type": "string", "description": "The hash the card showed; a changed card is refused" } },
                "required": ["cardId", "actionId"],
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true },
            "_meta": { "ui": { "resourceUri": CARD_URI, "visibility": ["app"] } },
        }),
    ]
}

/// Adds the card resource and tools to a relayed `tools/list` or `resources/list`
/// reply. Anything else passes unchanged. The edge's own names can't be shadowed.
pub fn with_card_entries(rpc_method: &str, reply: Vec<u8>) -> Vec<u8> {
    let (key, is_tools) = match rpc_method {
        "tools/list" => ("tools", true),
        "resources/list" => ("resources", false),
        _ => return reply,
    };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&reply) else {
        return reply;
    };
    if doc.get("error").is_some() && !is_tools {
        doc = json!({ "jsonrpc": "2.0", "id": doc["id"].clone(), "result": { "resources": [] } });
    }
    let Some(list) = doc
        .get_mut("result")
        .and_then(|r| r.get_mut(key))
        .and_then(Value::as_array_mut)
    else {
        return reply;
    };
    list.retain(|t| {
        if is_tools {
            !t["name"].as_str().is_some_and(|n| CARD_TOOLS.contains(&n))
        } else {
            t["uri"] != CARD_URI
        }
    });
    if is_tools {
        list.extend(card_tools());
    } else {
        list.push(resource_entry());
    }
    serde_json::to_vec(&doc).unwrap_or(reply)
}

// ─── resources/read ──────────────────────────────────────────────────────────

/// `Some(reply)` for a read of the card resource; `None` for anything else.
pub fn intercept_resources(rpc_method: &str, id: &Value, params: &Value) -> Option<Value> {
    if rpc_method != "resources/read" || params["uri"].as_str() != Some(CARD_URI) {
        return None;
    }
    Some(mcp_protocol::rpc_ok(
        id,
        json!({ "contents": [{
            "uri": CARD_URI,
            "mimeType": MCP_APP_MIME,
            "text": CARD_HTML,
            "_meta": { "ui": {
                "csp": { "connectDomains": [], "resourceDomains": [], "frameDomains": [] },
                "prefersBorder": true,
            } },
        }] }),
    ))
}

// ─── tools/call ──────────────────────────────────────────────────────────────

fn tool_error(code: &str, message: &str) -> Value {
    json!({ "isError": true, "content": [{ "type": "text", "text": message }], "structuredContent": { "code": code } })
}

fn tool_ok(result: Value, text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": result })
}

fn web_url() -> String {
    std::env::var("ALLTERNIT_WEB_URL")
        .ok()
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| u.starts_with("https://"))
        .unwrap_or_else(|| DEFAULT_WEB_URL.to_string())
}

/// Same length and bytes, without stopping at the first difference.
fn same_hash(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// The caller's own card, validated against the answer contract.
async fn find_card(
    store: &dyn AnswerCardStore,
    user_id: &str,
    card_id: &str,
) -> Result<(Value, Value), Value> {
    let items = store.items(user_id).await.map_err(|e| {
        tracing::warn!("mcp edge answer cards: inbox read failed: {e}");
        tool_error(
            "runtime_unreachable",
            "Your Allternit computer could not be reached. Try again in a minute.",
        )
    })?;
    let item = items
        .into_iter()
        .find(|i| i["id"].as_str() == Some(card_id))
        .ok_or_else(|| {
            tool_error(
                "card_not_found",
                "No such card. It may be answered, expired or not yours.",
            )
        })?;
    let card = item
        .get("card")
        .filter(|c| c.is_object())
        .cloned()
        .ok_or_else(|| tool_error("card_not_found", "That item has no card."))?;
    let card = crate::answer_contract::validate(&card.to_string())
        .map_err(|_| tool_error("card_invalid", "The card is not a valid Allternit answer."))?;
    Ok((item, card))
}

async fn show(store: &dyn AnswerCardStore, user_id: &str, args: &Value) -> Value {
    let Some(card_id) = args["cardId"].as_str().filter(|c| !c.is_empty()) else {
        return tool_error("invalid_card", "cardId is required");
    };
    let (item, card) = match find_card(store, user_id, card_id).await {
        Ok(v) => v,
        Err(e) => return e,
    };
    let text = crate::answer_contract::as_text(&card.to_string());
    let mut result = tool_ok(
        json!({ "cardId": card_id, "title": item["title"], "card": card, "contentHash": item["contentHash"], "webUrl": web_url() }),
        text,
    );
    result["_meta"] = json!({ "ui": { "resourceUri": CARD_URI } });
    result
}

async fn list(store: &dyn AnswerCardStore, user_id: &str) -> Value {
    let items = match store.items(user_id).await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("mcp edge answer cards: inbox read failed: {e}");
            return tool_error(
                "runtime_unreachable",
                "Your Allternit computer could not be reached. Try again in a minute.",
            );
        }
    };
    let cards: Vec<Value> = items
        .iter()
        .filter(|i| i["card"].is_object())
        .take(MAX_LISTED)
        .map(|i| json!({ "cardId": i["id"], "title": i["title"], "answerLine": i["card"]["answerLine"] }))
        .collect();
    let text = if cards.is_empty() {
        "No cards are waiting.".to_string()
    } else {
        cards
            .iter()
            .map(|c| {
                format!(
                    "{}: {}",
                    c["cardId"].as_str().unwrap_or(""),
                    c["title"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    tool_ok(json!({ "cards": cards }), text)
}

fn find_action(card: &Value, action_id: &str) -> Result<AnswerAction, Value> {
    let extras = EnvelopeExtras::from_envelope(card)
        .map_err(|_| tool_error("card_invalid", "The card's buttons are malformed."))?;
    extras
        .actions
        .unwrap_or_default()
        .into_iter()
        .find(|a| a.id == action_id)
        .ok_or_else(|| tool_error("action_not_found", "That card has no such button."))
}

/// A write or an inbox action, after the owner, hash and action checks.
async fn run_action(
    store: &dyn AnswerCardStore,
    user_id: &str,
    can_act: bool,
    args: &Value,
) -> Value {
    let (Some(card_id), Some(action_id)) = (
        args["cardId"].as_str().filter(|c| !c.is_empty()),
        args["actionId"].as_str().filter(|a| !a.is_empty()),
    ) else {
        return tool_error("invalid_card", "cardId and actionId are required");
    };
    let (item, card) = match find_card(store, user_id, card_id).await {
        Ok(v) => v,
        Err(e) => return e,
    };
    let action = match find_action(&card, action_id) {
        Ok(a) => a,
        Err(e) => return e,
    };
    let changed = || {
        tool_error("card_changed", "This card changed since you saw it. Nothing was run. Open it again to review the new version.")
    };
    let op = match (action.kind, action.role) {
        (AnswerActionKind::Mutation, _) => {
            // A write needs an acting scope; `agents:read` alone only reads cards.
            if !can_act {
                return tool_error(
                    INSUFFICIENT_SCOPE,
                    "connectors:use is required to run this button",
                );
            }
            let Some(seen) = args["contentHash"].as_str().filter(|h| !h.is_empty()) else {
                return tool_error("hash_required", "A write needs the card's contentHash.");
            };
            // The runtime recomputed `contentHash` when it listed the item just now.
            let Some(current) = item["contentHash"].as_str().filter(|h| !h.is_empty()) else {
                return tool_error("card_not_approvable", "This card has nothing to approve.");
            };
            if !same_hash(seen, current)
                || action
                    .content_hash
                    .as_deref()
                    .is_some_and(|staged| !same_hash(staged, current))
            {
                return changed();
            }
            CardOp::Approve {
                content_hash: current.to_string(),
            }
        }
        (AnswerActionKind::Inbox, AnswerActionRole::Later) => CardOp::Snooze,
        (AnswerActionKind::Inbox, AnswerActionRole::Dismiss) => CardOp::Dismiss,
        (AnswerActionKind::Reply, _) => {
            return tool_error(
                "reply_is_a_message",
                "A reply button sends a message from the card; nothing runs here.",
            )
        }
        _ => return tool_error("action_not_supported", "That button is not run from here."),
    };
    let done = matches!(op, CardOp::Approve { .. });
    let label = action.label.clone();
    match store.act(user_id, card_id, op).await {
        Ok((status, _)) if (200..300).contains(&status) => tool_ok(
            json!({ "cardId": card_id, "actionId": action_id, "done": true }),
            if done {
                format!("{label}: done.")
            } else {
                format!("{label}.")
            },
        ),
        Ok((409, _)) => changed(),
        Ok((404, _)) => tool_error("card_not_found", "That card is already answered."),
        Ok((status, _)) => {
            tracing::warn!(status, "mcp edge answer cards: runtime refused the action");
            tool_error(
                "action_failed",
                "Allternit could not run that. Nothing changed.",
            )
        }
        Err(e) => {
            tracing::warn!("mcp edge answer cards: action relay failed: {e}");
            tool_error(
                "runtime_unreachable",
                "Your Allternit computer could not be reached. Nothing changed.",
            )
        }
    }
}

/// Called by `mcp_edge::serve` for `tools/call` before the exported-apps hook.
/// `Some(reply)` for the three card tools; `None` relays.
pub async fn intercept_tool_call(
    store: &dyn AnswerCardStore,
    user_id: &str,
    can_act: bool,
    rpc_method: &str,
    id: &Value,
    params: &Value,
) -> Option<Value> {
    if rpc_method != "tools/call" {
        return None;
    }
    let tool = params["name"].as_str()?;
    let args = &params["arguments"];
    let result = match tool {
        SHOW_TOOL => show(store, user_id, args).await,
        LIST_TOOL => list(store, user_id).await,
        RUN_TOOL => run_action(store, user_id, can_act, args).await,
        _ => return None,
    };
    Some(mcp_protocol::rpc_ok(id, result))
}

// ─── runtime store ───────────────────────────────────────────────────────────

/// Reads the caller's inbox on their own computer, over the signed relay with a
/// data-plane token minted for that user (the same way team messages are sent).
pub struct RuntimeCardStore<'a> {
    pub state: &'a Arc<ApiState>,
}

impl RuntimeCardStore<'_> {
    async fn relay(
        &self,
        user_id: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM runtime_devices WHERE user_id = $1 AND revoked_at IS NULL AND credential_expires_at > CURRENT_TIMESTAMP ORDER BY last_seen_at DESC NULLS LAST, created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.state.db)
        .await
        .map_err(|e| e.to_string())?;
        let connected = super::runtime_relay::connected_runtime_ids().await;
        let runtime_id = ids
            .iter()
            .find(|id| connected.contains(*id))
            .or(ids.first())
            .cloned()
            .ok_or("no runtime")?;
        let jwt = crate::auth::dataplane_jwt::mint(user_id, &runtime_id, "runtime:execute")
            .map_err(|_| "data-plane token unavailable".to_string())?;
        let trusted = std::collections::HashMap::from([(
            "authorization".to_string(),
            format!("Bearer {jwt}"),
        )]);
        let response = super::runtime_relay::relay_signed_request_to_runtime_with(
            &self.state.db,
            &self.state.contabo_runtime_service,
            &self.state.quota_service,
            &self.state.provisioning_service,
            user_id,
            &runtime_id,
            super::runtime_relay::RelayRequest {
                method: method.to_string(),
                path: path.to_string(),
                headers: std::collections::HashMap::from([(
                    "content-type".to_string(),
                    "application/json".to_string(),
                )]),
                body: STANDARD.encode(body.unwrap_or_else(|| json!({})).to_string()),
                body_encoding: "base64".to_string(),
            },
            &["content-type"],
            trusted,
        )
        .await
        .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        ))
    }
}

#[async_trait::async_trait]
impl AnswerCardStore for RuntimeCardStore<'_> {
    async fn items(&self, user_id: &str) -> Result<Vec<Value>, String> {
        let (status, body) = self
            .relay(user_id, "GET", "/api/v1/inbox?scope=ready", None)
            .await?;
        if !(200..300).contains(&status) {
            return Err(format!("inbox answered {status}"));
        }
        Ok(body["items"].as_array().cloned().unwrap_or_default())
    }

    async fn act(&self, user_id: &str, item_id: &str, op: CardOp) -> Result<(u16, Value), String> {
        // `item_id` came out of the caller's own inbox list, never from the request.
        let base = format!("/api/v1/inbox/{item_id}");
        match op {
            CardOp::Approve { content_hash } => {
                self.relay(
                    user_id,
                    "POST",
                    &format!("{base}/approve"),
                    Some(json!({ "contentHash": content_hash, "surface": "mcp-app" })),
                )
                .await
            }
            CardOp::Snooze => {
                self.relay(user_id, "POST", &format!("{base}/snooze"), Some(json!({})))
                    .await
            }
            CardOp::Dismiss => {
                self.relay(user_id, "POST", &format!("{base}/dismiss"), Some(json!({})))
                    .await
            }
        }
    }
}

// ─── the page ────────────────────────────────────────────────────────────────

/// The card page: inline CSS and JS, no network. It talks to the host over the
/// MCP Apps postMessage bridge only. Text is always set with `textContent`.
pub const CARD_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><title>Allternit card</title>
<style>
:root{--bg:#fff;--fg:#1a1a1a;--muted:#6b6b6b;--fill:#f3f3f2;--line:#e3e3e1;--accent:#1a1a1a;--on-accent:#fff;--danger:#b3261e;--ok:#1d7a46}
@media (prefers-color-scheme:dark){:root{--bg:#1c1c1e;--fg:#f2f2f0;--muted:#a1a1a6;--fill:#2a2a2d;--line:#3a3a3d;--accent:#f2f2f0;--on-accent:#1c1c1e;--danger:#ff8a80;--ok:#6fd49b}}
*{box-sizing:border-box}html,body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif}
.card{padding:16px;display:flex;flex-direction:column;gap:12px}
h1{margin:0;font-size:16px;line-height:1.3}
.line{margin:0;color:var(--muted)}
.fields{display:grid;grid-template-columns:max-content 1fr;gap:6px 14px;margin:0}
.fields dt{color:var(--muted)}.fields dd{margin:0;overflow-wrap:anywhere}
table{border-collapse:collapse;width:100%;font-size:13px}th,td{text-align:left;padding:6px 8px;border-bottom:1px solid var(--line)}th{color:var(--muted);font-weight:600}
ul{margin:0;padding-left:18px}
.chart{width:100%;height:auto}.chart text{fill:var(--muted);font-size:10px}.chart rect{fill:var(--accent)}
.actions,.confirm{display:flex;flex-wrap:wrap;gap:8px;align-items:center}
button{font:inherit;border-radius:8px;border:1px solid var(--line);background:var(--fill);color:var(--fg);padding:7px 14px;cursor:pointer}
button.primary,button.allow{background:var(--accent);color:var(--on-accent);border-color:var(--accent)}
button:disabled{opacity:.5;cursor:default}button:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.confirm{background:var(--fill);border-radius:10px;padding:10px 12px}.confirm span{flex:1 1 100%}
.note{margin:0;font-size:13px}.note.ok{color:var(--ok)}.note.bad{color:var(--danger)}
.empty{color:var(--muted)}
@media (prefers-reduced-motion:no-preference){button{transition:opacity .15s}}
</style></head>
<body><main class="card" id="root"><p class="empty">Loading the card</p></main>
<script>
(function(){
"use strict";
var pending={},seq=1,S={cardId:null,card:null,hash:null,webUrl:null,ask:null,busy:false,note:null,bad:false,done:false};
var root=document.getElementById("root");
function send(m){parent.postMessage(m,"*")}
function request(method,params){return new Promise(function(res,rej){var id=seq++;pending[id]={res:res,rej:rej};send({jsonrpc:"2.0",id:id,method:method,params:params})})}
function notify(method,params){send({jsonrpc:"2.0",method:method,params:params})}
function h(tag,cls,text){var e=document.createElement(tag);if(cls)e.className=cls;if(text!=null)e.textContent=String(text);return e}
function scalar(v){return v==null?"":typeof v==="object"?JSON.stringify(v):String(v)}
function renderChart(d){
  var vals=d.values.map(Number),max=Math.max.apply(null,vals.concat([1])),n=vals.length,w=320,bh=16,gap=6,pad=90,out="";
  for(var i=0;i<n;i++){var y=i*(bh+gap),bw=Math.max(1,Math.round((w-pad-40)*Math.max(vals[i],0)/max));
    out+='<text x="0" y="'+(y+12)+'">'+esc(clip(d.labels[i],14))+'</text><rect x="'+pad+'" y="'+y+'" width="'+bw+'" height="'+bh+'" rx="3"></rect><text x="'+(pad+bw+4)+'" y="'+(y+12)+'">'+esc(vals[i])+'</text>'}
  var box=h("div");box.innerHTML='<svg class="chart" viewBox="0 0 '+w+' '+Math.max(n*(bh+gap),bh)+'" role="img" aria-label="Bar chart">'+out+'</svg>';return box}
function esc(s){return String(s).replace(/[&<>"]/g,function(c){return{"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]})}
function clip(s,n){s=String(s);return s.length>n?s.slice(0,n-1)+"…":s}
function renderTable(d){var t=h("table"),hd=h("tr");d.headers.forEach(function(x){hd.appendChild(h("th",null,x))});var th=h("thead");th.appendChild(hd);t.appendChild(th);
  var tb=h("tbody");d.rows.forEach(function(r){var tr=h("tr");r.forEach(function(c){tr.appendChild(h("td",null,scalar(c)))});tb.appendChild(tr)});t.appendChild(tb);return t}
function renderFields(list){var dl=h("dl","fields");list.forEach(function(f){dl.appendChild(h("dt",null,f.label||f.id||f.name||f.title||""));dl.appendChild(h("dd",null,scalar(f.value!=null?f.value:f.text!=null?f.text:f.body!=null?f.body:f.detail)))});return dl}
function renderList(items){var ul=h("ul");items.forEach(function(x){ul.appendChild(h("li",null,typeof x==="object"&&x?(x.title||x.text||x.label||x.question||scalar(x)):x))});return ul}
function renderData(d,into){
  if(!d||typeof d!=="object")return;
  if(typeof d.text==="string")into.appendChild(h("p",null,d.text));
  if(Array.isArray(d.headers)&&Array.isArray(d.rows))into.appendChild(renderTable(d));
  if(Array.isArray(d.labels)&&Array.isArray(d.values))into.appendChild(renderChart(d));
  ["fields","inputs","metrics","facts"].forEach(function(k){if(Array.isArray(d[k])&&d[k].length)into.appendChild(renderFields(d[k]))});
  ["items","steps","options","fix","done","inProgress","blocked","next","sources","entries"].forEach(function(k){if(Array.isArray(d[k])&&d[k].length)into.appendChild(renderList(d[k]))});
  ["question","cause","verification","verify","recommendation","message","summary","note","source"].forEach(function(k){if(typeof d[k]==="string"&&d[k])into.appendChild(h("p",k==="source"||k==="note"?"line":null,d[k]))});
}
function find(id){var a=(S.card&&S.card.actions)||[];for(var i=0;i<a.length;i++)if(a[i].id===id)return a[i];return null}
function press(a){
  if(S.busy||S.done)return;
  if(a.kind==="reply"){request("ui/message",{role:"user",content:[{type:"text",text:a.label}]}).then(function(){S.note="Sent to the chat.";S.bad=false;draw()},function(){S.note="The chat did not take it.";S.bad=true;draw()});return}
  if(a.role==="open"&&S.webUrl){request("ui/open-link",{url:S.webUrl}).catch(function(){});return}
  if(a.kind==="mutation"){S.ask=a.id;S.note=null;draw();return}
  run(a)}
function run(a){
  S.busy=true;S.ask=null;S.note=null;draw();
  request("tools/call",{name:"run_card_action",arguments:{cardId:S.cardId,actionId:a.id,contentHash:a.contentHash||S.hash||""}}).then(function(r){
    S.busy=false;var bad=r&&r.isError;S.bad=!!bad;S.done=!bad;
    S.note=(r&&r.content&&r.content[0]&&r.content[0].text)||(bad?"That did not run.":"Done.");draw()
  },function(){S.busy=false;S.bad=true;S.note="That did not run. Nothing changed.";draw()})}
function draw(){
  var c=S.card;root.textContent="";
  if(!c){root.appendChild(h("p","empty","Loading the card"));return}
  root.appendChild(h("h1",null,c.title||"Card"));
  if(c.answerLine)root.appendChild(h("p","line",c.answerLine));
  renderData(c.data,root);
  if(c.app&&S.webUrl){var o=h("button",null,"Open in Allternit");o.type="button";o.onclick=function(){request("ui/open-link",{url:S.webUrl}).catch(function(){})};var w=h("div","actions");w.appendChild(o);root.appendChild(w)}
  var ask=S.ask&&find(S.ask);
  if(ask){
    var bar=h("div","confirm");bar.setAttribute("role","group");bar.setAttribute("aria-label","Confirm");
    bar.appendChild(h("span",null,"Allow “"+ask.label+"”? This changes something outside this chat."));
    var al=h("button","allow","Allow");al.type="button";al.onclick=function(){run(ask)};
    var ca=h("button",null,"Cancel");ca.type="button";ca.onclick=function(){S.ask=null;draw()};
    bar.appendChild(al);bar.appendChild(ca);root.appendChild(bar)
  }else if(c.actions&&c.actions.length){
    var row=h("div","actions");
    c.actions.forEach(function(a){var b=h("button",a.role==="primary"?"primary":null,a.label);b.type="button";b.disabled=S.busy||S.done;b.onclick=function(){press(a)};row.appendChild(b)});
    root.appendChild(row)
  }
  if(S.note)root.appendChild(h("p","note "+(S.bad?"bad":"ok"),S.note));
  notify("ui/notifications/size-changed",{height:Math.ceil(document.documentElement.getBoundingClientRect().height)})
}
function take(res){
  var s=res&&res.structuredContent;
  if(!s||!s.card){if(res&&res.isError){S.card=null;root.textContent="";root.appendChild(h("p","note bad",(res.content&&res.content[0]&&res.content[0].text)||"The card could not be shown."))}return}
  S.cardId=s.cardId;S.card=s.card;S.hash=s.contentHash||null;S.webUrl=s.webUrl||null;S.ask=null;S.note=null;S.done=false;S.busy=false;draw()}
window.addEventListener("message",function(e){
  if(e.source!==parent)return;var m=e.data;if(!m||m.jsonrpc!=="2.0")return;
  if(m.id!=null&&!m.method){var p=pending[m.id];if(p){delete pending[m.id];m.error?p.rej(m.error):p.res(m.result)}return}
  if(m.method==="ui/notifications/tool-result")take(m.params);
  else if(m.method==="ui/resource-teardown"&&m.id!=null)send({jsonrpc:"2.0",id:m.id,result:{}});
});
request("ui/initialize",{appInfo:{name:"allternit-answer-card",version:"1.0.0"},appCapabilities:{},protocolVersion:"2026-01-26"}).then(function(){notify("ui/notifications/initialized",{})},function(){});
})();
</script></body></html>"##;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const HASH: &str = "0123456789abcdef0123456789abcdef";

    fn card() -> Value {
        json!({
            "version": 1, "template": "quick-answer", "title": "Assign ALT-218", "data": { "text": "Assign it to Sam?" },
            "answerLine": "One ticket is unassigned.",
            "actions": [
                { "id": "assign", "label": "Assign", "role": "primary", "kind": "mutation", "serverId": "linear", "tool": "assign", "args": { "id": "ALT-218" } },
                { "id": "later", "label": "Later", "role": "later", "kind": "inbox" },
                { "id": "no", "label": "Dismiss", "role": "dismiss", "kind": "inbox" },
                { "id": "why", "label": "Why?", "role": "edit", "kind": "reply" },
            ],
        })
    }

    #[derive(Default)]
    struct Fake {
        /// (user, item)
        items: Vec<(String, Value)>,
        acted: Mutex<Vec<(String, String, CardOp)>>,
        status: u16,
    }

    impl Fake {
        fn new() -> Self {
            Fake {
                items: vec![(
                    "alice".into(),
                    json!({ "id": "ready:r1", "title": "Assign ALT-218", "card": card(), "contentHash": HASH }),
                )],
                acted: Mutex::new(vec![]),
                status: 200,
            }
        }
    }

    #[async_trait::async_trait]
    impl AnswerCardStore for Fake {
        async fn items(&self, user_id: &str) -> Result<Vec<Value>, String> {
            Ok(self
                .items
                .iter()
                .filter(|(u, _)| u == user_id)
                .map(|(_, i)| i.clone())
                .collect())
        }
        async fn act(
            &self,
            user_id: &str,
            item_id: &str,
            op: CardOp,
        ) -> Result<(u16, Value), String> {
            self.acted
                .lock()
                .unwrap()
                .push((user_id.into(), item_id.into(), op));
            Ok((self.status, json!({})))
        }
    }

    async fn call(store: &Fake, user: &str, tool: &str, args: Value) -> Value {
        call_as(store, user, true, tool, args).await
    }

    async fn call_as(store: &Fake, user: &str, can_act: bool, tool: &str, args: Value) -> Value {
        intercept_tool_call(
            store,
            user,
            can_act,
            "tools/call",
            &json!(1),
            &json!({ "name": tool, "arguments": args }),
        )
        .await
        .expect("answered at the edge")["result"]
            .clone()
    }

    #[test]
    fn the_resource_is_listed_and_read_with_the_mcp_app_mime_type_and_a_closed_csp() {
        let out = with_card_entries(
            "resources/list",
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "resources": [] } })
                .to_string()
                .into_bytes(),
        );
        let doc: Value = serde_json::from_slice(&out).unwrap();
        let entry = &doc["result"]["resources"][0];
        assert_eq!(entry["uri"], CARD_URI);
        assert_eq!(entry["mimeType"], "text/html;profile=mcp-app");

        let read = intercept_resources("resources/read", &json!(2), &json!({ "uri": CARD_URI }))
            .expect("served here");
        let content = &read["result"]["contents"][0];
        assert_eq!(content["mimeType"], "text/html;profile=mcp-app");
        assert_eq!(content["_meta"]["ui"]["csp"]["connectDomains"], json!([]));
        assert!(intercept_resources(
            "resources/read",
            &json!(3),
            &json!({ "uri": "ui://allternit/apps/x" })
        )
        .is_none());

        let tools = with_card_entries(
            "tools/list",
            json!({ "jsonrpc": "2.0", "id": 1, "result": { "tools": [] } })
                .to_string()
                .into_bytes(),
        );
        let doc: Value = serde_json::from_slice(&tools).unwrap();
        let show = doc["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == SHOW_TOOL)
            .unwrap();
        assert_eq!(show["_meta"]["ui"]["resourceUri"], CARD_URI);
    }

    #[tokio::test]
    async fn show_returns_the_card_for_its_owner() {
        let store = Fake::new();
        let r = call(&store, "alice", SHOW_TOOL, json!({ "cardId": "ready:r1" })).await;
        assert_eq!(r["structuredContent"]["card"]["title"], "Assign ALT-218");
        assert_eq!(r["structuredContent"]["contentHash"], HASH);
        assert_eq!(r["_meta"]["ui"]["resourceUri"], CARD_URI);
    }

    #[tokio::test]
    async fn a_foreign_card_is_refused_and_nothing_runs() {
        let store = Fake::new();
        for tool in [SHOW_TOOL, RUN_TOOL] {
            let r = call(
                &store,
                "mallory",
                tool,
                json!({ "cardId": "ready:r1", "actionId": "assign", "contentHash": HASH }),
            )
            .await;
            assert_eq!(r["isError"], true);
            assert_eq!(r["structuredContent"]["code"], "card_not_found");
        }
        assert!(store.acted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_hash_mismatch_is_refused_and_a_missing_hash_too() {
        let store = Fake::new();
        let r = call(&store, "alice", RUN_TOOL, json!({ "cardId": "ready:r1", "actionId": "assign", "contentHash": "ffffffffffffffffffffffffffffffff" })).await;
        assert_eq!(r["structuredContent"]["code"], "card_changed");
        let r = call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "assign" }),
        )
        .await;
        assert_eq!(r["structuredContent"]["code"], "hash_required");
        assert!(store.acted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_matching_hash_approves_with_that_hash_and_a_runtime_409_is_card_changed() {
        let mut store = Fake::new();
        let r = call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "assign", "contentHash": HASH }),
        )
        .await;
        assert_eq!(r["structuredContent"]["done"], true);
        assert_eq!(
            store.acted.lock().unwrap()[0],
            (
                "alice".into(),
                "ready:r1".into(),
                CardOp::Approve {
                    content_hash: HASH.into()
                }
            )
        );
        store.status = 409;
        let r = call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "assign", "contentHash": HASH }),
        )
        .await;
        assert_eq!(r["structuredContent"]["code"], "card_changed");
    }

    #[tokio::test]
    async fn inbox_actions_snooze_and_dismiss_and_replies_never_run_here() {
        let store = Fake::new();
        call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "later" }),
        )
        .await;
        call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "no" }),
        )
        .await;
        let r = call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "why" }),
        )
        .await;
        assert_eq!(r["structuredContent"]["code"], "reply_is_a_message");
        let r = call(
            &store,
            "alice",
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "nope" }),
        )
        .await;
        assert_eq!(r["structuredContent"]["code"], "action_not_found");
        let ops: Vec<CardOp> = store
            .acted
            .lock()
            .unwrap()
            .iter()
            .map(|a| a.2.clone())
            .collect();
        assert_eq!(ops, vec![CardOp::Snooze, CardOp::Dismiss]);
    }

    #[tokio::test]
    async fn a_mutation_with_only_agents_read_is_refused_but_reads_and_inbox_actions_still_run() {
        let store = Fake::new();
        let r = call_as(
            &store,
            "alice",
            false,
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "assign", "contentHash": HASH }),
        )
        .await;
        assert_eq!(r["isError"], true);
        assert_eq!(r["structuredContent"]["code"], INSUFFICIENT_SCOPE);
        assert!(store.acted.lock().unwrap().is_empty());
        assert_eq!(
            call_as(
                &store,
                "alice",
                false,
                SHOW_TOOL,
                json!({ "cardId": "ready:r1" })
            )
            .await["structuredContent"]["cardId"],
            "ready:r1"
        );
        assert_eq!(
            call_as(&store, "alice", false, LIST_TOOL, json!({})).await["structuredContent"]
                ["cards"][0]["cardId"],
            "ready:r1"
        );
        call_as(
            &store,
            "alice",
            false,
            RUN_TOOL,
            json!({ "cardId": "ready:r1", "actionId": "later" }),
        )
        .await;
        assert_eq!(store.acted.lock().unwrap()[0].2, CardOp::Snooze);
    }

    #[test]
    fn the_page_has_no_external_urls() {
        for needle in ["http://", "https://", "//cdn", "src=", "@import", "url("] {
            assert!(
                !CARD_HTML.contains(needle),
                "page must not contain {needle}"
            );
        }
    }
}
