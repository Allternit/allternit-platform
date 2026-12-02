//! Channel card presses (OpenUI channels step 7). Contract:
//! `handoffs/openui-channels-2026-12-01/CONTRACT.md` §3–§5.
//!
//! A button on a channel card carries `ca:<cardId8>:<token>` (Slack `action_id`, Discord
//! `custom_id`, Telegram `callback_data`, Teams `data.ca`, WhatsApp reply `id`). This module:
//!
//! - parses each provider's press payload into a [`RawPress`] ([`parse_slack_block_actions`],
//!   [`parse_discord_component`], [`parse_teams_action`], [`parse_telegram_callback`],
//!   [`parse_whatsapp_buttons`]). The webhook (`channel_transports::webhook_h`) has already
//!   verified the platform signature; nothing here weakens it;
//! - answers the platform inside 3 s ([`ack`]) and does the rest in a spawned task
//!   ([`spawn_presses`]);
//! - resolves the press to a [`ChannelAction`] ([`resolve_press`]): the `channel_cards` row by
//!   `(binding, conversation, message)`, the `cardId8` check (a mismatch is a stale button:
//!   "This card has changed"), the token → action id map and `isOwner` from the owner's
//!   verified identity (`factory_owner_identities`, see `channel_auth::is_card_owner`);
//! - plans and runs the press flow ([`plan_press`], [`run_press`]):
//!   - `reply`: the label becomes the next turn in that conversation (through the normal
//!     inbound path, so the sender allowlist and the dedupe still apply);
//!   - `inbox`: `later` / `dismiss` close the card with a one-line note (owner only);
//!   - `mutation` by a non-owner: a private "Ask <owner>" ([`PrivateReply`]); the card stays;
//!   - `mutation` by the owner: the write is staged as a gateway approval (the inbox shows it
//!     as an `approval` item), its inbox `contentHash` is pinned on the card's action, and
//!     the card re-renders with Allow / Cancel (`$ca_pending`, `$ca_stage = confirm`);
//!   - Allow (owner only): the inbox item's `contentHash` must still match (else
//!     `$ca_stage = failed`, "This changed …"), the approval is decided with
//!     `gateway_runner::respond_approval` (the same call `POST /inbox/:id/approve` makes for
//!     an `approval` item), then the tool runs through the MCP dispatcher, whose kernel
//!     check still applies. `$ca_stage = done | failed` and `$ca_note` carry the result;
//!   - Cancel: denies the staged approval and re-renders the original card.
//!
//! Private answers go through [`PrivateReply`]. The default answers Slack with an ephemeral
//! `response_url` post, Discord with an ephemeral (flag 64) interaction follow-up, Telegram
//! with `answerCallbackQuery` + `show_alert`, WhatsApp in its 1:1 chat, and Teams with a text
//! reply in the conversation. Steps 8/9 can register a better one per provider with
//! [`set_private_reply`] (Teams: a 1:1 message to the presser).

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use once_cell::sync::Lazy;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use tracing::warn;

use crate::answer_contract::{
    self, AnswerAction, AnswerActionKind, AnswerActionRole, ChannelAction, ChannelActor,
    ChannelProvider, EnvelopeExtras, CHANNEL_ACTION_ALLOW, CHANNEL_ACTION_CANCEL,
    CHANNEL_ACTION_SUBMIT, STATE_KEY_NOTE, STATE_KEY_PENDING, STATE_KEY_STAGE,
};
use crate::channel_cards::CardRow;
use crate::channel_gateway::{BindingRow, ChannelTransport, Inbound, InboundKind, Outbound};
use crate::channel_transports::{pick, Account, HttpReq, HttpSend, ReqwestSend};
use crate::AppState;

/// "This card has changed": a stale button (old card, a re-render, or a finished step).
pub const STALE_NOTE: &str = "This card has changed.";

// ---------------------------------------------------------------- raw press

/// Where a private answer to the presser goes, per provider.
#[derive(Debug, Clone, PartialEq)]
pub enum ReplyHandle {
    /// Slack `response_url` (ephemeral posts need no token).
    Slack { response_url: Option<String> },
    /// Discord interaction follow-up webhook (`/webhooks/{application_id}/{token}`).
    Discord {
        application_id: String,
        token: String,
    },
    /// Telegram `answerCallbackQuery`.
    Telegram { callback_query_id: String },
    /// Teams: the conversation's serviceUrl (a reply goes back into it).
    Teams { service_url: Option<String> },
    /// WhatsApp: the chat is 1:1 with the presser already.
    Whatsapp,
}

/// One press, before the card is looked up.
#[derive(Debug, Clone, PartialEq)]
pub struct RawPress {
    pub provider: ChannelProvider,
    /// The binding's external conversation key (`slack:<ch>:<root>`, `discord:<ch>`, …).
    pub conversation: String,
    /// The card's message id as `channel_cards.message_id` stores it (the post receipt).
    pub message_id: String,
    /// `ca:<cardId8>:<token>`.
    pub callback: String,
    /// Unique per press (action_ts, interaction id, callback id, activity id, wamid):
    /// a redelivered press is the same id.
    pub press_id: String,
    pub value: Option<Value>,
    pub patch: Option<Map<String, Value>>,
    pub actor: ChannelActor,
    /// Where the conversation lives, for a reply turn (`Inbound` fields).
    pub workspace: Option<String>,
    pub channel: String,
    pub thread: Option<String>,
    pub reply: ReplyHandle,
}

fn s_of(v: &Value, ptr: &str) -> Option<String> {
    v.pointer(ptr).and_then(|x| {
        x.as_str()
            .map(str::to_string)
            .or_else(|| x.as_i64().map(|n| n.to_string()))
    })
}

fn is_ca(id: &str) -> bool {
    answer_contract::parse_channel_callback_id(id).is_some()
}

// ---------------------------------------------------------------- Slack

/// The JSON in a Slack interactivity form body (`payload=<urlencoded JSON>`).
pub fn slack_form_payload(body: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(body).ok()?;
    let raw = text.split('&').find_map(|kv| kv.strip_prefix("payload="))?;
    let plus_decoded = raw.replace('+', " ");
    let decoded = urlencoding::decode(&plus_decoded).ok()?;
    serde_json::from_str(&decoded).ok()
}

/// Slack `block_actions`: the first action whose `action_id` is a `ca:` id.
pub fn parse_slack_block_actions(p: &Value) -> Option<RawPress> {
    if p["type"].as_str() != Some("block_actions") {
        return None;
    }
    let action = p["actions"]
        .as_array()?
        .iter()
        .find(|a| a["action_id"].as_str().is_some_and(is_ca))?;
    let channel = s_of(p, "/channel/id").or_else(|| s_of(p, "/container/channel_id"))?;
    let message_ts = s_of(p, "/container/message_ts").or_else(|| s_of(p, "/message/ts"))?;
    let root = s_of(p, "/message/thread_ts").unwrap_or_else(|| message_ts.clone());
    let value = action
        .pointer("/selected_option/value")
        .cloned()
        .or_else(|| action.get("value").cloned());
    Some(RawPress {
        provider: ChannelProvider::Slack,
        conversation: format!("slack:{channel}:{root}"),
        message_id: message_ts,
        callback: action["action_id"].as_str()?.to_string(),
        press_id: s_of(action, "/action_ts")
            .unwrap_or_else(|| s_of(p, "/trigger_id").unwrap_or_default()),
        value,
        patch: None,
        actor: ChannelActor {
            platform_user_id: s_of(p, "/user/id")?,
            name: s_of(p, "/user/name").or_else(|| s_of(p, "/user/username")),
        },
        workspace: s_of(p, "/team/id"),
        channel,
        thread: Some(root),
        reply: ReplyHandle::Slack {
            response_url: s_of(p, "/response_url"),
        },
    })
}

// ---------------------------------------------------------------- Discord

/// Discord interaction type 3 (MESSAGE_COMPONENT) with a `ca:` `custom_id`.
pub fn parse_discord_component(p: &Value) -> Option<RawPress> {
    if p["type"].as_i64() != Some(3) {
        return None;
    }
    let custom = p.pointer("/data/custom_id").and_then(Value::as_str)?;
    if !is_ca(custom) {
        return None;
    }
    let channel = s_of(p, "/channel_id").or_else(|| s_of(p, "/message/channel_id"))?;
    let user = p.pointer("/member/user").or_else(|| p.get("user"))?;
    let value = p
        .pointer("/data/values")
        .and_then(Value::as_array)
        .and_then(|v| match v.len() {
            0 => None,
            1 => Some(v[0].clone()),
            _ => Some(Value::Array(v.clone())),
        });
    Some(RawPress {
        provider: ChannelProvider::Discord,
        conversation: format!("discord:{channel}"),
        message_id: s_of(p, "/message/id")?,
        callback: custom.to_string(),
        press_id: s_of(p, "/id")?,
        value,
        patch: None,
        actor: ChannelActor {
            platform_user_id: s_of(user, "/id")?,
            name: s_of(user, "/global_name").or_else(|| s_of(user, "/username")),
        },
        workspace: s_of(p, "/guild_id"),
        channel,
        thread: None,
        reply: ReplyHandle::Discord {
            application_id: s_of(p, "/application_id")?,
            token: s_of(p, "/token")?,
        },
    })
}

/// Discord's answer to a component press: DEFERRED_UPDATE_MESSAGE (type 6). The card is
/// edited (or a follow-up posted) afterwards.
pub fn discord_ack() -> Value {
    json!({ "type": 6 })
}

// ---------------------------------------------------------------- Teams

/// Teams Adaptive Card press: `invoke` `adaptiveCard/action` (Action.Execute, data in
/// `value.action.data`) or a `message` with `value` and no text (Action.Submit). The card
/// id rides in `data.ca`; the other data fields are the batched `patch`.
pub fn parse_teams_action(a: &Value) -> Option<RawPress> {
    let data = match a["type"].as_str()? {
        "invoke" if a["name"].as_str() == Some("adaptiveCard/action") => {
            a.pointer("/value/action/data")?
        }
        "message" => a.get("value").filter(|v| v.is_object())?,
        _ => return None,
    };
    let callback = data.get("ca").and_then(Value::as_str)?;
    if !is_ca(callback) {
        return None;
    }
    let conv = s_of(a, "/conversation/id")?;
    let patch: Map<String, Value> = data
        .as_object()?
        .iter()
        .filter(|(k, _)| k.as_str() != "ca")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Some(RawPress {
        provider: ChannelProvider::Teams,
        conversation: format!("teams:{conv}"),
        message_id: s_of(a, "/replyToId")?,
        callback: callback.to_string(),
        press_id: s_of(a, "/id")?,
        value: None,
        patch: (!patch.is_empty()).then_some(patch),
        actor: ChannelActor {
            platform_user_id: s_of(a, "/from/id")?,
            name: s_of(a, "/from/name"),
        },
        workspace: s_of(a, "/serviceUrl"),
        channel: conv,
        thread: None,
        reply: ReplyHandle::Teams {
            service_url: s_of(a, "/serviceUrl"),
        },
    })
}

/// The HTTP answer to a Teams press. Action.Execute needs an invoke response; a submit
/// message only needs a 200.
pub fn teams_ack(activity: &Value) -> Value {
    if activity["type"].as_str() == Some("invoke") {
        json!({ "statusCode": 200, "type": "application/vnd.microsoft.activity.message", "value": "" })
    } else {
        json!({})
    }
}

// ---------------------------------------------------------------- Telegram

/// Telegram `callback_query` whose data is a `ca:` id (`fa:` stays with Factory approvals).
pub fn parse_telegram_callback(u: &Value) -> Option<RawPress> {
    let cq = u.get("callback_query")?;
    let data = cq.get("data").and_then(Value::as_str)?;
    if !is_ca(data) {
        return None;
    }
    let chat = s_of(cq, "/message/chat/id")?;
    let mid = s_of(cq, "/message/message_id")?;
    let name = s_of(cq, "/from/username").or_else(|| s_of(cq, "/from/first_name"));
    Some(RawPress {
        provider: ChannelProvider::Telegram,
        conversation: format!("telegram:{chat}"),
        // The Telegram transport stores `<chat>:<message_id>` as the post receipt.
        message_id: format!("{chat}:{mid}"),
        callback: data.to_string(),
        press_id: s_of(cq, "/id")?,
        value: None,
        patch: None,
        actor: ChannelActor {
            platform_user_id: s_of(cq, "/from/id")?,
            name,
        },
        workspace: None,
        channel: chat,
        thread: s_of(cq, "/message/message_thread_id"),
        reply: ReplyHandle::Telegram {
            callback_query_id: s_of(cq, "/id")?,
        },
    })
}

/// True when this Telegram update is a card press (route it before Factory approvals).
pub fn telegram_is_press(u: &Value) -> bool {
    parse_telegram_callback(u).is_some()
}

// ---------------------------------------------------------------- WhatsApp

/// WhatsApp interactive `button_reply` (and `list_reply`) messages with a `ca:` id. The card
/// is the message the reply answers (`context.id`).
pub fn parse_whatsapp_buttons(p: &Value) -> Vec<RawPress> {
    let mut out = Vec::new();
    for entry in p["entry"].as_array().into_iter().flatten() {
        for change in entry["changes"].as_array().into_iter().flatten() {
            let v = &change["value"];
            let Some(pnid) = s_of(v, "/metadata/phone_number_id") else {
                continue;
            };
            for m in v["messages"].as_array().into_iter().flatten() {
                if m["type"].as_str() != Some("interactive") {
                    continue;
                }
                let reply = m
                    .pointer("/interactive/button_reply")
                    .or_else(|| m.pointer("/interactive/list_reply"));
                let (Some(id), Some(from), Some(wamid), Some(card)) = (
                    reply.and_then(|r| r["id"].as_str()).filter(|id| is_ca(id)),
                    s_of(m, "/from"),
                    s_of(m, "/id"),
                    s_of(m, "/context/id"),
                ) else {
                    continue;
                };
                let name = v["contacts"]
                    .as_array()
                    .and_then(|c| {
                        c.iter()
                            .find(|c| s_of(c, "/wa_id").as_deref() == Some(&from))
                    })
                    .and_then(|c| s_of(c, "/profile/name"));
                out.push(RawPress {
                    provider: ChannelProvider::Whatsapp,
                    conversation: format!("whatsapp:{pnid}:{from}"),
                    message_id: card,
                    callback: id.to_string(),
                    press_id: wamid,
                    value: None,
                    patch: None,
                    actor: ChannelActor {
                        platform_user_id: from.clone(),
                        name,
                    },
                    workspace: s_of(entry, "/id"),
                    channel: pnid.clone(),
                    thread: Some(from),
                    reply: ReplyHandle::Whatsapp,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- ack

/// The platform's answer, sent before any work (all five need one inside 3 s).
pub fn ack(provider: ChannelProvider, payload: &Value) -> Response {
    match provider {
        ChannelProvider::Discord => Json(discord_ack()).into_response(),
        ChannelProvider::Teams => Json(teams_ack(payload)).into_response(),
        ChannelProvider::Slack => StatusCode::OK.into_response(),
        ChannelProvider::Telegram | ChannelProvider::Whatsapp => {
            Json(json!({ "ok": true })).into_response()
        }
    }
}

/// Answer the platform now and handle the presses in the background.
pub fn spawn_presses(
    st: &Arc<AppState>,
    acct: &Account,
    tx: Arc<dyn ChannelTransport>,
    presses: Vec<RawPress>,
    payload: &Value,
) -> Response {
    let Some(provider) = presses.first().map(|p| p.provider) else {
        return Json(json!({ "ok": true, "ignored": true })).into_response();
    };
    let (st2, acct) = (st.clone(), acct.clone());
    tokio::spawn(async move {
        for press in presses {
            run_press(&st2, &acct, tx.clone(), press).await;
        }
    });
    ack(provider, payload)
}

/// Slack interactivity for a connection: the caller verified the request (the legacy
/// signing secret in `webhook_h`, or the cloud relay for the shared app). Step 8 calls this
/// from the shared-app relay once cloud-api forwards Slack interactivity.
pub fn slack_interaction(
    st: &Arc<AppState>,
    acct: &Account,
    tx: Arc<dyn ChannelTransport>,
    payload: &Value,
) -> Response {
    match parse_slack_block_actions(payload) {
        Some(press) => spawn_presses(st, acct, tx, vec![press], payload),
        // Other interactivity (shortcuts, view submissions) is not ours yet: a 200 keeps Slack quiet.
        None => StatusCode::OK.into_response(),
    }
}

// ---------------------------------------------------------------- resolve

/// Why a press was not resolved to a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unresolved {
    /// Not a `ca:` id (another module's button).
    NotOurs,
    /// No card, a different card behind the message, or a token the card doesn't have.
    Stale,
}

/// The card a press points at (§4 step 2), as a [`ChannelAction`]. `is_owner` comes from
/// `channel_auth::is_card_owner`.
pub fn resolve_press(
    conn: &Connection,
    binding_id: &str,
    conversation: &str,
    press: &RawPress,
    is_owner: bool,
) -> Result<(ChannelAction, CardRow), Unresolved> {
    let (card8, token) =
        answer_contract::parse_channel_callback_id(&press.callback).ok_or(Unresolved::NotOurs)?;
    let row =
        crate::channel_cards::card_by_message(conn, binding_id, conversation, &press.message_id)
            .ok_or(Unresolved::Stale)?;
    if answer_contract::card_id_prefix(&row.card_id) != card8 {
        return Err(Unresolved::Stale);
    }
    let actions = card_actions(&row.envelope);
    let action_id =
        answer_contract::channel_action_id_for_token(&token, &actions).ok_or(Unresolved::Stale)?;
    let action = ChannelAction {
        v: ChannelAction::VERSION,
        provider: press.provider,
        binding_id: binding_id.to_string(),
        conversation_id: conversation.to_string(),
        message_id: press.message_id.clone(),
        card_id: row.card_id.clone(),
        action_id,
        value: press.value.clone(),
        patch: press.patch.clone(),
        actor: press.actor.clone(),
        is_owner,
    };
    Ok((action, row))
}

/// The envelope's actions (empty when it has none or they are malformed).
pub fn card_actions(envelope: &Value) -> Vec<AnswerAction> {
    EnvelopeExtras::from_envelope(envelope)
        .ok()
        .and_then(|e| e.actions)
        .unwrap_or_default()
}

// ---------------------------------------------------------------- plan

/// What one press does.
#[derive(Debug, Clone, PartialEq)]
pub enum PressStep {
    /// A private one-line answer to the presser; the card does not change.
    Tell(String),
    /// The label (or submitted fields) becomes the next turn in the conversation.
    Turn(String),
    /// `later` / `dismiss` on the card's own item: close the card with a note.
    Inbox { note: String },
    /// Owner pressed a write: stage it and show Allow / Cancel.
    Stage(AnswerAction),
    /// Owner pressed Allow on the staged write.
    Allow(AnswerAction),
    /// Owner pressed Cancel on the staged write.
    Cancel(String),
}

fn stage_of(row: &CardRow) -> Option<&str> {
    row.state.get(STATE_KEY_STAGE).and_then(Value::as_str)
}

fn pending_of(row: &CardRow) -> Option<&str> {
    row.state.get(STATE_KEY_PENDING).and_then(Value::as_str)
}

/// "Ask Eoj": what a non-owner sees when they press a write, Allow or Cancel.
pub fn ask_owner(owner_name: &str) -> String {
    format!("Ask {owner_name}. Only they can approve this.")
}

/// The press flow (§4 steps 3–7), before any side effect.
pub fn plan_press(action: &ChannelAction, row: &CardRow, owner_name: &str) -> PressStep {
    let actions = card_actions(&row.envelope);
    let staged = || {
        (stage_of(row) == Some("confirm"))
            .then(|| pending_of(row))
            .flatten()
            .and_then(|id| actions.iter().find(|a| a.id == id))
            .filter(|a| a.kind == AnswerActionKind::Mutation)
            .cloned()
    };
    match action.action_id.as_str() {
        CHANNEL_ACTION_ALLOW | CHANNEL_ACTION_CANCEL if !action.is_owner => {
            PressStep::Tell(ask_owner(owner_name))
        }
        CHANNEL_ACTION_ALLOW => match staged() {
            Some(a) => PressStep::Allow(a),
            None => PressStep::Tell(STALE_NOTE.into()),
        },
        CHANNEL_ACTION_CANCEL => match staged() {
            Some(a) => PressStep::Cancel(a.id),
            None => PressStep::Tell(STALE_NOTE.into()),
        },
        CHANNEL_ACTION_SUBMIT => {
            let fields: Vec<String> = action
                .patch
                .iter()
                .flatten()
                .map(|(k, v)| {
                    format!(
                        "{k}: {}",
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string())
                    )
                })
                .collect();
            if fields.is_empty() {
                PressStep::Tell(STALE_NOTE.into())
            } else {
                PressStep::Turn(fields.join("\n"))
            }
        }
        id => {
            let Some(a) = actions.iter().find(|a| a.id == id) else {
                return PressStep::Tell(STALE_NOTE.into());
            };
            if matches!(stage_of(row), Some("running")) {
                return PressStep::Tell("That is already running.".into());
            }
            match a.kind {
                AnswerActionKind::Reply => PressStep::Turn(a.label.clone()),
                AnswerActionKind::Inbox if !action.is_owner => {
                    PressStep::Tell(ask_owner(owner_name))
                }
                AnswerActionKind::Inbox => PressStep::Inbox {
                    note: match a.role {
                        AnswerActionRole::Later => "Snoozed for an hour.".into(),
                        AnswerActionRole::Dismiss => "Dismissed.".into(),
                        _ => format!("{}.", a.label),
                    },
                },
                AnswerActionKind::Mutation if !action.is_owner => {
                    PressStep::Tell(ask_owner(owner_name))
                }
                AnswerActionKind::Mutation => PressStep::Stage(a.clone()),
            }
        }
    }
}

// ---------------------------------------------------------------- private replies

/// A private answer to the person who pressed. Steps 8/9 may register a better one per
/// provider (Teams: a 1:1 message) with [`set_private_reply`].
#[async_trait]
pub trait PrivateReply: Send + Sync {
    async fn tell(&self, acct: &Account, press: &RawPress, text: &str) -> Result<(), String>;
}

static PRIVATE_REPLIES: Lazy<RwLock<HashMap<ChannelProvider, Arc<dyn PrivateReply>>>> =
    Lazy::new(Default::default);

/// Replace the private reply for one provider (steps 8/9).
pub fn set_private_reply(provider: ChannelProvider, reply: Arc<dyn PrivateReply>) {
    if let Ok(mut map) = PRIVATE_REPLIES.write() {
        map.insert(provider, reply);
    }
}

fn private_reply_for(
    provider: ChannelProvider,
    tx: Arc<dyn ChannelTransport>,
) -> Arc<dyn PrivateReply> {
    PRIVATE_REPLIES
        .read()
        .ok()
        .and_then(|m| m.get(&provider).cloned())
        .unwrap_or_else(|| {
            Arc::new(DefaultPrivateReply {
                http: Arc::new(ReqwestSend),
                tx,
            })
        })
}

/// The default private answer per provider (see the module docs).
pub struct DefaultPrivateReply {
    pub http: Arc<dyn HttpSend>,
    pub tx: Arc<dyn ChannelTransport>,
}

#[async_trait]
impl PrivateReply for DefaultPrivateReply {
    async fn tell(&self, acct: &Account, press: &RawPress, text: &str) -> Result<(), String> {
        let req = match &press.reply {
            ReplyHandle::Slack {
                response_url: Some(url),
            } => HttpReq {
                url: url.clone(),
                headers: vec![],
                body: json!({ "response_type": "ephemeral", "replace_original": false, "text": text }),
            },
            ReplyHandle::Discord {
                application_id,
                token,
            } => HttpReq {
                url: format!("https://discord.com/api/v10/webhooks/{application_id}/{token}"),
                headers: vec![],
                body: json!({ "content": text, "flags": 64 }),
            },
            ReplyHandle::Telegram { callback_query_id } => {
                telegram_answer(acct, callback_query_id, Some(text))
            }
            // Teams (until step 9 registers a 1:1 reply), WhatsApp (already 1:1) and a
            // Slack press without a response_url: a text reply in the conversation.
            _ => {
                let out = Outbound {
                    workspace: press.workspace.clone(),
                    channel: press.channel.clone(),
                    thread: press.thread.clone(),
                    text: text.to_string(),
                    identity: None,
                };
                return self
                    .tx
                    .post(&out)
                    .await
                    .map(|_| ())
                    .map_err(|e| format!("{e:?}"));
            }
        };
        let r = self.http.post_json(req).await?;
        if (200..300).contains(&r.status) {
            Ok(())
        } else {
            Err(format!("private reply refused ({})", r.status))
        }
    }
}

/// `answerCallbackQuery`, with `show_alert` when there is something to say.
fn telegram_answer(acct: &Account, callback_query_id: &str, text: Option<&str>) -> HttpReq {
    let token = pick(&acct.secret, "botToken");
    let mut body = json!({ "callback_query_id": callback_query_id });
    if let Some(t) = text.filter(|t| !t.is_empty()) {
        body["text"] = json!(t.chars().take(190).collect::<String>());
        body["show_alert"] = json!(true);
    }
    HttpReq {
        url: format!("https://api.telegram.org/bot{token}/answerCallbackQuery"),
        headers: vec![],
        body,
    }
}

// ---------------------------------------------------------------- run

fn owner_name(conn: &Connection, owner: &str) -> String {
    conn.query_row(
        "SELECT COALESCE(NULLIF(name, ''), email) FROM users WHERE id = ?1",
        params![owner],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()
    .ok()
    .flatten()
    .flatten()
    .and_then(|n| n.split_whitespace().next().map(str::to_string))
    .unwrap_or_else(|| "the owner".to_string())
}

/// Handle one press end to end. Never fails the caller: problems are logged and, where the
/// presser can act on them, told to them privately.
pub async fn run_press(
    st: &Arc<AppState>,
    acct: &Account,
    tx: Arc<dyn ChannelTransport>,
    press: RawPress,
) {
    let replier = private_reply_for(press.provider, tx.clone());
    let binding = crate::channel_gateway::find_binding_for(
        &st.db,
        &acct.owner,
        Some(&acct.id),
        press.provider.as_str(),
        &press.conversation,
    );
    let planned = binding.as_ref().and_then(|b| {
        let conn = st.db.connect().ok()?;
        let is_owner = crate::channel_auth::is_card_owner(
            &conn,
            &acct.id,
            press.provider.as_str(),
            &acct.owner,
            Some(&press.actor.platform_user_id),
        );
        match resolve_press(&conn, &b.id, &b.conversation, &press, is_owner) {
            Ok((action, row)) => {
                let step = plan_press(&action, &row, &owner_name(&conn, &acct.owner));
                Some(Ok((action, row, step)))
            }
            Err(Unresolved::NotOurs) => None,
            Err(Unresolved::Stale) => Some(Err(())),
        }
    });
    let (action, row, step) = match planned {
        None if binding.is_some() => return,
        None | Some(Err(())) => {
            if let Err(e) = replier.tell(acct, &press, STALE_NOTE).await {
                warn!(
                    provider = press.provider.as_str(),
                    "card press: stale-card reply failed: {e}"
                );
            }
            return;
        }
        Some(Ok(p)) => p,
    };
    let b = binding.expect("resolved presses have a binding");
    // Telegram wants exactly one answerCallbackQuery: `Tell` sends it with the text;
    // every other step answers it empty now, before the slower work.
    if let ReplyHandle::Telegram { callback_query_id } = &press.reply {
        if !matches!(step, PressStep::Tell(_)) {
            let _ = ReqwestSend
                .post_json(telegram_answer(acct, callback_query_id, None))
                .await;
        }
    }
    tracing::info!(provider = press.provider.as_str(), card = %action.card_id, action = %action.action_id, owner = action.is_owner, "channel card press");
    let outcome = match step {
        PressStep::Tell(text) => replier.tell(acct, &press, &text).await,
        PressStep::Turn(text) => reply_turn(st, acct, tx.clone(), &b, &press, text).await,
        PressStep::Inbox { note } => {
            let mut state = row.state.clone();
            state.insert(STATE_KEY_STAGE.into(), json!("done"));
            state.insert(STATE_KEY_NOTE.into(), json!(note));
            rerender(st, tx.as_ref(), &b, &row, &press.message_id, state).await
        }
        PressStep::Stage(a) => stage(st, tx.as_ref(), &b, &row, &press.message_id, &a).await,
        PressStep::Allow(a) => allow(st, tx.as_ref(), &b, &row, &press.message_id, &a).await,
        PressStep::Cancel(id) => cancel(st, tx.as_ref(), &b, &row, &press.message_id, &id).await,
    };
    if let Err(e) = outcome {
        warn!(provider = press.provider.as_str(), card = %action.card_id, "card press failed: {e}");
    }
}

/// A reply press runs as an inbound message: same binding, allowlist, dedupe and turn queue.
async fn reply_turn(
    st: &Arc<AppState>,
    acct: &Account,
    tx: Arc<dyn ChannelTransport>,
    b: &BindingRow,
    press: &RawPress,
    text: String,
) -> Result<(), String> {
    let id = format!("press:{}:{}", press.callback, press.press_id);
    let e = Inbound {
        kind: InboundKind::Message,
        workspace: press.workspace.clone().or_else(|| b.workspace.clone()),
        channel: press.channel.clone(),
        conversation: b.conversation.clone(),
        thread: press.thread.clone().or_else(|| b.external_thread.clone()),
        remote_id: id.clone(),
        message_id: id,
        text: Some(text),
        user: Some(press.actor.platform_user_id.clone()),
        reaction: None,
        added: None,
        cursor: None,
        own: false,
    };
    let (turns, failed) =
        crate::channel_transports::accept_events(st, acct, tx, vec![e], Default::default()).await;
    crate::channel_transports::run_turns(st, turns).await;
    failed.map_or(Ok(()), Err)
}

/// Compile the card with `state` and show it (edit, or a follow-up on WhatsApp). A compile
/// failure posts the note as text so the presser still sees the result.
async fn rerender(
    st: &Arc<AppState>,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    row: &CardRow,
    message_id: &str,
    state: Map<String, Value>,
) -> Result<(), String> {
    let provider = ChannelProvider::parse(&row.provider).ok_or("unknown card provider")?;
    match crate::channel_cards::compile_card(provider, &row.envelope, Some(state.clone()), None)
        .await
    {
        Ok(mut render) => {
            // Keep the runtime's own keys even if the compiler drops them.
            for (k, v) in &state {
                if k.starts_with("$ca_") {
                    render.state.insert(k.clone(), v.clone());
                }
            }
            if state.get(STATE_KEY_PENDING).is_none() {
                render.state.remove(STATE_KEY_PENDING);
            }
            let card = crate::channel_cards::ChannelCard {
                card_id: row.card_id.clone(),
                provider,
                envelope: row.envelope.clone(),
                render,
                prose: String::new(),
                follow_up: false,
            };
            crate::channel_gateway::deliver_card_update(&st.db, tx, b, &card, message_id)
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}"))
        }
        Err(e) => {
            save_state(st, &row.card_id, &state);
            let note = state
                .get(STATE_KEY_NOTE)
                .and_then(Value::as_str)
                .unwrap_or_default();
            if note.is_empty() {
                return Err(e.to_string());
            }
            let out = Outbound {
                workspace: b.workspace.clone(),
                channel: b.channel.clone().unwrap_or_default(),
                thread: b.external_thread.clone(),
                text: note.to_string(),
                identity: None,
            };
            tx.post(&out)
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}"))
        }
    }
}

/// Store `$state` when no re-render happened (compile failed), so the next press sees it.
fn save_state(st: &Arc<AppState>, card_id: &str, state: &Map<String, Value>) {
    if let Ok(conn) = st.db.connect() {
        let _ = conn.execute(
            "UPDATE channel_cards SET state = ?1, updated_at = ?2 WHERE card_id = ?3",
            params![
                Value::Object(state.clone()).to_string(),
                chrono::Utc::now().to_rfc3339(),
                card_id
            ],
        );
    }
}

/// The gateway approval correlation id for one card write.
pub fn stage_correlation(card_id: &str, action_id: &str) -> String {
    format!("ca:{card_id}:{action_id}")
}

/// Pin the staged write's inbox `contentHash` on the card's action (contract: set by the
/// runtime when it stages the write, never by the model).
fn pin_content_hash(
    conn: &Connection,
    row: &CardRow,
    action_id: &str,
    hash: &str,
) -> rusqlite::Result<Value> {
    let mut envelope = row.envelope.clone();
    if let Some(list) = envelope.get_mut("actions").and_then(Value::as_array_mut) {
        for a in list
            .iter_mut()
            .filter(|a| a["id"].as_str() == Some(action_id))
        {
            a["contentHash"] = json!(hash);
        }
    }
    conn.execute(
        "UPDATE channel_cards SET envelope = ?1, updated_at = ?2 WHERE card_id = ?3",
        params![
            envelope.to_string(),
            chrono::Utc::now().to_rfc3339(),
            row.card_id
        ],
    )?;
    Ok(envelope)
}

/// The inbox item for a staged approval, as `GET /inbox` shows it.
fn inbox_item(conn: &Connection, owner: &str, approval_id: &str) -> Option<Value> {
    let want = format!("approval:{approval_id}");
    crate::inbox_needs::collect(conn, owner, crate::inbox_needs::DEFAULT_UNANSWERED_MINUTES)
        .ok()?
        .into_iter()
        .find(|it| it["id"].as_str() == Some(want.as_str()))
}

/// Owner pressed a write: stage it as a gateway approval, pin its `contentHash`, re-render
/// with Allow / Cancel.
async fn stage(
    st: &Arc<AppState>,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    row: &CardRow,
    message_id: &str,
    a: &AnswerAction,
) -> Result<(), String> {
    let (server, tool) = (
        a.server_id.clone().ok_or("mutation without serverId")?,
        a.tool.clone().ok_or("mutation without tool")?,
    );
    let corr = stage_correlation(&row.card_id, &a.id);
    let envelope = {
        let conn = st.db.connect().map_err(|e| e.to_string())?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM gateway_approvals WHERE owner = ?1 AND correlation_id = ?2 AND state = 'pending' ORDER BY created_at DESC LIMIT 1",
                params![b.owner, corr],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let aid = match existing {
            Some(id) => id,
            None => {
                let (bot_id, generation, session_id): (String, i64, String) = conn
                    .query_row(
                        "SELECT t.bot_id, COALESCE(s.generation, 1), COALESCE(s.session_id, '') FROM bot_threads t
                         LEFT JOIN bot_thread_sessions s ON s.thread_id = t.id
                         WHERE t.id = ?1 ORDER BY s.generation DESC LIMIT 1",
                        params![b.thread_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .map_err(|e| format!("card thread: {e}"))?;
                let cx = crate::gateway_runner::Cx {
                    owner: b.owner.clone(),
                    thread_id: b.thread_id.clone(),
                    bot_id,
                    generation,
                    session_id,
                    exec: json!({ "vendor": b.provider }),
                };
                let detail = json!({
                    "source": "channel_card",
                    "provider": b.provider,
                    "cardId": row.card_id,
                    "actionId": a.id,
                    "label": a.label,
                    "serverId": server,
                    "tool": tool,
                    "args": a.args.clone().map(Value::Object).unwrap_or_else(|| json!({})),
                });
                crate::gateway_runner::create_approval(
                    &st.db,
                    &cx,
                    "tool",
                    &format!("{server}.{tool}"),
                    None,
                    detail,
                    Some(&corr),
                )
                .map_err(|e| e.message)?
            }
        };
        let hash = inbox_item(&conn, &b.owner, &aid)
            .and_then(|it| it["contentHash"].as_str().map(str::to_string))
            .ok_or("the staged write is not in the inbox")?;
        pin_content_hash(&conn, row, &a.id, &hash).map_err(|e| e.to_string())?
    };
    let mut state = row.state.clone();
    state.insert(STATE_KEY_PENDING.into(), json!(a.id));
    state.insert(STATE_KEY_STAGE.into(), json!("confirm"));
    state.remove(STATE_KEY_NOTE);
    let row = CardRow {
        envelope,
        ..row.clone()
    };
    rerender(st, tx, b, &row, message_id, state).await
}

/// Allow: the inbox approve path pinned by `contentHash`, then the write, then the result.
async fn allow(
    st: &Arc<AppState>,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    row: &CardRow,
    message_id: &str,
    a: &AnswerAction,
) -> Result<(), String> {
    let mut state = row.state.clone();
    let result = approve_and_run(st, &b.owner, &row.card_id, a).await;
    let (stage, note) = match &result {
        Ok(note) => ("done", note.clone()),
        Err(note) => ("failed", note.clone()),
    };
    state.insert(STATE_KEY_STAGE.into(), json!(stage));
    state.insert(STATE_KEY_NOTE.into(), json!(note));
    state.remove(STATE_KEY_PENDING);
    rerender(st, tx, b, row, message_id, state).await
}

/// `Ok(note)` when the write ran, `Err(note)` with the one-line reason otherwise.
async fn approve_and_run(
    st: &Arc<AppState>,
    owner: &str,
    card_id: &str,
    a: &AnswerAction,
) -> Result<String, String> {
    let corr = stage_correlation(card_id, &a.id);
    let (aid, item) = {
        let conn = st.db.connect().map_err(|e| e.to_string())?;
        let aid: Option<String> = conn
            .query_row(
                "SELECT id FROM gateway_approvals WHERE owner = ?1 AND correlation_id = ?2 AND state = 'pending' ORDER BY created_at DESC LIMIT 1",
                params![owner, corr],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let aid = aid.ok_or_else(|| STALE_NOTE.to_string())?;
        let item = inbox_item(&conn, owner, &aid);
        (aid, item)
    };
    // Same check as `POST /inbox/:id/approve` with contentHash: what the owner saw is what runs.
    let Some(item) = item else {
        return Err("This was already answered in Allternit.".into());
    };
    if a.content_hash.is_none() || item["contentHash"].as_str() != a.content_hash.as_deref() {
        return Err("This changed since you saw it. Press it again to review.".into());
    }
    let aai = crate::gateway_runner::transport(st);
    // The verified owner identity pressed Allow on a signed webhook: the person's act, as for
    // Factory approvals answered on a channel (`factory_approvals_channels::handle_answer`).
    crate::gateway_runner::respond_approval(
        &st.db,
        aai.as_ref(),
        owner,
        &aid,
        "approve",
        ("user", owner),
        &crate::authority::adapters::Gate::Person,
    )
    .await
    .map_err(|e| format!("Not approved: {}", e.message))?;
    let (server, tool) = (
        a.server_id.as_deref().unwrap_or(""),
        a.tool.as_deref().unwrap_or(""),
    );
    let args = a
        .args
        .clone()
        .map(Value::Object)
        .unwrap_or_else(|| json!({}));
    // The kernel check in the dispatcher still applies to the call itself.
    let ctx = crate::authority::check::CheckCtx::new(st.db.clone(), owner, None);
    match st
        .mcp_dispatcher
        .dispatch_call(&ctx, &format!("{server}.{tool}"), args)
        .await
    {
        Ok(_) => Ok(format!("Done: {}.", a.label)),
        Err(e) => {
            let first: String = e
                .lines()
                .next()
                .unwrap_or("unknown error")
                .chars()
                .take(160)
                .collect();
            Err(format!(
                "Approved, but it didn't run ({first}). Open it in Allternit."
            ))
        }
    }
}

/// Cancel: deny the staged approval and show the original card again.
async fn cancel(
    st: &Arc<AppState>,
    tx: &dyn ChannelTransport,
    b: &BindingRow,
    row: &CardRow,
    message_id: &str,
    action_id: &str,
) -> Result<(), String> {
    let corr = stage_correlation(&row.card_id, action_id);
    let aid: Option<String> = st.db.connect().ok().and_then(|c| {
        c.query_row(
            "SELECT id FROM gateway_approvals WHERE owner = ?1 AND correlation_id = ?2 AND state = 'pending' ORDER BY created_at DESC LIMIT 1",
            params![b.owner, corr],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    });
    if let Some(aid) = aid {
        let aai = crate::gateway_runner::transport(st);
        if let Err(e) = crate::gateway_runner::respond_approval(
            &st.db,
            aai.as_ref(),
            &b.owner,
            &aid,
            "deny",
            ("user", &b.owner),
            &crate::authority::adapters::Gate::Person,
        )
        .await
        {
            warn!(approval = %aid, "card cancel: deny failed: {}", e.message);
        }
    }
    let mut state = row.state.clone();
    state.insert(STATE_KEY_STAGE.into(), json!("cancelled"));
    state.remove(STATE_KEY_PENDING);
    state.remove(STATE_KEY_NOTE);
    rerender(st, tx, b, row, message_id, state).await
}

/// The callback token for an envelope action index (`0`–`3`); Allow / Cancel use
/// `answer_contract::CALLBACK_TOKEN_ALLOW` / `CALLBACK_TOKEN_CANCEL`.
pub fn token_for_index(i: usize) -> Option<String> {
    (i < answer_contract::MAX_ACTIONS).then(|| i.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel_cards::{insert_card, new_card_id, set_message_id, ChannelCard};
    use crate::db::DbHandle;

    const ENVELOPE: &str = r#"{"version":1,"template":"plan","title":"ALT-218 needs an owner","data":{"items":["Assign Dana Kim"]},
        "actions":[
          {"id":"apply","label":"Apply changes","role":"primary","kind":"mutation","serverId":"linear","tool":"update_issue","args":{"id":"ALT-218","assignee":"dana"}},
          {"id":"why","label":"Why Dana?","role":"edit","kind":"reply"},
          {"id":"later","label":"Later","role":"later","kind":"inbox"}
        ]}"#;

    fn envelope() -> Value {
        answer_contract::validate(ENVELOPE).expect("test envelope must validate")
    }

    fn render() -> answer_contract::ChannelCardRenderOutput {
        answer_contract::ChannelCardRenderOutput {
            output: json!({}),
            text: "ALT-218 needs an owner".into(),
            action_map: Map::new(),
            charts: vec![],
            forms: Map::new(),
            state: Map::new(),
            lang_source: "root = Root([])".into(),
        }
    }

    /// A stored Slack card posted as message `1700000100.000001`.
    fn stored_card(conn: &Connection) -> String {
        let card = ChannelCard {
            card_id: new_card_id(),
            provider: ChannelProvider::Slack,
            envelope: envelope(),
            render: render(),
            prose: String::new(),
            follow_up: false,
        };
        insert_card(conn, "b-1", "slack:C1:1700000000.000100", None, &card).unwrap();
        set_message_id(conn, &card.card_id, "1700000100.000001").unwrap();
        card.card_id
    }

    fn slack_payload(action_id: &str) -> Value {
        json!({
            "type": "block_actions",
            "team": { "id": "T1", "domain": "acme" },
            "user": { "id": "U2", "username": "dana", "name": "dana", "team_id": "T1" },
            "api_app_id": "A1",
            "trigger_id": "123.456.abc",
            "container": { "type": "message", "message_ts": "1700000100.000001", "channel_id": "C1", "is_ephemeral": false },
            "channel": { "id": "C1", "name": "ops" },
            "message": { "type": "message", "ts": "1700000100.000001", "thread_ts": "1700000000.000100", "text": "ALT-218 needs an owner" },
            "response_url": "https://hooks.slack.com/actions/T1/1/abc",
            "actions": [{ "action_id": action_id, "block_id": "b1", "type": "button", "text": { "type": "plain_text", "text": "Apply changes" }, "value": "0", "action_ts": "1700000200.000300" }]
        })
    }

    fn press(callback: &str) -> RawPress {
        let mut p = parse_slack_block_actions(&slack_payload(callback)).expect("slack press");
        p.callback = callback.to_string();
        p
    }

    #[test]
    fn callback_ids_round_trip_inside_telegrams_64_bytes() {
        let id = new_card_id();
        for token in ["0", "1", "2", "3", "y", "x", "s"] {
            let cb = answer_contract::channel_callback_id(&id, token);
            assert!(
                cb.len() <= answer_contract::TELEGRAM_CALLBACK_MAX_BYTES,
                "{cb}"
            );
            let (card8, t) = answer_contract::parse_channel_callback_id(&cb).unwrap();
            assert_eq!(card8, answer_contract::card_id_prefix(&id));
            assert_eq!(t, token);
        }
        assert_eq!(token_for_index(2).as_deref(), Some("2"));
        assert_eq!(token_for_index(4), None);
        // Factory approval buttons keep their own path.
        assert!(answer_contract::parse_channel_callback_id("fa:ap1:a:123456").is_none());
    }

    #[test]
    fn slack_block_actions_parse_from_the_form_body() {
        let payload = slack_payload("ca:0a1b2c3d:0");
        let form = format!("payload={}", urlencoding::encode(&payload.to_string()));
        let back = slack_form_payload(form.as_bytes()).expect("form payload");
        let p = parse_slack_block_actions(&back).expect("press");
        assert_eq!(p.provider, ChannelProvider::Slack);
        assert_eq!(p.conversation, "slack:C1:1700000000.000100");
        assert_eq!(p.message_id, "1700000100.000001");
        assert_eq!(p.callback, "ca:0a1b2c3d:0");
        assert_eq!(p.press_id, "1700000200.000300");
        assert_eq!(p.actor.platform_user_id, "U2");
        assert_eq!(
            p.reply,
            ReplyHandle::Slack {
                response_url: Some("https://hooks.slack.com/actions/T1/1/abc".into())
            }
        );
        // Not ours: a different action id, or another interactivity type.
        assert!(parse_slack_block_actions(&slack_payload("approve_btn")).is_none());
        assert!(parse_slack_block_actions(&json!({ "type": "view_submission" })).is_none());
    }

    #[test]
    fn discord_component_interactions_parse_and_defer() {
        let p = json!({
            "id": "1180000000000000001", "application_id": "1170000000000000000", "type": 3,
            "token": "aW50ZXJhY3Rpb24tdG9rZW4", "version": 1, "guild_id": "1100", "channel_id": "1200",
            "member": { "user": { "id": "1300", "username": "dana", "global_name": "Dana" }, "roles": [] },
            "message": { "id": "1400", "channel_id": "1200", "content": "" },
            "data": { "custom_id": "ca:0a1b2c3d:y", "component_type": 2 }
        });
        let press = parse_discord_component(&p).expect("press");
        assert_eq!(press.conversation, "discord:1200");
        assert_eq!(press.message_id, "1400");
        assert_eq!(press.callback, "ca:0a1b2c3d:y");
        assert_eq!(press.actor.platform_user_id, "1300");
        assert_eq!(press.actor.name.as_deref(), Some("Dana"));
        assert!(
            matches!(press.reply, ReplyHandle::Discord { ref application_id, .. } if application_id == "1170000000000000000")
        );
        assert_eq!(discord_ack(), json!({ "type": 6 }));
        // A slash command (type 2) is not a press; neither is a non-ca custom id.
        let mut cmd = p.clone();
        cmd["type"] = json!(2);
        assert!(parse_discord_component(&cmd).is_none());
        let mut other = p;
        other["data"]["custom_id"] = json!("menu:1");
        assert!(parse_discord_component(&other).is_none());
    }

    #[test]
    fn teams_execute_and_submit_parse_with_the_patch() {
        let execute = json!({
            "type": "invoke", "name": "adaptiveCard/action", "id": "f:inv-1",
            "serviceUrl": "https://smba.trafficmanager.net/amer/",
            "from": { "id": "29:dana", "name": "Dana Kim", "aadObjectId": "aad-1" },
            "conversation": { "id": "a:conv-1", "conversationType": "channel" },
            "replyToId": "1700000100001",
            "value": { "action": { "type": "Action.Execute", "verb": "ca", "data": { "ca": "ca:0a1b2c3d:s", "note": "ship it" } } }
        });
        let p = parse_teams_action(&execute).expect("execute press");
        assert_eq!(p.conversation, "teams:a:conv-1");
        assert_eq!(p.message_id, "1700000100001");
        assert_eq!(p.callback, "ca:0a1b2c3d:s");
        assert_eq!(
            p.patch.as_ref().and_then(|m| m.get("note")),
            Some(&json!("ship it"))
        );
        assert_eq!(teams_ack(&execute)["statusCode"], 200);
        let submit = json!({
            "type": "message", "id": "1700000200002", "serviceUrl": "https://smba.trafficmanager.net/amer/",
            "from": { "id": "29:dana", "name": "Dana Kim" }, "conversation": { "id": "a:conv-1" },
            "replyToId": "1700000100001", "value": { "ca": "ca:0a1b2c3d:1" }
        });
        let p = parse_teams_action(&submit).expect("submit press");
        assert_eq!(p.callback, "ca:0a1b2c3d:1");
        assert_eq!(p.patch, None);
        assert_eq!(teams_ack(&submit), json!({}));
        // A normal message is not a press.
        assert!(parse_teams_action(
            &json!({ "type": "message", "text": "hi", "id": "1", "conversation": { "id": "c" } })
        )
        .is_none());
    }

    #[test]
    fn telegram_ca_callbacks_parse_and_fa_ones_do_not() {
        let u = json!({
            "update_id": 9001,
            "callback_query": {
                "id": "4382bfdwdsb323b2d9", "chat_instance": "-123",
                "from": { "id": 4242, "is_bot": false, "first_name": "Dana", "username": "dana" },
                "message": { "message_id": 77, "chat": { "id": -100555, "type": "supergroup" }, "date": 1700000000, "text": "ALT-218" },
                "data": "ca:0a1b2c3d:x"
            }
        });
        let p = parse_telegram_callback(&u).expect("press");
        assert_eq!(p.conversation, "telegram:-100555");
        assert_eq!(p.message_id, "-100555:77");
        assert_eq!(p.actor.platform_user_id, "4242");
        assert!(telegram_is_press(&u));
        let mut fa = u;
        fa["callback_query"]["data"] = json!("fa:ap1:a:123456");
        assert!(parse_telegram_callback(&fa).is_none());
        assert!(crate::factory_approvals_channels::telegram_is_factory(&fa));
    }

    #[test]
    fn whatsapp_button_replies_point_at_the_card_message() {
        let p = json!({ "object": "whatsapp_business_account", "entry": [{ "id": "WABA1", "changes": [{ "field": "messages", "value": {
            "messaging_product": "whatsapp",
            "metadata": { "display_phone_number": "15550001111", "phone_number_id": "PN1" },
            "contacts": [{ "profile": { "name": "Dana" }, "wa_id": "15557654321" }],
            "messages": [
                { "context": { "from": "15550001111", "id": "wamid.CARD" }, "from": "15557654321", "id": "wamid.PRESS", "timestamp": "1700000300",
                  "type": "interactive", "interactive": { "type": "button_reply", "button_reply": { "id": "ca:0a1b2c3d:0", "title": "Apply changes" } } },
                { "from": "15557654321", "id": "wamid.TEXT", "timestamp": "1700000301", "type": "text", "text": { "body": "hi" } }
            ]
        } }] }] });
        let presses = parse_whatsapp_buttons(&p);
        assert_eq!(presses.len(), 1);
        let p0 = &presses[0];
        assert_eq!(p0.conversation, "whatsapp:PN1:15557654321");
        assert_eq!(p0.message_id, "wamid.CARD");
        assert_eq!(p0.press_id, "wamid.PRESS");
        assert_eq!(p0.actor.name.as_deref(), Some("Dana"));
        // The text message is left for the normal inbound path.
        assert_eq!(crate::channel_transports::whatsapp_normalize(&p).len(), 1);
    }

    #[test]
    fn a_press_resolves_to_its_card_and_a_stale_one_does_not() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let card_id = stored_card(&conn);
        let cb = answer_contract::channel_callback_id(&card_id, "0");
        let (action, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&cb),
            true,
        )
        .expect("resolves");
        assert_eq!(action.card_id, card_id);
        assert_eq!(action.action_id, "apply");
        assert!(action.is_owner && action.is_supported());
        assert_eq!(row.card_id, card_id);
        // A button from another card on the same message: stale.
        let other = answer_contract::channel_callback_id(&new_card_id(), "0");
        assert_eq!(
            resolve_press(
                &conn,
                "b-1",
                "slack:C1:1700000000.000100",
                &press(&other),
                true
            )
            .unwrap_err(),
            Unresolved::Stale
        );
        // A token the card has no action for: stale.
        let missing = answer_contract::channel_callback_id(&card_id, "3");
        assert_eq!(
            resolve_press(
                &conn,
                "b-1",
                "slack:C1:1700000000.000100",
                &press(&missing),
                true
            )
            .unwrap_err(),
            Unresolved::Stale
        );
        // No card behind that message (another conversation): stale.
        assert_eq!(
            resolve_press(&conn, "b-1", "slack:C9:1", &press(&cb), true).unwrap_err(),
            Unresolved::Stale
        );
        // Allow on a card that isn't waiting for it: "This card has changed".
        let allow = answer_contract::channel_callback_id(&card_id, "y");
        let (a, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&allow),
            true,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &row, "Eoj"),
            PressStep::Tell(STALE_NOTE.into())
        );
    }

    #[test]
    fn a_non_owner_is_told_to_ask_the_owner_and_the_owner_gets_allow() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let card_id = stored_card(&conn);
        let write = answer_contract::channel_callback_id(&card_id, "0");
        // Owner identity: U1 verified on acct-1; U2 is someone else in the channel.
        conn.execute(
            "INSERT INTO factory_owner_identities (account_id, channel, owner, identity, verified_at) VALUES ('acct-1', 'slack', 'user-a', 'U1', '2026-12-01T00:00:00Z')",
            [],
        )
        .unwrap();
        assert!(crate::channel_auth::is_card_owner(
            &conn,
            "acct-1",
            "slack",
            "user-a",
            Some("U1")
        ));
        assert!(!crate::channel_auth::is_card_owner(
            &conn,
            "acct-1",
            "slack",
            "user-a",
            Some("U2")
        ));
        assert!(!crate::channel_auth::is_card_owner(
            &conn,
            "acct-2",
            "slack",
            "user-a",
            Some("U1")
        ));

        let (a, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&write),
            false,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &row, "Eoj"),
            PressStep::Tell(ask_owner("Eoj"))
        );
        let (a, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&write),
            true,
        )
        .unwrap();
        assert!(matches!(plan_press(&a, &row, "Eoj"), PressStep::Stage(ref w) if w.id == "apply"));

        // A reply press is anyone's (the allowlist is checked on the inbound path).
        let reply = answer_contract::channel_callback_id(&card_id, "1");
        let (a, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&reply),
            false,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &row, "Eoj"),
            PressStep::Turn("Why Dana?".into())
        );
        // An inbox press is the owner's.
        let later = answer_contract::channel_callback_id(&card_id, "2");
        let (a, row) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&later),
            false,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &row, "Eoj"),
            PressStep::Tell(ask_owner("Eoj"))
        );

        // Once staged, Allow and Cancel are the owner's too.
        let mut staged = row.clone();
        staged
            .state
            .insert(STATE_KEY_PENDING.into(), json!("apply"));
        staged
            .state
            .insert(STATE_KEY_STAGE.into(), json!("confirm"));
        let allow = answer_contract::channel_callback_id(&card_id, "y");
        let (mut a, _) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&allow),
            false,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &staged, "Eoj"),
            PressStep::Tell(ask_owner("Eoj"))
        );
        a.is_owner = true;
        assert!(
            matches!(plan_press(&a, &staged, "Eoj"), PressStep::Allow(ref w) if w.id == "apply")
        );
        let cancel = answer_contract::channel_callback_id(&card_id, "x");
        let (a, _) = resolve_press(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            &press(&cancel),
            true,
        )
        .unwrap();
        assert_eq!(
            plan_press(&a, &staged, "Eoj"),
            PressStep::Cancel("apply".into())
        );
    }

    #[test]
    fn pinning_the_content_hash_touches_only_that_action() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let card_id = stored_card(&conn);
        let row = crate::channel_cards::card_by_id(&conn, &card_id).unwrap();
        let env = pin_content_hash(&conn, &row, "apply", "h-123").unwrap();
        let actions = card_actions(&env);
        assert_eq!(actions[0].content_hash.as_deref(), Some("h-123"));
        assert_eq!(actions[1].content_hash, None);
        let stored = crate::channel_cards::card_by_id(&conn, &card_id).unwrap();
        assert_eq!(
            card_actions(&stored.envelope)[0].content_hash.as_deref(),
            Some("h-123")
        );
        assert_eq!(
            stage_correlation(&card_id, "apply"),
            format!("ca:{card_id}:apply")
        );
    }
}
