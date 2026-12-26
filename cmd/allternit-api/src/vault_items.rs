//! The Vault list and its access rules (docs `security/vault`).
//!
//! An item is a saved login (`saved:<name>`, the sealed `aci_credentials` store), a bot's key
//! (`bot:<agent_secrets.id>`) or a connected app (read-only here). A rule says whether one bot may
//! use one item without asking: `ask`, `day` or `always`. It covers only filling the login or
//! handing the key over. Texts, calls, emails and posts keep asking.
//!
//! Loosening a rule takes a person's session, and so does a yes to an ask. A rule stores the item's
//! site and the date its rules count from (`Item::rules_since`), and counts as Ask when either differs
//! from the item.
//!
//! Declared inside `allternit_vault`. No response, log or stored row here carries a value.

use axum::{
    extract::{Extension, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, patch, put},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::{err, internal, ApiError};
use crate::aci_credentials::{CredentialStoreError, CREDENTIALS};
use crate::{auth::AuthUser, db::DbHandle, enterprise_auth::CredentialContext, AppState};

const DAY_HOURS: i64 = 24;
/// How long a key's ask waits, and how long a "no" keeps new asks for that key away.
const ASK_TTL_HOURS: i64 = 24;
/// A yes covers the bot's next turn within this time (the kernel's approval token lives as long).
const YES_TTL_MINUTES: i64 = 15;
/// Marks a key's ask in `gateway_approvals.correlation_id`, before the item id.
const KEY_ASK: &str = "vault-key:";
/// The thread of an ask no conversation raised.
const VAULT_THREAD: &str = "vault";
const DETAIL_MAX_CHARS: usize = 200;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/vault/items", get(list_items))
        .route("/vault/items/:kind/:id", patch(update_item))
        .route("/vault/items/:kind/:id/rules/:bot_id", put(set_rule))
}

// ---------------------------------------------------------------- rules

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Rule {
    Ask,
    Day,
    Always,
}

impl Rule {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ask" => Some(Self::Ask),
            "day" => Some(Self::Day),
            "always" => Some(Self::Always),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Day => "day",
            Self::Always => "always",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Login,
    Key,
    App,
}

/// The rule in force now for one bot and one item.
#[derive(Debug, PartialEq, Eq)]
struct InForce {
    /// `None`: a key saved before rules, or outside the Vault, that nobody set a rule for.
    rule: Option<Rule>,
    source: &'static str,
    until: Option<String>,
}

struct Item {
    id: String,
    kind: Kind,
    name: String,
    username: Option<String>,
    site: Option<String>,
    hint: Option<String>,
    last_used_at: Option<String>,
    created_at: String,
    /// Rules set for an earlier version of the item don't count: when a key was saved, or when a
    /// login was saved or last moved to another website.
    rules_since: String,
    /// `(id, name)`.
    bots: Vec<(String, String)>,
}

impl Item {
    /// The website a login's rule is tied to. Keys have no site.
    fn rule_site(&self) -> Option<String> {
        self.site
            .as_deref()
            .filter(|_| self.kind == Kind::Login)
            .and_then(website)
    }

    fn can_loosen(&self) -> bool {
        match self.kind {
            Kind::Login => self.rule_site().is_some(),
            Kind::Key => true,
            Kind::App => false,
        }
    }
}

/// The host of a login's binding when it names a website. An app binding (`com.apple.Safari`,
/// `Terminal`) names no page the server could check, so its rule can't be loosened.
fn website(bind: &str) -> Option<String> {
    let host = crate::aci_credentials::normalize_credential_domain(Some(bind));
    let labels: Vec<&str> = host.split('.').collect();
    (labels.len() > 1 && labels.iter().all(|l| !l.is_empty()) && labels[0] != "com").then_some(host)
}

fn in_force(
    conn: &Connection,
    user_id: &str,
    item: &Item,
    bot_id: &str,
    now: DateTime<Utc>,
) -> rusqlite::Result<InForce> {
    if item.kind == Kind::App {
        return Ok(InForce {
            rule: None,
            source: "default",
            until: None,
        });
    }
    let row: Option<(String, Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT rule, site, item_created_at, expires_at FROM bot_access_rules WHERE user_id = ?1 AND item_id = ?2 AND bot_id = ?3",
            params![user_id, item.id, bot_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((rule, site, since, expires_at)) = row else {
        return Ok(match item.kind {
            Kind::Key => InForce {
                rule: None,
                source: "before_rules",
                until: None,
            },
            _ => InForce {
                rule: Some(Rule::Ask),
                source: "default",
                until: None,
            },
        });
    };
    if site != item.rule_site() || since != item.rules_since {
        return Ok(InForce {
            rule: Some(Rule::Ask),
            source: "default",
            until: None,
        });
    }
    Ok(match Rule::parse(&rule) {
        Some(Rule::Always) => InForce {
            rule: Some(Rule::Always),
            source: "set",
            until: None,
        },
        Some(Rule::Day)
            if expires_at
                .as_deref()
                .and_then(parse_ts)
                .is_some_and(|t| t > now) =>
        {
            InForce {
                rule: Some(Rule::Day),
                source: "set",
                until: expires_at,
            }
        }
        _ => InForce {
            rule: Some(Rule::Ask),
            source: "set",
            until: None,
        },
    })
}

fn write_rule(
    conn: &Connection,
    user_id: &str,
    item: &Item,
    bot_id: &str,
    rule: Rule,
    now: DateTime<Utc>,
) -> rusqlite::Result<()> {
    let kind = if item.kind == Kind::Key {
        "key"
    } else {
        "login"
    };
    let expires = (rule == Rule::Day).then(|| (now + Duration::hours(DAY_HOURS)).to_rfc3339());
    conn.execute(
        "INSERT INTO bot_access_rules (user_id, item_id, bot_id, item_kind, rule, site, item_created_at, expires_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(user_id, item_id, bot_id) DO UPDATE SET item_kind = excluded.item_kind, rule = excluded.rule,
             site = excluded.site, item_created_at = excluded.item_created_at, expires_at = excluded.expires_at, updated_at = excluded.updated_at",
        params![user_id, item.id, bot_id, kind, rule.as_str(), item.rule_site(), item.rules_since, expires, now.to_rfc3339()],
    )?;
    Ok(())
}

fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

// ---------------------------------------------------------------- items

const BOT_NAME: &str = "COALESCE(CASE WHEN json_valid(a.config) THEN NULLIF(json_extract(a.config, '$.botProfile.displayName'), '') END, a.name)";

fn bots_of(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT a.id, {BOT_NAME} FROM agents a WHERE a.user_id = ?1 AND a.archived_at IS NULL
           AND (a.is_bot = 1 OR (json_valid(a.config) AND json_extract(a.config, '$.isBot') = 1)) ORDER BY 2, 1"
    ))?;
    let bots = stmt.query_map(params![user_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    bots.collect()
}

fn login_items(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Item>> {
    let bots = bots_of(conn, user_id)?;
    CREDENTIALS
        .list_metadata(user_id)
        .into_iter()
        .map(|m| {
            let id = login_id(&m.name);
            let last_used_at = conn
                .query_row(
                    "SELECT last_used_at FROM vault_item_uses WHERE user_id = ?1 AND item_id = ?2",
                    params![user_id, id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(Item {
                id,
                kind: Kind::Login,
                name: m.name,
                username: m.username,
                site: m.bind,
                hint: m.hint,
                last_used_at,
                rules_since: m.bind_changed_at.unwrap_or_else(|| m.created_at.clone()),
                created_at: m.created_at,
                bots: bots.clone(),
            })
        })
        .collect()
}

fn key_items(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Item>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT 'bot:' || s.id, s.key, NULLIF(s.description, ''), COALESCE(s.created_at, ''), a.id, {BOT_NAME},
                (SELECT u.last_used_at FROM vault_item_uses u WHERE u.user_id = a.user_id AND u.item_id = 'bot:' || s.id)
         FROM agent_secrets s JOIN agents a ON a.id = s.agent_id
         WHERE a.user_id = ?1 AND a.archived_at IS NULL AND s.key NOT LIKE 'harness:%' ORDER BY s.key, 6"
    ))?;
    let items = stmt.query_map(params![user_id], |r| {
        Ok(Item {
            id: r.get(0)?,
            kind: Kind::Key,
            name: r.get(1)?,
            username: None,
            site: None,
            hint: r.get(2)?,
            created_at: r.get(3)?,
            rules_since: r.get(3)?,
            bots: vec![(r.get(4)?, r.get(5)?)],
            last_used_at: r.get(6)?,
        })
    })?;
    items.collect()
}

/// Connected apps, read-only. An MCP server names the bots it is added to. For the other
/// connectors this runtime keeps no per-bot record, so `bots` is empty.
fn app_items(conn: &Connection, user_id: &str) -> rusqlite::Result<Vec<Item>> {
    let app = |id: String,
               name: String,
               username: Option<String>,
               created_at: String,
               bots: Vec<(String, String)>| Item {
        id: format!("app:{id}"),
        kind: Kind::App,
        name,
        username,
        site: None,
        hint: None,
        last_used_at: None,
        rules_since: created_at.clone(),
        created_at,
        bots,
    };
    let mut stmt = conn.prepare(
        "SELECT id, connector_id, NULLIF(account, ''), COALESCE(created_at, '') FROM connector_connections
         WHERE user_id = ?1 AND status = 'connected' ORDER BY connector_id, account",
    )?;
    let mut out = stmt
        .query_map(params![user_id], |r| {
            Ok(app(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, Vec::new()))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = conn.prepare("SELECT id, name, COALESCE(created_at, '') FROM mcp_connectors WHERE user_id = ?1 ORDER BY name")?;
    let servers = stmt
        .query_map(params![user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, String, String)>>>()?;
    let mut bots = conn.prepare(&format!(
        "SELECT a.id, {BOT_NAME} FROM agents a WHERE a.user_id = ?1 AND a.archived_at IS NULL AND json_valid(a.mcp_connector_ids)
           AND EXISTS (SELECT 1 FROM json_each(a.mcp_connector_ids) c WHERE c.value = ?2) ORDER BY 2, 1"
    ))?;
    for (id, name, created_at) in servers {
        let used_by = bots
            .query_map(params![user_id, id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.push(app(id, name, None, created_at, used_by));
    }
    Ok(out)
}

fn login_id(name: &str) -> String {
    format!("saved:{name}")
}

fn find(conn: &Connection, user_id: &str, kind: &str, id: &str) -> Result<Item, ApiError> {
    let items = match kind {
        "login" => login_items(conn, user_id),
        "key" => key_items(conn, user_id),
        "app" => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "read_only",
                "Change what an app can do in Connections.",
            ))
        }
        _ => Ok(Vec::new()),
    };
    items
        .map_err(internal)?
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| {
            err(
                StatusCode::NOT_FOUND,
                "not_found",
                "This item is not in your Vault.",
            )
        })
}

fn has_linux_computer(conn: &Connection, bot_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM computers WHERE bot_id = ?1 AND kind = 'cloud_desktop' AND status != 'deleted'
           AND lower(COALESCE(os, '')) NOT LIKE 'win%' AND lower(COALESCE(os, '')) NOT LIKE 'mac%')",
        params![bot_id],
        |r| r.get(0),
    )
}

fn item_json(
    conn: &Connection,
    user_id: &str,
    item: &Item,
    now: DateTime<Utc>,
) -> rusqlite::Result<Value> {
    let bots = item
        .bots
        .iter()
        .map(|(bot_id, name)| {
            let at = in_force(conn, user_id, item, bot_id, now)?;
            // Keys are checked at every hand-over. A login's day/always needs a page the server can
            // read, and only a bot's own Linux computer has one: every other fill still asks.
            let enforced = match item.kind {
                Kind::Key => true,
                Kind::Login => at.rule == Some(Rule::Ask) || has_linux_computer(conn, bot_id)?,
                Kind::App => false,
            };
            Ok(json!({ "bot_id": bot_id, "name": name, "rule": at.rule, "rule_source": at.source, "until": at.until, "enforced": enforced }))
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "id": item.id,
        "kind": item.kind,
        "name": item.name,
        "username": item.username,
        "site": item.site,
        "hint": item.hint,
        "last_used_at": item.last_used_at,
        "created_at": item.created_at,
        "can_loosen": item.can_loosen(),
        "bots": bots,
    }))
}

// ---------------------------------------------------------------- routes

async fn list_items(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
) -> Result<Json<Value>, ApiError> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let conn = db.connect().map_err(internal)?;
        let mut items = login_items(&conn, &user.user_id).map_err(internal)?;
        items.extend(key_items(&conn, &user.user_id).map_err(internal)?);
        items.extend(app_items(&conn, &user.user_id).map_err(internal)?);
        let now = Utc::now();
        let items = items
            .iter()
            .map(|i| item_json(&conn, &user.user_id, i, now))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        Ok::<_, ApiError>(Json(json!({ "items": items })))
    })
    .await
    .map_err(internal)?
}

/// 403 unless the signed-in person made this request themselves.
async fn require_person(
    state: &AppState,
    headers: &HeaderMap,
    api_credential: bool,
    user_id: &str,
) -> Result<(), ApiError> {
    if acted_by_person(state, headers, api_credential, user_id).await {
        return Ok(());
    }
    Err(err(
        StatusCode::FORBIDDEN,
        "person_required",
        "Change this from a signed-in Allternit app.",
    ))
}

pub(crate) async fn acted_by_person(
    state: &AppState,
    headers: &HeaderMap,
    api_credential: bool,
    user_id: &str,
) -> bool {
    crate::authority::routes::machine_marker(headers, api_credential, user_id).is_none()
        && crate::subscription_routes::person_acted(state, headers, user_id)
            .await
            .is_ok()
}

#[derive(Deserialize)]
struct RuleBody {
    rule: String,
}

async fn set_rule(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path((kind, id, bot_id)): Path<(String, String, String)>,
    Json(body): Json<RuleBody>,
) -> Result<Json<Value>, ApiError> {
    let rule = Rule::parse(&body.rule).ok_or_else(|| {
        err(
            StatusCode::BAD_REQUEST,
            "invalid_rule",
            "rule must be ask, day or always.",
        )
    })?;
    let (item, current) = {
        let conn = state.db.connect().map_err(internal)?;
        let item = find(&conn, &user.user_id, &kind, &id)?;
        if !item.bots.iter().any(|(bot, _)| *bot == bot_id) {
            return Err(err(
                StatusCode::NOT_FOUND,
                "not_found",
                "This bot can't use this item.",
            ));
        }
        let current = in_force(&conn, &user.user_id, &item, &bot_id, Utc::now())
            .map_err(internal)?
            .rule;
        (item, current)
    };
    let loosens = !matches!(
        (rule, current),
        (Rule::Ask, _) | (Rule::Day | Rule::Always, Some(Rule::Always))
    );
    if loosens {
        require_person(&state, &headers, credential.is_some(), &user.user_id).await?;
    }
    if rule != Rule::Ask && !item.can_loosen() {
        return Err(err(
            StatusCode::CONFLICT,
            "site_required",
            "Add the login's website first.",
        ));
    }
    let conn = state.db.connect().map_err(internal)?;
    let now = Utc::now();
    write_rule(&conn, &user.user_id, &item, &bot_id, rule, now).map_err(internal)?;
    if rule != Rule::Ask {
        close_asks(&state.db, &conn, &user.user_id, &item.id).map_err(internal)?;
    }
    record(
        &state.db,
        &bot_id,
        VAULT_THREAD,
        None,
        "vault.rule_set",
        ("user", user.user_id.as_str()),
        json!({ "item": item.id, "name": item.name, "rule": rule }),
    );
    Ok(Json(
        json!({ "item": item_json(&conn, &user.user_id, &item, now).map_err(internal)? }),
    ))
}

/// A missing or null field stays as it is; an empty string clears it.
#[derive(Deserialize)]
struct ItemBody {
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    hint: Option<String>,
    #[serde(default)]
    site: Option<String>,
}

async fn update_item(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path((kind, id)): Path<(String, String)>,
    Json(body): Json<ItemBody>,
) -> Result<Json<Value>, ApiError> {
    let invalid = |message: &str| err(StatusCode::BAD_REQUEST, "invalid_value", message);
    for text in [&body.username, &body.hint].into_iter().flatten() {
        if text.chars().count() > DETAIL_MAX_CHARS || text.chars().any(char::is_control) {
            return Err(invalid("Use one line of up to 200 characters."));
        }
    }
    let item = find(
        &state.db.connect().map_err(internal)?,
        &user.user_id,
        &kind,
        &id,
    )?;
    require_person(&state, &headers, credential.is_some(), &user.user_id).await?;
    if item.kind == Kind::Key {
        if [&body.username, &body.site]
            .into_iter()
            .flatten()
            .any(|v| !v.trim().is_empty())
        {
            return Err(invalid("A key has a hint, but no username or site."));
        }
        if let Some(hint) = &body.hint {
            let row_id = item.id.trim_start_matches("bot:");
            let conn = state.db.connect().map_err(internal)?;
            conn.execute("UPDATE agent_secrets SET description = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2", params![hint.trim(), row_id])
                .map_err(internal)?;
        }
    } else {
        // `https://github.com/login` is saved as `github.com`; an app name is kept as typed.
        let site = body.site.as_deref().map(|s| {
            if s.contains('/') {
                crate::aci_credentials::normalize_credential_domain(Some(s))
            } else {
                s.trim().to_string()
            }
        });
        CREDENTIALS
            .set_details(
                &user.user_id,
                &item.name,
                body.username.as_deref(),
                body.hint.as_deref(),
                site.as_deref(),
            )
            .map_err(|e| match e {
                CredentialStoreError::NotFound => err(
                    StatusCode::NOT_FOUND,
                    "not_found",
                    "This item is not in your Vault.",
                ),
                CredentialStoreError::InvalidValue(why) => invalid(&why),
                other => internal(format!("{other:?}")),
            })?;
    }
    let conn = state.db.connect().map_err(internal)?;
    let item = find(&conn, &user.user_id, &kind, &id)?;
    Ok(Json(
        json!({ "item": item_json(&conn, &user.user_id, &item, Utc::now()).map_err(internal)? }),
    ))
}

// ---------------------------------------------------------------- saved logins

/// Whether the owner's rule lets this bot fill the login without asking.
///
/// `bot_id` is the bot at work on its own computer (`computer_toolset::vault_rule_bot`), and
/// `host` is the https page its own Chrome reported (`computer_login_page`). A caller's own word for
/// either is never enough: without both, the fill asks. The host has to be the login's site exactly
/// (`www.` aside): a subdomain can belong to someone else.
pub(crate) fn login_fill_allowed(
    db: &DbHandle,
    user_id: &str,
    bot_id: Option<&str>,
    name: &str,
    host: Option<&str>,
) -> bool {
    let (Some(bot_id), Some(host)) = (bot_id, host) else {
        return false;
    };
    let allowed = || -> rusqlite::Result<bool> {
        let conn = db.connect()?;
        let Some(item) = login_items(&conn, user_id)?
            .into_iter()
            .find(|i| i.name == name)
        else {
            return Ok(false);
        };
        if !item.bots.iter().any(|(bot, _)| bot == bot_id) {
            return Ok(false);
        }
        let on_site = item.rule_site().is_some_and(|site| {
            site == crate::aci_credentials::normalize_credential_domain(Some(host))
        });
        let rule = in_force(&conn, user_id, &item, bot_id, Utc::now())?.rule;
        Ok(on_site && matches!(rule, Some(Rule::Day | Rule::Always)))
    };
    allowed().unwrap_or_else(|error| {
        tracing::warn!(%error, "could not read the login's rule; the fill asks");
        false
    })
}

pub(crate) fn mark_login_used(db: &DbHandle, user_id: &str, name: &str) {
    mark_used(db, user_id, &login_id(name));
}

fn mark_used(db: &DbHandle, user_id: &str, item_id: &str) {
    let write = || -> rusqlite::Result<usize> {
        db.connect()?.execute(
            "INSERT INTO vault_item_uses (user_id, item_id, last_used_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(user_id, item_id) DO UPDATE SET last_used_at = excluded.last_used_at",
            params![user_id, item_id, Utc::now().to_rfc3339()],
        )
    };
    if let Err(error) = write() {
        tracing::warn!(%error, "could not record when a Vault item was used");
    }
}

// ---------------------------------------------------------------- bot keys

/// What a bot gets for one of its stored keys right now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum KeyAccess {
    /// Saved before rules and never given one: stored, and not handed over.
    NoRule,
    Allowed(Rule),
    /// The owner said yes to this use. The approval is not spent yet.
    Approved(String),
    /// Not handed over: why, and the approval behind it when there is one.
    Held(HeldKey, Option<String>),
}

/// Why a stored key stays with the server. The names go to the bot and to clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HeldKey {
    /// Nobody has asked the owner yet.
    Ask,
    /// The owner has an open approval.
    Waiting,
    /// The owner said no in the last day.
    Refused,
    /// The owner said yes to another chat with this bot, which has not used it yet.
    OtherChat,
    /// Saved before rules: the owner has to choose one in Vault.
    NoRule,
    /// The rule could not be read.
    Unavailable,
}

/// What one turn gets: the values the rules allow, and the names of the rest.
#[derive(Default)]
pub(crate) struct TurnKeys {
    pub values: Map<String, Value>,
    pub held: BTreeMap<String, HeldKey>,
}

/// Give a new key its Ask rule. Run it in the transaction that inserts the key.
pub(crate) fn ask_for_new_key(
    tx: &Connection,
    user_id: &str,
    bot_id: &str,
    row_id: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO bot_access_rules (user_id, item_id, bot_id, item_kind, rule, site, item_created_at, expires_at, updated_at)
         SELECT ?1, 'bot:' || id, ?2, 'key', 'ask', NULL, COALESCE(created_at, ''), NULL, ?4 FROM agent_secrets WHERE id = ?3",
        params![user_id, bot_id, row_id, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Forget a deleted key's rules and last use. Run it in the transaction that deletes the key.
pub(crate) fn forget_key(tx: &Connection, row_id: &str) -> rusqlite::Result<()> {
    let item_id = format!("bot:{row_id}");
    tx.execute(
        "DELETE FROM bot_access_rules WHERE item_id = ?1",
        params![item_id],
    )?;
    tx.execute(
        "DELETE FROM vault_item_uses WHERE item_id = ?1",
        params![item_id],
    )?;
    Ok(())
}

/// Close asks nobody needs to answer any more: the key is gone, or its rule now allows it.
pub(crate) fn close_asks(
    db: &DbHandle,
    conn: &Connection,
    user_id: &str,
    item_id: &str,
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare("SELECT id FROM gateway_approvals WHERE owner = ?1 AND correlation_id = ?2 AND state = 'pending'")?;
    let ids = stmt
        .query_map(params![user_id, correlation(item_id)], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for id in &ids {
        conn.execute(
            "UPDATE gateway_approvals SET state = 'expired', resolved_at = ?1 WHERE id = ?2 AND state = 'pending'",
            params![Utc::now().to_rfc3339(), id],
        )?;
    }
    crate::phone_messages::closed_by_expiry(db, &ids);
    Ok(())
}

fn correlation(item_id: &str) -> String {
    format!("{KEY_ASK}{item_id}")
}

/// Whether this approval asks the owner to let a bot use a key.
pub(crate) fn is_key_ask(db: &DbHandle, approval_id: &str) -> rusqlite::Result<bool> {
    let correlation: Option<Option<String>> = db
        .connect()?
        .query_row(
            "SELECT correlation_id FROM gateway_approvals WHERE id = ?1 AND authority = 'allternit'",
            params![approval_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(correlation
        .flatten()
        .is_some_and(|c| c.starts_with(KEY_ASK)))
}

fn key_item(conn: &Connection, user_id: &str, bot_id: &str, key: &str) -> Result<Item, String> {
    key_items(conn, user_id)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|i| i.name == key && i.bots.iter().any(|(bot, _)| bot == bot_id))
        .ok_or_else(|| "this key is not stored".to_string())
}

/// Whether the bot may have one key now. Reads only: it opens no ask and spends no yes. The caller
/// has checked that `user_id` owns the bot.
pub(crate) fn key_access(
    db: &DbHandle,
    user_id: &str,
    bot_id: &str,
    key: &str,
    session_id: Option<&str>,
) -> Result<KeyAccess, String> {
    let conn = db.connect().map_err(|e| e.to_string())?;
    let item = key_item(&conn, user_id, bot_id, key)?;
    let now = Utc::now();
    match in_force(&conn, user_id, &item, bot_id, now)
        .map_err(|e| e.to_string())?
        .rule
    {
        None => return Ok(KeyAccess::NoRule),
        Some(rule @ (Rule::Day | Rule::Always)) => return Ok(KeyAccess::Allowed(rule)),
        Some(Rule::Ask) => {}
    }
    let last: Option<(String, String, bool, Option<String>, Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT id, state, consumed, resolved_at, expires_at, thread_id, json_extract(detail_json, '$.callingSession') FROM gateway_approvals
             WHERE owner = ?1 AND bot_id = ?2 AND correlation_id = ?3 AND authority = 'allternit' ORDER BY created_at DESC LIMIT 1",
            params![user_id, bot_id, correlation(&item.id)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some((id, state, consumed, resolved_at, expires_at, thread, asked_by)) = last {
        let answered = resolved_at.as_deref().and_then(parse_ts);
        let within = |t: Duration| answered.is_some_and(|at| now - at < t);
        match state.as_str() {
            "approved" if !consumed && within(Duration::minutes(YES_TTL_MINUTES)) => {
                // The yes belongs to the chat that asked, so a routine or another chat can't use it up.
                let same_chat = asked_by.is_none()
                    || asked_by.as_deref() == session_id
                    || (thread != VAULT_THREAD && thread == thread_of(&conn, bot_id, session_id).0);
                return Ok(if same_chat {
                    KeyAccess::Approved(id)
                } else {
                    KeyAccess::Held(HeldKey::OtherChat, Some(id))
                });
            }
            "pending"
                if expires_at
                    .as_deref()
                    .and_then(parse_ts)
                    .map_or(true, |t| t > now) =>
            {
                return Ok(KeyAccess::Held(HeldKey::Waiting, Some(id)))
            }
            "denied" if within(Duration::hours(ASK_TTL_HOURS)) => {
                return Ok(KeyAccess::Held(HeldKey::Refused, Some(id)))
            }
            _ => {}
        }
    }
    Ok(KeyAccess::Held(HeldKey::Ask, None))
}

/// The bot needs this key now: ask the owner, unless they were asked already or said no in the last
/// day. The answer is the state after that.
pub(crate) fn ask_for_key(
    db: &DbHandle,
    user_id: &str,
    bot_id: &str,
    key: &str,
    session_id: Option<&str>,
) -> Result<KeyAccess, String> {
    // Two commands at once must not open two asks for one key.
    static ASKING: Mutex<()> = Mutex::new(());
    let _one = ASKING.lock().unwrap_or_else(|p| p.into_inner());
    let access = key_access(db, user_id, bot_id, key, session_id)?;
    if access != KeyAccess::Held(HeldKey::Ask, None) {
        return Ok(access);
    }
    open_ask(db, user_id, bot_id, key, session_id)
        .map(|id| KeyAccess::Held(HeldKey::Waiting, Some(id)))
}

fn open_ask(
    db: &DbHandle,
    user_id: &str,
    bot_id: &str,
    key: &str,
    session_id: Option<&str>,
) -> Result<String, String> {
    let conn = &db.connect().map_err(|e| e.to_string())?;
    let item = &key_item(conn, user_id, bot_id, key)?;
    let now = Utc::now();
    let (thread_id, generation) = thread_of(conn, bot_id, session_id);
    let bot_name = item
        .bots
        .first()
        .map_or("Your bot", |(_, name)| name.as_str());
    let expires = crate::phone_messages::ts(now + Duration::hours(ASK_TTL_HOURS));
    let detail = json!({
        "summary": format!("Let {bot_name} use the key {} for its next message", item.name),
        "key": item.name,
        "callingSession": session_id,
        "expiresAt": expires,
    });
    let cx = crate::gateway_runner::Cx {
        owner: user_id.into(),
        thread_id,
        bot_id: bot_id.into(),
        generation,
        session_id: session_id.unwrap_or_default().into(),
        exec: json!({ "vendor": "vault" }),
    };
    let id = crate::gateway_runner::create_approval(
        db,
        &cx,
        "allternit",
        &format!("use the key {}", item.name),
        None,
        detail,
        Some(&correlation(&item.id)),
    )
    .map_err(|e| e.message)?;
    conn.execute(
        "UPDATE gateway_approvals SET expires_at = ?1 WHERE id = ?2",
        params![expires, id],
    )
    .map_err(|e| e.to_string())?;
    crate::phone_messages::start_expiry_waiter(db);
    Ok(id)
}

/// The bot's thread behind a session, so the ask shows where the work is.
fn thread_of(conn: &Connection, bot_id: &str, session_id: Option<&str>) -> (String, i64) {
    session_id
        .and_then(|session| {
            conn.query_row(
                "SELECT s.thread_id, s.generation FROM bot_thread_sessions s JOIN bot_threads t ON t.id = s.thread_id
                 WHERE s.session_id = ?1 AND t.bot_id = ?2 ORDER BY s.generation DESC LIMIT 1",
                params![session, bot_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
        })
        .unwrap_or_else(|| (VAULT_THREAD.to_string(), 1))
}

/// Spend a yes. Only the call that claims the row gets the key.
fn spend(db: &DbHandle, approval_id: &str) -> bool {
    let claimed = db
        .connect()
        .and_then(|c| c.execute("UPDATE gateway_approvals SET consumed = 1 WHERE id = ?1 AND state = 'approved' AND consumed = 0", params![approval_id]))
        .is_ok_and(|n| n == 1);
    claimed
        && crate::authority::adapters::gateway::consume(db, approval_id)
            .map_err(|why| tracing::warn!(approval = approval_id, %why, "a key's approval could not be spent; the key stays held"))
            .is_ok()
}

/// The keys the rules let this turn hand to the bot's tool processes, and the names of the others.
/// Rules are read on every turn, so a tightened or expired one stops the next hand-over. `stored` is
/// the bot's keys as `KEY` to value. It spends a waiting yes, so call it only when a turn is about to
/// run. It never asks the owner: that happens when the bot needs a held key ([`ask_for_key`]).
pub(crate) fn keys_for_turn(
    db: &DbHandle,
    user_id: &str,
    bot_id: &str,
    session_id: &str,
    stored: Map<String, Value>,
) -> TurnKeys {
    let mut turn = TurnKeys::default();
    for (key, value) in stored {
        let by = match key_access(db, user_id, bot_id, &key, Some(session_id)) {
            Ok(KeyAccess::Allowed(rule)) => Ok(rule.as_str()),
            Ok(KeyAccess::Approved(id)) if spend(db, &id) => Ok("approval"),
            Ok(KeyAccess::Approved(_)) => Err(HeldKey::Unavailable),
            Ok(KeyAccess::Held(why, _)) => Err(why),
            Ok(KeyAccess::NoRule) => Err(HeldKey::NoRule),
            Err(error) => {
                tracing::warn!(%bot_id, %error, "could not check a key's rule; the turn runs without that key");
                Err(HeldKey::Unavailable)
            }
        };
        match by {
            Ok(by) => {
                note_handover(db, user_id, bot_id, session_id, &key, by);
                turn.values.insert(key, value);
            }
            Err(why) => {
                turn.held.insert(key, why);
            }
        }
    }
    turn
}

fn note_handover(
    db: &DbHandle,
    user_id: &str,
    bot_id: &str,
    session_id: &str,
    key: &str,
    by: &str,
) {
    let Ok(conn) = db.connect() else { return };
    if let Ok(item) = key_item(&conn, user_id, bot_id, key) {
        mark_used(db, user_id, &item.id);
    }
    let (thread_id, _) = thread_of(&conn, bot_id, Some(session_id));
    record(
        db,
        bot_id,
        &thread_id,
        Some(session_id),
        "vault.key_used",
        ("system", "vault"),
        json!({ "key": key, "by": by }),
    );
}

/// One line in the bot's activity record. Names only, never a value.
fn record(
    db: &DbHandle,
    bot_id: &str,
    thread_id: &str,
    session_id: Option<&str>,
    event: &str,
    actor: (&str, &str),
    payload: Value,
) {
    crate::gateway_runner::led(
        db, bot_id, thread_id, session_id, event, actor, payload, None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    const VALUE: &str = "made-up-vault-value-9876";

    /// Owner `u1` with the bots `b1` and `b2`.
    async fn state(temp: &std::path::Path) -> Arc<AppState> {
        let state = crate::test_helpers::app_state(temp).await;
        let conn = state.db.connect().unwrap();
        for (id, name) in [("b1", "Ada"), ("b2", "Bo")] {
            conn.execute("INSERT INTO agents (id, user_id, name, model, provider, is_bot) VALUES (?1, 'u1', ?2, 'm', 'p', 1)", params![id, name]).unwrap();
        }
        state
    }

    async fn call(
        state: &Arc<AppState>,
        method: &str,
        uri: &str,
        body: Value,
        person: bool,
    ) -> (StatusCode, String) {
        let user = AuthUser {
            user_id: "u1".into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: None,
            organization_id: None,
            organization_role: None,
            organization_slug: None,
        };
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .extension(user);
        if person {
            request = request.header(
                "x-allternit-human-proof",
                crate::subscription_routes::test_desktop_proof(),
            );
        }
        let response = router()
            .merge(crate::photon_routes::photon_router())
            .with_state(state.clone())
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn item(state: &Arc<AppState>, name: &str) -> Value {
        let (status, text) = call(state, "GET", "/vault/items", json!({}), false).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert!(!text.contains(VALUE), "the list carries a value");
        let list: Value = serde_json::from_str(&text).unwrap();
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn turn(state: &Arc<AppState>) -> Map<String, Value> {
        crate::photon_routes::bot_tool_secrets(&state.db, "u1", "b1", "ses_1").values
    }

    fn asks(state: &Arc<AppState>, status: &str) -> Vec<String> {
        let conn = state.db.connect().unwrap();
        let mut stmt = conn
            .prepare("SELECT id FROM gateway_approvals WHERE owner = 'u1' AND state = ?1")
            .unwrap();
        let ids = stmt.query_map(params![status], |r| r.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    }

    async fn answer(state: &Arc<AppState>, id: &str, decision: &str) {
        let tx = crate::gateway_runner::transport(state);
        crate::gateway_runner::respond_approval(
            &state.db,
            tx.as_ref(),
            "u1",
            id,
            decision,
            ("user", "u1"),
            &crate::authority::adapters::Gate::Person,
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_login_rule_needs_a_person_the_bot_and_the_page() {
        let _guard = crate::test_helpers::computer_use_dir_test_lock();
        let temp = tempfile::tempdir().unwrap().keep();
        std::env::set_var("ALLTERNIT_COMPUTER_USE_DIR", &temp);
        let state = state(&temp).await;
        for (name, site) in [("v3-github", Some("github.com")), ("v3-nosite", None)] {
            let _ = CREDENTIALS.delete("u1", name);
            CREDENTIALS
                .create(
                    "u1",
                    name,
                    crate::aci_credentials::CredentialType::Env,
                    VALUE,
                    site,
                )
                .unwrap();
        }
        let rule = "/vault/items/login/saved:v3-github/rules/b1";
        let fills = |bot: Option<&str>, host: Option<&str>| {
            login_fill_allowed(&state.db, "u1", bot, "v3-github", host)
        };

        assert_eq!(item(&state, "v3-github").await["bots"][0]["rule"], "ask");
        assert!(!fills(Some("b1"), Some("github.com")));
        let (status, text) = call(&state, "PUT", rule, json!({ "rule": "always" }), false).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(text.contains("person_required"), "{text}");
        assert!(!fills(Some("b1"), Some("github.com")));
        let (status, text) = call(
            &state,
            "PUT",
            "/vault/items/login/saved:v3-nosite/rules/b1",
            json!({ "rule": "day" }),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(text.contains("site_required"), "{text}");

        let (status, text) = call(&state, "PUT", rule, json!({ "rule": "always" }), true).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        assert!(fills(Some("b1"), Some("github.com")));
        assert!(fills(Some("b1"), Some("www.github.com")));
        for (bot, host) in [
            (Some("b1"), Some("gist.github.com")),
            (Some("b1"), Some("github.com.example.net")),
            (Some("b1"), Some("notgithub.com")),
            (Some("b1"), None),
            (Some("b2"), Some("github.com")),
            (Some("someone-elses-bot"), Some("github.com")),
            (None, Some("github.com")),
        ] {
            assert!(!fills(bot, host), "{bot:?} on {host:?} must ask");
        }

        // A day rule ends by itself.
        call(&state, "PUT", rule, json!({ "rule": "ask" }), false).await;
        let (status, _) = call(&state, "PUT", rule, json!({ "rule": "day" }), true).await;
        assert_eq!(status, StatusCode::OK);
        assert!(fills(Some("b1"), Some("github.com")));
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "UPDATE bot_access_rules SET expires_at = '2020-01-01T00:00:00Z'",
                [],
            )
            .unwrap();
        assert!(!fills(Some("b1"), Some("github.com")));
        assert_eq!(item(&state, "v3-github").await["bots"][0]["rule"], "ask");

        // Moving the login to another site drops the rule on both sites.
        call(&state, "PUT", rule, json!({ "rule": "always" }), true).await;
        let details = json!({ "site": "https://gitlab.com/login", "username": "ada" });
        let (status, _) = call(
            &state,
            "PATCH",
            "/vault/items/login/saved:v3-github",
            details.clone(),
            false,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(fills(Some("b1"), Some("github.com")));
        let (status, text) = call(
            &state,
            "PATCH",
            "/vault/items/login/saved:v3-github",
            details,
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let moved = item(&state, "v3-github").await;
        assert_eq!(
            (
                &moved["site"],
                &moved["username"],
                &moved["bots"][0]["rule"]
            ),
            (&json!("gitlab.com"), &json!("ada"), &json!("ask"))
        );
        assert!(!fills(Some("b1"), Some("github.com")) && !fills(Some("b1"), Some("gitlab.com")));

        // Moving it back does not bring the old rule back, on either route that changes the site.
        CREDENTIALS
            .set_details("u1", "v3-github", None, None, Some("github.com"))
            .unwrap();
        assert!(!fills(Some("b1"), Some("github.com")));
        call(&state, "PUT", rule, json!({ "rule": "always" }), true).await;
        assert!(fills(Some("b1"), Some("github.com")));
        for site in ["gitlab.com", "github.com"] {
            CREDENTIALS
                .update(
                    "u1",
                    "v3-github",
                    crate::aci_credentials::CredentialType::Env,
                    VALUE,
                    Some(site),
                )
                .unwrap();
        }
        assert!(!fills(Some("b1"), Some("github.com")));
        CREDENTIALS
            .set_details("u1", "v3-github", None, None, Some("gitlab.com"))
            .unwrap();

        // A login saved again under the same name does not inherit the old one's rule.
        call(&state, "PUT", rule, json!({ "rule": "always" }), true).await;
        assert!(fills(Some("b1"), Some("gitlab.com")));
        CREDENTIALS.delete("u1", "v3-github").unwrap();
        CREDENTIALS
            .create(
                "u1",
                "v3-github",
                crate::aci_credentials::CredentialType::Env,
                VALUE,
                Some("gitlab.com"),
            )
            .unwrap();
        assert!(!fills(Some("b1"), Some("gitlab.com")));
        for name in ["v3-github", "v3-nosite"] {
            CREDENTIALS.delete("u1", name).unwrap();
        }
    }

    #[tokio::test]
    async fn a_new_key_asks_and_one_yes_covers_one_turn() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path()).await;
        let key = "/agents/b1/secrets/DEMO_KEY";
        let (status, text) = call(&state, "PUT", key, json!({ "value": VALUE }), false).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
        let stored: String = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT encrypted_value FROM agent_secrets", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            stored.starts_with("enc:v1:"),
            "a key is never stored unencrypted"
        );
        let listed = item(&state, "DEMO_KEY").await;
        assert_eq!(
            (
                &listed["bots"][0]["rule"],
                &listed["bots"][0]["rule_source"],
                &listed["can_loosen"]
            ),
            (&json!("ask"), &json!("set"), &json!(true))
        );

        // Turns and status checks never ask the owner. Needing the key does, once.
        let resolve = |ask: bool| {
            let state = state.clone();
            async move {
                let body = json!({ "refs": [{ "name": "Demo", "key": "DEMO_KEY", "required": true }], "ask": ask, "session_id": "ses_1" });
                let (_, text) =
                    call(&state, "POST", "/agents/b1/secrets/resolve", body, false).await;
                assert!(!text.contains(VALUE));
                serde_json::from_str::<Value>(&text).unwrap()["held"].take()
            }
        };
        assert!(turn(&state).is_empty());
        assert_eq!(
            resolve(false).await,
            json!([{ "key": "DEMO_KEY", "approval_id": null, "state": "ask" }])
        );
        assert!(asks(&state, "pending").is_empty());
        let asked = resolve(true).await;
        assert_eq!(resolve(true).await, asked);
        let open = asks(&state, "pending");
        assert_eq!(
            asked,
            json!([{ "key": "DEMO_KEY", "approval_id": open[0], "state": "waiting" }])
        );
        assert_eq!(open.len(), 1);

        // The account's token alone can't say yes. The ask stays open for the person.
        let tx = crate::gateway_runner::transport(&state);
        let refused = crate::gateway_runner::respond_approval(
            &state.db,
            tx.as_ref(),
            "u1",
            &open[0],
            "approve",
            ("user", "u1"),
            &crate::authority::adapters::Gate::Unproven("no person proof"),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (refused.status, refused.code.as_str()),
            (403, "PERSON_REQUIRED")
        );
        assert_eq!(asks(&state, "pending"), open);

        answer(&state, &open[0], "approve").await;
        let other_chat = crate::photon_routes::bot_tool_secrets(&state.db, "u1", "b1", "ses_2");
        assert!(
            other_chat.values.is_empty(),
            "a yes belongs to the chat that asked"
        );
        assert_eq!(turn(&state)["DEMO_KEY"], VALUE);
        assert!(turn(&state).is_empty(), "a yes is used once");
        // A no holds the key, and needing it again does not ask again.
        resolve(true).await;
        answer(&state, &asks(&state, "pending")[0], "deny").await;
        assert!(turn(&state).is_empty());
        assert_eq!(resolve(true).await[0]["state"], "refused");
        assert!(asks(&state, "pending").is_empty());

        let (status, _) = call(&state, "DELETE", key, json!({}), false).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(item(&state, "DEMO_KEY").await, Value::Null);
        let rules: i64 = state
            .db
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM bot_access_rules", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rules, 0);
        let (status, _) = call(&state, "DELETE", key, json!({}), false).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_key_rule_decides_every_turn() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path()).await;
        // Saved before rules: listed, and not handed over until the owner picks a rule.
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO agent_secrets (id, agent_id, user_id, name, key, encrypted_value) VALUES ('s1', 'b1', 'u1', 'Old', 'OLD_KEY', ?1)",
                params![crate::token_crypto::seal(VALUE)],
            )
            .unwrap();
        let listed = item(&state, "OLD_KEY").await;
        assert_eq!(
            (
                &listed["bots"][0]["rule"],
                &listed["bots"][0]["rule_source"]
            ),
            (&Value::Null, &json!("before_rules"))
        );
        assert!(turn(&state).is_empty());
        let refs = json!({ "refs": [{ "name": "Old", "key": "OLD_KEY" }], "ask": true });
        let (_, text) = call(&state, "POST", "/agents/b1/secrets/resolve", refs, false).await;
        assert!(text.contains(r#""needs_rule":["OLD_KEY"]"#), "{text}");
        assert!(asks(&state, "pending").is_empty());

        let rule = "/vault/items/key/bot:s1/rules/b1";
        let (status, _) = call(&state, "PUT", rule, json!({ "rule": "day" }), false).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(turn(&state).is_empty());
        let (status, _) = call(
            &state,
            "PUT",
            "/vault/items/key/bot:s1/rules/b2",
            json!({ "rule": "day" }),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "a key belongs to one bot");

        for allow in ["always", "day"] {
            let (status, text) = call(&state, "PUT", rule, json!({ "rule": allow }), true).await;
            assert_eq!(status, StatusCode::OK, "{text}");
            assert_eq!(turn(&state)["OLD_KEY"], VALUE, "{allow}");
        }
        state
            .db
            .connect()
            .unwrap()
            .execute(
                "UPDATE bot_access_rules SET expires_at = '2020-01-01T00:00:00Z'",
                [],
            )
            .unwrap();
        assert!(
            turn(&state).is_empty(),
            "an expired day stops the next turn"
        );
        call(&state, "PUT", rule, json!({ "rule": "always" }), true).await;
        assert_eq!(turn(&state)["OLD_KEY"], VALUE);
        call(&state, "PUT", rule, json!({ "rule": "ask" }), false).await;
        assert!(
            turn(&state).is_empty(),
            "tightening needs no person and stops the next turn"
        );
    }
}
