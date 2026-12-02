//! Channel cards (OpenUI channels step 6). Contract:
//! `handoffs/openui-channels-2026-12-01/CONTRACT.md` §4–§6, §8, §9.
//!
//! A reply whose ```openui fence holds an answer envelope v1 can go to a channel as a
//! native card (Slack Block Kit, Discord Components V2, Teams Adaptive Card, Telegram
//! inline keyboard, WhatsApp interactive) instead of plain text. This module:
//!
//! - finds the envelope in a reply ([`envelope_in`]);
//! - reads the owner's card pref per provider ([`card_pref_for`]). Prefs are server state in
//!   the `runtime_settings` key/value table (V142), row `(user_id = owner, key =`
//!   [`CARD_PREFS_KEY`]`)`, whose value is the JSON map `{"slack":"text",...}` of
//!   `GET/PUT /api/v1/channels/card-prefs`. A missing row, a missing provider or a bad value
//!   is `rich`. The route (step 9) reads and writes through [`card_prefs`] / [`save_card_prefs`];
//! - compiles the envelope with `gizzi channel-card render --provider <p>` ([`compile_card`]):
//!   stdin [`ChannelCardRenderInput`], stdout [`ChannelCardRenderOutput`], env `DO_NOT_TRACK=1`,
//!   `OPENUI_RUNTIME_TELEMETRY_ENABLED` removed, [`COMPILE_TIMEOUT`]. When gizzi is missing,
//!   fails or is slow the caller sends text as before (`answer_contract::as_text` via
//!   `openui_text::to_plain_text`);
//! - stores each posted card in `channel_cards` (V315) so a press can find it again.
//!
//! What an adapter can do with a card is its [`CardSupport`]
//! (`ChannelTransport::card_support`). The default is none: the gateway then never spawns
//! gizzi and the reply goes out as text. Steps 8/9 turn it on per provider by implementing
//! `post_card` / `update_card` on their transports.
//!
//! WhatsApp rules (≤3 buttons, edit dropped first, 20-char labels) are the compiler's job.
//! Here: a WhatsApp card goes out only inside the 24-hour customer-service window
//! ([`whatsapp_window_open`]), and a re-rendered card is a follow-up message, never an edit
//! ([`update_mode`]).

use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::answer_contract::{
    self, CardPref, ChannelCardInteraction, ChannelCardPrefs, ChannelCardRenderInput,
    ChannelCardRenderOutput, ChannelProvider, CHANNEL_COMPILER_ENV, CHANNEL_COMPILER_ENV_REMOVE,
    WHATSAPP_SESSION_WINDOW_HOURS,
};
use crate::db::DbHandle;

/// `runtime_settings.key` of the owner's channel card prefs.
pub const CARD_PREFS_KEY: &str = "channel_card_prefs";

/// How long one `gizzi channel-card render` may take before the reply goes out as text.
pub const COMPILE_TIMEOUT: Duration = Duration::from_secs(5);

/// Largest compiler stdout we parse (a provider payload is a few KiB).
const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// The web app a card's "Open in Allternit" link points at when `ALLTERNIT_WEB_URL` is unset.
pub const DEFAULT_WEB_URL: &str = "https://ai.allternit.com";

/// The web app URL sent to the compiler as `webUrl` (CONTRACT.md addendum, step 10):
/// `ALLTERNIT_WEB_URL` when it is an http(s) URL, else [`DEFAULT_WEB_URL`]. No trailing slash.
pub fn web_url() -> String {
    std::env::var("ALLTERNIT_WEB_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .unwrap_or_else(|| DEFAULT_WEB_URL.to_string())
}

// ---------------------------------------------------------------- capability

/// What one adapter does with a compiled card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CardSupport {
    /// `post_card` sends the provider payload (not only the text).
    pub post: bool,
    /// `update_card` edits a posted card in place.
    pub edit: bool,
}

impl CardSupport {
    /// Text only: replies with a card go out as text and gizzi is never spawned.
    pub const NONE: CardSupport = CardSupport {
        post: false,
        edit: false,
    };
}

/// How a re-rendered card (a press result) reaches the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardUpdateMode {
    /// Replace the posted message.
    Edit,
    /// Post a new message under it (WhatsApp, or an adapter that can't edit).
    FollowUp,
}

/// Edit only when the platform edits messages (not WhatsApp) and the adapter implements it.
pub fn update_mode(provider: ChannelProvider, support: CardSupport) -> CardUpdateMode {
    if provider.edits_messages() && support.edit {
        CardUpdateMode::Edit
    } else {
        CardUpdateMode::FollowUp
    }
}

/// A compiled card on its way to a channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelCard {
    /// Full `channel_cards.card_id` (uuid simple); callback ids use its first 8 chars.
    pub card_id: String,
    pub provider: ChannelProvider,
    pub envelope: Value,
    pub render: ChannelCardRenderOutput,
    /// The reply's text outside the card fence, as plain text (may be empty). A transport
    /// shows it above the card; `Outbound.text` stays the whole reply as text.
    pub prose: String,
    /// A follow-up message for an earlier card (no edit on this provider).
    pub follow_up: bool,
}

// ---------------------------------------------------------------- card id

/// A new `card_id`: uuid v4, simple form (32 lowercase hex chars).
pub fn new_card_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// ---------------------------------------------------------------- envelope in a reply

fn is_open_line(line: &str) -> bool {
    matches!(line.trim(), "```openui" | "```openui-lang")
}

fn envelope_from(body: &str) -> Option<Value> {
    let body = body.trim();
    if !body.starts_with('{') {
        return None;
    }
    answer_contract::validate(body).ok()
}

/// The first ```openui fence that holds a valid answer envelope v1, and the reply with that
/// fence removed (raw, other fences kept). None when the reply has no envelope (an OpenUI
/// Lang card, an app fence, or a cut-off fence): it goes out as text.
pub fn envelope_in(text: &str) -> Option<(Value, String)> {
    let mut rest = String::new();
    let mut fence: Option<(String, String)> = None; // (open line, body)
    for line in text.split_inclusive('\n') {
        match fence.as_mut() {
            None if is_open_line(line) => fence = Some((line.to_string(), String::new())),
            None => rest.push_str(line),
            Some((open, body)) if line.trim() == "```" => {
                if let Some(envelope) = envelope_from(body) {
                    for tail in text[rest.len() + open.len() + body.len() + line.len()..]
                        .split_inclusive('\n')
                    {
                        rest.push_str(tail);
                    }
                    return Some((envelope, rest));
                }
                rest.push_str(open);
                rest.push_str(body);
                rest.push_str(line);
                fence = None;
            }
            Some((_, body)) => body.push_str(line),
        }
    }
    None
}

// ---------------------------------------------------------------- card prefs

/// The owner's card prefs. Unknown providers and bad values are ignored (= rich).
pub fn card_prefs(conn: &Connection, owner: &str) -> ChannelCardPrefs {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM runtime_settings WHERE user_id = ?1 AND key = ?2",
            params![owner, CARD_PREFS_KEY],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let map: Map<String, Value> = raw
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    map.into_iter()
        .filter_map(|(k, v)| {
            let provider = ChannelProvider::parse(&k)?;
            let pref: CardPref = serde_json::from_value(v).ok()?;
            Some((provider, pref))
        })
        .collect()
}

/// Store the whole map (PUT semantics).
pub fn save_card_prefs(
    conn: &Connection,
    owner: &str,
    prefs: &ChannelCardPrefs,
) -> rusqlite::Result<()> {
    let value = serde_json::to_string(prefs).unwrap_or_else(|_| "{}".into());
    conn.execute(
        "INSERT INTO runtime_settings (user_id, key, value, updated_at) VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP) \
         ON CONFLICT(user_id, key) DO UPDATE SET value = excluded.value, updated_at = CURRENT_TIMESTAMP",
        params![owner, CARD_PREFS_KEY, value],
    )?;
    Ok(())
}

/// One provider's pref for this owner; `rich` unless the owner chose `text`.
pub fn card_pref_for(conn: &Connection, owner: &str, provider: ChannelProvider) -> CardPref {
    answer_contract::card_pref(&card_prefs(conn, owner), provider)
}

// ---------------------------------------------------------------- WhatsApp window

/// True when the other party wrote on this binding within the last 24 hours (WhatsApp's
/// customer-service window). Outside it a business may not send interactive messages, so
/// the reply goes out as text.
pub fn whatsapp_window_open(
    conn: &Connection,
    binding_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    let last: Option<String> = conn
        .query_row(
            "SELECT MAX(created_at) FROM channel_message_log WHERE binding_id = ?1 AND direction = 'inbound' AND kind = 'message'",
            params![binding_id],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    let Some(at) = last.and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok()) else {
        return false;
    };
    now.signed_duration_since(at.with_timezone(&chrono::Utc))
        < chrono::Duration::hours(WHATSAPP_SESSION_WINDOW_HOURS)
}

// ---------------------------------------------------------------- compile

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    /// No gizzi-code binary (`ALLTERNIT_GIZZI_BIN`, next to this executable, or on PATH).
    GizziMissing,
    Spawn(String),
    Timeout,
    /// Non-zero exit.
    Failed(String),
    /// Exit 0 but stdout was not a `ChannelCardRenderOutput`.
    BadOutput(String),
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CompileError::GizziMissing => write!(f, "gizzi-code not found"),
            CompileError::Spawn(e) => write!(f, "could not start gizzi: {e}"),
            CompileError::Timeout => write!(f, "gizzi channel-card render timed out"),
            CompileError::Failed(e) => write!(f, "gizzi channel-card render failed: {e}"),
            CompileError::BadOutput(e) => write!(f, "gizzi channel-card render output: {e}"),
        }
    }
}

/// Compile one card with the installed gizzi. Errors mean "send text instead".
pub async fn compile_card(
    provider: ChannelProvider,
    envelope: &Value,
    state: Option<Map<String, Value>>,
    interaction: Option<ChannelCardInteraction>,
) -> Result<ChannelCardRenderOutput, CompileError> {
    let input = ChannelCardRenderInput {
        envelope: envelope.clone(),
        state,
        interaction,
        web_url: None,
    };
    let bin = crate::cloud_worker::gizzi_bin();
    compile_card_with(
        bin.as_deref(),
        COMPILE_TIMEOUT,
        provider,
        &input,
        &web_url(),
    )
    .await
}

/// The stdin JSON: [`ChannelCardRenderInput`] with `webUrl` set to the runtime's web URL.
fn render_stdin(input: &ChannelCardRenderInput, web_url: &str) -> Result<Vec<u8>, CompileError> {
    let mut value = serde_json::to_value(input).map_err(|e| CompileError::Spawn(e.to_string()))?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("webUrl".into(), Value::String(web_url.to_string()));
    }
    serde_json::to_vec(&value).map_err(|e| CompileError::Spawn(e.to_string()))
}

/// [`compile_card`] with the binary, timeout and web URL given (tests).
pub async fn compile_card_with(
    bin: Option<&Path>,
    timeout: Duration,
    provider: ChannelProvider,
    input: &ChannelCardRenderInput,
    web_url: &str,
) -> Result<ChannelCardRenderOutput, CompileError> {
    use tokio::io::AsyncWriteExt;

    let bin = bin.ok_or(CompileError::GizziMissing)?;
    let body = render_stdin(input, web_url)?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(["channel-card", "render", "--provider", provider.as_str()])
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in CHANNEL_COMPILER_ENV {
        cmd.env(k, v);
    }
    for k in CHANNEL_COMPILER_ENV_REMOVE {
        cmd.env_remove(k);
    }
    let run = async move {
        let mut child = cmd
            .spawn()
            .map_err(|e| CompileError::Spawn(e.to_string()))?;
        // Write stdin alongside reading stdout so a large envelope can't fill both pipes.
        if let Some(mut stdin) = child.stdin.take() {
            tokio::spawn(async move {
                let _ = stdin.write_all(&body).await;
                let _ = stdin.shutdown().await;
            });
        }
        child
            .wait_with_output()
            .await
            .map_err(|e| CompileError::Spawn(e.to_string()))
    };
    // On timeout the future (and the child, kill_on_drop) is dropped.
    let out = tokio::time::timeout(timeout, run)
        .await
        .map_err(|_| CompileError::Timeout)??;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail: String = stderr.trim().chars().take(300).collect();
        return Err(CompileError::Failed(format!("{}: {detail}", out.status)));
    }
    parse_render_output(&out.stdout)
}

/// stdout is one JSON object; tolerate log lines before it by falling back to the last line.
fn parse_render_output(stdout: &[u8]) -> Result<ChannelCardRenderOutput, CompileError> {
    if stdout.len() > MAX_OUTPUT_BYTES {
        return Err(CompileError::BadOutput("too large".into()));
    }
    let text = String::from_utf8_lossy(stdout);
    let whole = serde_json::from_str::<ChannelCardRenderOutput>(text.trim());
    match whole {
        Ok(out) => Ok(out),
        Err(e) => text
            .lines()
            .rev()
            .find(|l| l.trim_start().starts_with('{'))
            .and_then(|l| serde_json::from_str(l.trim()).ok())
            .ok_or_else(|| CompileError::BadOutput(e.to_string())),
    }
}

// ---------------------------------------------------------------- send-time decision

/// A reply that should go out as a card, before compiling.
#[derive(Debug, Clone, PartialEq)]
pub struct CardPlan {
    pub provider: ChannelProvider,
    pub envelope: Value,
    /// The reply without the card fence, as plain text.
    pub prose: String,
}

/// Should this reply go out as a card? Some only when the adapter posts cards, the binding's
/// provider is a card provider (not SMS, email or WhatsApp personal), the reply holds an
/// envelope, the owner's pref for the provider is `rich`, and (WhatsApp) the 24-hour window
/// is open. Sync DB reads only; compile with [`build_card`].
pub fn plan_card(
    db: &DbHandle,
    owner: &str,
    binding_id: &str,
    provider: &str,
    support: CardSupport,
    text: &str,
) -> Option<CardPlan> {
    if !support.post {
        return None;
    }
    let provider = ChannelProvider::parse(provider)?;
    let (envelope, rest) = envelope_in(text)?;
    let conn = db.connect().ok()?;
    if card_pref_for(&conn, owner, provider) != CardPref::Rich {
        return None;
    }
    if provider == ChannelProvider::Whatsapp
        && !whatsapp_window_open(&conn, binding_id, chrono::Utc::now())
    {
        return None;
    }
    let prose = crate::openui_text::to_plain_text(rest.trim());
    Some(CardPlan {
        provider,
        envelope,
        prose,
    })
}

/// Compile a planned card. None (logged) = send text as today.
pub async fn build_card(plan: CardPlan) -> Option<ChannelCard> {
    match compile_card(plan.provider, &plan.envelope, None, None).await {
        Ok(render) => Some(ChannelCard {
            card_id: new_card_id(),
            provider: plan.provider,
            envelope: plan.envelope,
            render,
            prose: plan.prose,
            follow_up: false,
        }),
        Err(e) => {
            tracing::warn!(provider = plan.provider.as_str(), error = %e, "channel card fell back to text");
            None
        }
    }
}

// ---------------------------------------------------------------- store

/// One `channel_cards` row.
#[derive(Debug, Clone, PartialEq)]
pub struct CardRow {
    pub card_id: String,
    pub binding_id: String,
    pub provider: String,
    pub conversation_id: String,
    pub message_id: Option<String>,
    pub envelope: Value,
    pub state: Map<String, Value>,
    pub lang_source: String,
    pub created_at: String,
    pub updated_at: String,
}

const CARD_COLS: &str = "card_id, binding_id, provider, conversation_id, message_id, envelope, state, lang_source, created_at, updated_at";

fn card_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CardRow> {
    let envelope: String = r.get(5)?;
    let state: String = r.get(6)?;
    Ok(CardRow {
        card_id: r.get(0)?,
        binding_id: r.get(1)?,
        provider: r.get(2)?,
        conversation_id: r.get(3)?,
        message_id: r.get(4)?,
        envelope: serde_json::from_str(&envelope).unwrap_or(Value::Null),
        state: serde_json::from_str(&state).unwrap_or_default(),
        lang_source: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

/// Store a posted card. `conversation_id` is the binding's external conversation key.
pub fn insert_card(
    conn: &Connection,
    binding_id: &str,
    conversation_id: &str,
    message_id: Option<&str>,
    card: &ChannelCard,
) -> rusqlite::Result<()> {
    let at = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO channel_cards (card_id, binding_id, provider, conversation_id, message_id, envelope, state, lang_source, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            card.card_id,
            binding_id,
            card.provider.as_str(),
            conversation_id,
            message_id,
            card.envelope.to_string(),
            Value::Object(card.render.state.clone()).to_string(),
            card.render.lang_source,
            at
        ],
    )?;
    Ok(())
}

pub fn card_by_id(conn: &Connection, card_id: &str) -> Option<CardRow> {
    conn.query_row(
        &format!("SELECT {CARD_COLS} FROM channel_cards WHERE card_id = ?1"),
        params![card_id],
        card_row,
    )
    .optional()
    .ok()
    .flatten()
}

/// The card a press points at (§4 step 2). The caller checks `card_id` against cardId8.
pub fn card_by_message(
    conn: &Connection,
    binding_id: &str,
    conversation_id: &str,
    message_id: &str,
) -> Option<CardRow> {
    conn.query_row(
        &format!(
            "SELECT {CARD_COLS} FROM channel_cards WHERE binding_id = ?1 AND conversation_id = ?2 AND message_id = ?3 ORDER BY created_at DESC LIMIT 1"
        ),
        params![binding_id, conversation_id, message_id],
        card_row,
    )
    .optional()
    .ok()
    .flatten()
}

pub fn set_message_id(conn: &Connection, card_id: &str, message_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE channel_cards SET message_id = ?1, updated_at = ?2 WHERE card_id = ?3",
        params![message_id, chrono::Utc::now().to_rfc3339(), card_id],
    )?;
    Ok(())
}

/// Save a re-render's `$state` and Lang source.
pub fn save_render(
    conn: &Connection,
    card_id: &str,
    render: &ChannelCardRenderOutput,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE channel_cards SET state = ?1, lang_source = ?2, updated_at = ?3 WHERE card_id = ?4",
        params![
            Value::Object(render.state.clone()).to_string(),
            render.lang_source,
            chrono::Utc::now().to_rfc3339(),
            card_id
        ],
    )?;
    Ok(())
}

// ---------------------------------------------------------------- button keys

/// The `ca:<cardId8>:<token>` id a compiler button key stands for. The compiler names buttons
/// `a0`..`a3`, `allow`, `cancel` (its actionMap keys); none of those is a callback id, so every
/// transport maps them here before posting. `open` (the link button) and unknown keys: `None`.
pub fn callback_for_key(card: &ChannelCard, key: &str) -> Option<String> {
    answer_contract::channel_callback_token(key)
        .map(|t| answer_contract::channel_callback_id(&card.card_id, t))
}

/// The URL of the compiler's `Open in Allternit` button (its `open` actionMap entry). The engine
/// emits that button like any other (a `custom_id` / `action_id` / `callback_data` of `open`), so a
/// transport turns it into a real link button with this URL.
pub fn open_url(card: &ChannelCard) -> Option<String> {
    card.render
        .action_map
        .get("open")?
        .pointer("/plan/steps")?
        .as_array()?
        .iter()
        .find(|s| s["type"].as_str() == Some("open_url"))?
        .get("url")?
        .as_str()
        .map(str::to_string)
}

/// Call `f` on every JSON object under `node`, parents first.
pub fn walk_objects(node: &mut Value, f: &mut dyn FnMut(&mut Map<String, Value>)) {
    match node {
        Value::Object(m) => {
            f(m);
            for v in m.values_mut() {
                walk_objects(v, f);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| walk_objects(v, f)),
        _ => {}
    }
}

/// Real `@openuidev/channels@0.3.0` output (rendered through step 10's compiler) pinned as fixtures:
/// one status-report card with fields, an app region and four actions (`fields`), a chart card
/// (`chart`) and the Allow step (`confirm`). Tests of every transport parse these.
#[cfg(test)]
pub mod fixtures {
    use super::*;

    pub fn output(provider: &str, name: &str) -> Value {
        let raw = match (provider, name) {
            ("slack", "fields") => include_str!("channel_card_fixtures/slack.fields.json"),
            ("slack", "chart") => include_str!("channel_card_fixtures/slack.chart.json"),
            ("slack", "confirm") => include_str!("channel_card_fixtures/slack.confirm.json"),
            ("discord", "fields") => include_str!("channel_card_fixtures/discord.fields.json"),
            ("discord", "chart") => include_str!("channel_card_fixtures/discord.chart.json"),
            ("discord", "confirm") => include_str!("channel_card_fixtures/discord.confirm.json"),
            ("teams", "fields") => include_str!("channel_card_fixtures/teams.fields.json"),
            ("teams", "chart") => include_str!("channel_card_fixtures/teams.chart.json"),
            ("teams", "confirm") => include_str!("channel_card_fixtures/teams.confirm.json"),
            ("telegram", "fields") => include_str!("channel_card_fixtures/telegram.fields.json"),
            ("telegram", "chart") => include_str!("channel_card_fixtures/telegram.chart.json"),
            ("telegram", "confirm") => include_str!("channel_card_fixtures/telegram.confirm.json"),
            ("whatsapp", "fields") => include_str!("channel_card_fixtures/whatsapp.fields.json"),
            ("whatsapp", "chart") => include_str!("channel_card_fixtures/whatsapp.chart.json"),
            ("whatsapp", "confirm") => include_str!("channel_card_fixtures/whatsapp.confirm.json"),
            _ => panic!("no fixture {provider}.{name}"),
        };
        serde_json::from_str(raw).expect("fixture is JSON")
    }

    fn action_map(provider: &str) -> Map<String, Value> {
        let raw = match provider {
            "slack" => include_str!("channel_card_fixtures/slack.actions.json"),
            "discord" => include_str!("channel_card_fixtures/discord.actions.json"),
            "teams" => include_str!("channel_card_fixtures/teams.actions.json"),
            "telegram" => include_str!("channel_card_fixtures/telegram.actions.json"),
            "whatsapp" => include_str!("channel_card_fixtures/whatsapp.actions.json"),
            _ => panic!("no fixture for {provider}"),
        };
        let v: Value = serde_json::from_str(raw).expect("fixture is JSON");
        v["actionMap"].as_object().cloned().unwrap_or_default()
    }

    /// A card whose `render.output` is the real fixture. Card id `abcdef0123...` so callback ids are `ca:abcdef01:<token>`.
    pub fn card(provider: ChannelProvider, name: &str) -> ChannelCard {
        let p = provider.as_str();
        let mut action_map = action_map(p);
        if p == "whatsapp" {
            // The WhatsApp fixture has no `open` button (no URL button on WhatsApp); keep the map as rendered.
            action_map.remove("open");
        }
        ChannelCard {
            card_id: "abcdef0123456789abcdef0123456789".into(),
            provider,
            envelope: serde_json::json!({}),
            render: ChannelCardRenderOutput {
                output: output(p, name),
                text: String::new(),
                action_map,
                charts: vec![],
                forms: Default::default(),
                state: Default::default(),
                lang_source: String::new(),
            },
            prose: String::new(),
            follow_up: false,
        }
    }

    pub const CARD8: &str = "abcdef01";

    /// Every string under `key`, anywhere in `node`, in document order.
    pub fn collect(node: &Value, key: &str) -> Vec<String> {
        fn go(v: &Value, key: &str, out: &mut Vec<String>) {
            match v {
                Value::Object(m) => {
                    if let Some(s) = m.get(key).and_then(Value::as_str) {
                        out.push(s.to_string());
                    }
                    m.values().for_each(|x| go(x, key, out));
                }
                Value::Array(a) => a.iter().for_each(|x| go(x, key, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        go(node, key, &mut out);
        out
    }

    /// `ca:abcdef01:<t>` for each token.
    pub fn ids(tokens: &[&str]) -> Vec<String> {
        tokens.iter().map(|t| format!("ca:{CARD8}:{t}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ENVELOPE: &str = r#"{"version":1,"template":"plan","title":"ALT-218 needs an owner","data":{"items":["Assign Dana Kim"]}}"#;

    fn envelope() -> Value {
        answer_contract::validate(ENVELOPE).expect("test envelope must validate")
    }

    fn render() -> ChannelCardRenderOutput {
        ChannelCardRenderOutput {
            output: json!({ "blocks": [] }),
            text: "ALT-218 needs an owner".into(),
            action_map: Map::new(),
            charts: vec![],
            forms: Map::new(),
            state: Map::new(),
            lang_source: "root = Root([])".into(),
        }
    }

    fn input() -> ChannelCardRenderInput {
        ChannelCardRenderInput {
            envelope: envelope(),
            state: None,
            interaction: None,
            web_url: None,
        }
    }

    #[test]
    fn card_id_is_uuid_simple_and_prefix_fits_the_callback() {
        let id = new_card_id();
        assert_eq!(id.len(), 32);
        assert!(id
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)));
        assert_ne!(id, new_card_id());
        let prefix = answer_contract::card_id_prefix(&id);
        assert_eq!(prefix, &id[..answer_contract::CARD_ID_PREFIX_CHARS]);
        let cb = answer_contract::channel_callback_id(&id, "0");
        assert_eq!(cb, format!("ca:{prefix}:0"));
        assert_eq!(
            answer_contract::parse_channel_callback_id(&cb),
            Some((prefix, "0".to_string()))
        );
    }

    #[test]
    fn pref_defaults_to_rich_and_reads_the_stored_map() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        for p in ChannelProvider::ALL {
            assert_eq!(card_pref_for(&conn, "user-a", p), CardPref::Rich);
        }
        let mut prefs = ChannelCardPrefs::new();
        prefs.insert(ChannelProvider::Slack, CardPref::Text);
        save_card_prefs(&conn, "user-a", &prefs).unwrap();
        assert_eq!(
            card_pref_for(&conn, "user-a", ChannelProvider::Slack),
            CardPref::Text
        );
        assert_eq!(
            card_pref_for(&conn, "user-a", ChannelProvider::Teams),
            CardPref::Rich
        );
        // Another owner is untouched.
        assert_eq!(
            card_pref_for(&conn, "user-b", ChannelProvider::Slack),
            CardPref::Rich
        );
        // Unknown providers and bad values are ignored, not an error that hides the rest.
        conn.execute(
            "UPDATE runtime_settings SET value = ?1 WHERE user_id = 'user-a' AND key = ?2",
            params![
                json!({ "sms": "text", "discord": "fancy", "teams": "text" }).to_string(),
                CARD_PREFS_KEY
            ],
        )
        .unwrap();
        assert_eq!(
            card_pref_for(&conn, "user-a", ChannelProvider::Discord),
            CardPref::Rich
        );
        assert_eq!(
            card_pref_for(&conn, "user-a", ChannelProvider::Teams),
            CardPref::Text
        );
    }

    #[test]
    fn whatsapp_results_follow_up_instead_of_editing() {
        let both = CardSupport {
            post: true,
            edit: true,
        };
        assert_eq!(
            update_mode(ChannelProvider::Whatsapp, both),
            CardUpdateMode::FollowUp
        );
        assert_eq!(
            update_mode(ChannelProvider::Slack, both),
            CardUpdateMode::Edit
        );
        // An adapter that can't edit yet also follows up.
        let post_only = CardSupport {
            post: true,
            edit: false,
        };
        assert_eq!(
            update_mode(ChannelProvider::Telegram, post_only),
            CardUpdateMode::FollowUp
        );
    }

    #[tokio::test]
    async fn compile_falls_back_when_gizzi_is_missing() {
        let r = compile_card_with(
            None,
            COMPILE_TIMEOUT,
            ChannelProvider::Slack,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert_eq!(r, Err(CompileError::GizziMissing));
        let gone = std::env::temp_dir().join(format!("no-gizzi-{}", new_card_id()));
        let r = compile_card_with(
            Some(gone.as_path()),
            COMPILE_TIMEOUT,
            ChannelProvider::Slack,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert!(matches!(r, Err(CompileError::Spawn(_))), "{r:?}");
    }

    #[cfg(unix)]
    fn fake_gizzi(script: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("fake-gizzi-{}", new_card_id()));
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn compile_reads_stdout_and_passes_the_contract_env() {
        let out = serde_json::to_string(&render()).unwrap();
        // Echo the env the contract pins into the text so the test can see it.
        let bin = fake_gizzi(&format!(
            "grep -q '\"webUrl\":\"https://ai.allternit.com\"' || exit 6\n[ \"$1 $2 $3 $4\" = \"channel-card render --provider whatsapp\" ] || exit 3\n[ -z \"$OPENUI_RUNTIME_TELEMETRY_ENABLED\" ] || exit 4\n[ \"$DO_NOT_TRACK\" = 1 ] || exit 5\necho 'log line'\necho '{out}'"
        ));
        let r = compile_card_with(
            Some(bin.as_path()),
            COMPILE_TIMEOUT,
            ChannelProvider::Whatsapp,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert_eq!(r, Ok(render()));
        let _ = std::fs::remove_file(bin);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn compile_falls_back_on_error_timeout_and_bad_output() {
        let fail = fake_gizzi("cat >/dev/null\necho boom >&2\nexit 2");
        let r = compile_card_with(
            Some(fail.as_path()),
            COMPILE_TIMEOUT,
            ChannelProvider::Slack,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert!(
            matches!(r, Err(CompileError::Failed(ref e)) if e.contains("boom")),
            "{r:?}"
        );
        let slow = fake_gizzi("sleep 5");
        let r = compile_card_with(
            Some(slow.as_path()),
            Duration::from_millis(200),
            ChannelProvider::Slack,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert_eq!(r, Err(CompileError::Timeout));
        let junk = fake_gizzi("cat >/dev/null\necho not-json");
        let r = compile_card_with(
            Some(junk.as_path()),
            COMPILE_TIMEOUT,
            ChannelProvider::Slack,
            &input(),
            DEFAULT_WEB_URL,
        )
        .await;
        assert!(matches!(r, Err(CompileError::BadOutput(_))), "{r:?}");
        for p in [fail, slow, junk] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn envelope_is_found_and_cut_from_the_reply() {
        let reply = format!("Here it is.\n```openui\n{ENVELOPE}\n```\nAnything else?");
        let (env, rest) = envelope_in(&reply).expect("envelope");
        assert_eq!(env, envelope());
        assert_eq!(rest, "Here it is.\nAnything else?");
        // OpenUI Lang cards, invalid JSON and cut-off fences are not envelopes.
        assert!(envelope_in("```openui\nroot = Root([])\n```").is_none());
        assert!(envelope_in("```openui\n{\"version\":1}\n```").is_none());
        assert!(envelope_in(&format!("```openui\n{ENVELOPE}\n")).is_none());
        assert!(envelope_in("no card").is_none());
        // A Lang card before the envelope stays in the rest.
        let two = format!("```openui\nroot = Root([])\n```\n```openui\n{ENVELOPE}\n```\n");
        let (_, rest) = envelope_in(&two).expect("second fence");
        assert_eq!(rest, "```openui\nroot = Root([])\n```\n");
    }

    #[test]
    fn whatsapp_window_is_24_hours_from_the_last_inbound() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let now = chrono::Utc::now();
        assert!(!whatsapp_window_open(&conn, "b-1", now));
        let at = (now - chrono::Duration::hours(2)).to_rfc3339();
        conn.execute(
            "INSERT INTO channel_message_log (id, owner, binding_id, thread_id, direction, kind, remote_id, correlation_id, state, detail_json, created_at, updated_at)
             VALUES ('cml-1','user-a','b-1','th-1','inbound','message','wamid.1',NULL,'confirmed','{}',?1,?1)",
            params![at],
        )
        .unwrap();
        assert!(whatsapp_window_open(&conn, "b-1", now));
        assert!(!whatsapp_window_open(
            &conn,
            "b-1",
            now + chrono::Duration::hours(23)
        ));
    }

    #[test]
    fn card_rows_round_trip_by_message() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        let card = ChannelCard {
            card_id: new_card_id(),
            provider: ChannelProvider::Slack,
            envelope: envelope(),
            render: render(),
            prose: String::new(),
            follow_up: false,
        };
        insert_card(&conn, "b-1", "slack:C1:1700000000.000100", None, &card).unwrap();
        assert!(card_by_message(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            "1700000100.000001"
        )
        .is_none());
        set_message_id(&conn, &card.card_id, "1700000100.000001").unwrap();
        let row = card_by_message(
            &conn,
            "b-1",
            "slack:C1:1700000000.000100",
            "1700000100.000001",
        )
        .expect("row");
        assert_eq!(row.card_id, card.card_id);
        assert_eq!(row.provider, "slack");
        assert_eq!(row.envelope, envelope());
        let mut next = render();
        next.state
            .insert(answer_contract::STATE_KEY_STAGE.into(), json!("confirm"));
        next.lang_source = "root = Root([allow])".into();
        save_render(&conn, &card.card_id, &next).unwrap();
        let row = card_by_id(&conn, &card.card_id).expect("row");
        assert_eq!(row.state.get("$ca_stage"), Some(&json!("confirm")));
        assert_eq!(row.lang_source, "root = Root([allow])");
    }
}
