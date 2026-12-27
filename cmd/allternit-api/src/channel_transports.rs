//! Teams, Discord and WhatsApp behind [`ChannelTransport`] (Piece C), plus the
//! generic channel webhook and the WhatsApp "Muse control lane".
//!
//! Everything platform-specific is split into pure functions (verify,
//! normalize, build the outbound request, parse its response) so it is tested
//! offline against each platform's documented payload shapes. The only I/O is
//! the injected [`HttpSend`]. Secrets come from `provider_account_bindings`
//! sealed `secret_ref` (JSON object per provider), never from Bot records:
//!
//! * teams:    `{ securityToken, accessToken }` (outgoing-webhook HMAC + static bearer) or `{ appId, appPassword }` (Bot Framework JWT in, client-credentials token out; see `teams_auth`)
//! * discord:  `{ publicKey, webhookUrl }`        (Ed25519 interactions key + channel webhook)
//! * whatsapp: `{ appSecret, verifyToken, accessToken, phoneNumberId }`
//! * telegram: `{ botToken, webhookSecret, botUsername }` (setWebhook `secret_token` in, Bot API `sendMessage` out)

use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use hmac::{Hmac, Mac};
use rusqlite::params;
use serde_json::{json, Value};
use sha2::Sha256;
use tracing::warn;

use crate::channel_gateway::*;
use crate::db::DbHandle;
use crate::gateway_runner::{AaiError, AaiTransport};
use crate::AppState;

type HmacSha256 = Hmac<Sha256>;

pub const PROVIDERS: [&str; 7] = ["slack", "teams", "discord", "whatsapp", "telegram", "whatsapp-personal", "sms"];

// ---------------------------------------------------------------- http seam

#[derive(Debug, Clone)]
pub struct HttpReq {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

#[derive(Debug, Clone)]
pub struct HttpResp {
    pub status: u16,
    pub body: Value,
}

#[async_trait]
pub trait HttpSend: Send + Sync {
    /// `Err` = the request may not have reached the platform (timeout, connection).
    async fn post_json(&self, req: HttpReq) -> Result<HttpResp, String>;
    /// GET a JSON document (OpenID metadata, JWKS).
    async fn get_json(&self, _url: &str) -> Result<HttpResp, String> {
        Err("GET is not supported by this transport".into())
    }
    /// POST `application/x-www-form-urlencoded` (OAuth token endpoints).
    async fn post_form(&self, _url: &str, _form: Vec<(String, String)>) -> Result<HttpResp, String> {
        Err("form POST is not supported by this transport".into())
    }
    /// GET raw bytes, reading at most `limit` (a platform's file download). `(status, body)`.
    async fn get_bytes(&self, _url: &str, _headers: Vec<(String, String)>, _limit: usize) -> Result<(u16, Vec<u8>), String> {
        Err("file download is not supported by this transport".into())
    }
    /// POST `multipart/form-data`: the text `fields` and one file part named `file_field` (Telegram uploads).
    async fn post_multipart(&self, _url: &str, _fields: Vec<(String, String)>, _file_field: &str, _file: &crate::channel_files::ChannelFile) -> Result<HttpResp, String> {
        Err("file upload is not supported by this transport".into())
    }
}

pub struct ReqwestSend;

/// Client for one outbound transport call. Several of these URLs are
/// tenant-supplied (Discord webhookUrl) or come from inbound activities (Teams
/// serviceUrl), so every call goes through the shared egress guard: no literal
/// loopback/private/link-local host, names resolved once by
/// `PublicOnlyResolver`, and no redirects.
fn guarded_client(url: &str) -> Result<reqwest::Client, String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "blocked: not a valid URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("blocked: only http(s) destinations are allowed".into());
    }
    let host = parsed.host_str().ok_or_else(|| "blocked: URL has no host".to_string())?;
    if allternit_factory_engine::egress::host_is_forbidden_literal(host) {
        return Err("blocked non-public destination".into());
    }
    reqwest::Client::builder()
        .dns_resolver(Arc::new(allternit_factory_engine::egress::PublicOnlyResolver))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

/// How [`ReqwestSend::post_json`] starts its error when no connection was made, so nothing was sent.
pub const NOT_CONNECTED: &str = "not connected: ";

#[async_trait]
impl HttpSend for ReqwestSend {
    async fn post_json(&self, req: HttpReq) -> Result<HttpResp, String> {
        // A post that carries files (cloud relays them to the platform) needs longer than a text one.
        let secs = if req.body.get("files").is_some() || req.body.get("dataBase64").is_some() { 60 } else { 15 };
        let mut r = guarded_client(&req.url)?.post(&req.url).timeout(std::time::Duration::from_secs(secs)).json(&req.body);
        for (k, v) in &req.headers {
            r = r.header(k, v);
        }
        let resp = r.send().await.map_err(|e| if e.is_connect() { format!("{NOT_CONNECTED}{e}") } else { e.to_string() })?;
        let status = resp.status().as_u16();
        let retry_after = retry_after_header(resp.headers());
        let body = resp.json::<Value>().await.unwrap_or(Value::Null);
        Ok(HttpResp { status, body: with_retry_after(status, body, retry_after) })
    }
    async fn get_json(&self, url: &str) -> Result<HttpResp, String> {
        let resp = guarded_client(url)?.get(url).timeout(std::time::Duration::from_secs(15)).send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok(HttpResp { status, body: resp.json::<Value>().await.unwrap_or(Value::Null) })
    }
    async fn get_bytes(&self, url: &str, headers: Vec<(String, String)>, limit: usize) -> Result<(u16, Vec<u8>), String> {
        let mut req = guarded_client(url)?.get(url).timeout(std::time::Duration::from_secs(60));
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        let mut resp = req.send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let mut out = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            if out.len() + chunk.len() > limit {
                return Err("too_large".into());
            }
            out.extend_from_slice(&chunk);
        }
        Ok((status, out))
    }
    async fn post_form(&self, url: &str, form: Vec<(String, String)>) -> Result<HttpResp, String> {
        let resp = guarded_client(url)?.post(url).timeout(std::time::Duration::from_secs(15)).form(&form).send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok(HttpResp { status, body: resp.json::<Value>().await.unwrap_or(Value::Null) })
    }
    async fn post_multipart(&self, url: &str, fields: Vec<(String, String)>, file_field: &str, file: &crate::channel_files::ChannelFile) -> Result<HttpResp, String> {
        let (content_type, body) = crate::channel_files::multipart(&fields, file_field, file);
        let resp = guarded_client(url)?.post(url).timeout(std::time::Duration::from_secs(60)).header("content-type", content_type).body(body).send().await.map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok(HttpResp { status, body: resp.json::<Value>().await.unwrap_or(Value::Null) })
    }
}

/// A cloud relay's 503 that means "this channel isn't set up here" (definite),
/// as opposed to an outage (uncertain).
pub(crate) fn not_configured(body: &Value) -> bool {
    body.get("error").and_then(Value::as_str).is_some_and(|e| e.ends_with("_not_configured"))
}

/// A `Retry-After` header in seconds (the HTTP-date form is ignored).
pub(crate) fn retry_after_header(h: &reqwest::header::HeaderMap) -> Option<u64> {
    h.get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok())
}

/// HttpResp carries no headers, so a 429's `Retry-After` header rides in the
/// body as `retryAfter` (unless the body already says how long), where
/// [`PostError::rate_limited`] reads it.
pub(crate) fn with_retry_after(status: u16, mut body: Value, secs: Option<u64>) -> Value {
    if let (429, Some(secs)) = (status, secs) {
        match &mut body {
            Value::Object(m) if !m.contains_key("retry_after") && !m.contains_key("retryAfter") && m.get("parameters").and_then(|p| p.get("retry_after")).is_none() => {
                m.insert("retryAfter".into(), json!(secs));
            }
            Value::Null => body = json!({ "retryAfter": secs }),
            _ => {}
        }
    }
    body
}

/// Definite vs uncertain outcome of a platform reply.
fn judge(resp: Result<HttpResp, String>, id_of: impl Fn(&Value) -> Option<String>) -> Result<String, PostError> {
    let r = resp.map_err(PostError::Uncertain)?;
    match r.status {
        200..=299 => id_of(&r.body).ok_or_else(|| PostError::Uncertain("the platform accepted the post but returned no message id".into())),
        500..=599 => Err(PostError::Uncertain(format!("platform returned {}", r.status))),
        429 => Err(PostError::rate_limited(&r.body)),
        s => Err(PostError::Rejected(format!("platform returned {s}: {}", r.body))),
    }
}

fn hdr<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    h.get(k).and_then(|v| v.to_str().ok())
}

fn s_of(v: &Value, ptr: &str) -> Option<String> {
    v.pointer(ptr).and_then(|x| x.as_str().map(str::to_string).or_else(|| x.as_i64().map(|n| n.to_string())))
}

/// A secret field: `key` from a JSON object secret, else the raw string.
pub(crate) fn pick(secret: &str, key: &str) -> String {
    serde_json::from_str::<Value>(secret).ok().and_then(|v| v.get(key).and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| if secret.trim_start().starts_with('{') { String::new() } else { secret.to_string() })
}

fn exact(requested: Option<&str>, own: Option<&str>) -> Identity {
    Identity { id: requested.map(str::to_string), exact: requested.is_none() || requested == own }
}

fn relay_text(out: &Outbound, relayed: bool) -> String {
    match (&out.identity, relayed) {
        (Some(who), true) => format!("{who}: {}", out.text),
        _ => out.text.clone(),
    }
}

fn ev(kind: InboundKind, conversation: String, channel: String, remote_id: String, message_id: String) -> Inbound {
    Inbound { kind, workspace: None, channel, conversation, thread: None, remote_id, message_id, text: None, user: None, reaction: None, added: None, cursor: None, own: false }
}

// ---------------------------------------------------------------- Teams

pub struct TeamsTransport {
    /// Bot Framework app credentials (client-credentials token + inbound JWT), when configured.
    pub auth: Option<Arc<crate::teams_auth::TeamsAuth>>,
    pub http: Arc<dyn HttpSend>,
    pub access_token: Option<String>,
    pub own_identity: Option<String>,
}

pub fn teams_normalize(a: &Value) -> Vec<Inbound> {
    let (Some(ty), Some(conv)) = (a["type"].as_str(), s_of(a, "/conversation/id")) else { return vec![] };
    let key = format!("teams:{conv}");
    let id = s_of(a, "/id").unwrap_or_default();
    let mut base = ev(InboundKind::Message, key, conv.clone(), id.clone(), id.clone());
    // serviceUrl is where replies go; it rides in `workspace`.
    base.workspace = s_of(a, "/serviceUrl");
    base.user = s_of(a, "/from/id");
    base.own = a.pointer("/from/role").and_then(Value::as_str) == Some("bot");
    match ty {
        "message" if !id.is_empty() => {
            base.text = s_of(a, "/text");
            base.cursor = Some(id);
            vec![base]
        }
        "messageUpdate" if !id.is_empty() => {
            base.kind = InboundKind::Edited;
            base.remote_id = format!("edit:{id}:{}", s_of(a, "/timestamp").unwrap_or_default());
            base.text = s_of(a, "/text");
            vec![base]
        }
        "messageDelete" if !id.is_empty() => {
            base.kind = InboundKind::Deleted;
            base.remote_id = format!("del:{id}");
            vec![base]
        }
        "messageReaction" => {
            let target = s_of(a, "/replyToId").unwrap_or_default();
            let ts = s_of(a, "/timestamp").unwrap_or_default();
            let mut out = Vec::new();
            for (list, added) in [("reactionsAdded", true), ("reactionsRemoved", false)] {
                for r in a.get(list).and_then(Value::as_array).into_iter().flatten() {
                    let kind = r["type"].as_str().unwrap_or_default().to_string();
                    let mut e = base.clone();
                    e.kind = InboundKind::ReactionUpdated;
                    e.message_id = target.clone();
                    e.remote_id = format!("react:{target}:{}:{kind}:{}:{ts}", e.user.clone().unwrap_or_default(), if added { "add" } else { "remove" });
                    e.reaction = Some(kind);
                    e.added = Some(added);
                    out.push(e);
                }
            }
            out
        }
        _ => vec![],
    }
}

#[async_trait]
impl ChannelTransport for TeamsTransport {
    fn provider(&self) -> &'static str {
        "teams"
    }
    fn capabilities(&self) -> crate::channel_gateway::Capabilities {
        crate::channel_gateway::Capabilities { text: true, threads: false, history: false, files_out: false, files_in: false, reactions: true, edits: true, delivery_receipts: false, per_bot_identity: false }
    }
    /// Teams outgoing webhook: `Authorization: HMAC <base64(HMAC-SHA256(base64decode(securityToken), body))>`.
    fn verify(&self, secret: &str, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        let token = pick(secret, "securityToken");
        let key = base64::engine::general_purpose::STANDARD.decode(token.trim()).map_err(|_| "the Teams security token is not base64")?;
        let given = hdr(headers, "authorization").and_then(|a| a.strip_prefix("HMAC ")).ok_or("missing Authorization: HMAC header")?;
        let given = base64::engine::general_purpose::STANDARD.decode(given.trim()).map_err(|_| "bad HMAC encoding")?;
        let mut mac = HmacSha256::new_from_slice(&key).map_err(|_| "bad key")?;
        mac.update(body);
        mac.verify_slice(&given).map_err(|_| "Teams HMAC mismatch".to_string())
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        teams_normalize(payload)
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        exact(requested, self.own_identity.as_deref())
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        let token = match &self.auth {
            Some(a) => a.access_token().await.map_err(|e| PostError::Rejected(format!("Teams token: {e}")))?,
            None => self.access_token.clone().ok_or_else(|| PostError::Rejected("no Teams access token configured".into()))?,
        };
        let service = out.workspace.clone().ok_or_else(|| PostError::Rejected("no Teams serviceUrl for this conversation".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let url = format!("{}/v3/conversations/{}/activities", service.trim_end_matches('/'), out.channel);
        let body = json!({ "type": "message", "text": relay_text(out, relayed) });
        let resp = self.http.post_json(HttpReq { url, headers: vec![("Authorization".into(), format!("Bearer {token}"))], body }).await;
        judge(resp, |b| b["id"].as_str().map(str::to_string)).map(|remote_id| Receipt { remote_id, relayed })
    }
}

// ---------------------------------------------------------------- Discord

pub struct DiscordTransport {
    pub http: Arc<dyn HttpSend>,
    pub webhook_url: Option<String>,
    pub own_identity: Option<String>,
}

pub fn discord_normalize(p: &Value) -> Vec<Inbound> {
    let (t, d) = match p.get("t").and_then(Value::as_str) {
        Some(t) => (t, p.get("d").unwrap_or(&Value::Null)),
        None => return vec![],
    };
    let Some(channel) = s_of(d, "/channel_id") else { return vec![] };
    let conv = format!("discord:{channel}");
    let mut e = ev(InboundKind::Message, conv, channel, String::new(), String::new());
    e.workspace = s_of(d, "/guild_id");
    let seq = p.get("s").and_then(Value::as_i64).map(|n| n.to_string()).unwrap_or_default();
    match t {
        "MESSAGE_CREATE" => {
            let id = s_of(d, "/id").unwrap_or_default();
            e.remote_id = id.clone();
            e.message_id = id.clone();
            e.cursor = Some(id);
            e.text = s_of(d, "/content");
            e.user = s_of(d, "/author/id");
            e.own = d.pointer("/author/bot").and_then(Value::as_bool).unwrap_or(false);
            vec![e]
        }
        "MESSAGE_UPDATE" => {
            let id = s_of(d, "/id").unwrap_or_default();
            e.kind = InboundKind::Edited;
            e.remote_id = format!("edit:{id}:{}", s_of(d, "/edited_timestamp").unwrap_or_default());
            e.message_id = id;
            e.text = s_of(d, "/content");
            e.user = s_of(d, "/author/id");
            vec![e]
        }
        "MESSAGE_DELETE" => {
            let id = s_of(d, "/id").unwrap_or_default();
            e.kind = InboundKind::Deleted;
            e.remote_id = format!("del:{id}");
            e.message_id = id;
            vec![e]
        }
        "MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_REMOVE" => {
            let mid = s_of(d, "/message_id").unwrap_or_default();
            let emoji = s_of(d, "/emoji/name").unwrap_or_default();
            let added = t.ends_with("ADD");
            e.kind = InboundKind::ReactionUpdated;
            e.user = s_of(d, "/user_id");
            e.remote_id = format!("react:{mid}:{}:{emoji}:{}:{seq}", e.user.clone().unwrap_or_default(), if added { "add" } else { "remove" });
            e.message_id = mid;
            e.reaction = Some(emoji);
            e.added = Some(added);
            vec![e]
        }
        _ => vec![],
    }
}

#[async_trait]
impl ChannelTransport for DiscordTransport {
    async fn voice_clip(&self, channel: &str, url: &str) -> Option<Vec<u8>> {
        crate::channel_attachments::discord_download(self.http.as_ref(),channel,url).await
    }
    async fn post_voice(&self, out: &Outbound, clip: &crate::channel_files::ChannelFile) -> Result<Receipt, PostError> {
        let hook = self.webhook_url.as_deref().ok_or_else(|| PostError::Rejected("Discord webhook missing".into()))?;
        let mut url = reqwest::Url::parse(hook).map_err(|_| PostError::Rejected("Invalid webhook".into()))?;
        url.query_pairs_mut().append_pair("wait","true");
        if let Some(thread) = out.thread.as_deref().filter(|t|!t.is_empty()) { url.query_pairs_mut().append_pair("thread_id",thread); }
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let payload = json!({"content":relay_text(out,relayed),"allowed_mentions":{"parse":[]}});
        let resp = self.http.post_multipart(url.as_str(), vec![("payload_json".into(),payload.to_string())], "files[0]",clip).await;
        let remote_id = judge(resp.map_err(|_| "Discord voice delivery unconfirmed".to_owned()),|b|s_of(b,"/id"))?;
        Ok(Receipt{ remote_id,relayed })
    }
    fn provider(&self) -> &'static str {
        "discord"
    }
    fn capabilities(&self) -> crate::channel_gateway::Capabilities {
        crate::channel_gateway::Capabilities { text: true, threads: false, history: false, files_out: false, files_in: false, reactions: true, edits: true, delivery_receipts: false, per_bot_identity: false }
    }
    /// Discord interactions/webhook events: Ed25519 over `timestamp + body`.
    fn verify(&self, secret: &str, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        use ed25519_dalek::{Signature, Verifier, VerifyingKey};
        let pk = hex::decode(pick(secret, "publicKey").trim()).map_err(|_| "public key is not hex")?;
        let pk: [u8; 32] = pk.try_into().map_err(|_| "public key must be 32 bytes")?;
        let sig = hex::decode(hdr(headers, "x-signature-ed25519").ok_or("missing x-signature-ed25519")?).map_err(|_| "bad signature encoding")?;
        let sig: [u8; 64] = sig.try_into().map_err(|_| "signature must be 64 bytes")?;
        let ts = hdr(headers, "x-signature-timestamp").ok_or("missing x-signature-timestamp")?;
        let mut msg = ts.as_bytes().to_vec();
        msg.extend_from_slice(body);
        VerifyingKey::from_bytes(&pk).map_err(|_| "bad public key")?.verify(&msg, &Signature::from_bytes(&sig)).map_err(|_| "Discord signature mismatch".to_string())
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        discord_normalize(payload)
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        exact(requested, self.own_identity.as_deref())
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        let hook = self.webhook_url.clone().ok_or_else(|| PostError::Rejected("no Discord webhook configured".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let mut url = format!("{hook}?wait=true");
        if let Some(t) = &out.thread {
            url.push_str(&format!("&thread_id={t}"));
        }
        let mut body = json!({ "content": out.text });
        if let (Some(name), true) = (&out.identity, relayed) {
            body["username"] = json!(name);
        }
        judge(self.http.post_json(HttpReq { url, headers: vec![], body }).await, |b| b["id"].as_str().map(str::to_string)).map(|remote_id| Receipt { remote_id, relayed })
    }
}

// ---------------------------------------------------------------- WhatsApp

pub struct WhatsAppTransport {
    pub http: Arc<dyn HttpSend>,
    pub access_token: Option<String>,
    pub own_identity: Option<String>,
}

pub fn whatsapp_normalize(p: &Value) -> Vec<Inbound> {
    let mut out = Vec::new();
    for entry in p.get("entry").and_then(Value::as_array).into_iter().flatten() {
        for change in entry.get("changes").and_then(Value::as_array).into_iter().flatten() {
            let v = &change["value"];
            let Some(pnid) = s_of(v, "/metadata/phone_number_id") else { continue };
            let mk = |kind, wa: &str, remote: String, mid: String| {
                let mut e = ev(kind, format!("whatsapp:{pnid}:{wa}"), pnid.clone(), remote, mid);
                e.thread = Some(wa.to_string());
                e.workspace = s_of(entry, "/id");
                e
            };
            for m in v.get("messages").and_then(Value::as_array).into_iter().flatten() {
                let (Some(from), Some(id)) = (s_of(m, "/from"), s_of(m, "/id")) else { continue };
                let ts = s_of(m, "/timestamp");
                match m["type"].as_str() {
                    Some("audio") if m.pointer("/audio/id").and_then(Value::as_str).is_some() => {
                        let mut e = mk(InboundKind::Message, &from, id.clone(), id);
                        e.text = Some("[Voice note]".into());
                        e.user = Some(from.clone());
                        e.cursor = ts;
                        out.push(e);
                    }
                    Some("text") => {
                        let mut e = mk(InboundKind::Message, &from, id.clone(), id);
                        e.text = s_of(m, "/text/body");
                        e.user = Some(from.clone());
                        e.cursor = ts;
                        out.push(e);
                    }
                    Some("reaction") => {
                        let target = s_of(m, "/reaction/message_id").unwrap_or_default();
                        let emoji = s_of(m, "/reaction/emoji").unwrap_or_default();
                        let mut e = mk(InboundKind::ReactionUpdated, &from, format!("react:{target}:{from}:{id}"), target);
                        e.user = Some(from.clone());
                        e.added = Some(!emoji.is_empty());
                        e.reaction = Some(emoji);
                        out.push(e);
                    }
                    _ => {}
                }
            }
            for st in v.get("statuses").and_then(Value::as_array).into_iter().flatten() {
                let (Some(id), Some(status), Some(to)) = (s_of(st, "/id"), s_of(st, "/status"), s_of(st, "/recipient_id")) else { continue };
                let mut e = mk(InboundKind::Delivery, &to, format!("status:{id}:{status}"), id);
                e.text = Some(status);
                out.push(e);
            }
        }
    }
    out
}

#[async_trait]
impl ChannelTransport for WhatsAppTransport {
    async fn voice_clip(&self, channel: &str, id: &str) -> Option<Vec<u8>> {
        crate::whatsapp_speech::download(channel, id, self.access_token.as_deref()?).await
    }
    async fn post_voice(&self, out: &Outbound, clip: &crate::channel_files::ChannelFile) -> Result<Receipt,PostError> {
        let token = self.access_token.as_deref().ok_or_else(||PostError::Rejected("WhatsApp token missing".into()))?;
        let to = out.thread.as_deref().filter(|v|!v.is_empty()).ok_or_else(||PostError::Rejected("WhatsApp recipient missing".into()))?;
        let id = crate::whatsapp_speech::upload(&out.channel,token,&clip.data).await.ok_or_else(||PostError::Rejected("WhatsApp audio upload failed".into()))?;
        let body = json!({"messaging_product":"whatsapp","to":to,"type":"audio","audio":{"id":id}});
        let url = format!("https://graph.facebook.com/v25.0/{}/messages",out.channel);
        let resp = self.http.post_json(HttpReq{url,headers:vec![("Authorization".into(),format!("Bearer {token}"))],body}).await;
        let remote_id = judge(resp, |r| s_of(r,"/messages/0/id"))?;
        Ok(Receipt {remote_id,relayed:true})
    }
    fn provider(&self) -> &'static str {
        "whatsapp"
    }
    fn capabilities(&self) -> crate::channel_gateway::Capabilities {
        crate::channel_gateway::Capabilities { text: true, threads: false, history: false, files_out: false, files_in: false, reactions: true, edits: false, delivery_receipts: true, per_bot_identity: false }
    }
    /// `X-Hub-Signature-256: sha256=<hex HMAC-SHA256(appSecret, raw body)>`.
    fn verify(&self, secret: &str, headers: &HeaderMap, body: &[u8]) -> Result<(), String> {
        let given = hdr(headers, "x-hub-signature-256").and_then(|s| s.strip_prefix("sha256=")).ok_or("missing x-hub-signature-256")?;
        let given = hex::decode(given).map_err(|_| "bad signature encoding")?;
        let mut mac = HmacSha256::new_from_slice(pick(secret, "appSecret").as_bytes()).map_err(|_| "bad key")?;
        mac.update(body);
        mac.verify_slice(&given).map_err(|_| "WhatsApp signature mismatch".to_string())
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        whatsapp_normalize(payload)
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        exact(requested, self.own_identity.as_deref())
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        let token = self.access_token.clone().ok_or_else(|| PostError::Rejected("no WhatsApp access token configured".into()))?;
        let to = out.thread.clone().ok_or_else(|| PostError::Rejected("no WhatsApp recipient for this conversation".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let url = format!("https://graph.facebook.com/v20.0/{}/messages", out.channel);
        let body = json!({ "messaging_product": "whatsapp", "to": to, "type": "text", "text": { "body": relay_text(out, relayed) } });
        judge(self.http.post_json(HttpReq { url, headers: vec![("Authorization".into(), format!("Bearer {token}"))], body }).await, |b| b.pointer("/messages/0/id").and_then(Value::as_str).map(str::to_string))
            .map(|remote_id| Receipt { remote_id, relayed })
    }

    fn card_support(&self) -> crate::channel_cards::CardSupport {
        // No edit: a WhatsApp message can't be changed, so a press result is a follow-up message.
        crate::channel_cards::CardSupport {
            post: true,
            edit: false,
        }
    }

    /// An interactive reply-button message. Any chart PNG goes first as an image message (media
    /// upload, then `type:image`); the compiler sends no chart slot on WhatsApp today, so this is
    /// usually empty. `remote_id` is the wamid, which a press names in `context.id`.
    async fn post_card(
        &self,
        out: &Outbound,
        card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        let token = self
            .access_token
            .clone()
            .ok_or_else(|| PostError::Rejected("no WhatsApp access token configured".into()))?;
        let to = out.thread.clone().ok_or_else(|| {
            PostError::Rejected("no WhatsApp recipient for this conversation".into())
        })?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let speaker = if relayed {
            out.identity.as_deref()
        } else {
            None
        };
        let interactive = crate::channel_whatsapp_app::whatsapp_interactive(card, speaker)
            .ok_or_else(|| PostError::Rejected("whatsapp_card_payload_missing".into()))?;
        let auth = vec![("Authorization".to_string(), format!("Bearer {token}"))];
        let messages = format!("https://graph.facebook.com/v20.0/{}/messages", out.channel);
        for (_, file) in crate::channel_charts::chart_files(&card.render.charts) {
            let media = format!("https://graph.facebook.com/v20.0/{}/media", out.channel);
            let fields = vec![
                ("messaging_product".to_string(), "whatsapp".to_string()),
                ("type".to_string(), file.mime.clone()),
            ];
            // A chart that won't go out never blocks the card.
            let Ok(r) = self
                .http
                .post_multipart(&media, fields, "file", &file)
                .await
            else {
                continue;
            };
            let Some(media_id) = r
                .body
                .get("id")
                .and_then(Value::as_str)
                .filter(|_| (200..300).contains(&r.status))
            else {
                continue;
            };
            let body = json!({ "messaging_product": "whatsapp", "recipient_type": "individual", "to": to, "type": "image", "image": { "id": media_id } });
            let _ = self
                .http
                .post_json(HttpReq {
                    url: messages.clone(),
                    headers: auth.clone(),
                    body,
                })
                .await;
        }
        let body = json!({ "messaging_product": "whatsapp", "recipient_type": "individual", "to": to, "type": "interactive", "interactive": interactive });
        judge(
            self.http
                .post_json(HttpReq {
                    url: messages,
                    headers: auth,
                    body,
                })
                .await,
            |b| {
                b.pointer("/messages/0/id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            },
        )
        .map(|remote_id| Receipt { remote_id, relayed })
    }
}

// ---------------------------------------------------------------- Telegram

pub struct TelegramTransport {
    pub http: Arc<dyn HttpSend>,
    pub bot_token: Option<String>,
    pub own_identity: Option<String>,
}

/// Equal-length, data-independent comparison for the webhook secret.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Bot API `Update` objects (webhook body). One conversation per chat; forum
/// topics ride in `thread` (`message_thread_id`) so replies land in the topic.
pub fn telegram_normalize(u: &Value) -> Vec<Inbound> {
    let update_id = s_of(u, "/update_id");
    let msg = |m: &Value, kind: InboundKind| -> Option<Inbound> {
        let chat = s_of(m, "/chat/id")?;
        let mid = s_of(m, "/message_id")?;
        let mut e = ev(kind, format!("telegram:{chat}"), chat.clone(), String::new(), mid.clone());
        e.thread = s_of(m, "/message_thread_id");
        e.text = s_of(m, "/text").or_else(|| s_of(m, "/caption"));
        e.user = s_of(m, "/from/id").or_else(|| s_of(m, "/sender_chat/id"));
        e.own = m.pointer("/from/is_bot").and_then(Value::as_bool).unwrap_or(false);
        e.remote_id = match kind {
            InboundKind::Edited => format!("edit:{chat}:{mid}:{}", s_of(m, "/edit_date").unwrap_or_default()),
            _ => format!("{chat}:{mid}"),
        };
        e.cursor = update_id.clone();
        Some(e)
    };
    if let Some(m) = u.get("message").or_else(|| u.get("channel_post")) {
        return msg(m, InboundKind::Message).into_iter().collect();
    }
    if let Some(m) = u.get("edited_message").or_else(|| u.get("edited_channel_post")) {
        return msg(m, InboundKind::Edited).into_iter().collect();
    }
    if let Some(r) = u.get("message_reaction") {
        let (Some(chat), Some(mid)) = (s_of(r, "/chat/id"), s_of(r, "/message_id")) else { return vec![] };
        let emoji = |k: &str| r.get(k).and_then(Value::as_array).and_then(|a| a.iter().find_map(|x| s_of(x, "/emoji")));
        let (new, old) = (emoji("new_reaction"), emoji("old_reaction"));
        let added = new.is_some();
        let mut e = ev(InboundKind::ReactionUpdated, format!("telegram:{chat}"), chat.clone(), String::new(), mid.clone());
        e.user = s_of(r, "/user/id");
        e.remote_id = format!("react:{chat}:{mid}:{}:{}", e.user.clone().unwrap_or_default(), update_id.clone().unwrap_or_default());
        e.reaction = new.or(old);
        e.added = Some(added);
        return vec![e];
    }
    vec![]
}

#[async_trait]
impl ChannelTransport for TelegramTransport {
    async fn post_voice(&self, out: &Outbound, clip: &crate::channel_files::ChannelFile) -> Result<Receipt, PostError> {
        let token = self.bot_token.as_deref().ok_or_else(|| PostError::Rejected("missing Telegram token".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let caption = relay_text(out, relayed);
        if caption.encode_utf16().count() > 1024 {
            return Err(PostError::Rejected("voice caption too long".into()));
        }
        let mut fields = vec![("chat_id".into(), out.channel.clone()), ("caption".into(), caption)];
        if let Some(topic) = out.thread.as_deref().and_then(|t| t.parse::<i64>().ok()) {
            fields.push(("message_thread_id".into(), topic.to_string()));
        }
        let url = format!("https://api.telegram.org/bot{token}/sendVoice");
        let response = self.http.post_multipart(&url, fields, "voice", clip).await;
        let remote_id = judge(response.map_err(|_| "Telegram voice delivery unconfirmed".to_owned()), |b| b.pointer("/result/message_id").and_then(Value::as_i64).map(|m| format!("{}:{m}", out.channel)))?;
        Ok(Receipt { remote_id, relayed })
    }
    async fn voice_clip(&self, _channel: &str, file_id: &str) -> Option<Vec<u8>> {
        crate::channel_attachments::telegram_download(self.http.as_ref(), self.bot_token.as_deref()?, file_id).await.ok()
    }
    fn provider(&self) -> &'static str {
        "telegram"
    }
    fn capabilities(&self) -> crate::channel_gateway::Capabilities {
        crate::channel_gateway::Capabilities { text: true, threads: false, history: false, files_out: true, files_in: true, reactions: true, edits: true, delivery_receipts: false, per_bot_identity: false }
    }
    /// `setWebhook(secret_token=…)`: Telegram echoes it in `X-Telegram-Bot-Api-Secret-Token`.
    fn verify(&self, secret: &str, headers: &HeaderMap, _body: &[u8]) -> Result<(), String> {
        let want = pick(secret, "webhookSecret");
        if want.is_empty() {
            return Err("no Telegram webhookSecret configured".into());
        }
        let given = hdr(headers, "x-telegram-bot-api-secret-token").ok_or("missing x-telegram-bot-api-secret-token")?;
        if same_secret(given, &want) { Ok(()) } else { Err("Telegram secret token mismatch".into()) }
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        telegram_normalize(payload)
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        exact(requested, self.own_identity.as_deref())
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        let token = self.bot_token.clone().ok_or_else(|| PostError::Rejected("no Telegram bot token configured".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let url = format!("https://api.telegram.org/bot{token}/sendMessage");
        let mut body = json!({ "chat_id": out.channel, "text": relay_text(out, relayed) });
        if let Some(topic) = out.thread.as_deref().and_then(|t| t.parse::<i64>().ok()) {
            body["message_thread_id"] = json!(topic);
        }
        let chat = out.channel.clone();
        judge(self.http.post_json(HttpReq { url, headers: vec![], body }).await, |b| {
            b.pointer("/result/message_id").and_then(Value::as_i64).map(|m| format!("{chat}:{m}"))
        })
        .map(|remote_id| Receipt { remote_id, relayed })
    }

    fn card_support(&self) -> crate::channel_cards::CardSupport {
        crate::channel_cards::CardSupport {
            post: true,
            edit: true,
        }
    }

    /// `sendMessage` with the compiler's inline keyboard (https://core.telegram.org/bots/api#inlinekeyboardmarkup).
    /// Order: the reply's prose (plain text), one `sendPhoto` per chart PNG, then the card. The
    /// receipt's `remote_id` is `<chat>:<message_id>` of the card message.
    async fn post_card(
        &self,
        out: &Outbound,
        card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        let token = self
            .bot_token
            .clone()
            .ok_or_else(|| PostError::Rejected("no Telegram bot token configured".into()))?;
        let body = telegram_card_body(card)
            .ok_or_else(|| PostError::Rejected("telegram_card_payload_missing".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let topic = out.thread.as_deref().and_then(|t| t.parse::<i64>().ok());
        let chat = out.channel.clone();
        let mut sent_any = false;
        let lead = telegram_lead_text(out, relayed, card);
        if !lead.is_empty() {
            let mut b = json!({ "chat_id": out.channel, "text": lead });
            if let Some(t) = topic {
                b["message_thread_id"] = json!(t);
            }
            let url = format!("https://api.telegram.org/bot{token}/sendMessage");
            judge(
                self.http
                    .post_json(HttpReq {
                        url,
                        headers: vec![],
                        body: b,
                    })
                    .await,
                |b| telegram_remote_id(&chat, b),
            )?;
            sent_any = true;
        }
        for (_, file) in crate::channel_charts::chart_files(&card.render.charts) {
            let mut fields = vec![("chat_id".to_string(), out.channel.clone())];
            if let Some(t) = topic {
                fields.push(("message_thread_id".into(), t.to_string()));
            }
            let url = format!("https://api.telegram.org/bot{token}/sendPhoto");
            match judge(
                self.http.post_multipart(&url, fields, "photo", &file).await,
                |b| telegram_remote_id(&chat, b),
            ) {
                Ok(_) => sent_any = true,
                // A chart that won't go out never blocks the card: its table/text carry the numbers.
                Err(e) => tracing::warn!(error = ?e, "telegram chart photo not sent"),
            }
        }
        let mut body = body;
        body["chat_id"] = json!(out.channel);
        if let Some(t) = topic {
            body["message_thread_id"] = json!(t);
        }
        let url = format!("https://api.telegram.org/bot{token}/sendMessage");
        match judge(
            self.http
                .post_json(HttpReq {
                    url,
                    headers: vec![],
                    body,
                })
                .await,
            |b| telegram_remote_id(&chat, b),
        ) {
            Ok(remote_id) => Ok(Receipt { remote_id, relayed }),
            // Prose or a chart already went out: a text fallback would repeat it.
            Err(PostError::Rejected(why)) if sent_any => Err(PostError::Uncertain(format!(
                "the card was refused after other parts were sent: {why}"
            ))),
            Err(e) => Err(e),
        }
    }

    /// `editMessageText` on `<chat>:<message_id>` (the receipt `remote_id` of `post_card`): text and
    /// inline keyboard replaced. Charts stay as posted. Telegram's "message is not modified" is success.
    async fn update_card(
        &self,
        _out: &Outbound,
        message_id: &str,
        card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        let token = self
            .bot_token
            .clone()
            .ok_or_else(|| PostError::Rejected("no Telegram bot token configured".into()))?;
        let (chat, mid) = telegram_split_remote_id(message_id)
            .ok_or_else(|| PostError::Rejected("card_update_unsupported".into()))?;
        let mut body = telegram_card_body(card)
            .ok_or_else(|| PostError::Rejected("telegram_card_payload_missing".into()))?;
        body["chat_id"] = json!(chat);
        body["message_id"] = json!(mid);
        let url = format!("https://api.telegram.org/bot{token}/editMessageText");
        let resp = self
            .http
            .post_json(HttpReq {
                url,
                headers: vec![],
                body,
            })
            .await
            .map_err(PostError::Uncertain)?;
        if resp.status == 400
            && resp
                .body
                .get("description")
                .and_then(Value::as_str)
                .is_some_and(|d| d.contains("message is not modified"))
        {
            return Ok(Receipt {
                remote_id: message_id.to_string(),
                relayed: false,
            });
        }
        let id = message_id.to_string();
        judge(Ok(resp), move |_| Some(id.clone())).map(|remote_id| Receipt {
            remote_id,
            relayed: false,
        })
    }

    /// `sendPhoto` for a JPEG/PNG, `sendDocument` for the rest (https://core.telegram.org/bots/api#senddocument).
    /// A single file carries the text as its caption when it fits Telegram's 1024 characters; otherwise the
    /// text goes first as its own message, then each file.
    async fn post_files(&self, out: &Outbound, files: &[crate::channel_files::ChannelFile]) -> Result<Receipt, PostError> {
        let token = self.bot_token.clone().ok_or_else(|| PostError::Rejected("no Telegram bot token configured".into()))?;
        let relayed = !self.identity(out.identity.as_deref()).exact;
        let text = relay_text(out, relayed);
        let caption_fits = files.len() == 1 && text.chars().count() <= 1024;
        let mut first: Option<String> = if caption_fits { None } else { Some(self.post(out).await?.remote_id) };
        for file in files {
            let (method, field) = if matches!(file.mime.as_str(), "image/jpeg" | "image/png") { ("sendPhoto", "photo") } else { ("sendDocument", "document") };
            let mut fields = vec![("chat_id".to_string(), out.channel.clone())];
            if let Some(topic) = out.thread.as_deref().and_then(|t| t.parse::<i64>().ok()) {
                fields.push(("message_thread_id".into(), topic.to_string()));
            }
            if caption_fits {
                fields.push(("caption".into(), text.clone()));
            }
            let url = format!("https://api.telegram.org/bot{token}/{method}");
            let chat = out.channel.clone();
            let sent = judge(self.http.post_multipart(&url, fields, field, file).await, |b| b.pointer("/result/message_id").and_then(Value::as_i64).map(|m| format!("{chat}:{m}")));
            match (sent, &first) {
                (Ok(id), None) => first = Some(id),
                (Ok(_), Some(_)) => {}
                // Something already went out: don't let a retry post it twice.
                (Err(PostError::Rejected(why)), Some(_)) => return Err(PostError::Uncertain(format!("some attachments were not delivered: {why}"))),
                (Err(e), _) => return Err(e),
            }
        }
        first.map(|remote_id| Receipt { remote_id, relayed }).ok_or_else(|| PostError::Rejected("nothing to send".into()))
    }
}

/// Telegram's `<chat>:<message_id>` remote id (the same form `telegram_normalize` uses).
pub fn telegram_remote_id(chat: &str, resp: &Value) -> Option<String> {
    resp.pointer("/result/message_id")
        .and_then(Value::as_i64)
        .map(|m| format!("{chat}:{m}"))
}

/// `(chat, message_id)` from a `<chat>:<message_id>` remote id. The chat may be negative
/// (`-100123:9`), so the split is at the last colon.
pub fn telegram_split_remote_id(id: &str) -> Option<(String, i64)> {
    let (chat, mid) = id.rsplit_once(':')?;
    (!chat.is_empty()).then_some(())?;
    Some((chat.to_string(), mid.parse().ok()?))
}

/// Telegram HTML for the compiler's RichText: a string, a typed node (`{type:"bold"|"italic"|"code"|
/// "link"..., text}`), or a list of either.
fn telegram_rich_html(v: &Value) -> String {
    let esc = |t: &str| {
        t.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    match v {
        Value::String(t) => esc(t),
        Value::Array(list) => list.iter().map(telegram_rich_html).collect(),
        Value::Object(m) => {
            let inner = m.get("text").map(telegram_rich_html).unwrap_or_default();
            match m.get("type").and_then(Value::as_str) {
                Some("bold") => format!("<b>{inner}</b>"),
                Some("italic") => format!("<i>{inner}</i>"),
                Some("code") => format!("<code>{inner}</code>"),
                Some("link" | "url") => match m.get("url").and_then(Value::as_str) {
                    Some(u) => format!("<a href=\"{}\">{inner}</a>", esc(u).replace('"', "&quot;")),
                    None => inner,
                },
                _ => inner,
            }
        }
        _ => String::new(),
    }
}

/// The `sendMessage` / `editMessageText` body of a card from the compiler's Telegram payload,
/// `{blocks, keyboard}`: `blocks` are rich-text blocks (`heading`, `table`, `paragraph`, and `photo`
/// for a chart, which goes out as its own PNG), shown here as HTML text; `keyboard` is rows of
/// `{text, callback_data}`, sent as `reply_markup.inline_keyboard` with each `callback_data` swapped
/// for its `ca:` id (and the `open` button for a url button). Telegram caps text at 4096
/// characters. `None` when the payload holds no text.
pub fn telegram_card_body(card: &crate::channel_cards::ChannelCard) -> Option<Value> {
    let out = &card.render.output;
    let mut lines: Vec<String> = Vec::new();
    for block in out.get("blocks")?.as_array()? {
        let line = match block.get("type").and_then(Value::as_str) {
            Some("heading") => format!(
                "<b>{}</b>",
                block
                    .get("text")
                    .map(telegram_rich_html)
                    .unwrap_or_default()
            ),
            Some("table") => block
                .get("cells")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .map(|row| {
                            row.as_array()
                                .map(|cells| {
                                    cells
                                        .iter()
                                        .map(|c| {
                                            telegram_rich_html(
                                                c.get("text").unwrap_or(&Value::Null),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join("  ")
                                })
                                .unwrap_or_default()
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
            Some("photo") => String::new(),
            _ => block
                .get("text")
                .map(telegram_rich_html)
                .unwrap_or_default(),
        };
        if !line.trim().is_empty() {
            lines.push(line);
        }
    }
    let mut text = String::new();
    for line in lines {
        if text.chars().count() + line.chars().count() + 2 > 4096 {
            break;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&line);
    }
    if text.trim().is_empty() {
        return None;
    }
    let open = crate::channel_cards::open_url(card);
    let rows: Vec<Value> = out
        .get("keyboard")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    Value::Array(
                        row.as_array()
                            .map(|btns| {
                                btns.iter()
                                    .filter_map(|b| {
                                        let label = b.get("text").and_then(Value::as_str)?;
                                        let key = b.get("callback_data").and_then(Value::as_str)?;
                                        if let Some(id) =
                                            crate::channel_cards::callback_for_key(card, key)
                                        {
                                            Some(json!({ "text": label, "callback_data": id }))
                                        } else if key == "open" {
                                            open.as_ref()
                                                .map(|u| json!({ "text": label, "url": u }))
                                        } else {
                                            None
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    )
                })
                .filter(|r| r.as_array().is_some_and(|a| !a.is_empty()))
                .collect()
        })
        .unwrap_or_default();
    let mut body = json!({ "text": text, "parse_mode": "HTML" });
    if !rows.is_empty() {
        body["reply_markup"] = json!({ "inline_keyboard": rows });
    }
    Some(body)
}

/// The plain message ahead of a card: the speaking bot's name when the reply is relayed, then the
/// reply's prose. Empty for a follow-up card (its prose went out with the first card).
fn telegram_lead_text(
    out: &Outbound,
    relayed: bool,
    card: &crate::channel_cards::ChannelCard,
) -> String {
    if card.follow_up {
        return String::new();
    }
    let prose = card.prose.trim();
    match (&out.identity, relayed, prose.is_empty()) {
        (Some(who), true, false) => format!("{who}: {prose}"),
        (_, _, false) => prose.chars().take(4096).collect(),
        _ => String::new(),
    }
}

/// Point a Telegram bot at its public address (the cloud-api channel inbound
/// URL, which queues for this runtime and wakes it). Telegram echoes `secret`
/// back in `X-Telegram-Bot-Api-Secret-Token`, which `verify` checks.
pub async fn telegram_set_webhook(http: &dyn HttpSend, bot_token: &str, url: &str, secret: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Telegram needs an https webhook address".into());
    }
    if bot_token.is_empty() || secret.is_empty() {
        return Err("this Telegram connection has no bot token or webhook secret".into());
    }
    let req = HttpReq {
        url: format!("https://api.telegram.org/bot{bot_token}/setWebhook"),
        headers: vec![],
        body: json!({ "url": url, "secret_token": secret }),
    };
    let r = http.post_json(req).await?;
    if (200..300).contains(&r.status) && r.body.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(())
    } else {
        Err(format!(
            "Telegram setWebhook failed: {}",
            r.body.get("description").and_then(Value::as_str).unwrap_or("unexpected reply")
        ))
    }
}

// ---------------------------------------------------------------- accounts + factory

#[derive(Debug, Clone)]
pub struct Account {
    pub id: String,
    pub owner: String,
    pub restricted_bot: Option<String>,
    /// Unsealed secret (JSON object text, or a raw string). Never logged.
    pub secret: String,
}

pub(crate) fn accounts(db: &DbHandle, provider: &str, only: Option<&str>) -> Vec<Account> {
    let Ok(conn) = db.connect() else { return vec![] };
    let sql = "SELECT id, owner, restricted_bot_id, secret_ref FROM provider_account_bindings WHERE vendor = ?1 AND secret_ref IS NOT NULL AND secret_ref <> '' AND (?2 IS NULL OR id = ?2)";
    let Ok(mut q) = conn.prepare(sql) else { return vec![] };
    q.query_map(params![provider, only], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?)))
        .map(|rows| {
            rows.filter_map(Result::ok)
                .map(|(id, owner, restricted_bot, sealed)| Account { id, owner, restricted_bot, secret: crate::token_crypto::open(&sealed) })
                .filter(|a| !a.secret.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn build_transport(provider: &str, secret: &str, http: Arc<dyn HttpSend>) -> Option<Arc<dyn ChannelTransport>> {
    let token = |k: &str| Some(pick(secret, k)).filter(|s| !s.is_empty());
    Some(match provider {
        "slack" => match crate::channel_slack_app::SlackAppTransport::from_secret(secret, http, None) {
            // A shared-app connection (team metadata in the sealed secret)
            // sends through the cloud; anything else is a legacy env-token
            // install.
            Some(shared) => Arc::new(shared),
            None => Arc::new(SlackTransport::from_env()),
        },
        "teams" => Arc::new(TeamsTransport {
            auth: match (token("appId"), token("appPassword")) {
                (Some(id), Some(pw)) => Some(crate::teams_auth::shared(http.clone(), &id, &pw)),
                _ => None,
            },
            http,
            access_token: token("accessToken"), own_identity: token("botId") }),
        "discord" if crate::channel_discord_app::is_app_secret(secret) => Arc::new(crate::channel_discord_app::DiscordAppTransport::from_secret(secret, http)),
        "discord" => Arc::new(DiscordTransport { http, webhook_url: token("webhookUrl"), own_identity: token("botId") }),
        "whatsapp" if crate::channel_whatsapp_app::is_business(secret) => Arc::new(crate::channel_whatsapp_app::WhatsAppBusinessTransport::from_secret(secret, http)),
        "whatsapp" => Arc::new(WhatsAppTransport { http, access_token: token("accessToken"), own_identity: token("phoneNumberId") }),
        "telegram" => Arc::new(TelegramTransport { http, bot_token: token("botToken"), own_identity: token("botUsername") }),
        "whatsapp-personal" if crate::channel_whatsapp_personal::enabled() => Arc::new(crate::channel_whatsapp_personal::WhatsAppPersonalTransport::from_secret(secret, http)),
        "sms" => Arc::new(crate::channel_phone::build_sms(http, secret).with_runtime_token(crate::phone_sync::runtime_bearer())),
        _ => return None,
    })
}

/// The production transport for a binding (its provider account's secrets).
pub fn transport_for(state: &Arc<AppState>, b: &BindingRow) -> Option<Arc<dyn ChannelTransport>> {
    if b.provider == "slack" {
        // A shared-app connection sends through the cloud (its sealed secret
        // names the team); bindings without one keep the legacy env-token
        // transport, like the pre-shared-app flow.
        if let Some(acct) = b.account.as_deref().and_then(|id| accounts(&state.db, "slack", Some(id)).into_iter().next()) {
            return build_transport("slack", &acct.secret, Arc::new(ReqwestSend));
        }
        return build_transport("slack", "", Arc::new(ReqwestSend));
    }
    let acct = accounts(&state.db, &b.provider, b.account.as_deref()).into_iter().next()?;
    build_transport(&b.provider, &acct.secret, Arc::new(ReqwestSend))
}

// ---------------------------------------------------------------- inbound routing

pub struct Routed {
    pub binding: Option<BindingRow>,
    pub recorded: Recorded,
    /// `(session, bot, text)` when this event should run a bot turn.
    pub turn: Option<(String, String, String)>,
    /// The answering bot's name, put before its reply when several bots
    /// share the connection (so the chat can tell them apart).
    pub speaker: Option<String>,
    /// Said in the chat instead of a turn: why no bot answered and how to fix it.
    pub notice: Option<String>,
    /// The person behind a direct message (see `people`); replies may go to another of their channels.
    pub person: Option<String>,
}

/// A bot switched on for a channel connection.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberBot {
    pub id: String,
    pub name: String,
}

/// The bots switched on for `acct`, default first. A connection restricted to
/// one bot (set up before bots could share connections) has that bot.
pub(crate) fn member_bots(db: &DbHandle, acct: &Account) -> Vec<MemberBot> {
    let Ok(conn) = db.connect() else { return vec![] };
    let mut out: Vec<MemberBot> = conn
        .prepare(
            "SELECT m.bot_id, COALESCE(NULLIF(a.name, ''), m.bot_id) FROM channel_account_bots m JOIN agents a ON a.id = m.bot_id
             WHERE m.account_id = ?1 AND m.owner = ?2 ORDER BY m.is_default DESC, m.created_at, m.bot_id",
        )
        .and_then(|mut q| q.query_map(params![acct.id, acct.owner], |r| Ok(MemberBot { id: r.get(0)?, name: r.get(1)? }))?.collect())
        .unwrap_or_default();
    if out.is_empty() {
        if let Some(bot) = &acct.restricted_bot {
            let name = conn.query_row("SELECT name FROM agents WHERE id = ?1", params![bot], |r| r.get::<_, String>(0)).unwrap_or_else(|_| bot.clone());
            out.push(MemberBot { id: bot.clone(), name });
        }
    }
    out
}

fn handle(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The bot an "@name" in `text` addresses, among `bots`. Names compare without
/// case, spaces or punctuation, so "@Finance-Analyst" finds "finance analyst".
pub(crate) fn mentioned_bot<'a>(text: &str, bots: &'a [MemberBot]) -> Option<&'a MemberBot> {
    text.split_whitespace()
        .filter_map(|w| w.strip_prefix('@'))
        .map(handle)
        .filter(|h| !h.is_empty())
        .find_map(|h| bots.iter().find(|b| handle(&b.name) == h || handle(&b.id) == h))
}

/// A bot of the connection's owner named by an "@name" in `text` that is not
/// switched on for the connection (so the chat can be told how to fix it).
pub(crate) fn mentioned_off_bot(db: &DbHandle, acct: &Account, text: &str, members: &[MemberBot]) -> Option<MemberBot> {
    if !text.contains('@') {
        return None;
    }
    let conn = db.connect().ok()?;
    let owned: Vec<MemberBot> = conn
        .prepare("SELECT id, COALESCE(NULLIF(name, ''), id) FROM agents WHERE user_id = ?1")
        .and_then(|mut q| q.query_map(params![acct.owner], |r| Ok(MemberBot { id: r.get(0)?, name: r.get(1)? }))?.collect())
        .unwrap_or_default();
    let off: Vec<MemberBot> = owned.into_iter().filter(|b| !members.iter().any(|m| m.id == b.id)).collect();
    mentioned_bot(text, &off).cloned()
}

pub(crate) fn off_bot_notice(name: &str, provider: &str) -> String {
    let place = CHANNEL_NAME.iter().find(|(p, _)| *p == provider).map(|(_, n)| *n).unwrap_or(provider);
    format!("{name} isn't switched on for this {place} chat yet. To add it, open {name} in Allternit → Agent Gateway → Messaging and switch this connection on, or tap \"Turn on\" in the thread.")
}

pub(crate) const NO_BOT_NOTICE: &str = "No Allternit bot is switched on for this chat yet. In Allternit, open a bot → Agent Gateway → Messaging and switch this connection on.";

const CHANNEL_NAME: [(&str, &str); 6] = [("whatsapp-personal", "WhatsApp"), ("telegram", "Telegram"), ("discord", "Discord"), ("whatsapp", "WhatsApp"), ("teams", "Teams"), ("slack", "Slack")];

/// A bot whose vendor lane is a channel (e.g. Muse over WhatsApp): replies on
/// its conversation are the vendor's answers, pulled by the lane transport,
/// never new user turns.
fn lane_conversation(db: &DbHandle, thread_id: &str) -> bool {
    let Ok(conn) = db.connect() else { return false };
    conn.query_row(
        "SELECT COUNT(*) FROM bot_threads t JOIN bot_execution_bindings e ON e.bot_id = t.bot_id WHERE t.id = ?1 AND e.type = 'vendor' AND e.preferred_lane = 'channel'",
        params![thread_id],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        > 0
}

/// Binding + record for one inbound event. A new conversation opens a thread
/// on the connection's default bot; with no bot switched on, it is ignored.
/// "@name" in a message routes it to that bot instead, in a sub-thread of the
/// conversation's thread.
pub async fn route_inbound<R: crate::thread_routes::ThreadRuntime>(db: &DbHandle, rt: &R, acct: &Account, provider: &str, e: &Inbound) -> Result<Routed, String> {
    let none = |recorded| Ok(Routed { binding: None, recorded, turn: None, speaker: None, notice: None, person: None });
    let bots = member_bots(db, acct);
    // Shared Discord app: "@Allternit name", "/name" and replies become "@name".
    let hooked;
    let e = if provider == "discord" { hooked = crate::channel_discord_app::rewrite(db, acct, &bots, e); &hooked } else { e };
    let mut binding = find_binding_for(db, &acct.owner, Some(&acct.id), provider, &e.conversation);
    let who = crate::people::sender(db, &acct.owner, provider, e);
    if let (Some(b), Some(s)) = (&binding, &who) {
        // A conversation whose person was split off, or merged away, follows the sender.
        if let Some(bot) = bots.first().map(|m| m.id.as_str()).or(acct.restricted_bot.as_deref()) {
            if let Some(moved) = crate::people::rebind_if_moved(db, rt, &acct.owner, b, s, bot, provider, e.text.as_deref().unwrap_or("")).await? {
                binding = Some(moved);
            }
        }
    }
    if binding.is_none() && !e.own && e.kind == InboundKind::Message {
        let text = e.text.clone().unwrap_or_default();
        if text.trim().is_empty() {
            return none(Recorded::Duplicate);
        }
        let Some(default) = bots.first() else {
            // Silence reads as "broken": say once per conversation that no bot is on.
            let first = NO_BOT_TOLD.lock().map(|mut told| told.insert(format!("{}:{}", acct.id, e.conversation))).unwrap_or(false);
            return Ok(Routed { binding: None, recorded: Recorded::Duplicate, turn: None, speaker: None, notice: first.then(|| NO_BOT_NOTICE.to_string()), person: None });
        };
        let title: String = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("Message").trim().chars().take(80).collect();
        // A direct message lands in the sender's one thread for this bot (every channel they use),
        // not in a thread of its own for this chat.
        let session = match who.as_ref().filter(|s| s.direct) {
            Some(s) => crate::people::person_thread(db, rt, &acct.owner, &s.person, &default.id, provider, &e.conversation, &s.name, &text).await?,
            None => crate::thread_routes::channel_thread(db, rt, &default.id, provider, &e.conversation, &title, &text).await?,
        };
        let thread_id: String = db
            .connect()
            .map_err(|x| x.to_string())?
            .query_row("SELECT thread_id FROM bot_thread_sessions WHERE session_id = ?1", params![session], |r| r.get(0))
            .map_err(|x| x.to_string())?;
        binding = Some(ensure_binding_on(db, &acct.owner, &thread_id, provider, e, Some(&acct.id)).map_err(|x| x.to_string())?);
    }
    let Some(b) = binding else { return none(Recorded::Duplicate) };
    let recorded = record_inbound(db, &b, e)?;
    let (mut turn, mut speaker, mut notice) = (None, None, None);
    if recorded == Recorded::New && e.kind == InboundKind::Message && !e.own && !lane_conversation(db, &b.thread_id) {
        let row: Option<(String, String)> = db
            .connect()
            .map_err(|x| x.to_string())?
            .query_row(
                "SELECT s.session_id, t.bot_id FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id WHERE s.thread_id = ?1 ORDER BY s.generation DESC LIMIT 1",
                params![b.thread_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let text = e.text.clone().unwrap_or_default();
        let off = if mentioned_bot(&text, &bots).is_none() { mentioned_off_bot(db, acct, &text, &bots) } else { None };
        if let (Some(off), Some((_, current))) = (off, row.as_ref()) {
            // Named a bot that isn't on here: tell the chat, and offer the switch in the thread.
            crate::gateway_runner::led(
                db,
                current,
                &b.thread_id,
                None,
                "channel.bot.unavailable",
                ("system", "channel"),
                json!({ "botId": off.id, "botName": off.name, "accountId": acct.id, "provider": provider, "remoteId": e.remote_id }),
                Some(format!("chan:{}:off:{}", b.id, e.remote_id)),
            );
            notice = Some(off_bot_notice(&off.name, provider));
        } else if let Some((session, bot)) = row {
            let (session, bot) = match mentioned_bot(&text, &bots).filter(|m| m.id != bot) {
                Some(m) => {
                    let title: String = format!("{} on {provider}", m.name).chars().take(80).collect();
                    let s = crate::thread_routes::channel_thread_under(db, rt, &m.id, provider, &e.conversation, &title, &text, Some(&b.thread_id)).await?;
                    (s, m.id.clone())
                }
                None => (session, bot),
            };
            if bots.len() > 1 {
                speaker = bots.iter().find(|m| m.id == bot).map(|m| m.name.clone());
            }
            let prefix = crate::people::turn_prefix(db, &acct.owner, Some(bot.as_str()), provider, who.as_ref(), e.user.as_deref(), &text);
            turn = Some((session, bot, prefix));
        }
    }
    Ok(Routed { binding: Some(b), recorded, turn, speaker, notice, person: who.filter(|s| s.direct).map(|s| s.person) })
}

/// Conversations already told that no bot is switched on (once per process).
static NO_BOT_TOLD: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
/// Senders already told they aren't allowed (`account:sender`), so a refused
/// sender gets one explanation, not one per message.
static SENDER_REFUSAL_TOLD: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);

pub fn channel_webhook_router() -> Router<Arc<AppState>> {
    Router::new().route("/webhooks/channels/:provider", post(webhook_h).get(whatsapp_challenge))
}

/// Meta's subscribe handshake.
async fn whatsapp_challenge(State(state): State<Arc<AppState>>, Path(provider): Path<String>, Query(q): Query<std::collections::HashMap<String, String>>) -> Response {
    if provider != "whatsapp" || q.get("hub.mode").map(String::as_str) != Some("subscribe") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let given = q.get("hub.verify_token").cloned().unwrap_or_default();
    if !given.is_empty() && accounts(&state.db, "whatsapp", None).iter().any(|a| pick(&a.secret, "verifyToken") == given) {
        return q.get("hub.challenge").cloned().unwrap_or_default().into_response();
    }
    StatusCode::FORBIDDEN.into_response()
}

/// Route normalized inbound events into threads, run the resulting turns, and post replies back.
/// Shared by the webhook and the Discord gateway websocket.
/// The chat-facing line when a bot couldn't answer: who, and the first line of why.
/// Anyone who can message the bot sees it, so URLs and hosts are cut, not just the first line kept.
pub(crate) fn failure_notice(speaker: Option<&str>, err: &str) -> String {
    static URL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)(:\s*)?(error sending request for url\s*)?\(?\b[a-z][a-z0-9+.-]*://[^\s)]*\)?").unwrap());
    let first = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unknown error");
    let why = URL.replace_all(first, "");
    let why = why.trim().trim_end_matches(|c: char| c == ':' || c == ',' || c.is_whitespace());
    let why: String = if why.is_empty() { "unknown error" } else { why }.chars().take(160).collect();
    format!("{} couldn't answer this time ({why}). Try again in a moment.", speaker.unwrap_or("The bot"))
}

pub async fn dispatch_events(st: &Arc<AppState>, acct: &Account, tx: Arc<dyn ChannelTransport>, events: Vec<Inbound>) {
    dispatch_events_with_files(st, acct, tx, events, Default::default()).await
}

/// [`dispatch_events`] for a payload that carried files (`channel_attachments::inbound_files`):
/// each message's files are downloaded and kept in the user's files before it is
/// recorded, so the thread message shows them as downloads.
///
/// Accepts every event (records it, queues its turn), then runs the turns. A
/// webhook that must answer the platform should use [`accept_and_ack`] instead,
/// so the answer goes out after the events are recorded but before the turns run.
pub async fn dispatch_events_with_files(st: &Arc<AppState>, acct: &Account, tx: Arc<dyn ChannelTransport>, events: Vec<Inbound>, files: crate::channel_attachments::InboundFiles) {
    let (turns, failed) = accept_events(st, acct, tx.clone(), events, files).await;
    if let Some(err) = failed {
        warn!(provider = tx.provider(), "channel inbound failed: {err}");
    }
    run_turns(st, turns).await;
}

/// The webhook answer for a batch of inbound events: record them all first,
/// then answer `200` and run their bot turns in the background. If recording
/// failed the answer is `500`, so the platform (or the cloud queue) delivers
/// again; events already recorded are no-ops on the retry, and their turns
/// still run.
pub async fn accept_and_ack(st: &Arc<AppState>, acct: &Account, tx: Arc<dyn ChannelTransport>, events: Vec<Inbound>, files: crate::channel_attachments::InboundFiles) -> Response {
    let (turns, failed) = accept_events(st, acct, tx.clone(), events, files).await;
    let st2 = st.clone();
    tokio::spawn(async move { run_turns(&st2, turns).await });
    match failed {
        None => Json(json!({ "ok": true })).into_response(),
        Some(err) => {
            warn!(provider = tx.provider(), "channel inbound failed; asking for redelivery: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "inbound_not_recorded" }))).into_response()
        }
    }
}

/// A bot turn an inbound message started. It is stored on the message's
/// `channel_message_log` row (`detail_json.turn`) before the platform is
/// answered, moves queued -> running -> done, and is picked up again by
/// [`recover_channel_turns`] after a restart.
#[derive(Clone)]
pub struct AcceptedTurn {
    pub voice_file: Option<String>,
    pub binding: BindingRow,
    pub remote_id: String,
    pub tx: Arc<dyn ChannelTransport>,
    pub session: String,
    pub bot: String,
    pub text: String,
    pub speaker: Option<String>,
    pub person: Option<String>,
}

fn set_turn_state(db: &DbHandle, binding: &str, remote_id: &str, turn: &Value) {
    if let Ok(c) = db.connect() {
        let _ = c.execute(
            "UPDATE channel_message_log SET detail_json = json_set(detail_json, '$.turn', json(?3)), updated_at = ?4 WHERE binding_id = ?1 AND direction = 'inbound' AND remote_id = ?2",
            params![binding, remote_id, turn.to_string(), crate::agent_gateway_routes::now()],
        );
    }
}

fn turn_json(t: &AcceptedTurn, state: &str) -> Value {
    json!({ "state": state, "voiceFile": if state == "queued" { t.voice_file.as_deref() } else { None }, "session": t.session, "bot": t.bot, "text": t.text, "speaker": t.speaker, "person": t.person })
}

/// Record every event and queue the turns they start. Notices (no bot on,
/// sender refused, pairing, Factory approval answers) are posted here. Returns
/// the queued turns and the first recording error, if any.
pub async fn accept_events(st: &Arc<AppState>, acct: &Account, tx: Arc<dyn ChannelTransport>, events: Vec<Inbound>, files: crate::channel_attachments::InboundFiles) -> (Vec<AcceptedTurn>, Option<String>) {
    let rt = crate::thread_routes::GizziRuntime { db: st.db.clone() };
    accept_events_with(st, &rt, acct, tx, events, files).await
}

/// [`accept_events`] with the thread runtime passed in (tests run without gizzi).
pub async fn accept_events_with<R: crate::thread_routes::ThreadRuntime>(
    st: &Arc<AppState>,
    rt: &R,
    acct: &Account,
    tx: Arc<dyn ChannelTransport>,
    events: Vec<Inbound>,
    files: crate::channel_attachments::InboundFiles,
) -> (Vec<AcceptedTurn>, Option<String>) {
    let mut turns = vec![];
    let mut failed = None;
    for mut e in events {
        if let Some(remote) = files.get(&e.remote_id).filter(|_| e.kind == InboundKind::Message && !e.own) {
            if matches!(tx.provider(), "discord" | "whatsapp") {
                // Voice references are private to this bound transport, not ordinary uploads.
                let enabled = find_binding_for(&st.db,&acct.owner,Some(&acct.id),tx.provider(),&e.conversation)
                    .is_some_and(|b| crate::channel_speech::mode(&b) != crate::channel_speech::Mode::Off);
                if e.text.as_deref().unwrap_or_default().trim().is_empty() || tx.provider()=="whatsapp" {
                    if !enabled { continue; }
                    e.text = Some("[Voice note]".into());
                }
            } else {
            let http: Arc<dyn HttpSend> = Arc::new(ReqwestSend);
            let cloud = crate::channel_attachments::CloudFiles::from_env(http.clone());
            let fetcher = crate::channel_attachments::Fetcher::for_account(tx.provider(), &acct.secret);
            let logged = message_already_logged(&st.db, tx.provider(), &e.remote_id);
            crate::channel_attachments::ingest_for_event(http, &cloud, &fetcher, tx.provider(), &mut e, remote, logged).await;
            }
        }
        // Managed Bots onboarding: a /start <nonce> to a freshly delivered
        // child bot pairs the Telegram user, answers in the chat, and never
        // reaches the bots below.
        if tx.provider() == "telegram" {
            if let Some(outcome) = pair_telegram_start(&st.db, acct, &e) {
                if let Err(err) = tx
                    .post(&Outbound {
                        workspace: e.workspace.clone(),
                        channel: e.channel.clone(),
                        thread: e.thread.clone(),
                        text: outcome.reply,
                        identity: None,
                    })
                    .await
                {
                    warn!(provider = "telegram", "pairing reply failed: {err:?}");
                }
                let st = st.clone();
                tokio::spawn(async move { notify_cloud_paired(&st, outcome.notify).await });
                continue;
            }
        }
        // Factory approval answers on Slack / SMS, and `verify <code>` owner pairing there and
        // on Discord / Teams / WhatsApp (the card-press owner check): checked against the
        // owner's verified identity and a one-time code, never routed to a bot.
        if e.kind == InboundKind::Message
            && !e.own
            && e.text
                .as_deref()
                .is_some_and(|t| crate::factory_approvals_channels::owns_text(tx.provider(), t))
        {
            let ans = crate::factory_approvals_channels::Answer { channel: tx.provider(), account: acct, sender: e.user.as_deref(), text: e.text.as_deref().unwrap_or(""), message_id: &e.message_id, forwarded: false };
            if let Some(reply) = crate::factory_approvals_channels::handle_answer(st, ans).await.filter(|r| !r.is_empty()) {
                let out = Outbound { workspace: e.workspace.clone(), channel: e.channel.clone(), thread: e.thread.clone(), text: reply, identity: None };
                if let Err(err) = tx.post(&out).await {
                    warn!(provider = tx.provider(), "factory approval reply failed: {err:?}");
                }
            }
            crate::channel_attachments::discard_kept(tx.provider(), &e.remote_id);
            continue;
        }
        // Who may make the bot act (audit S16): a sender the account's policy
        // doesn't allow is refused before anything is recorded or run.
        let mut from_owner = false;
        if !e.own {
            let rule = st.db.connect().map(|c| crate::channel_auth::account_rule(&c, &acct.id, tx.provider())).unwrap_or_default();
            from_owner = e.kind == InboundKind::Message && rule.is_owner(e.user.as_deref());
            if !rule.allows(e.user.as_deref()) {
                if let Ok(c) = st.db.connect() {
                    crate::channel_auth::record_rejection(
                        &c,
                        &crate::channel_auth::Rejection { channel: tx.provider(), binding: &acct.id, bot_id: acct.restricted_bot.as_deref(), owner: Some(&acct.owner), sender: e.user.as_deref() },
                    );
                }
                // Say why once per sender, so the owner can add themselves.
                let first = e.kind == InboundKind::Message
                    && SENDER_REFUSAL_TOLD.lock().map(|mut told| told.insert(format!("{}:{}", acct.id, e.user.as_deref().unwrap_or("")))).unwrap_or(false);
                if first {
                    let out = Outbound {
                        workspace: e.workspace.clone(),
                        channel: e.channel.clone(),
                        thread: e.thread.clone(),
                        text: crate::channel_auth::refusal_notice(tx.provider(), e.user.as_deref()),
                        identity: None,
                    };
                    if let Err(err) = tx.post(&out).await {
                        warn!(provider = tx.provider(), "sender refusal notice failed: {err:?}");
                    }
                }
                crate::channel_attachments::discard_kept(tx.provider(), &e.remote_id);
                continue;
            }
        }
        let routed = route_inbound(&st.db, rt, acct, tx.provider(), &e).await;
        // The owner's own words grow their Memory Drive (Settings → Memory →
        // Sources), whether or not a bot answers in this chat; never on a replay.
        // (A connection with no bot records nothing, so it counts too; capture
        // itself drops a repeat of the same message.)
        if from_owner && routed.as_ref().is_ok_and(|r| r.recorded == Recorded::New || r.binding.is_none()) {
            if let Some(said) = e.text.as_deref() {
                crate::memory_capture::owner_channel_turn(&st.db, &acct.owner, &crate::memory_capture::channel_label(tx.provider(), &e.channel), said);
            }
        }
        // Files kept for a message that was not recorded (a replay) are dropped, not left behind.
        crate::channel_attachments::discard_kept(tx.provider(), &e.remote_id);
        match routed {
            // Pause all bots: the message is recorded (it shows as unanswered in
            // Needs you) but no auto-reply starts. The verified owner still gets one.
            Ok(Routed { binding: Some(_), turn: Some((_, bot, _)), .. }) if !from_owner && crate::bots_pause::is_paused_db(&st.db, &acct.owner) => {
                tracing::info!(provider = %tx.provider(), bot = %bot, "bots paused: inbound kept, no auto-reply");
            }
            Ok(Routed { binding: Some(b), turn: Some((session, bot, text)), speaker, person, .. }) => {
                let voice_file = files.get(&e.remote_id).filter(|_| crate::channel_speech::mode(&b) != crate::channel_speech::Mode::Off).and_then(|items| items.iter().find_map(|item| match &item.source {
                    crate::channel_attachments::Source::WhatsAppVoice { id } if tx.provider()=="whatsapp" => Some(id.clone()),
                    crate::channel_attachments::Source::DiscordVoice { url } if tx.provider()=="discord" => Some(url.clone()),
                    crate::channel_attachments::Source::TelegramVoice { file_id } if tx.provider() == "telegram" => Some(file_id.clone()),
                    _ => None,
                }));
                let t = AcceptedTurn { voice_file, binding: b, remote_id: e.remote_id.clone(), tx: tx.clone(), session, bot, text, speaker, person };
                set_turn_state(&st.db, &t.binding.id, &t.remote_id, &turn_json(&t, "queued"));
                turns.push(t);
            }
            Ok(Routed { notice: Some(notice), binding, .. }) => {
                let posted = match &binding {
                    Some(b) => post_reply(&st.db, tx.as_ref(), b, &b.external_thread.clone().unwrap_or_default(), &notice).await,
                    None => tx
                        .post(&Outbound { workspace: e.workspace.clone(), channel: e.channel.clone(), thread: e.thread.clone(), text: notice, identity: None })
                        .await
                        .map(|_| ())
                        .map_err(|err| format!("{err:?}")),
                };
                if let Err(err) = posted {
                    warn!(provider = %tx.provider(), "channel notice failed: {err}");
                }
            }
            Ok(_) => {}
            Err(err) => {
                failed.get_or_insert(err);
            }
        }
    }
    (turns, failed)
}

/// Turns of one bot session run one at a time, in arrival order; other
/// conversations are not held up.
static SESSION_LOCKS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = std::sync::LazyLock::new(Default::default);

fn session_lock(session: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut locks = SESSION_LOCKS.lock().unwrap_or_else(|p| p.into_inner());
    if locks.len() > 4096 {
        locks.retain(|_, l| Arc::strong_count(l) > 1);
    }
    locks.entry(session.to_string()).or_default().clone()
}

pub async fn run_turns(st: &Arc<AppState>, turns: Vec<AcceptedTurn>) {
    for t in turns {
        run_turn(st, t).await;
    }
}

/// Run one accepted turn and post its reply (or a failure notice) back.
pub async fn run_turn(st: &Arc<AppState>, t: AcceptedTurn) {
    let lock = session_lock(&t.session);
    let _held = lock.lock().await;
    set_turn_state(&st.db, &t.binding.id, &t.remote_id, &turn_json(&t, "running"));
    use crate::channel_speech::{self, Mode};
    let mode = channel_speech::mode(&t.binding);
    let mut input = t.text.clone();
    if let Some(id) = t.voice_file.as_deref().filter(|_| mode != Mode::Off) {
        let transcript = match t.tx.voice_clip(t.binding.channel.as_deref().unwrap_or_default(), id).await {
            Some(clip) => channel_speech::transcribe(clip).await,
            None => None,
        };
        let Some(words) = transcript else {
            let thread = t.binding.external_thread.as_deref().unwrap_or_default();
            let notice = "I couldn't transcribe this voice note. Try a shorter note or send the message as text.";
            if post_reply(&st.db, t.tx.as_ref(), &t.binding, thread, notice).await.is_err() {
                warn!("voice note failure notice could not be confirmed");
            }
            set_turn_state(&st.db, &t.binding.id, &t.remote_id, &turn_json(&t, "speech_failed"));
            return;
        };
        input.push_str("\nVoice note transcript: ");
        input.push_str(&words);
    }
    let result = crate::agent_session_routes::send_bot_turn(&st.db, &t.session, &t.bot, &input).await;
    let speak = result.is_ok() && (mode == Mode::Always || (mode == Mode::Notes && t.voice_file.is_some()));
    let reply = match result {
        Ok(reply) => t.speaker.as_ref().map(|n| format!("{n}: {reply}")).unwrap_or(reply),
        // Say so in the chat: silence reads as "the bot is broken".
        Err(err) => {
            warn!("channel turn failed: {err}");
            failure_notice(t.speaker.as_deref(), &err.to_string())
        }
    };
    // The person may have asked for replies elsewhere (pinned channel); a group chat answers in place.
    let (b, tx) = match t.person.as_deref().and_then(|p| crate::people::choose_reply(&st.db, &t.binding.owner, p, Some(&t.binding), None)) {
        Some(c) if c.binding.id != t.binding.id => match transport_for(st, &c.binding) {
            Some(other) => (c.binding, other),
            None => (t.binding.clone(), t.tx.clone()),
        },
        _ => (t.binding.clone(), t.tx.clone()),
    };
    let thread = b.external_thread.clone().unwrap_or_default();
    if let Err(err) = crate::channel_gateway::post_speech_reply(&st.db, tx.as_ref(), &b, &thread, &reply, speak && b.id == t.binding.id).await {
        warn!(provider = %b.provider, "channel reply failed: {err}");
    }
    set_turn_state(&st.db, &t.binding.id, &t.remote_id, &turn_json(&t, "done"));
}

/// Confirm `unconfirmed` posts from platform history, for every binding whose
/// adapter can replay (see `Capabilities::history`). Returns how many it confirmed.
pub async fn reconcile_unconfirmed(st: &Arc<AppState>) -> usize {
    let ids: Vec<String> = st
        .db
        .connect()
        .ok()
        .and_then(|c| {
            c.prepare("SELECT DISTINCT binding_id FROM channel_message_log WHERE direction = 'outbound' AND state = 'unconfirmed'")
                .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
                .ok()
        })
        .unwrap_or_default();
    let mut confirmed = 0;
    for id in ids {
        let Some(b) = crate::channel_gateway::binding_by_id(&st.db, &id) else { continue };
        let Some(tx) = transport_for(st, &b) else { continue };
        if !tx.capabilities().history {
            continue;
        }
        match crate::channel_gateway::reconcile_binding(&st.db, tx.as_ref(), &b).await {
            Ok(n) => confirmed += n,
            Err(err) => warn!(provider = %b.provider, "reconciling unconfirmed posts failed: {err}"),
        }
    }
    confirmed
}

/// Restart recovery for inbound turns. A turn still `queued` never started:
/// it runs now. A turn still `running` was cut off part-way (it may already
/// have used tools), so it is not run twice: it becomes `interrupted` and the
/// chat is told to send the message again. Returns `(requeued, interrupted)`.
pub async fn recover_channel_turns(st: &Arc<AppState>) -> (usize, usize) {
    recover_channel_turns_with(st, |b| transport_for(st, b)).await
}

/// [`recover_channel_turns`] with the transport lookup passed in (tests).
pub async fn recover_channel_turns_with(st: &Arc<AppState>, resolve: impl Fn(&BindingRow) -> Option<Arc<dyn ChannelTransport>>) -> (usize, usize) {
    let rows: Vec<(String, String, String)> = match st.db.connect() {
        Ok(c) => c
            .prepare(
                "SELECT binding_id, remote_id, json_extract(detail_json, '$.turn') FROM channel_message_log
                 WHERE direction = 'inbound' AND json_extract(detail_json, '$.turn.state') IN ('queued', 'running') ORDER BY created_at",
            )
            .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
            .unwrap_or_default(),
        Err(_) => return (0, 0),
    };
    let (mut requeued, mut interrupted, mut queue) = (0, 0, vec![]);
    for (binding_id, remote_id, turn) in rows {
        let turn: Value = serde_json::from_str(&turn).unwrap_or(Value::Null);
        let Some(b) = crate::channel_gateway::binding_by_id(&st.db, &binding_id) else { continue };
        let Some(tx) = resolve(&b) else { continue };
        let t = AcceptedTurn {
            voice_file: turn["voiceFile"].as_str().map(str::to_owned),
            binding: b,
            remote_id,
            tx,
            session: turn["session"].as_str().unwrap_or_default().to_string(),
            bot: turn["bot"].as_str().unwrap_or_default().to_string(),
            text: turn["text"].as_str().unwrap_or_default().to_string(),
            speaker: turn["speaker"].as_str().map(str::to_string),
            person: turn["person"].as_str().map(str::to_string),
        };
        if t.session.is_empty() || t.bot.is_empty() {
            continue;
        }
        if turn["state"] == "queued" {
            requeued += 1;
            queue.push(t);
            continue;
        }
        interrupted += 1;
        set_turn_state(&st.db, &t.binding.id, &t.remote_id, &turn_json(&t, "interrupted"));
        let notice = format!("{} was interrupted by a restart before it finished. Send your message again to continue.", t.speaker.as_deref().unwrap_or("The bot"));
        if let Err(err) = post_reply(&st.db, t.tx.as_ref(), &t.binding, &t.binding.external_thread.clone().unwrap_or_default(), &notice).await {
            warn!(provider = %t.binding.provider, "interrupted-turn notice failed: {err}");
        }
    }
    run_turns(st, queue).await;
    (requeued, interrupted)
}

/// Whether this platform message already has a row in the log (a retry of a delivery we handled).
fn message_already_logged(db: &DbHandle, provider: &str, remote_id: &str) -> bool {
    db.connect()
        .ok()
        .and_then(|c| c.query_row("SELECT 1 FROM channel_message_log WHERE correlation_id = ?1 AND direction = 'inbound' LIMIT 1", params![format!("{provider}:{remote_id}")], |_| Ok(())).ok())
        .is_some()
}

/// What a managed-onboarding `/start <nonce>` produced.
pub(crate) struct PairingOutcome {
    pub(crate) reply: String,
    pub(crate) notify: PairingNotify,
}

/// The cloud onboarding row to report the pairing to. `pair_nonce` is echoed
/// back as the capability (the route requires state `connected` + nonce match).
pub(crate) struct PairingNotify {
    pub(crate) onboarding_id: String,
    pub(crate) pair_nonce: String,
}

/// Telegram Managed Bots pairing: the cloud wizard relayed a child bot token
/// here with a one-time nonce; the first person who opens the child bot and
/// sends `/start <nonce>` claims the Telegram account (their Telegram user id
/// becomes `tg_owner_user_id`) and the nonce burns. Returns `None` for
/// anything else — plain `/start`, a wrong nonce, our own echoes, other
/// providers — so normal routing is untouched.
pub(crate) fn pair_telegram_start(db: &DbHandle, acct: &Account, e: &Inbound) -> Option<PairingOutcome> {
    use rusqlite::OptionalExtension;
    if e.kind != InboundKind::Message || e.own {
        return None;
    }
    let text = e.text.as_deref()?.trim();
    let mut tokens = text.split_whitespace();
    let command = tokens.next()?.split('@').next()?; // group form: /start@ChildBot
    if command != "/start" {
        return None;
    }
    let nonce = tokens.next()?; // a plain /start routes normally
    let user = e.user.as_deref()?.to_string();
    let conn = db.connect().ok()?;
    let (pending, onboarding_id): (String, String) = conn
        .query_row(
            "SELECT COALESCE(pair_nonce, ''), COALESCE(pair_onboarding_id, '') FROM provider_account_bindings WHERE id = ?1 AND owner = ?2",
            params![acct.id, acct.owner],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()??;
    if pending.is_empty() || pending != nonce {
        return None;
    }
    // Claim atomically: a concurrent duplicate /start loses the race here.
    let claimed = conn
        .execute(
            "UPDATE provider_account_bindings SET tg_owner_user_id = ?2, pair_nonce = NULL, updated_at = ?3 WHERE id = ?1 AND owner = ?4 AND pair_nonce = ?5",
            params![acct.id, user, crate::agent_gateway_routes::now(), acct.owner, nonce],
        )
        .ok()?;
    if claimed == 0 {
        return None;
    }
    let name = member_bots(db, acct)
        .into_iter()
        .next()
        .map(|m| m.name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "your bot".to_string());
    Some(PairingOutcome {
        reply: format!("Connected. You're talking to {name} on Allternit."),
        notify: PairingNotify { onboarding_id, pair_nonce: nonce.to_string() },
    })
}

/// Report the pairing to the cloud onboarding row so its status flips to
/// `paired`. Best-effort: the reply above already told the user; a missed
/// call only leaves cloud status stale, and the user flow does not depend on it.
async fn notify_cloud_paired(st: &Arc<AppState>, notify: PairingNotify) {
    let Some(base) = st.config.cloud_api_url() else { return };
    let url = format!(
        "{}/api/v1/channel-onboarding/telegram/{}/paired",
        base.trim_end_matches('/'),
        notify.onboarding_id
    );
    let _ = crate::net_client::client()
        .post(&url)
        .json(&json!({ "pairNonce": notify.pair_nonce }))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
}

async fn webhook_h(State(state): State<Arc<AppState>>, Path(provider): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    // Slack events have their own routes; here only interactivity (a card press, form body
    // `payload=`) for a legacy signing-secret install. The shared app's presses come through
    // the cloud relay (`channel_actions::slack_interaction`).
    if provider == "slack" {
        return slack_interactivity(&state, &headers, &body).await;
    }
    if !PROVIDERS.contains(&provider.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let candidates = accounts(&state.db, &provider, None);
    // Bot Framework: a Bearer JWT (validated against Microsoft's JWKS, audience = the bot's app id).
    let mut matched = None;
    if provider == "teams" {
        if let (Some(authz), Ok(activity)) = (hdr(&headers, "authorization").filter(|a| a.starts_with("Bearer ")), serde_json::from_slice::<Value>(&body)) {
            for a in &candidates {
                let (id, pw) = (pick(&a.secret, "appId"), pick(&a.secret, "appPassword"));
                if id.is_empty() {
                    continue;
                }
                let auth = crate::teams_auth::shared(Arc::new(ReqwestSend), &id, &pw);
                if auth.validate(authz, &activity).await.is_ok() {
                    if let Some(tx) = build_transport(&provider, &a.secret, Arc::new(ReqwestSend)) {
                        matched = Some((a.clone(), tx));
                        break;
                    }
                }
            }
        }
    }
    let matched = matched.or_else(|| {
        candidates.into_iter().find_map(|a| {
            let tx = build_transport(&provider, &a.secret, Arc::new(ReqwestSend))?;
            tx.verify(&a.secret, &headers, &body).ok().map(|_| (a, tx))
        })
    });
    let Some((acct, tx)) = matched else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid_signature" }))).into_response();
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_json" }))).into_response();
    };
    // Card presses (OpenUI channels step 7): acked now, handled in the background.
    if let Some(resp) = card_presses(&state, &acct, &tx, &provider, &payload) {
        return resp;
    }
    // Factory approval answers (buttons, `approve <node> <code>`, `verify <code>`)
    // are read from the raw update (forwarding lives there) and never routed to a bot.
    if provider == "telegram" && crate::factory_approvals_channels::telegram_is_factory(&payload) {
        let st = state.clone();
        tokio::spawn(async move { crate::factory_approvals_channels::telegram_update(&st, &acct, &payload).await });
        return Json(json!({ "ok": true })).into_response();
    }
    let events = tx.normalize(&payload);
    let files = crate::channel_attachments::inbound_files(&provider, &payload);
    // WhatsApp batches: button replies (handled in the background) next to normal messages.
    if provider == "whatsapp" {
        let presses = crate::channel_actions::parse_whatsapp_buttons(&payload);
        if !presses.is_empty() {
            let _ =
                crate::channel_actions::spawn_presses(&state, &acct, tx.clone(), presses, &payload);
        }
    }
    // Recorded before the platform hears back; the turns run after.
    accept_and_ack(&state, &acct, tx, events, files).await
}

/// A card press (or Discord's PING) on Discord, Teams or Telegram: the platform's answer,
/// with the press handled in the background. `None` = not a press; route normally.
/// (WhatsApp presses ride in a batch with messages; `webhook_h` handles them inline.)
fn card_presses(
    state: &Arc<AppState>,
    acct: &Account,
    tx: &Arc<dyn ChannelTransport>,
    provider: &str,
    payload: &Value,
) -> Option<Response> {
    use crate::channel_actions as ca;
    let press = match provider {
        // The interactions endpoint must answer PING to be saved in the developer portal.
        "discord" if payload["type"].as_i64() == Some(1) => {
            return Some(Json(json!({ "type": 1 })).into_response())
        }
        // Any other component press (not ours) still needs an answer inside 3 s.
        "discord" if payload["type"].as_i64() == Some(3) => {
            match ca::parse_discord_component(payload) {
                Some(p) => p,
                None => return Some(Json(ca::discord_ack()).into_response()),
            }
        }
        "teams" => ca::parse_teams_action(payload)?,
        "telegram" => ca::parse_telegram_callback(payload)?,
        _ => return None,
    };
    Some(ca::spawn_presses(
        state,
        acct,
        tx.clone(),
        vec![press],
        payload,
    ))
}

/// `POST /webhooks/channels/slack`: Slack interactivity for a legacy (custom app) install,
/// verified with the runtime's Slack signing secret. Events and slash commands stay on their
/// own routes, so anything other than a `payload=` form is refused.
async fn slack_interactivity(state: &Arc<AppState>, headers: &HeaderMap, body: &Bytes) -> Response {
    let Some(payload) = crate::channel_actions::slack_form_payload(body) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(secret) = crate::config::AppConfig::load()
        .slack_signing_secret()
        .filter(|s| !s.is_empty())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if crate::slack_webhook_routes::verify_slack_signature(&secret, headers, body).is_err() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_signature" })),
        )
            .into_response();
    }
    let team = payload
        .pointer("/team/id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let slack = accounts(&state.db, "slack", None);
    // The connection for this team, else the legacy one (no team id is stored for it).
    let acct = slack.iter().find(|a| !team.is_empty() && pick(&a.secret, "teamId") == team).cloned().or_else(|| {
        let conn = state.db.connect().ok()?;
        conn.query_row(
            "SELECT id, owner FROM provider_account_bindings WHERE vendor = 'slack' AND auth_type = 'channel_oauth' AND external_account_id = 'legacy' ORDER BY created_at LIMIT 1",
            [],
            |r| Ok(Account { id: r.get(0)?, owner: r.get(1)?, restricted_bot: None, secret: String::new() }),
        )
        .ok()
    });
    let Some(acct) = acct else {
        return Json(json!({ "ok": true, "ignored": true })).into_response();
    };
    let Some(tx) = build_transport("slack", &acct.secret, Arc::new(ReqwestSend)) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "slack_not_configured" })),
        )
            .into_response();
    };
    crate::channel_actions::slack_interaction(state, &acct, tx, &payload)
}

// ---------------------------------------------------------------- Muse control lane

/// AAI transport for Bots whose vendor lane is `channel`: turns go out over
/// the account's channel transport and the vendor's replies come back as
/// `agent.message.completed` (who / whose / how from the binding). Anything
/// on another lane is passed through to `inner` untouched.
pub struct ChannelLaneTransport {
    state: Arc<AppState>,
    inner: Arc<dyn AaiTransport>,
    http: Arc<dyn HttpSend>,
}

impl ChannelLaneTransport {
    pub fn new(state: Arc<AppState>, inner: Arc<dyn AaiTransport>) -> Self {
        Self { state, inner, http: Arc::new(ReqwestSend) }
    }
    pub fn with_http(state: Arc<AppState>, inner: Arc<dyn AaiTransport>, http: Arc<dyn HttpSend>) -> Self {
        Self { state, inner, http }
    }
}

fn who_whose_how(binding: &Value) -> (String, String, String) {
    let g = |k: &str| binding.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let title = |s: String| s.chars().next().map(|c| c.to_uppercase().collect::<String>() + &s[c.len_utf8()..]).unwrap_or_default();
    let hint = |k: &str| binding.pointer(&format!("/capabilities/identity/{k}")).and_then(Value::as_str).map(str::to_string);
    let how = match g("adapterId").as_str() {
        "whatsapp" => "WhatsApp".to_string(),
        other => title(other.to_string()),
    };
    // who = the vendor's agent, whose = the vendor, how = the surface.
    (hint("who").unwrap_or_else(|| g("externalAgentId")), hint("whose").unwrap_or_else(|| title(g("vendor"))), hint("how").unwrap_or(how))
}

#[async_trait]
impl AaiTransport for ChannelLaneTransport {
    async fn call(&self, owner: &str, op: &str, binding: &Value, input: Value) -> Result<Value, AaiError> {
        self.call_cred(owner, op, binding, None, input).await
    }
    async fn append_transcript(&self, session_id: &str, text: &str, metadata: Value) -> Result<(), String> {
        self.inner.append_transcript(session_id, text, metadata).await
    }
    async fn call_cred(&self, owner: &str, op: &str, binding: &Value, credential: Option<&Value>, input: Value) -> Result<Value, AaiError> {
        if binding["preferredLane"].as_str() != Some("channel") {
            return self.inner.call_cred(owner, op, binding, credential, input).await;
        }
        let db = &self.state.db;
        let provider = binding["adapterId"].as_str().unwrap_or_default().to_string();
        let acct = accounts(db, &provider, binding["accountBindingId"].as_str()).into_iter().find(|a| a.owner == owner).ok_or_else(|| AaiError::new("AUTH_REQUIRED", format!("connect a {provider} account for this bot")))?;
        let tx = build_transport(&provider, &acct.secret, self.http.clone()).ok_or_else(|| AaiError::new("UNSUPPORTED", format!("{provider} is not a channel lane")))?;
        let pnid = pick(&acct.secret, "phoneNumberId");
        let contact = binding["externalAgentId"].as_str().unwrap_or_default().to_string();
        if contact.is_empty() {
            return Err(AaiError::new("UNSUPPORTED", "this bot has no contact to talk to on the channel"));
        }
        let conversation = format!("{provider}:{pnid}:{contact}");
        let internal = |e: String| AaiError::new("INTERNAL", e);
        match op {
            "agent.context.open" => {
                let thread = input["threadId"].as_str().ok_or_else(|| internal("threadId is required".into()))?;
                let mut e = ev(InboundKind::Message, conversation.clone(), pnid.clone(), String::new(), String::new());
                e.thread = Some(contact);
                ensure_binding_on(db, owner, thread, &provider, &e, Some(&acct.id)).map_err(|x| internal(x.to_string()))?;
                Ok(json!({ "contextId": conversation, "guarantee": "best_effort" }))
            }
            "agent.context.message" => {
                let b = find_binding_for(db, owner, Some(&acct.id), &provider, &conversation).ok_or_else(|| AaiError::new("CONTEXT_NOT_FOUND", "the channel conversation is not open"))?;
                let text = input["text"].as_str().unwrap_or_default().to_string();
                let corr = input["correlationId"].as_str().map(str::to_string).unwrap_or_else(|| crate::agent_gateway_routes::id("lane"));
                let r = send(db, tx.as_ref(), owner, &b.thread_id, &SendReq { text, correlation_id: Some(corr), ..Default::default() }).await.map_err(internal)?;
                match r {
                    SendOutcome::Sent { remote_id, .. } => Ok(json!({ "accepted": true, "remoteId": remote_id })),
                    SendOutcome::Replay { state, remote_id } if state == "confirmed" => Ok(json!({ "accepted": true, "remoteId": remote_id })),
                    SendOutcome::Unconfirmed { .. } | SendOutcome::Replay { .. } => {
                        let mut e = AaiError::new("DELIVERY_UNCONFIRMED", "the message may not have been delivered");
                        e.retryable = false;
                        Err(e)
                    }
                    SendOutcome::ApprovalRequired { .. } => Err(AaiError::new("APPROVAL_REQUIRED", "posting on this channel needs approval")),
                    SendOutcome::Denied(m) => Err(AaiError::new("CHANNEL_POLICY", m)),
                    SendOutcome::Rejected(m) => Err(AaiError::new("CHANNEL_REJECTED", m)),
                    SendOutcome::RateLimited { .. } => {
                        let mut e = AaiError::new("RATE_LIMITED", "the channel is rate limiting posts; nothing was sent");
                        e.retryable = true;
                        Err(e)
                    }
                    SendOutcome::ReadOnly | SendOutcome::NoBinding => Err(AaiError::new("CONTEXT_NOT_FOUND", "the channel conversation is not writable")),
                }
            }
            "agent.events" => {
                let b = find_binding_for(db, owner, Some(&acct.id), &provider, &conversation).ok_or_else(|| AaiError::new("CONTEXT_NOT_FOUND", "the channel conversation is not open"))?;
                let after: i64 = input["cursor"].as_str().and_then(|c| c.parse().ok()).unwrap_or(0);
                let limit = input["limit"].as_i64().unwrap_or(200).clamp(1, 500);
                let conn = db.connect().map_err(|e| internal(e.to_string()))?;
                let mut q = conn
                    .prepare("SELECT rowid, remote_id, detail_json FROM channel_message_log WHERE binding_id = ?1 AND direction = 'inbound' AND kind = 'message' AND rowid > ?2 ORDER BY rowid LIMIT ?3")
                    .map_err(|e| internal(e.to_string()))?;
                let rows: Vec<(i64, String, String)> = q
                    .query_map(params![b.id, after, limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .map_err(|e| internal(e.to_string()))?
                    .filter_map(Result::ok)
                    .collect();
                let (who, whose, how) = who_whose_how(binding);
                let cursor = rows.last().map(|r| r.0.to_string()).or_else(|| input["cursor"].as_str().map(str::to_string));
                let events: Vec<Value> = rows
                    .iter()
                    .map(|(_, remote, detail)| {
                        let d: Value = serde_json::from_str(detail).unwrap_or(Value::Null);
                        json!({
                            "type": "agent.message.completed", "remote_event_id": remote, "lane": "channel", "guarantee": "best_effort",
                            "who": who, "whose": whose, "how": how,
                            "payload": { "text": d["text"] },
                        })
                    })
                    .collect();
                Ok(json!({ "events": events, "cursor": cursor }))
            }
            "agent.context.close" => Ok(json!({ "closed": true })),
            other => Err(AaiError::new("UNSUPPORTED", format!("{other} is not available on a channel lane"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeHttp {
        sent: Mutex<Vec<HttpReq>>,
        reply: Mutex<Option<Result<HttpResp, String>>>,
        /// (url, text fields, file field, file name) of each multipart upload.
        uploads: Mutex<Vec<(String, Vec<(String, String)>, String, String)>>,
    }
    #[async_trait]
    impl HttpSend for FakeHttp {
        async fn post_multipart(&self, url: &str, fields: Vec<(String, String)>, file_field: &str, file: &crate::channel_files::ChannelFile) -> Result<HttpResp, String> {
            self.uploads.lock().unwrap().push((url.into(), fields, file_field.into(), file.filename.clone()));
            self.reply.lock().unwrap().clone().unwrap_or(Ok(HttpResp { status: 200, body: json!({}) }))
        }
        async fn post_json(&self, req: HttpReq) -> Result<HttpResp, String> {
            self.sent.lock().unwrap().push(req);
            self.reply.lock().unwrap().clone().unwrap_or(Ok(HttpResp { status: 200, body: json!({}) }))
        }
        async fn get_json(&self, url: &str) -> Result<HttpResp, String> {
            self.sent.lock().unwrap().push(HttpReq { url: url.into(), headers: vec![], body: json!(null) });
            self.reply.lock().unwrap().clone().unwrap_or(Ok(HttpResp { status: 200, body: json!({}) }))
        }
    }
    fn reply(status: u16, body: Value) -> Option<Result<HttpResp, String>> {
        Some(Ok(HttpResp { status, body }))
    }

    #[tokio::test]
    async fn telegram_webhook_points_the_bot_at_its_public_address() {
        let http = FakeHttp { sent: Mutex::new(vec![]), reply: Mutex::new(reply(200, json!({ "ok": true, "result": true }))), uploads: Mutex::default() };
        telegram_set_webhook(&http, "123:abc", "https://api.allternit.com/channels/in/k", "s3cret").await.unwrap();
        let sent = http.sent.lock().unwrap();
        assert_eq!(sent[0].url, "https://api.telegram.org/bot123:abc/setWebhook");
        assert_eq!(sent[0].body, json!({ "url": "https://api.allternit.com/channels/in/k", "secret_token": "s3cret" }));
    }

    #[tokio::test]
    async fn telegram_webhook_refuses_plain_http_and_reports_telegram_errors() {
        let http = FakeHttp { sent: Mutex::new(vec![]), reply: Mutex::new(reply(400, json!({ "ok": false, "description": "Bad Request: bad webhook" }))), uploads: Mutex::default() };
        assert!(telegram_set_webhook(&http, "t", "http://x", "s").await.unwrap_err().contains("https"));
        assert!(http.sent.lock().unwrap().is_empty());
        let err = telegram_set_webhook(&http, "t", "https://x", "s").await.unwrap_err();
        assert!(err.contains("bad webhook"), "{err}");
    }

    fn tg_card(output: Value, prose: &str) -> crate::channel_cards::ChannelCard {
        crate::channel_cards::ChannelCard {
            card_id: "e".repeat(32),
            provider: crate::answer_contract::ChannelProvider::Telegram,
            envelope: json!({}),
            render: crate::answer_contract::ChannelCardRenderOutput {
                output,
                text: "fallback".into(),
                action_map: Default::default(),
                charts: vec![],
                forms: Default::default(),
                state: Default::default(),
                lang_source: String::new(),
            },
            prose: prose.into(),
            follow_up: false,
        }
    }

    #[test]
    fn telegram_remote_ids_are_chat_colon_message() {
        assert_eq!(
            telegram_remote_id("-100123", &json!({ "result": { "message_id": 9 } })).as_deref(),
            Some("-100123:9")
        );
        assert_eq!(telegram_remote_id("5", &json!({ "result": true })), None);
        assert_eq!(
            telegram_split_remote_id("-100123:9"),
            Some(("-100123".to_string(), 9))
        );
        assert_eq!(telegram_split_remote_id("nope"), None);
        assert_eq!(telegram_split_remote_id("5:x"), None);
    }

    #[tokio::test]
    async fn a_telegram_card_posts_the_keyboard_and_returns_chat_colon_message() {
        let http = Arc::new(FakeHttp {
            sent: Mutex::default(),
            reply: Mutex::new(reply(
                200,
                json!({ "ok": true, "result": { "message_id": 77 } }),
            )),
            uploads: Mutex::default(),
        });
        let t = TelegramTransport {
            http: http.clone(),
            bot_token: Some("1:abc".into()),
            own_identity: None,
        };
        assert_eq!(
            t.card_support(),
            crate::channel_cards::CardSupport {
                post: true,
                edit: true
            }
        );
        let kb = json!({ "inline_keyboard": [[{ "text": "Approve", "callback_data": "ca:eeeeeeee:0" }]] });
        let card = tg_card(
            json!({ "blocks": [{ "type": "paragraph", "text": "Ticket 12" }], "keyboard": [[{ "text": "Approve", "callback_data": "a0" }]] }),
            "",
        );
        let out = Outbound {
            workspace: None,
            channel: "-100123".into(),
            thread: None,
            text: "fallback".into(),
            identity: None,
        };
        let r = t.post_card(&out, &card).await.unwrap();
        assert_eq!(r.remote_id, "-100123:77");
        let sent = http.sent.lock().unwrap();
        assert_eq!(
            sent.len(),
            1,
            "no prose and no chart: only the card message"
        );
        assert_eq!(sent[0].url, "https://api.telegram.org/bot1:abc/sendMessage");
        assert_eq!(sent[0].body["reply_markup"], kb);
        assert_eq!(sent[0].body["text"], "Ticket 12");
        assert_eq!(sent[0].body["chat_id"], "-100123");
        drop(sent);
        // No text in the payload: refused, the gateway sends text instead.
        assert!(matches!(
            t.post_card(&out, &tg_card(json!({ "x": 1 }), "")).await,
            Err(PostError::Rejected(_))
        ));
    }

    #[tokio::test]
    async fn a_telegram_update_edits_the_message_and_not_modified_is_success() {
        let http = Arc::new(FakeHttp {
            sent: Mutex::default(),
            reply: Mutex::new(reply(200, json!({ "ok": true, "result": true }))),
            uploads: Mutex::default(),
        });
        let t = TelegramTransport {
            http: http.clone(),
            bot_token: Some("1:abc".into()),
            own_identity: None,
        };
        let out = Outbound {
            workspace: None,
            channel: "-100123".into(),
            thread: None,
            text: String::new(),
            identity: None,
        };
        let card = tg_card(json!({ "blocks": [{ "type": "paragraph", "text": "Done" }], "keyboard": [] }), "");
        let r = t.update_card(&out, "-100123:77", &card).await.unwrap();
        assert_eq!(r.remote_id, "-100123:77");
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(
            sent.url,
            "https://api.telegram.org/bot1:abc/editMessageText"
        );
        assert_eq!(
            (
                sent.body["chat_id"].as_str(),
                sent.body["message_id"].as_i64()
            ),
            (Some("-100123"), Some(77))
        );
        *http.reply.lock().unwrap() = reply(
            400,
            json!({ "ok": false, "description": "Bad Request: message is not modified" }),
        );
        assert!(t.update_card(&out, "-100123:77", &card).await.is_ok());
        assert!(matches!(
            t.update_card(&out, "garbage", &card).await,
            Err(PostError::Rejected(_))
        ));
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
        }
        h
    }
    fn hmac_raw(key: &[u8], body: &[u8]) -> Vec<u8> {
        let mut m = HmacSha256::new_from_slice(key).unwrap();
        m.update(body);
        m.finalize().into_bytes().to_vec()
    }

    // ---- Telegram (Bot API Update JSON)

    #[test]
    fn telegram_verifies_the_webhook_secret_token() {
        let t = TelegramTransport { http: Arc::new(FakeHttp::default()), bot_token: None, own_identity: None };
        let secret = json!({ "botToken": "123:abc", "webhookSecret": "s3cret-token" }).to_string();
        assert!(t.verify(&secret, &headers(&[("x-telegram-bot-api-secret-token", "s3cret-token")]), b"{}").is_ok());
        assert!(t.verify(&secret, &headers(&[("x-telegram-bot-api-secret-token", "s3cret-tokeX")]), b"{}").is_err());
        assert!(t.verify(&secret, &headers(&[]), b"{}").is_err());
        // No configured secret: never accept, even an empty header.
        assert!(t.verify(&json!({ "botToken": "123:abc" }).to_string(), &headers(&[("x-telegram-bot-api-secret-token", "")]), b"{}").is_err());
    }

    #[test]
    fn telegram_updates_normalize() {
        let m = json!({ "update_id": 900, "message": { "message_id": 42, "message_thread_id": 7, "date": 1, "text": "hi bot",
            "chat": { "id": -1001234, "type": "supergroup", "title": "Ops" }, "from": { "id": 55, "is_bot": false, "first_name": "Dana" } } });
        let e = &telegram_normalize(&m)[0];
        assert_eq!((e.kind, e.conversation.as_str(), e.channel.as_str(), e.thread.as_deref()), (InboundKind::Message, "telegram:-1001234", "-1001234", Some("7")));
        assert_eq!((e.remote_id.as_str(), e.message_id.as_str(), e.text.as_deref(), e.user.as_deref(), e.cursor.as_deref()), ("-1001234:42", "42", Some("hi bot"), Some("55"), Some("900")));
        assert!(!e.own);
        let mut bot = m.clone();
        bot["message"]["from"]["is_bot"] = json!(true);
        assert!(telegram_normalize(&bot)[0].own);
        let ed = json!({ "update_id": 901, "edited_message": { "message_id": 42, "edit_date": 5, "text": "hi bot!", "chat": { "id": -1001234 }, "from": { "id": 55 } } });
        let e = &telegram_normalize(&ed)[0];
        assert_eq!((e.kind, e.remote_id.as_str(), e.message_id.as_str()), (InboundKind::Edited, "edit:-1001234:42:5", "42"));
        let photo = json!({ "update_id": 902, "channel_post": { "message_id": 3, "caption": "chart", "chat": { "id": -100999 }, "sender_chat": { "id": -100999 } } });
        assert_eq!(telegram_normalize(&photo)[0].text.as_deref(), Some("chart"));
        let r = json!({ "update_id": 903, "message_reaction": { "chat": { "id": -1001234 }, "message_id": 42, "user": { "id": 55 }, "date": 1,
            "old_reaction": [], "new_reaction": [{ "type": "emoji", "emoji": "👍" }] } });
        let e = &telegram_normalize(&r)[0];
        assert_eq!((e.kind, e.message_id.as_str(), e.reaction.as_deref(), e.added), (InboundKind::ReactionUpdated, "42", Some("👍"), Some(true)));
        let gone = json!({ "update_id": 904, "message_reaction": { "chat": { "id": -1001234 }, "message_id": 42, "user": { "id": 55 },
            "old_reaction": [{ "type": "emoji", "emoji": "👍" }], "new_reaction": [] } });
        assert_eq!(telegram_normalize(&gone)[0].added, Some(false));
        assert!(telegram_normalize(&json!({ "update_id": 905, "poll": {} })).is_empty());
    }

    #[tokio::test]
    async fn telegram_posts_with_send_message_into_the_topic() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 77 } }));
        let t = build_transport("telegram", &json!({ "botToken": "123:abc", "webhookSecret": "x", "botUsername": "scout_bot" }).to_string(), http.clone()).unwrap();
        let out = Outbound { workspace: None, channel: "-1001234".into(), thread: Some("7".into()), text: "3 new leads".into(), identity: None };
        let r = t.post(&out).await.unwrap();
        assert_eq!(r, Receipt { remote_id: "-1001234:77".into(), relayed: false });
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(sent.url, "https://api.telegram.org/bot123:abc/sendMessage");
        assert_eq!(sent.body, json!({ "chat_id": "-1001234", "text": "3 new leads", "message_thread_id": 7 }));
        // Posting as someone other than the bot is relayed with their name.
        *http.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 78 } }));
        let r = t.post(&Outbound { identity: Some("Scout".into()), thread: None, ..out.clone() }).await.unwrap();
        assert!(r.relayed);
        assert_eq!(http.sent.lock().unwrap()[1].body["text"], "Scout: 3 new leads");
        *http.reply.lock().unwrap() = reply(403, json!({ "ok": false, "description": "Forbidden: bot was kicked" }));
        assert!(matches!(t.post(&out).await, Err(PostError::Rejected(_))));
        let none = TelegramTransport { http, bot_token: None, own_identity: None };
        assert!(matches!(none.post(&out).await, Err(PostError::Rejected(_))));
    }

    fn file(name: &str, mime: &str) -> crate::channel_files::ChannelFile {
        crate::channel_files::ChannelFile { filename: name.into(), mime: mime.into(), data: b"bytes".to_vec() }
    }

    #[tokio::test]
    async fn telegram_sends_one_file_with_the_text_as_its_caption() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 91 } }));
        let t = TelegramTransport { http: http.clone(), bot_token: Some("123:abc".into()), own_identity: None };
        let out = Outbound { workspace: None, channel: "-1001234".into(), thread: Some("7".into()), text: "Here is the report".into(), identity: None };
        // A PDF goes as a document, a PNG as a photo; the text rides as the caption.
        let r = t.post_files(&out, &[file("report.pdf", "application/pdf")]).await.unwrap();
        assert_eq!(r.remote_id, "-1001234:91");
        t.post_files(&out, &[file("chart.png", "image/png")]).await.unwrap();
        let mut note = file("reply.ogg", "audio/ogg");
        note.data = b"OggS....OpusHead".to_vec();
        t.post_voice(&out, &note).await.unwrap();
        let up = http.uploads.lock().unwrap().clone();
        assert_eq!((up[0].0.as_str(), up[0].2.as_str(), up[0].3.as_str()), ("https://api.telegram.org/bot123:abc/sendDocument", "document", "report.pdf"));
        assert_eq!((up[1].0.as_str(), up[1].2.as_str()), ("https://api.telegram.org/bot123:abc/sendPhoto", "photo"));
        assert_eq!((up[2].0.as_str(), up[2].2.as_str()), ("https://api.telegram.org/bot123:abc/sendVoice", "voice"));
        assert!(up[0].1.contains(&("caption".to_string(), "Here is the report".to_string())));
        assert!(up[0].1.contains(&("chat_id".to_string(), "-1001234".to_string())));
        assert!(up[0].1.contains(&("message_thread_id".to_string(), "7".to_string())));
        assert!(http.sent.lock().unwrap().is_empty(), "no separate text message");
    }

    #[tokio::test]
    async fn telegram_posts_the_text_first_when_there_are_several_files_or_a_long_text() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 5 } }));
        let t = TelegramTransport { http: http.clone(), bot_token: Some("123:abc".into()), own_identity: None };
        let mut out = Outbound { workspace: None, channel: "42".into(), thread: None, text: "Two files".into(), identity: Some("Scout".into()) };
        let r = t.post_files(&out, &[file("a.txt", "text/plain"), file("b.txt", "text/plain")]).await.unwrap();
        assert_eq!(http.sent.lock().unwrap()[0].body["text"], "Scout: Two files", "relayed under the bot's name");
        let up = http.uploads.lock().unwrap().clone();
        assert_eq!(up.len(), 2);
        assert!(up.iter().all(|u| !u.1.iter().any(|(k, _)| k == "caption")));
        assert!(r.relayed);
        // One file but a caption longer than Telegram allows.
        out.text = "x".repeat(1100);
        t.post_files(&out, &[file("c.txt", "text/plain")]).await.unwrap();
        assert_eq!(http.sent.lock().unwrap().len(), 2);
        assert!(!http.uploads.lock().unwrap()[2].1.iter().any(|(k, _)| k == "caption"));
    }

    #[tokio::test]
    async fn telegram_failures_are_definite_unless_something_already_went_out() {
        let http = Arc::new(FakeHttp::default());
        let t = TelegramTransport { http: http.clone(), bot_token: Some("123:abc".into()), own_identity: None };
        let out = Outbound { workspace: None, channel: "42".into(), thread: None, text: "hi".into(), identity: None };
        *http.reply.lock().unwrap() = reply(400, json!({ "ok": false, "description": "Bad Request: file is too big" }));
        assert!(matches!(t.post_files(&out, &[file("a.bin", "application/octet-stream")]).await, Err(PostError::Rejected(m)) if m.contains("too big")));
        // The text went out, then the file was refused: not safe to retry as if nothing was sent.
        let two = [file("a.txt", "text/plain"), file("b.txt", "text/plain")];
        *http.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 1 } }));
        let ok_then_fail = Arc::new(FakeHttp::default());
        *ok_then_fail.reply.lock().unwrap() = reply(200, json!({ "ok": true, "result": { "message_id": 1 } }));
        let t2 = TelegramTransport { http: ok_then_fail.clone(), bot_token: Some("123:abc".into()), own_identity: None };
        t2.post(&out).await.unwrap();
        *ok_then_fail.reply.lock().unwrap() = Some(Err("timeout".into()));
        assert!(matches!(t2.post_files(&out, &two).await, Err(PostError::Uncertain(_))));
        let none = TelegramTransport { http, bot_token: None, own_identity: None };
        assert!(matches!(none.post_files(&out, &two).await, Err(PostError::Rejected(_))));
    }

    #[tokio::test]
    async fn platforms_without_a_bot_attachment_path_refuse_in_a_word_the_start_route_understands() {
        let t = DiscordTransport { http: Arc::new(FakeHttp::default()), webhook_url: None, own_identity: None };
        let out = Outbound { workspace: None, channel: "c".into(), thread: None, text: "hi".into(), identity: None };
        assert_eq!(t.post_files(&out, &[file("a.png", "image/png")]).await, Err(PostError::Rejected("attachments_unsupported".into())));
    }

    // ---- Teams (Bot Framework activity JSON)

    #[test]
    fn teams_verifies_the_outgoing_webhook_hmac() {
        let key = b"super-secret-key-bytes";
        let token = base64::engine::general_purpose::STANDARD.encode(key);
        let body = br#"{"type":"message"}"#;
        let good = format!("HMAC {}", base64::engine::general_purpose::STANDARD.encode(hmac_raw(key, body)));
        let t = TeamsTransport { auth: None, http: Arc::new(FakeHttp::default()), access_token: None, own_identity: None };
        assert!(t.verify(&json!({ "securityToken": token }).to_string(), &headers(&[("authorization", &good)]), body).is_ok());
        assert!(t.verify(&token, &headers(&[("authorization", &good)]), body).is_ok());
        assert!(t.verify(&token, &headers(&[("authorization", &good)]), br#"{"type":"tampered"}"#).is_err());
        assert!(t.verify(&token, &headers(&[]), body).is_err());
    }

    #[test]
    fn teams_activities_normalize() {
        let conv = "19:abc@thread.tacv2;messageid=1700000000000";
        let msg = json!({ "type": "message", "id": "1700000000123", "timestamp": "2026-01-01T00:00:00Z", "serviceUrl": "https://smba.trafficmanager.net/amer/", "channelId": "msteams",
            "from": { "id": "29:user", "name": "Sam" }, "conversation": { "id": conv, "conversationType": "channel", "tenantId": "t1" }, "recipient": { "id": "28:bot" }, "text": "hello team" });
        let e = &teams_normalize(&msg)[0];
        assert_eq!((e.kind, e.conversation.as_str(), e.text.as_deref(), e.cursor.as_deref()), (InboundKind::Message, format!("teams:{conv}").as_str(), Some("hello team"), Some("1700000000123")));
        assert_eq!(e.workspace.as_deref(), Some("https://smba.trafficmanager.net/amer/"));
        assert!(!e.own);
        let mut bot = msg.clone();
        bot["from"]["role"] = json!("bot");
        assert!(teams_normalize(&bot)[0].own);
        let react = json!({ "type": "messageReaction", "conversation": { "id": conv }, "from": { "id": "29:user" }, "replyToId": "1700000000123", "timestamp": "t", "reactionsAdded": [{ "type": "like" }], "reactionsRemoved": [{ "type": "heart" }] });
        let r = teams_normalize(&react);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].added, r[0].reaction.as_deref(), r[0].message_id.as_str()), (Some(true), Some("like"), "1700000000123"));
        assert_eq!(r[1].added, Some(false));
        let mut upd = msg.clone();
        upd["type"] = json!("messageUpdate");
        assert_eq!(teams_normalize(&upd)[0].kind, InboundKind::Edited);
        let mut del = msg.clone();
        del["type"] = json!("messageDelete");
        assert_eq!(teams_normalize(&del)[0].kind, InboundKind::Deleted);
        assert!(teams_normalize(&json!({ "type": "typing", "conversation": { "id": conv } })).is_empty());
    }

    #[tokio::test]
    async fn teams_posts_to_the_service_url_and_reads_the_activity_id() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(201, json!({ "id": "1700000000999" }));
        let t = TeamsTransport { auth: None, http: http.clone(), access_token: Some("tok".into()), own_identity: Some("28:bot".into()) };
        let out = Outbound { workspace: Some("https://smba.trafficmanager.net/amer/".into()), channel: "19:abc@thread.tacv2".into(), thread: None, text: "hi".into(), identity: None };
        assert_eq!(t.post(&out).await.unwrap(), Receipt { remote_id: "1700000000999".into(), relayed: false });
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(sent.url, "https://smba.trafficmanager.net/amer/v3/conversations/19:abc@thread.tacv2/activities");
        assert_eq!(sent.headers[0].1, "Bearer tok");
        assert_eq!(sent.body["type"], "message");
        let relayed = t.post(&Outbound { identity: Some("Gizzi".into()), ..out.clone() }).await.unwrap();
        assert!(relayed.relayed);
        assert_eq!(http.sent.lock().unwrap()[1].body["text"], "Gizzi: hi");
        *http.reply.lock().unwrap() = reply(503, json!({}));
        assert!(matches!(t.post(&out).await, Err(PostError::Uncertain(_))));
        *http.reply.lock().unwrap() = reply(403, json!({ "error": "forbidden" }));
        assert!(matches!(t.post(&out).await, Err(PostError::Rejected(_))));
        *http.reply.lock().unwrap() = Some(Err("timeout".into()));
        assert!(matches!(t.post(&out).await, Err(PostError::Uncertain(_))));
    }

    // ---- Discord (gateway dispatch + webhook post)

    #[test]
    fn discord_verifies_ed25519_and_normalizes_gateway_events() {
        use ed25519_dalek::{Signer, SigningKey};
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk = hex::encode(sk.verifying_key().to_bytes());
        let body = br#"{"type":1}"#;
        let ts = "1700000000";
        let mut msg = ts.as_bytes().to_vec();
        msg.extend_from_slice(body);
        let sig = hex::encode(sk.sign(&msg).to_bytes());
        let d = DiscordTransport { http: Arc::new(FakeHttp::default()), webhook_url: None, own_identity: None };
        let secret = json!({ "publicKey": pk }).to_string();
        assert!(d.verify(&secret, &headers(&[("x-signature-ed25519", &sig), ("x-signature-timestamp", ts)]), body).is_ok());
        assert!(d.verify(&secret, &headers(&[("x-signature-ed25519", &sig), ("x-signature-timestamp", "1700000001")]), body).is_err());
        assert!(d.verify(&secret, &headers(&[("x-signature-ed25519", &sig), ("x-signature-timestamp", ts)]), b"{}").is_err());

        let create = json!({ "op": 0, "t": "MESSAGE_CREATE", "s": 42, "d": { "id": "1100000000000000001", "channel_id": "222", "guild_id": "333", "content": "hey", "author": { "id": "444", "username": "sam", "bot": false } } });
        let e = &discord_normalize(&create)[0];
        assert_eq!((e.conversation.as_str(), e.workspace.as_deref(), e.text.as_deref(), e.own), ("discord:222", Some("333"), Some("hey"), false));
        assert!(discord_normalize(&json!({ "t": "MESSAGE_CREATE", "d": { "id": "1", "channel_id": "222", "author": { "id": "9", "bot": true } } }))[0].own);
        assert_eq!(discord_normalize(&json!({ "t": "MESSAGE_UPDATE", "d": { "id": "1", "channel_id": "222", "content": "hey!", "edited_timestamp": "x" } }))[0].kind, InboundKind::Edited);
        assert_eq!(discord_normalize(&json!({ "t": "MESSAGE_DELETE", "d": { "id": "1", "channel_id": "222" } }))[0].kind, InboundKind::Deleted);
        let r = &discord_normalize(&json!({ "t": "MESSAGE_REACTION_REMOVE", "s": 5, "d": { "user_id": "444", "channel_id": "222", "message_id": "1", "emoji": { "name": "fire" } } }))[0];
        assert_eq!((r.reaction.as_deref(), r.added, r.message_id.as_str()), (Some("fire"), Some(false), "1"));
        assert!(discord_normalize(&json!({ "t": "TYPING_START", "d": { "channel_id": "222" } })).is_empty());
    }

    #[tokio::test]
    async fn discord_posts_through_the_webhook_and_flags_identity_relays() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "id": "1100000000000000777" }));
        let d = DiscordTransport { http: http.clone(), webhook_url: Some("https://discord.com/api/webhooks/1/abc".into()), own_identity: None };
        let out = Outbound { workspace: None, channel: "222".into(), thread: Some("555".into()), text: "hi".into(), identity: Some("Gizzi".into()) };
        let r = d.post(&out).await.unwrap();
        assert!(r.relayed);
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(sent.url, "https://discord.com/api/webhooks/1/abc?wait=true&thread_id=555");
        assert_eq!(sent.body["username"], "Gizzi");
        assert_eq!(r.remote_id, "1100000000000000777");
    }

    // ---- WhatsApp Business Cloud API

    fn wa_payload() -> Value {
        json!({ "object": "whatsapp_business_account", "entry": [{ "id": "WABA1", "changes": [{ "field": "messages", "value": {
            "messaging_product": "whatsapp", "metadata": { "display_phone_number": "15550001111", "phone_number_id": "PN1" },
            "contacts": [{ "profile": { "name": "Sam" }, "wa_id": "15551234567" }],
            "messages": [
                { "from": "15551234567", "id": "wamid.A", "timestamp": "1700000000", "type": "text", "text": { "body": "hello" } },
                { "from": "15551234567", "id": "wamid.R", "timestamp": "1700000001", "type": "reaction", "reaction": { "message_id": "wamid.OUT", "emoji": "\u{1F44D}" } }
            ],
            "statuses": [{ "id": "wamid.OUT", "status": "delivered", "timestamp": "1700000002", "recipient_id": "15551234567" }]
        } }] }] })
    }

    #[test]
    fn whatsapp_verifies_the_app_secret_signature_and_normalizes_entries() {
        let body = wa_payload().to_string();
        let sig = format!("sha256={}", hex::encode(hmac_raw(b"app-secret", body.as_bytes())));
        let w = WhatsAppTransport { http: Arc::new(FakeHttp::default()), access_token: None, own_identity: None };
        let secret = json!({ "appSecret": "app-secret" }).to_string();
        assert!(w.verify(&secret, &headers(&[("x-hub-signature-256", &sig)]), body.as_bytes()).is_ok());
        assert!(w.verify(&secret, &headers(&[("x-hub-signature-256", &sig)]), b"{}").is_err());
        assert!(w.verify("wrong", &headers(&[("x-hub-signature-256", &sig)]), body.as_bytes()).is_err());
        let evs = w.normalize(&serde_json::from_str(&body).unwrap());
        assert_eq!(evs.len(), 3);
        assert_eq!((evs[0].kind, evs[0].conversation.as_str(), evs[0].text.as_deref(), evs[0].cursor.as_deref()), (InboundKind::Message, "whatsapp:PN1:15551234567", Some("hello"), Some("1700000000")));
        assert_eq!((evs[1].kind, evs[1].message_id.as_str(), evs[1].added), (InboundKind::ReactionUpdated, "wamid.OUT", Some(true)));
        assert_eq!((evs[2].kind, evs[2].remote_id.as_str(), evs[2].text.as_deref()), (InboundKind::Delivery, "status:wamid.OUT:delivered", Some("delivered")));
    }

    #[tokio::test]
    async fn whatsapp_posts_a_text_message_to_the_recipient() {
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "messaging_product": "whatsapp", "messages": [{ "id": "wamid.SENT" }] }));
        let w = WhatsAppTransport { http: http.clone(), access_token: Some("tok".into()), own_identity: None };
        let out = Outbound { workspace: None, channel: "PN1".into(), thread: Some("15551234567".into()), text: "hi".into(), identity: None };
        assert_eq!(w.post(&out).await.unwrap().remote_id, "wamid.SENT");
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(sent.url, "https://graph.facebook.com/v20.0/PN1/messages");
        assert_eq!((sent.body["to"].as_str(), sent.body["text"]["body"].as_str()), (Some("15551234567"), Some("hi")));
    }

    // ---- routing + Muse lane

    struct Rt;
    impl crate::thread_routes::ThreadRuntime for Rt {
        async fn create_session(&self, _b: &str, _n: &str, _t: &str, _c: bool, id: &str) -> Result<String, String> {
            Ok(format!("sess-{id}"))
        }
        async fn seed(&self, _s: &str, _t: &str) -> Result<(), String> {
            Ok(())
        }
        async fn handoff(&self, _s: &str, _r: &str, _c: &str, _b: Option<Value>) -> Result<(String, Value), String> {
            Err("no".into())
        }
    }

    async fn setup(tag: &str, secret: &str, provider: &str, restricted: Option<&str>) -> (Arc<AppState>, Account) {
        let dir = std::env::temp_dir().join(format!("allternit-ct-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let c = st.db.connect().unwrap();
        c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','b','m','p',1,'{}')", []).unwrap();
        c.execute(
            "INSERT INTO provider_account_bindings (id, owner, vendor, auth_type, secret_ref, restricted_bot_id, state, created_at, updated_at) VALUES ('acct-1','user-a',?1,'api_key',?2,?3,'CONNECTED','2026-01-01','2026-01-01')",
            params![provider, crate::token_crypto::seal(secret), restricted],
        )
        .unwrap();
        let a = accounts(&st.db, provider, None).remove(0);
        (st, a)
    }

    #[tokio::test]
    async fn an_inbound_message_creates_one_thread_and_binding_and_replays_do_nothing() {
        let (st, acct) = setup("route", &json!({ "appSecret": "s" }).to_string(), "whatsapp", Some("bot-1")).await;
        assert_eq!(acct.secret, json!({ "appSecret": "s" }).to_string());
        let evs = whatsapp_normalize(&wa_payload());
        let first = route_inbound(&st.db, &Rt, &acct, "whatsapp", &evs[0]).await.unwrap();
        assert_eq!(first.recorded, Recorded::New);
        let (_, bot, text) = first.turn.expect("a bot turn");
        assert_eq!(bot, "bot-1");
        assert!(text.contains("hello"));
        let replay = route_inbound(&st.db, &Rt, &acct, "whatsapp", &evs[0]).await.unwrap();
        assert_eq!(replay.recorded, Recorded::Duplicate);
        assert!(replay.turn.is_none());
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_threads", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        // The reaction lands on the same thread; a status event marks the outbound delivered.
        let b = first.binding.unwrap();
        st.db.connect().unwrap().execute(
            "INSERT INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, created_at, updated_at) VALUES ('m1','user-a',?1,?2,'outbound','message','wamid.OUT','c1','unconfirmed','t','t')",
            params![b.id, b.thread_id],
        ).unwrap();
        for e in &evs[1..] {
            assert_eq!(route_inbound(&st.db, &Rt, &acct, "whatsapp", e).await.unwrap().recorded, Recorded::New);
        }
        let state: String = st.db.connect().unwrap().query_row("SELECT state FROM channel_message_log WHERE id='m1'", [], |r| r.get(0)).unwrap();
        assert_eq!(state, "confirmed");
        let ev_n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_events WHERE thread_id=?1 AND event_type IN ('channel.message.received','channel.reaction.updated','channel.message.delivery')", params![b.thread_id], |r| r.get(0)).unwrap();
        assert_eq!(ev_n, 3);
        // R10: the delivery event names the outbound post and the state it moved to.
        let p: String = st.db.connect().unwrap().query_row("SELECT payload FROM bot_events WHERE thread_id=?1 AND event_type='channel.message.delivery'", params![b.thread_id], |r| r.get(0)).unwrap();
        let p: Value = serde_json::from_str(&p).unwrap();
        assert_eq!((p["messageId"].as_str(), p["state"].as_str(), p["delivery"].as_str()), (Some("wamid.OUT"), Some("confirmed"), Some("delivered")));
    }

    fn tg(update_id: i64, chat: i64, text: &str) -> Inbound {
        telegram_normalize(&json!({ "update_id": update_id, "message": { "message_id": update_id, "chat": { "id": chat, "type": "private" }, "from": { "id": chat, "username": "eoj" }, "text": text } })).remove(0)
    }

    /// Telegram getFile + file download, and the cloud's `files/ingest`.
    struct FileHttp;
    #[async_trait]
    impl HttpSend for FileHttp {
        async fn post_json(&self, req: HttpReq) -> Result<HttpResp, String> {
            Ok(if req.url.ends_with("/getFile") {
                HttpResp { status: 200, body: json!({ "ok": true, "result": { "file_path": "documents/q3.pdf" } }) }
            } else {
                HttpResp { status: 201, body: json!({ "fileId": "file-9", "name": req.body["name"], "contentType": req.body["contentType"], "bytes": 6 }) }
            })
        }
        async fn get_bytes(&self, _url: &str, _headers: Vec<(String, String)>, _limit: usize) -> Result<(u16, Vec<u8>), String> {
            Ok((200, b"%PDF-1".to_vec()))
        }
    }

    #[tokio::test]
    async fn a_file_only_message_opens_a_thread_whose_event_carries_the_kept_file() {
        let (st, acct) = setup("tgfile", "s", "telegram", Some("bot-1")).await;
        let update = json!({ "update_id": 40, "message": { "message_id": 40, "chat": { "id": 55, "type": "private" }, "from": { "id": 55 },
            "document": { "file_id": "D1", "file_name": "q3.pdf", "mime_type": "application/pdf", "file_size": 6 } } });
        let mut e = telegram_normalize(&update).remove(0);
        assert!(e.text.is_none(), "a document with no caption has no text of its own");
        let remote = crate::channel_attachments::inbound_files("telegram", &update).remove(&e.remote_id).expect("the document is found under the message's remote id");
        let http: Arc<dyn HttpSend> = Arc::new(FileHttp);
        let cloud = crate::channel_attachments::CloudFiles::new(http.clone(), Arc::new(crate::cloud_files::fakes::FakeUploader::default()), "https://api.test".into(), Some("rt".into()));
        let fetcher = crate::channel_attachments::Fetcher::Telegram { token: "1:a".into() };
        crate::channel_attachments::ingest_for_event(http, &cloud, &fetcher, "telegram", &mut e, &remote, false).await;
        assert_eq!(e.text.as_deref(), Some("[file: q3.pdf]"));

        let routed = route_inbound(&st.db, &Rt, &acct, "telegram", &e).await.unwrap();
        assert_eq!(routed.recorded, Recorded::New);
        assert!(routed.turn.expect("the bot sees that a file came").2.contains("[file: q3.pdf]"));
        let b = routed.binding.unwrap();
        let c = st.db.connect().unwrap();
        let payload: String = c.query_row("SELECT payload FROM bot_events WHERE thread_id=?1 AND event_type='channel.message.received'", params![b.thread_id], |r| r.get(0)).unwrap();
        let payload: Value = serde_json::from_str(&payload).unwrap();
        let files = payload.pointer("/files").or_else(|| payload.pointer("/payload/files")).expect("the event carries files").clone();
        assert_eq!(files, json!([{ "name": "q3.pdf", "mime": "application/pdf", "size": 6, "url": "https://api.test/api/v1/files/q3.pdf/raw?k=t" }]));
        let detail: String = c.query_row("SELECT detail_json FROM channel_message_log WHERE binding_id=?1 AND direction='inbound'", params![b.id], |r| r.get(0)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&detail).unwrap()["files"], files);
        // Taken once: a replay of the same message neither re-records nor leaves files behind.
        assert!(crate::channel_attachments::take_kept("telegram", &e.remote_id).is_none());
        assert!(message_already_logged(&st.db, "telegram", &e.remote_id));
        assert!(!message_already_logged(&st.db, "telegram", "55:999"));
    }

    fn add_bot(st: &Arc<AppState>, id: &str, name: &str) {
        st.db.connect().unwrap().execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1,'user-a',?2,'m','p',1,'{}')", params![id, name]).unwrap();
    }

    #[test]
    fn mentions_match_bot_names_without_case_or_punctuation() {
        let bots = vec![MemberBot { id: "b1".into(), name: "live-check".into() }, MemberBot { id: "b2".into(), name: "Finance Analyst".into() }];
        assert_eq!(mentioned_bot("hey @finance-analyst what's margin?", &bots).map(|b| b.id.as_str()), Some("b2"));
        assert_eq!(mentioned_bot("@LiveCheck ping", &bots).map(|b| b.id.as_str()), Some("b1"));
        assert!(mentioned_bot("email me@example.com", &bots).is_none());
        assert!(mentioned_bot("@AllternitBot hi", &bots).is_none());
    }

    #[test]
    fn a_failed_turn_tells_the_chat_who_and_why_in_one_line() {
        let n = failure_notice(Some("engineer"), "VENDOR_UNAVAILABLE: locator.click: Timeout 30000ms exceeded.\nCall log:\n - waiting");
        assert_eq!(n, "engineer couldn't answer this time (VENDOR_UNAVAILABLE: locator.click: Timeout 30000ms exceeded.). Try again in a moment.");
        assert!(failure_notice(None, "").starts_with("The bot couldn't answer"));
        let n = failure_notice(None, "the subscription gateway answered 502 Bad Gateway: proxy upstream is unreachable: error sending request for url (http://mail.news.allternit.com:30021/aai/call)");
        assert_eq!(n, "The bot couldn't answer this time (the subscription gateway answered 502 Bad Gateway: proxy upstream is unreachable). Try again in a moment.");
        assert!(!failure_notice(None, "GET https://10.0.0.5:7788/x failed").contains("10.0.0.5"));
    }

    #[tokio::test]
    async fn several_bots_share_a_connection_default_answers_and_a_mention_gets_a_sub_thread() {
        let (st, acct) = setup("members", "s", "telegram", None).await;
        add_bot(&st, "bot-2", "engineer");
        let c = st.db.connect().unwrap();
        c.execute("UPDATE provider_account_bindings SET auth_type = 'channel_oauth'", []).unwrap();
        // bot-1 ("b") switched on first = default; engineer second.
        assert_eq!(crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-1", "acct-1", true, false).unwrap()[0]["isDefault"], true);
        let ch = crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-2", "acct-1", true, false).unwrap();
        assert_eq!((ch[0]["enabled"].as_bool(), ch[0]["isDefault"].as_bool(), ch[0]["botCount"].as_i64()), (Some(true), Some(false), Some(2)));
        assert_eq!(member_bots(&st.db, &acct).iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), vec!["bot-1", "bot-2"]);

        let first = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(1, 77, "hello")).await.unwrap();
        let (_, bot, _) = first.turn.expect("default bot answers");
        assert_eq!((bot.as_str(), first.speaker.as_deref()), ("bot-1", Some("b")));
        let main = first.binding.unwrap();
        assert_eq!(main.account.as_deref(), Some("acct-1"), "replies go out on the connection the message came in on");
        let main_thread = main.thread_id;

        let m = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(2, 77, "@engineer fix the build")).await.unwrap();
        let (session, bot, text) = m.turn.expect("the mentioned bot answers");
        assert_eq!((bot.as_str(), m.speaker.as_deref()), ("bot-2", Some("engineer")));
        assert!(text.contains("@engineer fix the build"));
        let (child_bot, parent): (String, Option<String>) = c
            .query_row("SELECT t.bot_id, t.parent_thread_id FROM bot_threads t JOIN bot_thread_sessions s ON s.thread_id = t.id WHERE s.session_id = ?1", params![session], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((child_bot.as_str(), parent.as_deref()), ("bot-2", Some(main_thread.as_str())));
        // A second mention reuses the engineer's sub-thread.
        let again = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(3, 77, "@engineer and the tests")).await.unwrap();
        assert_eq!(again.turn.unwrap().0, session);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM bot_threads", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);

        // Switching the default off hands the role to engineer; new chats go there.
        let ch = crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-1", "acct-1", false, false).unwrap();
        assert_eq!(ch[0]["enabled"], false);
        let only = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(4, 88, "new chat")).await.unwrap();
        let (_, bot, _) = only.turn.unwrap();
        assert_eq!((bot.as_str(), only.speaker), ("bot-2", None));
    }

    #[tokio::test]
    async fn naming_a_bot_that_is_off_here_says_how_to_turn_it_on_and_runs_no_turn() {
        let (st, acct) = setup("offbot", "s", "telegram", None).await;
        add_bot(&st, "bot-2", "engineer");
        let c = st.db.connect().unwrap();
        c.execute("UPDATE provider_account_bindings SET auth_type = 'channel_oauth'", []).unwrap();
        crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-1", "acct-1", true, false).unwrap();
        let first = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(1, 77, "hello")).await.unwrap();
        assert!(first.turn.is_some() && first.notice.is_none());
        let thread = first.binding.unwrap().thread_id;

        let m = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(2, 77, "@engineer fix the build")).await.unwrap();
        assert!(m.turn.is_none(), "the default bot does not answer a message meant for engineer");
        let notice = m.notice.expect("the chat is told why");
        assert!(notice.starts_with("engineer isn't switched on for this Telegram chat"), "{notice}");
        let p: String = c.query_row("SELECT payload FROM bot_events WHERE thread_id = ?1 AND event_type = 'channel.bot.unavailable'", params![thread], |r| r.get(0)).unwrap();
        let p: Value = serde_json::from_str(&p).unwrap();
        assert_eq!((p["botId"].as_str(), p["accountId"].as_str()), (Some("bot-2"), Some("acct-1")));
        // A name that is no bot of theirs (a person, an email) changes nothing.
        let plain = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(3, 77, "ask @someone or mail me@example.com")).await.unwrap();
        assert!(plain.turn.is_some() && plain.notice.is_none());
    }

    #[tokio::test]
    async fn a_chat_with_no_bot_switched_on_is_told_once() {
        let (st, acct) = setup("nobot", "s", "telegram", None).await;
        st.db.connect().unwrap().execute("UPDATE provider_account_bindings SET auth_type = 'channel_oauth'", []).unwrap();
        let a = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(1, 91, "hi")).await.unwrap();
        assert_eq!((a.turn.is_none(), a.binding.is_none(), a.notice.as_deref()), (true, true, Some(NO_BOT_NOTICE)));
        let b = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(2, 91, "hello?")).await.unwrap();
        assert!(b.notice.is_none(), "said once per conversation, not on every message");
    }

    #[tokio::test]
    async fn a_connection_restricted_to_one_bot_keeps_it_when_another_is_switched_on() {
        let (st, acct) = setup("adopt", "s", "telegram", Some("bot-1")).await;
        add_bot(&st, "bot-2", "engineer");
        let c = st.db.connect().unwrap();
        c.execute("UPDATE provider_account_bindings SET auth_type = 'channel_oauth'", []).unwrap();
        let before = crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-2", "acct-1", true, false).unwrap();
        assert_eq!((before[0]["isDefault"].as_bool(), before[0]["botCount"].as_i64()), (Some(false), Some(2)));
        let acct = Account { restricted_bot: None, ..acct };
        assert_eq!(member_bots(&st.db, &acct).first().map(|b| b.id.as_str()), Some("bot-1"));
        // Another person's bot can't be switched on.
        c.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-x','user-b','x','m','p',1,'{}')", []).unwrap();
        assert_eq!(crate::channel_gateway::set_bot_channel(&c, "user-a", "bot-x", "acct-1", true, false).unwrap_err().0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn telegram_connects_from_the_token_alone_and_reconnecting_keeps_the_webhook_secret() {
        let dir = std::env::temp_dir().join(format!("allternit-ct-tgc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let http = FakeHttp { sent: Mutex::new(vec![]), reply: Mutex::new(reply(200, json!({ "ok": true, "result": { "username": "AllternitBot", "first_name": "Allternit" } }))), uploads: Mutex::default() };
        let body = |t: &str| crate::channel_gateway::TelegramConnectBody { bot_token: t.into(), display_name: None };
        let r = crate::channel_gateway::telegram_connect(&st, "user-a", body(" 123:abc "), &http).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(http.sent.lock().unwrap()[0].url, "https://api.telegram.org/bot123:abc/getMe");
        let a = accounts(&st.db, "telegram", None).remove(0);
        assert_eq!((pick(&a.secret, "botToken").as_str(), pick(&a.secret, "botUsername").as_str()), ("123:abc", "AllternitBot"));
        let secret = pick(&a.secret, "webhookSecret");
        assert!(secret.len() >= 32);
        let (state, handle, name): (String, String, String) = st.db.connect().unwrap()
            .query_row("SELECT state, external_account_id, display_name FROM provider_account_bindings", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!((state.as_str(), handle.as_str(), name.as_str()), ("CONNECTED", "AllternitBot", "Allternit"));
        // Same bot, new token (after /revoke): one connection, same webhook secret.
        crate::channel_gateway::telegram_connect(&st, "user-a", body("123:new"), &http).await;
        let all = accounts(&st.db, "telegram", None);
        assert_eq!(all.len(), 1);
        assert_eq!((pick(&all[0].secret, "botToken").as_str(), pick(&all[0].secret, "webhookSecret")), ("123:new", secret));
        // A token Telegram refuses stores nothing.
        *http.reply.lock().unwrap() = reply(401, json!({ "ok": false }));
        assert_eq!(crate::channel_gateway::telegram_connect(&st, "user-b", body("999:bad"), &http).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(crate::channel_gateway::telegram_connect(&st, "user-b", body("a b"), &http).await.status(), StatusCode::BAD_REQUEST);
        assert_eq!(accounts(&st.db, "telegram", None).len(), 1);
    }

    #[tokio::test]
    async fn an_account_with_no_bot_ignores_unknown_conversations() {
        let (st, acct) = setup("nobot", "s", "discord", None).await;
        let e = &discord_normalize(&json!({ "t": "MESSAGE_CREATE", "d": { "id": "1", "channel_id": "2", "content": "x", "author": { "id": "3" } } }))[0];
        let r = route_inbound(&st.db, &Rt, &acct, "discord", e).await.unwrap();
        assert!(r.binding.is_none() && r.turn.is_none());
    }

    #[tokio::test]
    async fn muse_over_whatsapp_sends_and_returns_replies_as_agent_message_completed() {
        let secret = json!({ "appSecret": "s", "accessToken": "tok", "phoneNumberId": "PN1" }).to_string();
        let (st, acct) = setup("muse", &secret, "whatsapp", None).await;
        let c = st.db.connect().unwrap();
        c.execute("INSERT INTO bot_threads (id, user_id, bot_id, title, status, last_activity_at, created_at, updated_at) VALUES ('th-m','user-a','bot-1','T','working','t','t','t')", []).unwrap();
        c.execute("INSERT INTO bot_thread_sessions (thread_id, generation, session_id, started_at) VALUES ('th-m',1,'s-th-m','t')", []).unwrap();
        c.execute(
            "INSERT INTO bot_execution_bindings (id, owner, bot_id, type, vendor, adapter_id, account_binding_id, preferred_lane, external_agent_id, capabilities_json, state)
             VALUES ('eb-m','user-a','bot-1','vendor','meta','whatsapp','acct-1','channel','15559990000','{\"identity\":{\"who\":\"Muse\"}}','READY')",
            [],
        ).unwrap();
        let binding = json!({ "id": "eb-m", "preferredLane": "channel", "vendor": "meta", "adapterId": "whatsapp", "accountBindingId": "acct-1", "externalAgentId": "15559990000", "capabilities": { "identity": { "who": "Muse" } } });
        let http = Arc::new(FakeHttp::default());
        *http.reply.lock().unwrap() = reply(200, json!({ "messages": [{ "id": "wamid.OUT1" }] }));
        struct Inner;
        #[async_trait]
        impl AaiTransport for Inner {
            async fn call(&self, _o: &str, _op: &str, _b: &Value, _i: Value) -> Result<Value, AaiError> {
                Err(AaiError::new("PASSTHROUGH", "inner"))
            }
        }
        let lane = ChannelLaneTransport::with_http(st.clone(), Arc::new(Inner), http.clone());
        let open = lane.call("user-a", "agent.context.open", &binding, json!({ "threadId": "th-m", "generation": 1 })).await.unwrap();
        let ctx = open["contextId"].as_str().unwrap().to_string();
        assert_eq!(ctx, "whatsapp:PN1:15559990000");
        lane.call("user-a", "agent.context.message", &binding, json!({ "contextId": ctx, "text": "make me a logo", "correlationId": "corr-1" })).await.unwrap();
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!((sent.body["to"].as_str(), sent.body["text"]["body"].as_str()), (Some("15559990000"), Some("make me a logo")));
        // Same correlation id: not sent twice.
        lane.call("user-a", "agent.context.message", &binding, json!({ "contextId": ctx, "text": "make me a logo", "correlationId": "corr-1" })).await.unwrap();
        assert_eq!(http.sent.lock().unwrap().len(), 1);
        // Muse answers on WhatsApp: the webhook records it, and no bot turn runs.
        let mut p = wa_payload();
        p["entry"][0]["changes"][0]["value"]["messages"][0]["from"] = json!("15559990000");
        p["entry"][0]["changes"][0]["value"]["messages"][0]["text"]["body"] = json!("here is your logo");
        let e = &whatsapp_normalize(&p)[0];
        let routed = route_inbound(&st.db, &Rt, &acct, "whatsapp", e).await.unwrap();
        assert_eq!(routed.recorded, Recorded::New);
        assert!(routed.turn.is_none());
        let ev = lane.call("user-a", "agent.events", &binding, json!({ "contextId": ctx })).await.unwrap();
        let first = &ev["events"][0];
        assert_eq!(first["type"], "agent.message.completed");
        assert_eq!((first["who"].as_str(), first["whose"].as_str(), first["how"].as_str()), (Some("Muse"), Some("Meta"), Some("WhatsApp")));
        assert_eq!(first["payload"]["text"], "here is your logo");
        // Resuming from the returned cursor yields nothing new.
        let again = lane.call("user-a", "agent.events", &binding, json!({ "contextId": ctx, "cursor": ev["cursor"] })).await.unwrap();
        assert!(again["events"].as_array().unwrap().is_empty());
        // Other lanes pass through untouched.
        let other = json!({ "preferredLane": "api" });
        assert_eq!(lane.call("user-a", "agent.events", &other, json!({})).await.unwrap_err().code, "PASSTHROUGH");
    }

    #[tokio::test]
    async fn reqwest_send_refuses_metadata_and_private_destinations() {
        let send = ReqwestSend;
        for url in ["http://169.254.169.254/latest", "http://10.1.2.3/hook", "http://127.0.0.1:8013/x", "http://localhost/x"] {
            let post = send.post_json(HttpReq { url: url.into(), headers: vec![], body: json!({}) }).await;
            assert!(post.unwrap_err().contains("blocked"), "{url}");
            assert!(send.get_json(url).await.unwrap_err().contains("blocked"), "{url}");
            assert!(send.post_form(url, vec![]).await.unwrap_err().contains("blocked"), "{url}");
        }
    }

    // ---- Telegram Managed Bots pairing (/start <nonce>)

    #[derive(Default)]
    struct RecordingTelegram {
        posted: Mutex<Vec<Outbound>>,
    }

    #[async_trait]
    impl ChannelTransport for RecordingTelegram {
        fn provider(&self) -> &'static str {
            "telegram"
        }
        fn verify(&self, _s: &str, _h: &HeaderMap, _b: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn normalize(&self, _payload: &Value) -> Vec<Inbound> {
            vec![]
        }
        fn identity(&self, requested: Option<&str>) -> Identity {
            Identity { id: requested.map(str::to_string), exact: true }
        }
        async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
            self.posted.lock().unwrap().push(out.clone());
            Ok(Receipt { remote_id: "m.1".into(), relayed: false })
        }
    }

    fn turn_state(st: &Arc<AppState>, remote_id: &str) -> Option<String> {
        st.db
            .connect()
            .unwrap()
            .query_row("SELECT json_extract(detail_json, '$.turn.state') FROM channel_message_log WHERE direction = 'inbound' AND remote_id = ?1", params![remote_id], |r| r.get(0))
            .unwrap()
    }

    #[tokio::test]
    async fn the_owners_messages_are_captured_even_without_a_bot_and_others_never_are() {
        let (st, acct) = setup("capture", &json!({ "botToken": "t" }).to_string(), "telegram", None).await;
        let conn = st.db.connect().unwrap();
        conn.execute("UPDATE provider_account_bindings SET sender_policy = 'anyone', allowed_senders = '[]' WHERE id = 'acct-1'", []).unwrap();
        conn.execute(
            "INSERT INTO factory_owner_identities (account_id, channel, owner, identity, verified_at) VALUES ('acct-1', 'telegram', ?1, '9001', '2026-10-17')",
            params![acct.owner],
        )
        .unwrap();
        let tx = Arc::new(RecordingTelegram::default());
        let captured = |st: &Arc<AppState>| -> Vec<(String, String)> {
            let c = st.db.connect().unwrap();
            let mut q = c.prepare("SELECT source, content FROM memory_observations WHERE source LIKE 'telegram:%' ORDER BY timestamp").unwrap();
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
        };
        let mine = tg(21, 9001, "My favorite test color is teal");
        accept_events_with(&st, &Rt, &acct, tx.clone(), vec![mine.clone()], Default::default()).await;
        accept_events_with(&st, &Rt, &acct, tx.clone(), vec![mine], Default::default()).await; // replay
        accept_events_with(&st, &Rt, &acct, tx.clone(), vec![tg(22, 9002, "I am someone else")], Default::default()).await;
        assert_eq!(captured(&st), vec![("telegram:chat/9001".to_string(), "My favorite test color is teal".to_string())]);
    }

    #[tokio::test]
    async fn an_inbound_message_is_recorded_with_its_turn_queued_before_the_platform_is_answered() {
        let (st, acct) = setup("accept", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        st.db.connect().unwrap().execute("UPDATE provider_account_bindings SET sender_policy = 'anyone', allowed_senders = '[]' WHERE id = 'acct-1'", []).unwrap();
        let tx = Arc::new(RecordingTelegram::default());
        let e = tg(11, 9001, "hello");
        let (turns, failed) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![e.clone()], Default::default()).await;
        assert!(failed.is_none());
        assert_eq!(turns.len(), 1);
        // Durable before any turn ran, and nothing was posted yet.
        assert_eq!(turn_state(&st, &e.remote_id).as_deref(), Some("queued"));
        assert!(tx.posted.lock().unwrap().is_empty());
        // A redelivery of the same update records nothing and queues nothing.
        let (again, _) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![e.clone()], Default::default()).await;
        assert!(again.is_empty());
        // Running the turn posts the answer (here a failure notice: no model in tests) and finishes it.
        run_turns(&st, turns).await;
        assert_eq!(turn_state(&st, &e.remote_id).as_deref(), Some("done"));
        assert_eq!(tx.posted.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn after_a_restart_queued_turns_run_and_cut_off_turns_are_never_run_twice() {
        let (st, acct) = setup("turns", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        st.db.connect().unwrap().execute("UPDATE provider_account_bindings SET sender_policy = 'anyone', allowed_senders = '[]' WHERE id = 'acct-1'", []).unwrap();
        let tx = Arc::new(RecordingTelegram::default());
        let (queued, cut) = (tg(21, 9002, "first"), tg(22, 9003, "second"));
        let (turns, _) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![queued.clone(), cut.clone()], Default::default()).await;
        assert_eq!(turns.len(), 2);
        // The process died: one turn never started, the other was mid-way.
        set_turn_state(&st.db, &turns[1].binding.id, &turns[1].remote_id, &turn_json(&turns[1], "running"));
        drop(turns);
        let tx2: Arc<dyn ChannelTransport> = tx.clone();
        assert_eq!(recover_channel_turns_with(&st, |_| Some(tx2.clone())).await, (1, 1));
        assert_eq!(turn_state(&st, &queued.remote_id).as_deref(), Some("done"));
        assert_eq!(turn_state(&st, &cut.remote_id).as_deref(), Some("interrupted"));
        let posted: Vec<String> = tx.posted.lock().unwrap().iter().map(|o| o.text.clone()).collect();
        assert_eq!(posted.len(), 2);
        assert!(posted.iter().any(|t| t.contains("interrupted by a restart")), "{posted:?}");
        // Nothing is left to recover.
        assert_eq!(recover_channel_turns_with(&st, |_| Some(tx2.clone())).await, (0, 0));
    }

    fn arm_pairing(st: &Arc<AppState>, nonce: &str) {
        st.db.connect().unwrap().execute(
            "UPDATE provider_account_bindings SET pair_nonce = ?1, pair_onboarding_id = 'onb-1' WHERE id = 'acct-1'",
            params![nonce],
        ).unwrap();
    }

    #[tokio::test]
    async fn start_nonce_pairs_the_chat_and_burns_the_nonce() {
        let (st, acct) = setup("pair", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        arm_pairing(&st, "nonce-1");

        // Wrong nonce, plain /start, and our own echoes never pair.
        assert!(pair_telegram_start(&st.db, &acct, &tg(1, 42, "/start nope")).is_none());
        assert!(pair_telegram_start(&st.db, &acct, &tg(2, 42, "/start")).is_none());
        let mut own = tg(3, 42, "/start nonce-1");
        own.own = true;
        assert!(pair_telegram_start(&st.db, &acct, &own).is_none());
        // Group command form pairs too.
        let outcome = pair_telegram_start(&st.db, &acct, &tg(4, 42, "/start@acme_support_bot nonce-1")).expect("pairs");
        assert_eq!(outcome.reply, "Connected. You're talking to b on Allternit.");
        assert_eq!(
            (outcome.notify.onboarding_id.as_str(), outcome.notify.pair_nonce.as_str()),
            ("onb-1", "nonce-1")
        );
        let c = st.db.connect().unwrap();
        let (owner, pending): (String, Option<String>) = c
            .query_row("SELECT tg_owner_user_id, pair_nonce FROM provider_account_bindings WHERE id = 'acct-1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(owner, "42");
        assert_eq!(pending, None, "the nonce burns on first use");
        // A second /start with the burned nonce routes normally instead.
        assert!(pair_telegram_start(&st.db, &acct, &tg(5, 43, "/start nonce-1")).is_none());
    }

    #[tokio::test]
    async fn start_wrong_nonce_still_routes_to_the_bots() {
        let (st, acct) = setup("pairwrong", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        arm_pairing(&st, "nonce-1");
        // No pairing happened…
        assert!(pair_telegram_start(&st.db, &acct, &tg(1, 42, "/start other")).is_none());
        // …and the ordinary inbound path still answers: a thread is created
        // for the default bot.
        let routed = route_inbound(&st.db, &Rt, &acct, "telegram", &tg(2, 42, "/start other")).await.unwrap();
        let (_, bot, _) = routed.turn.expect("routes like any /start");
        assert_eq!(bot, "bot-1");
        let pending: Option<String> = st
            .db
            .connect()
            .unwrap()
            .query_row("SELECT pair_nonce FROM provider_account_bindings WHERE id = 'acct-1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pending.as_deref(), Some("nonce-1"), "a wrong /start keeps the nonce pending");
    }

    #[tokio::test]
    async fn paused_bots_keep_inbound_unanswered_but_still_answer_the_owner() {
        let (st, acct) = setup("paused", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        let c = st.db.connect().unwrap();
        c.execute("UPDATE provider_account_bindings SET tg_owner_user_id = '42', allowed_senders = '[\"77\"]' WHERE id = 'acct-1'", []).unwrap();
        crate::bots_pause::set(&c, &acct.owner, true, Some("test")).unwrap();
        let tx = Arc::new(RecordingTelegram::default());
        // A person writes while paused: recorded, no turn, nothing posted back.
        let (turns, failed) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![tg(1, 77, "are you there?")], Default::default()).await;
        assert!(failed.is_none(), "{failed:?}");
        assert!(turns.is_empty(), "no auto-reply while paused");
        assert!(tx.posted.lock().unwrap().is_empty());
        let items = crate::inbox_needs::collect(&c, &acct.owner, 0).unwrap();
        assert!(items.iter().any(|i| i["kind"] == "unanswered" && i.to_string().contains("are you there?")), "an unanswered Needs-you item: {items:?}");
        // The owner's own message still runs.
        let (turns, _) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![tg(2, 42, "owner here")], Default::default()).await;
        assert_eq!(turns.len(), 1, "the owner's message still starts a turn");
        // After resume the person's next message is answered again.
        crate::bots_pause::set(&c, &acct.owner, false, None).unwrap();
        let (turns, _) = accept_events_with(&st, &Rt, &acct, tx.clone(), vec![tg(3, 77, "hello?")], Default::default()).await;
        assert_eq!(turns.len(), 1);
    }

    #[tokio::test]
    async fn dispatch_refuses_senders_the_account_does_not_allow() {
        let (st, acct) = setup("senders", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        let count = |sql: &str| -> i64 { st.db.connect().unwrap().query_row(sql, [], |r| r.get(0)).unwrap() };
        // A new account answers its owner only; nobody is listed, so user 42 is refused:
        // one notice naming their id, no thread, every refusal audited.
        let tx = Arc::new(RecordingTelegram::default());
        dispatch_events(&st, &acct, tx.clone(), vec![tg(1, 42, "hi"), tg(2, 42, "hello?")]).await;
        {
            let posts = tx.posted.lock().unwrap();
            assert_eq!(posts.len(), 1, "told once, not once per message");
            assert!(posts[0].text.contains("telegram ID 42"), "{}", posts[0].text);
        }
        assert_eq!(count("SELECT COUNT(*) FROM bot_threads"), 0);
        assert_eq!(count("SELECT COUNT(*) FROM channel_sender_audit WHERE binding = 'acct-1' AND action = 'rejected' AND sender = '42'"), 2);
        // Listed: the message passes the allowlist (no new refusal, no second notice).
        // Whether a bot then answers depends on a gizzi runtime, which CI doesn't run.
        st.db.connect().unwrap().execute("UPDATE provider_account_bindings SET allowed_senders = '[\"42\"]' WHERE id = 'acct-1'", []).unwrap();
        dispatch_events(&st, &acct, tx.clone(), vec![tg(3, 42, "hi again")]).await;
        assert_eq!(count("SELECT COUNT(*) FROM channel_sender_audit WHERE action = 'rejected' AND sender = '42'"), 2);
        assert!(!tx.posted.lock().unwrap().iter().skip(1).any(|p| p.text.contains("only answers people")), "no second refusal notice");
        // "anyone" lets a stranger through too.
        st.db.connect().unwrap().execute("UPDATE provider_account_bindings SET sender_policy = 'anyone', allowed_senders = '[]' WHERE id = 'acct-1'", []).unwrap();
        dispatch_events(&st, &acct, tx.clone(), vec![tg(4, 77, "anyone there?")]).await;
        assert_eq!(count("SELECT COUNT(*) FROM channel_sender_audit WHERE sender = '77'"), 0);
    }

    #[tokio::test]
    async fn dispatch_answers_a_pairing_start_without_running_a_turn() {
        let (st, acct) = setup("pairdisp", &json!({ "botToken": "t" }).to_string(), "telegram", Some("bot-1")).await;
        arm_pairing(&st, "nonce-9");
        let tx = Arc::new(RecordingTelegram::default());
        dispatch_events(&st, &acct, tx.clone(), vec![tg(1, 42, "/start nonce-9")]).await;
        let posts = tx.posted.lock().unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].text, "Connected. You're talking to b on Allternit.");
        drop(posts);
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM bot_threads", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "pairing never runs a bot turn");
    }
}

/// One contract, every adapter: the same platform answer means the same
/// outcome everywhere, and what an adapter says it can't do, it refuses
/// plainly. Each adapter is built ready to post, against a fake platform.
#[cfg(test)]
mod contract_tests {
    use super::*;
    use crate::channel_gateway::{Capabilities, HISTORY_UNSUPPORTED};
    use std::sync::Mutex;

    struct Platform(Mutex<Result<HttpResp, String>>);
    #[async_trait]
    impl HttpSend for Platform {
        async fn post_json(&self, _req: HttpReq) -> Result<HttpResp, String> {
            self.0.lock().unwrap().clone()
        }
        async fn post_multipart(&self, _u: &str, _f: Vec<(String, String)>, _ff: &str, _file: &crate::channel_files::ChannelFile) -> Result<HttpResp, String> {
            self.0.lock().unwrap().clone()
        }
    }

    fn adapters(http: Arc<dyn HttpSend>) -> Vec<(&'static str, Arc<dyn ChannelTransport>)> {
        let cloud = "https://cloud.test".to_string();
        vec![
            ("telegram", build_transport("telegram", r#"{"botToken":"1:a","botUsername":"b"}"#, http.clone()).unwrap()),
            ("whatsapp", build_transport("whatsapp", r#"{"accessToken":"t","phoneNumberId":"p"}"#, http.clone()).unwrap()),
            ("whatsapp business", Arc::new(crate::channel_whatsapp_app::WhatsAppBusinessTransport { http: http.clone(), cloud_url: cloud.clone(), cloud_token: Some("t".into()), phone_number_id: Some("p".into()) })),
            ("discord webhook", build_transport("discord", r#"{"webhookUrl":"https://discord.test/api/webhooks/1/x"}"#, http.clone()).unwrap()),
            (
                "discord app",
                Arc::new(crate::channel_discord_app::DiscordAppTransport {
                    http: http.clone(), db: None, cloud_base: Some(cloud.clone()), cloud_token: Some("t".into()), guild_id: Some("g".into()), public_key: None, relay_secret: None,
                }),
            ),
            ("teams webhook", Arc::new(TeamsTransport { http: http.clone(), auth: None, access_token: Some("t".into()), own_identity: None })),
            ("teams app", Arc::new(crate::channel_teams_app::TeamsAppCloudTransport { http: http.clone(), base: cloud.clone(), owner: "o".into(), token: Some("t".into()) })),
            ("slack app", Arc::new(crate::channel_slack_app::SlackAppTransport { http: http.clone(), cloud: Some(cloud.clone()), token: Some("t".into()), team_id: "T1".into(), db: None })),
            ("sms", Arc::new(crate::channel_phone::build_sms(http.clone(), r#"{"token":"t","numberId":"n"}"#))),
        ]
    }

    fn out() -> Outbound {
        Outbound { workspace: Some("https://smba.test".into()), channel: "C1".into(), thread: Some("+14155550123".into()), text: "hello".into(), identity: None }
    }

    async fn outcome(answer: Result<HttpResp, String>) -> Vec<(&'static str, Result<Receipt, PostError>)> {
        let http = Arc::new(Platform(Mutex::new(answer)));
        let mut v = vec![];
        for (name, tx) in adapters(http) {
            v.push((name, tx.post(&out()).await));
        }
        v
    }

    #[tokio::test]
    async fn a_throttle_is_rate_limited_with_the_wait_on_every_adapter() {
        for (name, r) in outcome(Ok(HttpResp { status: 429, body: json!({ "retry_after": 2 }) })).await {
            assert_eq!(r, Err(PostError::RateLimited { retry_after_secs: Some(2), detail: "rate limited".into() }), "{name}");
        }
    }

    #[tokio::test]
    async fn a_server_error_or_lost_connection_is_uncertain_on_every_adapter() {
        for (name, r) in outcome(Ok(HttpResp { status: 503, body: json!({}) })).await {
            assert!(matches!(r, Err(PostError::Uncertain(_))), "{name}: {r:?}");
        }
        for (name, r) in outcome(Err("connection reset".into())).await {
            assert!(matches!(r, Err(PostError::Uncertain(_))), "{name}: {r:?}");
        }
    }

    #[tokio::test]
    async fn a_refusal_is_a_definite_rejection_on_every_adapter() {
        for (name, r) in outcome(Ok(HttpResp { status: 400, body: json!({ "error": "bad" }) })).await {
            assert!(matches!(r, Err(PostError::Rejected(_))), "{name}: {r:?}");
        }
    }

    #[tokio::test]
    async fn what_an_adapter_says_it_cannot_do_it_refuses() {
        let http: Arc<dyn HttpSend> = Arc::new(Platform(Mutex::new(Ok(HttpResp { status: 200, body: json!({}) }))));
        let file = crate::channel_files::ChannelFile { filename: "a.txt".into(), mime: "text/plain".into(), data: b"hi".to_vec() };
        for (name, tx) in adapters(http) {
            let caps: Capabilities = tx.capabilities();
            assert!(caps.text, "{name}");
            if !caps.history {
                assert_eq!(tx.fetch_since("C1", None, None).await.unwrap_err(), HISTORY_UNSUPPORTED, "{name}");
            }
            if !caps.files_out {
                assert_eq!(tx.post_files(&out(), std::slice::from_ref(&file)).await, Err(PostError::Rejected("attachments_unsupported".into())), "{name}");
            }
        }
    }

    #[test]
    fn a_retry_after_header_is_kept_for_the_rate_limit() {
        assert_eq!(with_retry_after(429, Value::Null, Some(9)), json!({ "retryAfter": 9 }));
        assert_eq!(with_retry_after(429, json!({ "retry_after": 1 }), Some(9)), json!({ "retry_after": 1 }));
        assert_eq!(with_retry_after(200, json!({}), Some(9)), json!({}));
    }

    #[test]
    fn the_real_telegram_fixture_becomes_html_text_and_an_inline_keyboard_of_ca_ids() {
        use crate::channel_cards::fixtures as fx;
        let card = fx::card(crate::answer_contract::ChannelProvider::Telegram, "fields");
        let body = telegram_card_body(&card).expect("blocks hold text");
        assert_eq!(body["parse_mode"], "HTML");
        let text = body["text"].as_str().unwrap();
        assert!(text.starts_with("<b>ALT-218 needs an owner</b>"), "{text}");
        assert!(
            text.contains("<b>Blocked</b>  \u{2022} Owner missing"),
            "{text}"
        );
        let kb = &body["reply_markup"]["inline_keyboard"];
        assert_eq!(
            fx::collect(kb, "callback_data"),
            fx::ids(&["0", "1", "2", "3"])
        );
        assert!(fx::collect(kb, "callback_data")
            .iter()
            .all(|d| d.len() <= 64));
        assert_eq!(
            fx::collect(kb, "url"),
            vec!["https://ai.allternit.com".to_string()]
        );
        let chart = telegram_card_body(&fx::card(
            crate::answer_contract::ChannelProvider::Telegram,
            "chart",
        ))
        .unwrap();
        assert!(
            !chart["text"].as_str().unwrap().contains("attach://"),
            "the chart goes out as its own photo"
        );
        let confirm = telegram_card_body(&fx::card(
            crate::answer_contract::ChannelProvider::Telegram,
            "confirm",
        ))
        .unwrap();
        assert_eq!(
            fx::collect(&confirm["reply_markup"], "callback_data"),
            fx::ids(&["y", "x"])
        );
    }
}
