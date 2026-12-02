//! Microsoft Teams shared app — the runtime side (ao-teams).
//!
//! Allternit's shared Teams app (one single-tenant Azure Bot + a multi-tenant
//! Entra app, one Teams app package per customer tenant) talks to runtimes
//! through cloud-api: the bot's messaging endpoint lives there, and inbound
//! activities are queued and relayed to this runtime over its relay, waking it
//! if it sleeps. This module is the delivery address
//! (`POST /webhooks/teams-app`): cloud-api signs the relayed
//! request with the runtime's device token and the owner comes from that
//! verified signature ([`crate::relay_auth::RelayedAuth`]), the
//! activity is normalized with the shared [`crate::channel_transports::teams_normalize`],
//! routed through [`crate::channel_transports::route_inbound`] exactly like
//! every other channel, and replies go back out through
//! [`TeamsAppCloudTransport`], which asks the cloud to send
//! (`POST /api/v1/channels/teams/send`) — the app's secrets never reach here.
//!
//! Mention forms (this provider's hook, per CHANNELS_CONTRACTS): messages that
//! address the app itself ("@Allternit", "@AllternitBot", or Teams' rendered
//! `<at>Allternit</at>` tag) have that token stripped; a following "@name"
//! then routes to that member bot through the shared `route_inbound` logic.
//! The configurable tab's channel → bot binding is the same
//! `channel_account_bots` switchboard the Messaging UI already writes.

use async_trait::async_trait;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::channel_gateway::{Identity, Inbound, Outbound, PostError, Receipt};
use crate::channel_gateway::ChannelTransport;
use crate::channel_transports::{teams_normalize, Account, HttpReq, HttpResp, HttpSend};
use crate::db::DbHandle;
use crate::relay_auth::{RelaySecret, RelayedAuth};
use crate::AppState;

/// Bearer the runtime uses to call cloud-api's teams routes: the paired
/// runtime device token, provided by the host app.
const CLOUD_TOKEN_ENV: &str = "ALLTERNIT_CLOUD_TOKEN";

pub fn teams_app_router() -> Router<Arc<AppState>> {
    // "Ask <owner>" goes to the presser alone (a 1:1 chat), not to the whole conversation.
    crate::channel_actions::set_private_reply(
        crate::answer_contract::ChannelProvider::Teams,
        Arc::new(TeamsPrivateReply::from_process()),
    );
    teams_app_router_with(crate::relay_auth::process_secret())
}

pub fn teams_app_router_with(secret: Arc<dyn RelaySecret>) -> Router<Arc<AppState>> {
    // Not under /webhooks/channels/:provider — a static segment sibling of
    // that param route panics at router build on older axum/matchit.
    Router::new().route("/webhooks/teams-app", post(teams_app_webhook)).layer(crate::relay_auth::secret_layer(secret))
}

async fn teams_app_webhook(State(state): State<Arc<AppState>>, auth: RelayedAuth) -> Response {
    let owner = auth.owner.as_str();
    let Ok(activity) = serde_json::from_slice::<Value>(&auth.body) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_json" }))).into_response();
    };
    // Recorded before the queue hears back (it redelivers on an error); bot turns run after.
    let (Some(acct), Some(tx)) = (ensure_account(&state.db, owner), cloud_transport(&state, owner)) else {
        return Json(json!({ "ok": true, "ignored": true })).into_response();
    };
    // An Adaptive Card button press (invoke / submit with a `ca:` id) is not a chat message.
    if let Some(press) = crate::channel_actions::parse_teams_action(&activity) {
        return crate::channel_actions::spawn_presses(&state, &acct, tx, vec![press], &activity);
    }
    let names: Vec<String> = crate::channel_transports::member_bots(&state.db, &acct).iter().map(|b| b.name.clone()).collect();
    let events = normalize_activity(&activity, &names);
    crate::channel_transports::accept_and_ack(&state, &acct, tx, events, Default::default()).await
}

/// Normalize one relayed Bot Framework activity into channel inbounds, with
/// this provider's mention hook applied to message text.
fn normalize_activity(activity: &Value, member_names: &[String]) -> Vec<Inbound> {
    let mut events = teams_normalize(activity);
    for e in &mut events {
        if let Some(text) = e.text.take() {
            e.text = Some(rewrite_app_mention(&text, member_names));
        }
    }
    events
}

/// Strip the addressing of the shared app itself so "@Allternit <name> hi"
/// (or Teams' rendered "<at>Allternit</at> <name> hi") reads as "@name hi"
/// and the shared "@name" member-bot routing picks it up.
fn rewrite_app_mention(text: &str, member_names: &[String]) -> String {
    let mut out = text.to_string();
    loop {
        let Some(start) = out.to_ascii_lowercase().find("<at>allternit") else { break };
        let Some(rel_end) = out[start..].find("</at>") else { break };
        let end = start + rel_end + "</at>".len();
        // Swallow one following separator with the tag.
        let rest = &out[end..];
        let skip = rest.chars().next().map(|c| if c == ' ' || c == '\t' { c.len_utf8() } else { 0 }).unwrap_or(0);
        out.replace_range(start..end + skip, "");
    }
    let mut rest_words: Vec<String> = vec![];
    let mut dropped = false;
    // "@Allternit Scout ..." addresses Scout: the word right after a typed app
    // mention becomes "@Scout" for route_inbound when it names a member bot.
    let mut name_next = false;
    for w in out.split_whitespace() {
        if !dropped {
            let handle = w.trim_start_matches('@').to_ascii_lowercase();
            if handle == "allternit" || handle == "allternitbot" {
                dropped = true;
                name_next = true;
                continue;
            }
        }
        let is_member = |word: &str| {
            let handle = |x: &str| x.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
            member_names.iter().any(|n| handle(n) == handle(word))
        };
        if name_next && !w.starts_with('@') && is_member(w) {
            rest_words.push(format!("@{w}"));
        } else {
            rest_words.push(w.to_string());
        }
        name_next = false;
    }
    rest_words.join(" ")
}

/// The connection row the shared app answers on: `teams_app_connections`
/// (V217) remembers it per owner, and the `provider_account_bindings` row it
/// points at is what the Messaging switchboard turns bots on against. No
/// secret is stored — the shared app's credentials live only in cloud-api.
pub(crate) fn ensure_account(db: &DbHandle, owner: &str) -> Option<Account> {
    let account_id = format!("teams-app:{owner}");
    let conn = db.connect().ok()?;
    let now = crate::agent_gateway_routes::now();
    conn.execute(
        "INSERT OR IGNORE INTO teams_app_connections (owner, account_id, state, created_at, updated_at) VALUES (?1, ?2, 'CONNECTED', ?3, ?3)",
        rusqlite::params![owner, account_id, now],
    )
    .ok()?;
    conn.execute(
        "INSERT OR IGNORE INTO provider_account_bindings (id, owner, vendor, auth_type, external_account_id, display_name, scopes_json, state, created_at, updated_at)
         VALUES (?1, ?2, 'teams', 'channel_oauth', 'teams-app-shared', 'Microsoft Teams (Allternit app)', '[\"messages\"]', 'CONNECTED', ?3, ?3)",
        rusqlite::params![account_id, owner, now],
    )
    .ok()?;
    Some(Account { id: account_id, owner: owner.to_string(), restricted_bot: None, secret: "{}".to_string() })
}

/// `POST /gateway/channel-accounts/teams {runtimeId?}`: after the Microsoft sign-in, point the
/// owner's Teams installs at this computer (when `runtimeId` is given) and record the connection,
/// so bots can be switched on before the first message. 404 `not_installed` until the sign-in lands.
pub fn teams_app_connect_router() -> Router<Arc<AppState>> {
    Router::new().route("/gateway/channel-accounts/teams", post(teams_connect_h))
}

#[derive(Debug, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct TeamsConnectBody {
    runtime_id: Option<String>,
}

async fn teams_connect_h(
    State(state): State<Arc<AppState>>,
    axum::Extension(user): axum::Extension<crate::auth::AuthUser>,
    headers: axum::http::HeaderMap,
    body: Option<Json<TeamsConnectBody>>,
) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse};
    let base = crate::phone_sync::cloud_base();
    let base = base.trim_end_matches('/');
    // The caller's own sign-in when it has one, else this computer's device credential.
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| crate::phone_sync::runtime_bearer().map(|t| format!("Bearer {t}")));
    let Some(auth) = auth else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "not_signed_in", "message": "Sign in to Allternit on this computer first." }))).into_response();
    };
    let client = crate::net_client::client();
    if let Some(rt) = body.and_then(|Json(b)| b.runtime_id).filter(|r| !r.trim().is_empty()) {
        let _ = client
            .post(format!("{base}/api/v1/channels/teams/register"))
            .header("authorization", &auth)
            .json(&json!({ "runtimeId": rt }))
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await;
    }
    let resp = match client.get(format!("{base}/api/v1/channels/teams/installs")).header("authorization", &auth).timeout(std::time::Duration::from_secs(10)).send().await {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_GATEWAY, Json(json!({ "error": format!("cloud unreachable: {e}") }))).into_response(),
    };
    if resp.status() == StatusCode::SERVICE_UNAVAILABLE {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": "teams_not_configured" }))).into_response();
    }
    if !resp.status().is_success() {
        return (StatusCode::BAD_GATEWAY, Json(json!({ "error": format!("cloud returned {}", resp.status()) }))).into_response();
    }
    let installs: Value = resp.json().await.unwrap_or(Value::Null);
    connect_from_installs(&state.db, &user.user_id, &installs)
}

/// Record the connection when the owner has at least one install (the newest names it).
pub(crate) fn connect_from_installs(db: &DbHandle, owner: &str, installs: &Value) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse};
    let list = installs.get("installs").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(newest) = list.last() else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_installed" }))).into_response();
    };
    let Some(acct) = ensure_account(db, owner) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "account_not_recorded" }))).into_response();
    };
    let tenant = newest.get("tenantId").and_then(Value::as_str).unwrap_or_default();
    let name = newest.get("teamName").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or("Microsoft Teams");
    Json(json!({ "account": { "id": acct.id, "vendor": "teams", "displayName": name, "handle": tenant, "state": "CONNECTED" }, "tenants": list.len() })).into_response()
}

fn cloud_base(state: &AppState) -> Option<String> {
    state.config.cloud_api_url().map(|u| u.trim_end_matches('/').to_string())
}

fn cloud_transport(state: &Arc<AppState>, owner: &str) -> Option<Arc<dyn ChannelTransport>> {
    let base = cloud_base(state)?;
    let token = std::env::var(CLOUD_TOKEN_ENV).ok().filter(|s| !s.is_empty());
    Some(Arc::new(TeamsAppCloudTransport {
        http: Arc::new(crate::channel_transports::ReqwestSend),
        base,
        owner: owner.to_string(),
        token,
    }))
}

/// Outbound for shared-app Teams threads: instead of holding the app's
/// secrets, the runtime asks cloud-api to send
/// (`POST /api/v1/channels/teams/send`, authenticated with the runtime's
/// device token). `out.workspace` carries the Bot Framework `serviceUrl` and
/// `out.channel` the conversation id, exactly as `teams_normalize` produces.
pub struct TeamsAppCloudTransport {
    pub http: Arc<dyn HttpSend>,
    pub base: String,
    pub owner: String,
    pub token: Option<String>,
}

#[async_trait]
impl ChannelTransport for TeamsAppCloudTransport {
    fn provider(&self) -> &'static str {
        "teams"
    }
    fn capabilities(&self) -> crate::channel_gateway::Capabilities {
        crate::channel_gateway::Capabilities { text: true, threads: false, history: false, files_out: false, files_in: false, reactions: true, edits: true, delivery_receipts: false, per_bot_identity: true }
    }
    fn verify(&self, _secret: &str, _headers: &HeaderMap, _body: &[u8]) -> Result<(), String> {
        Err("the shared Teams app is authenticated at the cloud edge, not on this runtime".into())
    }
    fn normalize(&self, payload: &Value) -> Vec<Inbound> {
        teams_normalize(payload)
    }
    fn identity(&self, requested: Option<&str>) -> Identity {
        Identity { id: requested.map(str::to_string), exact: true }
    }
    async fn post(&self, out: &Outbound) -> Result<Receipt, PostError> {
        if out.channel.is_empty() {
            return Err(PostError::Rejected("no Teams conversation for this outbound".into()));
        }
        let token = self.token.clone().ok_or_else(|| {
            PostError::Rejected(format!("{CLOUD_TOKEN_ENV} is not set; the runtime cannot ask the cloud to send"))
        })?;
        let mut body = json!({ "conversationId": out.channel, "text": out.text });
        if let Some(service_url) = &out.workspace {
            body["serviceUrl"] = json!(service_url);
        }
        if let Some(name) = &out.identity {
            body["botName"] = json!(name);
        }
        let req = HttpReq {
            url: format!("{}/api/v1/channels/teams/send", self.base.trim_end_matches('/')),
            headers: vec![
                ("authorization".into(), format!("Bearer {token}")),
                ("x-allternit-user-id".into(), self.owner.clone()),
                ("content-type".into(), "application/json".into()),
            ],
            body,
        };
        let resp = self.http.post_json(req).await.map_err(PostError::Uncertain)?;
        teams_cloud_result(resp, false)
    }

    fn card_support(&self) -> crate::channel_cards::CardSupport {
        crate::channel_cards::CardSupport {
            post: true,
            edit: true,
        }
    }

    /// An Adaptive Card through the cloud (`attachments` next to the prose `text`). Chart PNGs
    /// are drawn here and sit inline in the card as data URIs. `remote_id` is the posted activity
    /// id; a press names it in `replyToId`, and each button's `data.ca` carries the callback id.
    async fn post_card(
        &self,
        out: &Outbound,
        card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        self.send_card(out, card, None).await
    }

    /// Replace the posted activity (`PUT .../activities/{id}` through the cloud).
    async fn update_card(
        &self,
        out: &Outbound,
        message_id: &str,
        card: &crate::channel_cards::ChannelCard,
    ) -> Result<Receipt, PostError> {
        self.send_card(out, card, Some(message_id)).await
    }
}

impl TeamsAppCloudTransport {
    fn cloud_headers(&self, token: &str) -> Vec<(String, String)> {
        vec![
            ("authorization".into(), format!("Bearer {token}")),
            ("x-allternit-user-id".into(), self.owner.clone()),
            ("content-type".into(), "application/json".into()),
        ]
    }

    async fn send_card(
        &self,
        out: &Outbound,
        card: &crate::channel_cards::ChannelCard,
        update: Option<&str>,
    ) -> Result<Receipt, PostError> {
        if out.channel.is_empty() {
            return Err(PostError::Rejected(
                "no Teams conversation for this outbound".into(),
            ));
        }
        let token = self.token.clone().ok_or_else(|| {
            PostError::Rejected(format!(
                "{CLOUD_TOKEN_ENV} is not set; the runtime cannot ask the cloud to send"
            ))
        })?;
        let attachments = teams_card_attachments(card, out.identity.as_deref())
            .ok_or_else(|| PostError::Rejected("teams_card_payload_missing".into()))?;
        let prose = if card.follow_up {
            ""
        } else {
            card.prose.trim()
        };
        let mut body = json!({ "conversationId": out.channel, "text": prose, "summary": card.render.text, "attachments": attachments });
        if let Some(service_url) = &out.workspace {
            body["serviceUrl"] = json!(service_url);
        }
        if let Some(id) = update {
            body["updateActivityId"] = json!(id);
        }
        let req = HttpReq {
            url: format!(
                "{}/api/v1/channels/teams/send",
                self.base.trim_end_matches('/')
            ),
            headers: self.cloud_headers(&token),
            body,
        };
        let resp = self
            .http
            .post_json(req)
            .await
            .map_err(PostError::Uncertain)?;
        let mut receipt = teams_cloud_result(resp, true)?;
        if let Some(id) = update {
            receipt.remote_id = id.to_string();
        }
        Ok(receipt)
    }
}

/// What the cloud's `/channels/teams/send` answer means. A card needs the activity id back
/// (`need_id`): without it no press could find the card.
fn teams_cloud_result(resp: HttpResp, need_id: bool) -> Result<Receipt, PostError> {
    match resp.status {
        200..=299 => {
            let id = resp.body["id"].as_str().unwrap_or_default().to_string();
            if need_id && id.is_empty() {
                return Err(PostError::Uncertain(
                    "the cloud accepted the Teams card but returned no activity id".into(),
                ));
            }
            Ok(Receipt {
                remote_id: id,
                relayed: false,
            })
        }
        429 => Err(PostError::rate_limited(&resp.body)),
        500..=599 => Err(PostError::Uncertain(format!(
            "cloud teams send returned {}",
            resp.status
        ))),
        s => Err(PostError::Rejected(format!(
            "cloud teams send returned {s}: {}",
            resp.body
        ))),
    }
}

/// The Adaptive Card of a compiled Teams payload: the card itself, or wrapped as
/// `{content}` / `{card}` / `{attachments:[{content}]}`.
fn adaptive_card_of(output: &Value) -> Option<Value> {
    let is_card = |v: &Value| v.get("type").and_then(Value::as_str) == Some("AdaptiveCard");
    [
        Some(output),
        output.get("content"),
        output.get("card"),
        output.pointer("/attachments/0/content"),
    ]
    .into_iter()
    .flatten()
    .find(|v| is_card(v))
    .cloned()
}

fn is_chart_placeholder(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    !u.starts_with("data:") && (u.contains("chart") || u.contains("placeholder"))
}

/// Swap each placeholder `Image` (the compiler's chart slot) for the next chart PNG as a data URI.
fn inline_chart_images(node: &mut Value, pngs: &mut std::vec::IntoIter<String>) -> usize {
    let mut n = 0;
    match node {
        Value::Object(map) => {
            let placeholder = map.get("type").and_then(Value::as_str) == Some("Image")
                && map
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(is_chart_placeholder);
            if placeholder {
                if let Some(uri) = pngs.next() {
                    map.insert("url".into(), Value::String(uri));
                    n += 1;
                }
            }
            for v in map.values_mut() {
                n += inline_chart_images(v, pngs);
            }
        }
        Value::Array(list) => {
            for v in list {
                n += inline_chart_images(v, pngs);
            }
        }
        _ => {}
    }
    n
}

fn png_data_uri(data: &[u8]) -> String {
    use base64::Engine as _;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    )
}

/// The activity attachments of a card: the Adaptive Card (with the speaking bot's name as a
/// header when given, and chart PNGs inline), plus an inline `image/png` attachment for any chart
/// the card had no slot for. `None` when the payload holds no Adaptive Card.
pub fn teams_card_attachments(
    card: &crate::channel_cards::ChannelCard,
    speaker: Option<&str>,
) -> Option<Vec<Value>> {
    let mut content = adaptive_card_of(&card.render.output)?;
    // `Action.Submit` comes with `data: {actionId: "a0"|"allow"|"cancel"|"open"}`; a press must carry
    // `data.ca`, and the link button is an `Action.OpenUrl`.
    let open = crate::channel_cards::open_url(card);
    crate::channel_cards::walk_objects(&mut content, &mut |m| {
        if m.get("type").and_then(Value::as_str) != Some("Action.Submit") {
            return;
        }
        let Some(key) = m
            .get("data")
            .and_then(|d| d.get("actionId"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        if let Some(id) = crate::channel_cards::callback_for_key(card, &key) {
            m.insert("data".into(), json!({ "ca": id }));
        } else if key == "open" {
            if let Some(u) = &open {
                m.insert("type".into(), json!("Action.OpenUrl"));
                m.remove("data");
                m.insert("url".into(), Value::String(u.clone()));
            }
        }
    });
    if let Some(name) = speaker.filter(|n| !n.trim().is_empty()) {
        if let Some(body) = content.get_mut("body").and_then(Value::as_array_mut) {
            body.insert(
                0,
                json!({ "type": "TextBlock", "text": name, "weight": "Bolder", "size": "Medium" }),
            );
        }
    }
    let charts = crate::channel_charts::chart_files(&card.render.charts);
    let uris: Vec<String> = charts.iter().map(|(_, f)| png_data_uri(&f.data)).collect();
    let mut iter = uris.clone().into_iter();
    let used = inline_chart_images(&mut content, &mut iter);
    let mut out = vec![
        json!({ "contentType": "application/vnd.microsoft.card.adaptive", "content": content }),
    ];
    for ((_, file), uri) in charts.iter().zip(uris).skip(used) {
        out.push(json!({ "contentType": "image/png", "contentUrl": uri, "name": file.filename }));
    }
    Some(out)
}

/// Every `data.ca` callback id on a card's actions (what a press sends back).
pub fn teams_callback_ids(content: &Value) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if let Some(ca) = m
                    .get("data")
                    .and_then(|d| d.get("ca"))
                    .and_then(Value::as_str)
                {
                    out.push(ca.to_string());
                }
                m.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(content, &mut out);
    out
}

/// The private "Ask <owner>" reply on Teams: a 1:1 chat with the person who pressed, opened by the
/// bot through the cloud (`privateTo` on `/channels/teams/send`), so the rest of the conversation
/// never sees it. The card does not change. Needs the app installed for that user (personal scope);
/// when Teams refuses, nothing is posted in the conversation either.
pub struct TeamsPrivateReply {
    pub http: Arc<dyn HttpSend>,
    /// Cloud base and bearer; `None` = resolve from the signed-in runtime at call time.
    pub base: Option<String>,
    pub token: Option<String>,
}

impl TeamsPrivateReply {
    pub fn from_process() -> Self {
        Self {
            http: Arc::new(crate::channel_transports::ReqwestSend),
            base: None,
            token: None,
        }
    }
}

#[async_trait]
impl crate::channel_actions::PrivateReply for TeamsPrivateReply {
    async fn tell(
        &self,
        acct: &Account,
        press: &crate::channel_actions::RawPress,
        text: &str,
    ) -> Result<(), String> {
        let base = self
            .base
            .clone()
            .unwrap_or_else(crate::phone_sync::cloud_base);
        let token = self
            .token
            .clone()
            .or_else(|| {
                std::env::var(CLOUD_TOKEN_ENV)
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .or_else(crate::phone_sync::runtime_bearer)
            .ok_or_else(|| {
                format!("{CLOUD_TOKEN_ENV} is not set; the runtime cannot ask the cloud to send")
            })?;
        let mut body = json!({ "conversationId": press.channel, "text": text, "privateTo": press.actor.platform_user_id });
        if let Some(service_url) = &press.workspace {
            body["serviceUrl"] = json!(service_url);
        }
        let req = HttpReq {
            url: format!("{}/api/v1/channels/teams/send", base.trim_end_matches('/')),
            headers: vec![
                ("authorization".into(), format!("Bearer {token}")),
                ("x-allternit-user-id".into(), acct.owner.clone()),
                ("content-type".into(), "application/json".into()),
            ],
            body,
        };
        let r = self.http.post_json(req).await?;
        if (200..300).contains(&r.status) {
            Ok(())
        } else {
            Err(format!("private Teams reply refused ({})", r.status))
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
        reply: Mutex<Option<Result<crate::channel_transports::HttpResp, String>>>,
    }
    #[async_trait]
    impl HttpSend for FakeHttp {
        async fn post_json(&self, req: HttpReq) -> Result<crate::channel_transports::HttpResp, String> {
            self.sent.lock().unwrap().push(req);
            self.reply.lock().unwrap().clone().unwrap_or(Ok(crate::channel_transports::HttpResp { status: 200, body: json!({ "id": "1700000000999" }) }))
        }
    }

    #[test]
    fn strips_the_app_mention_and_keeps_a_bot_mention() {
        assert_eq!(rewrite_app_mention("@Allternit Scout fix the build", &["Scout".to_string(), "Engineer".to_string()]), "@Scout fix the build");
        assert_eq!(rewrite_app_mention("@allternitbot @Engineer hi", &["Scout".to_string(), "Engineer".to_string()]), "@Engineer hi");
        assert_eq!(rewrite_app_mention("<at>Allternit</at> @engineer ping", &["Scout".to_string(), "Engineer".to_string()]), "@engineer ping");
        assert_eq!(rewrite_app_mention("<at>Allternit</at>\t@engineer ping", &[]), "@engineer ping");
        assert_eq!(rewrite_app_mention("@someone else", &["Scout".to_string(), "Engineer".to_string()]), "@someone else");
        assert_eq!(rewrite_app_mention("plain message", &["Scout".to_string(), "Engineer".to_string()]), "plain message");
        assert_eq!(rewrite_app_mention("@Allternit", &["Scout".to_string(), "Engineer".to_string()]), "");
    }

    #[test]
    fn normalized_messages_have_the_mention_hook_applied() {
        let activity = json!({ "type": "message", "id": "1", "timestamp": "t", "serviceUrl": "https://smba.test/amer/",
            "channelId": "msteams", "from": { "id": "29:user" },
            "conversation": { "id": "19:abc@thread.tacv2", "tenantId": "t1" },
            "text": "<at>Allternit</at> @Scout hello there" });
        let events = normalize_activity(&activity, &[]);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].text.as_deref(), Some("@Scout hello there"));
        assert_eq!(events[0].conversation, "teams:19:abc@thread.tacv2");
        assert_eq!(events[0].workspace.as_deref(), Some("https://smba.test/amer/"));
    }

    #[tokio::test]
    async fn signing_in_to_teams_records_the_connection_before_any_message() {
        let dir = std::env::temp_dir().join(format!("allternit-ta-connect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let body = |r: Response| async move { serde_json::from_slice::<Value>(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap() };
        // No sign-in yet: not installed, and nothing is recorded.
        assert_eq!(connect_from_installs(&st.db, "user-a", &json!({ "installs": [] })).status(), StatusCode::NOT_FOUND);
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM provider_account_bindings WHERE owner = 'user-a'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        let installs = json!({ "installs": [{ "tenantId": "t-1", "runtimeId": "rt-1", "teamName": "Acme", "installedAt": "2026-10-06T00:00:00Z" }] });
        let got = body(connect_from_installs(&st.db, "user-a", &installs)).await;
        assert_eq!((got["account"]["id"].as_str(), got["account"]["displayName"].as_str(), got["account"]["handle"].as_str()), (Some("teams-app:user-a"), Some("Acme"), Some("t-1")));
        // Idempotent: the same account again, still one row.
        assert_eq!(body(connect_from_installs(&st.db, "user-a", &installs)).await["account"]["id"], "teams-app:user-a");
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM provider_account_bindings WHERE owner = 'user-a' AND vendor = 'teams'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn the_shared_app_account_backstops_the_messaging_switchboard() {
        let dir = std::env::temp_dir().join(format!("allternit-ta-acct-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        st.db.connect().unwrap().execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','Scout','m','p',1,'{}')",
            [],
        ).unwrap();
        let acct = ensure_account(&st.db, "user-a").expect("account");
        assert_eq!(acct.id, "teams-app:user-a");
        // Idempotent: a second call changes nothing.
        ensure_account(&st.db, "user-a").unwrap();
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM provider_account_bindings WHERE id = 'teams-app:user-a'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let n: i64 = st.db.connect().unwrap().query_row("SELECT COUNT(*) FROM teams_app_connections WHERE owner = 'user-a'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        // The Messaging switchboard turns a bot on against it.
        let conn = st.db.connect().unwrap();
        let channels = crate::channel_gateway::set_bot_channel(&conn, "user-a", "bot-1", &acct.id, true, false).unwrap();
        assert_eq!(channels[0]["enabled"], true);
        let bots = crate::channel_transports::member_bots(&st.db, &acct);
        assert_eq!(bots.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), vec!["bot-1"]);
    }

    #[tokio::test]
    async fn a_shared_app_activity_opens_a_thread_on_the_switched_on_bot() {
        let dir = std::env::temp_dir().join(format!("allternit-ta-route-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        st.db.connect().unwrap().execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot-1','user-a','Scout','m','p',1,'{}')",
            [],
        ).unwrap();
        let acct = ensure_account(&st.db, "user-a").unwrap();
        let conn = st.db.connect().unwrap();
        crate::channel_gateway::set_bot_channel(&conn, "user-a", "bot-1", &acct.id, true, false).unwrap();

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

        let activity = json!({ "type": "message", "id": "1700000000123", "timestamp": "t", "serviceUrl": "https://smba.test/amer/",
            "channelId": "msteams", "from": { "id": "29:user", "name": "Sam" },
            "conversation": { "id": "19:abc@thread.tacv2", "tenantId": "t1" },
            "text": "@Allternit hello" });
        let e = normalize_activity(&activity, &[]).remove(0);
        assert_eq!(e.text.as_deref(), Some("hello"));
        let routed = crate::channel_transports::route_inbound(&st.db, &Rt, &acct, "teams", &e).await.unwrap();
        assert_eq!(routed.recorded, crate::channel_gateway::Recorded::New);
        let (_, bot, text) = routed.turn.expect("the switched-on bot answers");
        assert_eq!(bot, "bot-1");
        assert!(text.contains("hello"));
        let binding = routed.binding.unwrap();
        assert_eq!(binding.provider, "teams");
    }

    fn teams_card(
        charts: Vec<crate::answer_contract::ChannelChartSpec>,
    ) -> crate::channel_cards::ChannelCard {
        let output = json!({ "type": "AdaptiveCard", "version": "1.4", "body": [
            { "type": "TextBlock", "text": "Ticket 12" },
            { "type": "Image", "url": "https://example.invalid/chart/c1.png" }
        ], "actions": [
            { "type": "Action.Execute", "title": "Approve", "verb": "a0", "data": { "ca": "ca:aaaaaaaa:0" } },
            { "type": "Action.Execute", "title": "Dismiss", "data": { "ca": "ca:aaaaaaaa:1" } }
        ] });
        crate::channel_cards::ChannelCard {
            card_id: "a".repeat(32),
            provider: crate::answer_contract::ChannelProvider::Teams,
            envelope: json!({}),
            render: crate::answer_contract::ChannelCardRenderOutput {
                output,
                text: "Ticket 12".into(),
                action_map: Default::default(),
                charts,
                forms: Default::default(),
                state: Default::default(),
                lang_source: String::new(),
            },
            prose: "Two things need you.".into(),
            follow_up: false,
        }
    }
    fn chart() -> crate::answer_contract::ChannelChartSpec {
        crate::answer_contract::ChannelChartSpec {
            id: "c1".into(),
            kind: "line".into(),
            labels: vec!["a".into(), "b".into()],
            values: vec![1.0, 4.0],
            title: None,
            series: None,
            x_label: None,
            y_label: None,
        }
    }
    fn cloud_tx(http: Arc<FakeHttp>) -> TeamsAppCloudTransport {
        TeamsAppCloudTransport {
            http,
            base: "https://api.allternit.com".into(),
            owner: "user-a".into(),
            token: Some("dev-token".into()),
        }
    }
    fn card_out() -> Outbound {
        Outbound {
            workspace: Some("https://smba.test/amer/".into()),
            channel: "19:abc@thread.tacv2".into(),
            thread: None,
            text: "fallback".into(),
            identity: Some("Scout".into()),
        }
    }

    #[tokio::test]
    async fn a_teams_card_posts_attachments_and_the_press_finds_it_by_the_activity_id() {
        let http = Arc::new(FakeHttp::default());
        let t = cloud_tx(http.clone());
        assert_eq!(
            t.card_support(),
            crate::channel_cards::CardSupport {
                post: true,
                edit: true
            }
        );
        let r = t
            .post_card(&card_out(), &teams_card(vec![chart()]))
            .await
            .unwrap();
        assert_eq!(
            r.remote_id, "1700000000999",
            "remote_id is the posted activity id"
        );
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(
            sent.url,
            "https://api.allternit.com/api/v1/channels/teams/send"
        );
        assert_eq!(sent.body["text"], "Two things need you.");
        assert!(sent.body.get("updateActivityId").is_none());
        let att = sent.body["attachments"].as_array().unwrap();
        assert_eq!(
            att.len(),
            1,
            "the chart sits inline in the card, no extra attachment"
        );
        let content = &att[0]["content"];
        assert_eq!(
            content["body"][0]["text"], "Scout",
            "the speaking bot heads the card"
        );
        assert!(
            content["body"][2]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,"),
            "chart placeholder replaced by the PNG"
        );
        // Buttons carry the callback id in data.ca ...
        let ids = teams_callback_ids(content);
        assert_eq!(
            ids,
            vec!["ca:aaaaaaaa:0".to_string(), "ca:aaaaaaaa:1".to_string()]
        );
        // ... and a press (Action.Execute invoke replying to that activity) parses back to this card.
        let press = json!({ "type": "invoke", "name": "adaptiveCard/action", "id": "p1", "replyToId": r.remote_id, "serviceUrl": "https://smba.test/amer/",
            "from": { "id": "29:user", "name": "Sam" }, "conversation": { "id": "19:abc@thread.tacv2" },
            "value": { "action": { "type": "Action.Execute", "data": { "ca": ids[0] } } } });
        let raw = crate::channel_actions::parse_teams_action(&press).expect("a press");
        assert_eq!(
            (raw.message_id.as_str(), raw.callback.as_str()),
            ("1700000000999", "ca:aaaaaaaa:0")
        );
        // A payload that is no Adaptive Card is refused (the gateway sends text).
        let mut bad = teams_card(vec![]);
        bad.render.output = json!({ "x": 1 });
        assert!(matches!(
            t.post_card(&card_out(), &bad).await,
            Err(PostError::Rejected(_))
        ));
    }

    #[tokio::test]
    async fn a_chart_with_no_slot_goes_as_an_inline_image_attachment_and_an_update_names_the_activity(
    ) {
        let http = Arc::new(FakeHttp::default());
        let t = cloud_tx(http.clone());
        let mut card = teams_card(vec![chart()]);
        card.render.output["body"] = json!([{ "type": "TextBlock", "text": "Ticket 12" }]);
        t.post_card(&card_out(), &card).await.unwrap();
        let att = http.sent.lock().unwrap()[0].body["attachments"].clone();
        assert_eq!(att[1]["contentType"], "image/png");
        assert!(att[1]["contentUrl"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        let r = t
            .update_card(&card_out(), "1700000000555", &teams_card(vec![]))
            .await
            .unwrap();
        assert_eq!(r.remote_id, "1700000000555");
        assert_eq!(
            http.sent.lock().unwrap()[1].body["updateActivityId"],
            "1700000000555"
        );
    }

    #[tokio::test]
    async fn ask_owner_goes_to_the_presser_alone() {
        use crate::channel_actions::PrivateReply;
        let http = Arc::new(FakeHttp::default());
        let reply = TeamsPrivateReply {
            http: http.clone(),
            base: Some("https://api.allternit.com".into()),
            token: Some("dev-token".into()),
        };
        let press = crate::channel_actions::parse_teams_action(&json!({ "type": "invoke", "name": "adaptiveCard/action", "id": "p1", "replyToId": "9", "serviceUrl": "https://smba.test/amer/",
            "from": { "id": "29:user" }, "conversation": { "id": "19:abc@thread.tacv2" },
            "value": { "action": { "data": { "ca": "ca:aaaaaaaa:0" } } } })).unwrap();
        let acct = Account {
            id: "teams-app:user-a".into(),
            owner: "user-a".into(),
            restricted_bot: None,
            secret: "{}".into(),
        };
        reply
            .tell(&acct, &press, "Ask Sam to approve this.")
            .await
            .unwrap();
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(
            sent.url,
            "https://api.allternit.com/api/v1/channels/teams/send"
        );
        assert_eq!(sent.body["privateTo"], "29:user");
        assert_eq!(sent.body["text"], "Ask Sam to approve this.");
        assert!(sent
            .headers
            .iter()
            .any(|(k, v)| k == "x-allternit-user-id" && v == "user-a"));
        *http.reply.lock().unwrap() = Some(Ok(crate::channel_transports::HttpResp {
            status: 403,
            body: json!({}),
        }));
        assert!(
            reply.tell(&acct, &press, "x").await.is_err(),
            "a refusal is an error, never a public fallback"
        );
    }

    #[tokio::test]
    async fn the_cloud_transport_posts_to_the_cloud_send_route() {
        let http = Arc::new(FakeHttp::default());
        let tx = TeamsAppCloudTransport {
            http: http.clone(),
            base: "https://api.allternit.com".into(),
            owner: "user-a".into(),
            token: Some("dev-token".into()),
        };
        let out = Outbound {
            workspace: Some("https://smba.trafficmanager.net/amer/".into()),
            channel: "19:abc@thread.tacv2".into(),
            thread: None,
            text: "hi".into(),
            identity: Some("Scout".into()),
        };
        let receipt = tx.post(&out).await.unwrap();
        assert_eq!(receipt.remote_id, "1700000000999");
        assert!(!receipt.relayed);
        let sent = http.sent.lock().unwrap()[0].clone();
        assert_eq!(sent.url, "https://api.allternit.com/api/v1/channels/teams/send");
        assert!(sent.headers.iter().any(|(k, v)| k == "authorization" && v == "Bearer dev-token"));
        assert!(sent.headers.iter().any(|(k, v)| k == "x-allternit-user-id" && v == "user-a"));
        assert_eq!(sent.body["conversationId"], "19:abc@thread.tacv2");
        assert_eq!(sent.body["serviceUrl"], "https://smba.trafficmanager.net/amer/");
        assert_eq!(sent.body["botName"], "Scout");
        assert_eq!(sent.body["text"], "hi");

        // No token: a clear rejection, no request attempted.
        let no_token = TeamsAppCloudTransport { http: http.clone(), base: "https://api.allternit.com".into(), owner: "user-a".into(), token: None };
        assert!(matches!(no_token.post(&out).await, Err(PostError::Rejected(_))));
        // A cloud-side refusal is a definite rejection.
        *http.reply.lock().unwrap() = Some(Ok(crate::channel_transports::HttpResp { status: 404, body: json!({ "error": "conversation reference not found" }) }));
        assert!(matches!(tx.post(&out).await, Err(PostError::Rejected(_))));
    }

    #[tokio::test]
    async fn the_webhook_takes_its_owner_from_the_verified_signature() {
        use tower::ServiceExt;
        let dir = std::env::temp_dir().join(format!("allternit-ta-sig-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let secret = Arc::new(crate::relay_auth::StaticRelaySecret { token: "tok".into(), owner: "user-a".into() });
        let app = teams_app_router_with(secret).with_state(st.clone());
        let body = br#"{"type":"conversationUpdate"}"#;
        let status = |req: axum::http::Request<axum::body::Body>| {
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().status() }
        };
        // The old trusted header is just a header now: unsigned is refused.
        let mut forged = crate::relay_auth::relayed_post("/webhooks/teams-app", body, None);
        forged.headers_mut().insert("x-allternit-user-id", "user-a".parse().unwrap());
        assert_eq!(status(forged).await, StatusCode::UNAUTHORIZED);
        // Wrong key, and the right key for someone else's runtime, are refused.
        assert_eq!(status(crate::relay_auth::relayed_post("/webhooks/teams-app", body, Some(("other", "user-a")))).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status(crate::relay_auth::relayed_post("/webhooks/teams-app", body, Some(("tok", "user-b")))).await, StatusCode::UNAUTHORIZED);
        // Signed by cloud-api: accepted, and the connection is opened for the
        // signed owner.
        assert_eq!(status(crate::relay_auth::relayed_post("/webhooks/teams-app", body, Some(("tok", "user-a")))).await, StatusCode::OK);
        for _ in 0..50 {
            if ensure_account(&st.db, "user-a").is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(ensure_account(&st.db, "user-a").is_some());
    }

    #[test]
    fn the_real_teams_fixture_is_an_adaptive_card_with_data_ca_and_a_link_action() {
        use crate::channel_cards::fixtures as fx;
        let card = fx::card(crate::answer_contract::ChannelProvider::Teams, "fields");
        let att = teams_card_attachments(&card, None).expect("the output is an Adaptive Card");
        let content = &att[0]["content"];
        assert_eq!(content["type"], "AdaptiveCard");
        assert_eq!(teams_callback_ids(content), fx::ids(&["0", "1", "2", "3"]));
        let actions = content["body"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["type"] == "ActionSet")
            .unwrap()["actions"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(
            (actions[4]["type"].as_str(), actions[4]["url"].as_str()),
            (Some("Action.OpenUrl"), Some("https://ai.allternit.com"))
        );
        let confirm = teams_card_attachments(
            &fx::card(crate::answer_contract::ChannelProvider::Teams, "confirm"),
            None,
        )
        .unwrap();
        assert_eq!(
            teams_callback_ids(&confirm[0]["content"]),
            fx::ids(&["y", "x"])
        );
    }
}
