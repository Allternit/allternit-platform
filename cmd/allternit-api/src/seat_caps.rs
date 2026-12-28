//! Seat caps: the limit a bot's seat in the company view puts on it, enforced on this computer.
//!
//! * A cap only tightens. The effective rule is the tighter of the bot's own settings and its cap.
//! * It lives in its own table (`bot_seat_caps`), never in `agents.config`.
//! * Tightening needs the owner. Loosening or removing needs the person ([`autonomy::by_person`]).
//! * The synced company row can only create or tighten a cap ([`tighten_from_row`]).
//! * A bot that no person added gets the cap of the bot that added it ([`copy_to_new_bot`]).
//! * `ask`: every write asks. `limit`: a listed money tool whose amount the server can read may
//!   pass inside the item and day amounts (`seat_money`); every other write asks.
//! * A bot that leaves its seat keeps its cap until a person lifts it.
//! * A cap that can't be read counts as `ask`.
//!
//! Where it applies:
//! * every send that runs [`autonomy::evaluate`] (`autonomy::guards`);
//! * a session's own tools: [`hold_turn`] puts [`with_cap`]'s asks on the runtime session before a
//!   turn starts, and refuses the turn when it can't;
//! * the user's MCP connectors: `team_rules::gate_call`;
//! * the catalog connectors' `execute_action` and the other write tools of
//!   `/internal/connectors/mcp`: [`connector_gate`].

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use rusqlite::{params, types::Value as Sql, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::autonomy;
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::new_bot_limits::AddedBy;
use crate::seat_money;
use crate::AppState;

// ---------------------------------------------------------------- the cap

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    Ask,
    /// US cents. `item: 0` lets nothing pass; a missing item amount is read and saved as 0, never
    /// as "unlimited". `day: None` is no daily amount.
    Limit { item: i64, day: Option<i64> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cap {
    pub bot_id: String,
    /// `None`: a person lifted it. The row stays so `version` keeps growing.
    pub rule: Option<Rule>,
    pub seat_id: Option<String>,
    pub org: Option<String>,
    pub version: i64,
    pub updated_at: String,
}

impl Cap {
    fn blank(bot_id: &str, rule: Option<Rule>) -> Self {
        Cap { bot_id: bot_id.into(), rule, seat_id: None, org: None, version: 0, updated_at: String::new() }
    }

    fn to_json(&self, spent_today: i64) -> Value {
        let (mode, item, day) = columns(self.rule);
        json!({
            "botId": self.bot_id, "mode": mode, "perItemCents": item, "perDayCents": day,
            "spentTodayCents": spent_today, "seatId": self.seat_id, "org": self.org,
            "version": self.version, "updatedAt": self.updated_at,
        })
    }
}

fn columns(rule: Option<Rule>) -> (&'static str, Option<i64>, Option<i64>) {
    match rule {
        None => ("none", None, None),
        Some(Rule::Ask) => ("ask", None, None),
        Some(Rule::Limit { item, day }) => ("limit", Some(item), day),
    }
}

/// The stored row. Values that make no sense read as `ask`.
fn read(conn: &Connection, bot_id: &str) -> rusqlite::Result<Option<Cap>> {
    conn.query_row(
        "SELECT mode, per_item_cents, per_day_cents, seat_id, org, version, updated_at FROM bot_seat_caps WHERE bot_id = ?1",
        params![bot_id],
        |r| {
            let amount = |v: Sql| match v {
                Sql::Null => Ok(None),
                Sql::Integer(n) if n >= 0 => Ok(Some(n)),
                _ => Err(()),
            };
            let (item, day) = (amount(r.get(1)?), amount(r.get(2)?));
            let rule = match (r.get::<_, String>(0)?.as_str(), item, day) {
                ("none", _, _) => None,
                ("limit", Ok(item), Ok(day)) => Some(Rule::Limit { item: item.unwrap_or(0), day }),
                _ => Some(Rule::Ask),
            };
            Ok(Cap { bot_id: bot_id.into(), rule, seat_id: r.get(3)?, org: r.get(4)?, version: r.get(5)?, updated_at: r.get(6)? })
        },
    )
    .optional()
}

/// The cap in force for a bot. `None` = not capped. The one place that decides it: a cap that
/// can't be read is `ask`.
pub(crate) fn effective(conn: &Connection, bot_id: &str) -> Option<Cap> {
    match read(conn, bot_id) {
        Ok(cap) => cap.filter(|c| c.rule.is_some()),
        Err(e) => {
            tracing::warn!(error = %e, bot_id, "seat cap can't be read; the bot asks before every write");
            Some(Cap::blank(bot_id, Some(Rule::Ask)))
        }
    }
}

/// [`effective`] on a fresh connection.
pub(crate) fn effective_of(db: &DbHandle, bot_id: &str) -> Option<Cap> {
    match db.connect() {
        Ok(conn) => effective(&conn, bot_id),
        Err(_) => Some(Cap::blank(bot_id, Some(Rule::Ask))),
    }
}

/// Could `new` allow anything `old` did not? `None` is no cap.
fn loosens(new: Option<Rule>, old: Option<Rule>) -> bool {
    match (new, old) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(Rule::Ask), _) => false,
        (Some(Rule::Limit { .. }), Some(Rule::Ask)) => true,
        (Some(Rule::Limit { item, day }), Some(Rule::Limit { item: old_item, day: old_day })) => {
            item > old_item || autonomy::raises(day, old_day)
        }
    }
}

fn tighter(a: Rule, b: Rule) -> Rule {
    match (a, b) {
        (Rule::Limit { item: i, day: d }, Rule::Limit { item: j, day: e }) => Rule::Limit {
            item: i.min(j),
            // No day amount is no daily limit.
            day: d.into_iter().chain(e).min(),
        },
        _ => Rule::Ask,
    }
}

fn write(tx: &Connection, owner: &str, cap: &Cap) -> rusqlite::Result<()> {
    let (mode, item, day) = columns(cap.rule);
    tx.execute(
        "INSERT INTO bot_seat_caps (bot_id, owner, mode, per_item_cents, per_day_cents, seat_id, org, version, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)
         ON CONFLICT(bot_id) DO UPDATE SET owner = excluded.owner, mode = excluded.mode, per_item_cents = excluded.per_item_cents,
             per_day_cents = excluded.per_day_cents, seat_id = excluded.seat_id, org = excluded.org, version = excluded.version,
             updated_at = excluded.updated_at",
        params![cap.bot_id, owner, mode, item, day, cap.seat_id, cap.org, cap.version, cap.updated_at],
    )?;
    Ok(())
}

fn owns_bot(conn: &Connection, owner: &str, bot_id: &str) -> rusqlite::Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM agents WHERE id = ?1 AND user_id = ?2", params![bot_id, owner], |_| Ok(())).optional()?.is_some())
}

/// Give a bot no signed-in person added (`new_bot_limits`) the cap of the bot that added it, or,
/// when that isn't known, the tightest cap among the owner's other bots, those in Recently deleted
/// included. A cap already stored under this id (a restored or imported bot keeps its id) is only
/// ever tightened. Runs in the caller's transaction.
pub(crate) fn copy_to_new_bot(conn: &Connection, owner: &str, bot_id: &str, adder: Option<&str>) -> rusqlite::Result<()> {
    let from: Vec<String> = match adder {
        // Somebody else's bot, or one that is gone, can't vouch.
        Some(id) if owns_bot(conn, owner, id)? => vec![id.to_string()],
        _ => conn
            .prepare(
                "SELECT bot_id FROM bot_seat_caps
                  WHERE bot_id <> ?2
                    AND (bot_id IN (SELECT id FROM agents WHERE user_id = ?1)
                         OR bot_id IN (SELECT item_id FROM trash_items WHERE owner_id = ?1 AND kind = 'bot'))
                  ORDER BY bot_id",
            )?
            .query_map(params![owner, bot_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?,
    };
    let caps: Vec<Cap> = from.iter().filter_map(|b| effective(conn, b)).collect();
    let Some(rule) = caps.iter().filter_map(|c| c.rule).reduce(tighter) else { return Ok(()) };
    let stored = read(conn, bot_id)?;
    let old = stored.as_ref().and_then(|c| c.rule);
    let next = old.map_or(rule, |o| tighter(o, rule));
    if old == Some(next) {
        return Ok(());
    }
    let mut cap = stored.unwrap_or_else(|| Cap {
        org: caps.iter().find(|c| c.rule == Some(rule)).or(caps.first()).and_then(|c| c.org.clone()),
        ..Cap::blank(bot_id, None)
    });
    cap.rule = Some(next);
    cap.version += 1;
    cap.updated_at = crate::agent_gateway_routes::now();
    write(conn, owner, &cap)
}

// ---------------------------------------------------------------- HTTP

pub fn seat_caps_router() -> Router<Arc<AppState>> {
    Router::new().route("/office/seat-caps", get(list_h)).route("/office/seat-caps/:bot_id", put(put_h))
}

fn refuse(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn db_error() -> Response {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, "database_error", "The seat's limit couldn't be read or saved. Try again.")
}

async fn list_h(State(st): State<Arc<AppState>>, Extension(user): Extension<AuthUser>) -> Response {
    let caps = || -> rusqlite::Result<Vec<Value>> {
        let conn = st.db.connect()?;
        let bots: Vec<String> = conn
            .prepare("SELECT c.bot_id FROM bot_seat_caps c JOIN agents a ON a.id = c.bot_id WHERE a.user_id = ?1 ORDER BY c.bot_id")?
            .query_map(params![user.user_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::new();
        for cap in bots.iter().filter_map(|b| effective(&conn, b)) {
            out.push(cap.to_json(seat_money::spent_today(&conn, &cap.bot_id)?));
        }
        Ok(out)
    };
    let tools: Vec<Value> = seat_money::MONEY_TOOLS.iter().map(|t| json!({ "app": seat_money::catalog_app(t.app), "tool": t.tool })).collect();
    match caps() {
        Ok(caps) => Json(json!({ "caps": caps, "moneyTools": tools })).into_response(),
        Err(_) => db_error(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PutBody {
    mode: String,
    #[serde(default)]
    per_item_cents: Option<i64>,
    #[serde(default)]
    per_day_cents: Option<i64>,
    #[serde(default)]
    seat_id: Option<String>,
    #[serde(default)]
    org: Option<String>,
    /// The version the client last read; `null` when it knows of no cap.
    #[serde(default)]
    version: Option<i64>,
}

impl PutBody {
    fn rule(&self) -> Result<Option<Rule>, &'static str> {
        if [self.per_item_cents, self.per_day_cents].iter().flatten().any(|c| *c < 0) {
            return Err("perItemCents and perDayCents must be whole US cents, zero or more");
        }
        if [&self.seat_id, &self.org].into_iter().flatten().any(|s| s.len() > 200) {
            return Err("seatId or org is too long");
        }
        match self.mode.as_str() {
            "none" => Ok(None),
            "ask" => Ok(Some(Rule::Ask)),
            "limit" => Ok(Some(Rule::Limit { item: self.per_item_cents.unwrap_or(0), day: self.per_day_cents })),
            _ => Err("mode must be ask, limit or none"),
        }
    }
}

enum Saved {
    /// The cap as stored, and today's spending.
    Cap(Cap, i64),
    NotYours,
    /// Another change came first: what is stored now.
    Stale(Option<(Cap, i64)>),
    PersonRequired,
}

/// Compare and write in one immediate transaction, so the cap that was compared is the one replaced.
fn save(db: &DbHandle, owner: &str, bot_id: &str, rule: Option<Rule>, body: &PutBody, by_person: bool) -> rusqlite::Result<Saved> {
    let conn = db.connect()?;
    let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
    if !owns_bot(&tx, owner, bot_id)? {
        return Ok(Saved::NotYours);
    }
    let stored = read(&tx, bot_id)?;
    let spent = seat_money::spent_today(&tx, bot_id)?;
    let old = stored.as_ref().and_then(|c| c.rule);
    let version = stored.as_ref().map(|c| c.version);
    // No cap: the client says `null`, or names the version it read when the cap was lifted.
    if body.version != version && !(old.is_none() && body.version.is_none()) {
        return Ok(Saved::Stale(stored.filter(|c| c.rule.is_some()).map(|c| (c, spent))));
    }
    if loosens(rule, old) && !by_person {
        return Ok(Saved::PersonRequired);
    }
    if rule.is_none() && old.is_none() {
        return Ok(Saved::Cap(stored.unwrap_or_else(|| Cap::blank(bot_id, None)), spent));
    }
    let cap = Cap {
        bot_id: bot_id.into(),
        rule,
        seat_id: body.seat_id.clone(),
        org: body.org.clone(),
        version: version.unwrap_or(0) + 1,
        updated_at: crate::agent_gateway_routes::now(),
    };
    write(&tx, owner, &cap)?;
    tx.commit()?;
    Ok(Saved::Cap(cap, spent))
}

async fn put_h(
    State(st): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path(bot_id): Path<String>,
    Json(body): Json<PutBody>,
) -> Response {
    let by_person = autonomy::by_person(&st, &headers, credential.is_some(), &user.user_id).await;
    let rule = body.rule();
    // Whose bot it is comes first: a stranger learns nothing else.
    let rule = match (rule, st.db.connect().and_then(|c| owns_bot(&c, &user.user_id, &bot_id))) {
        (_, Err(_)) => return db_error(),
        (_, Ok(false)) => return not_yours(),
        (Err(message), _) => return refuse(StatusCode::BAD_REQUEST, "bad_request", message),
        (Ok(rule), _) => rule,
    };
    match save(&st.db, &user.user_id, &bot_id, rule, &body, by_person) {
        Ok(Saved::Cap(cap, spent)) => {
            refresh_sessions_bg(&st.db, &bot_id);
            Json(cap.to_json(spent)).into_response()
        }
        Ok(Saved::NotYours) => not_yours(),
        Ok(Saved::Stale(current)) => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "version_conflict",
                "message": "This limit changed since you opened it. Look at it again before you save.",
                "cap": current.map(|(cap, spent)| cap.to_json(spent)),
            })),
        )
            .into_response(),
        Ok(Saved::PersonRequired) => autonomy::person_required("seat cap"),
        Err(_) => db_error(),
    }
}

fn not_yours() -> Response {
    refuse(StatusCode::NOT_FOUND, "bot_not_found", "That bot isn't on this account.")
}

// ---------------------------------------------------------------- the synced company row

/// One seat of a company row, as the sync reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeatRule {
    pub bot_id: String,
    pub seat_id: Option<String>,
    /// `None`: the seat sets no cap.
    pub rule: Option<Rule>,
}

/// Create or tighten caps from the seats of one company row; never loosen one, because a computer
/// or a bot can write that row. A bot in several seats gets the tightest of them. Each bot's rule
/// is taken once: a row that says the same thing again does not undo what a person lifted since.
/// Returns the bots whose cap changed.
pub(crate) fn tighten_from_row(db: &DbHandle, owner: &str, org: &str, seats: &[SeatRule]) -> rusqlite::Result<Vec<String>> {
    let mut want: BTreeMap<&str, (Option<Rule>, Option<&str>)> = BTreeMap::new();
    for seat in seats {
        let entry = want.entry(seat.bot_id.as_str()).or_insert((None, None));
        let next = match (entry.0, seat.rule) {
            (Some(a), Some(b)) => Some(tighter(a, b)),
            (a, b) => a.or(b),
        };
        if next != entry.0 {
            *entry = (next, seat.seat_id.as_deref());
        }
    }
    let conn = db.connect()?;
    let tx = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
    let known: Vec<(String, String)> = tx
        .prepare("SELECT bot_id, rule FROM bot_seat_cap_rows WHERE owner = ?1 AND org = ?2")?
        .query_map(params![owner, org], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // A bot that left the company and comes back is read afresh. Its cap stays.
    for (bot, _) in known.iter().filter(|(b, _)| !want.contains_key(b.as_str())) {
        tx.execute("DELETE FROM bot_seat_cap_rows WHERE owner = ?1 AND org = ?2 AND bot_id = ?3", params![owner, org, bot])?;
    }
    let now = crate::agent_gateway_routes::now();
    let mut changed = Vec::new();
    for (bot, (rule, seat_id)) in want {
        let text = format!("{rule:?}");
        if known.iter().any(|(b, r)| b == bot && *r == text) || !owns_bot(&tx, owner, bot)? {
            continue;
        }
        tx.execute(
            "INSERT INTO bot_seat_cap_rows (owner, org, bot_id, rule, updated_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(owner, org, bot_id) DO UPDATE SET rule = excluded.rule, updated_at = excluded.updated_at",
            params![owner, org, bot, text, now],
        )?;
        let Some(rule) = rule else { continue };
        let stored = read(&tx, bot)?;
        let old = stored.as_ref().and_then(|c| c.rule);
        let next = old.map_or(rule, |o| tighter(o, rule));
        if old == Some(next) {
            continue;
        }
        let cap = Cap {
            bot_id: bot.to_string(),
            rule: Some(next),
            seat_id: seat_id.map(str::to_string),
            org: Some(org.to_string()),
            version: stored.map_or(0, |c| c.version) + 1,
            updated_at: now.clone(),
        };
        write(&tx, owner, &cap)?;
        changed.push(cap.bot_id);
    }
    tx.commit()?;
    Ok(changed)
}

// ---------------------------------------------------------------- a session's own tools

/// What a capped bot's session asks before using: the write and send tools every held thread asks
/// for (`thread_routes::WRITE_SEND_TOOLS`), and the tools that would get around those (a sub-agent
/// starts with its own open tools; code and scheduled work run later or elsewhere).
const CAP_TOOLS: [&str; 17] = [
    "bash", "write", "edit", "send_agent_email", "message_agent", "project_send", "channel_*", "phone_*", "send_text", "send_email",
    "task", "agent_batch", "agent_communicate", "run_code", "interpret", "automation", "artifact_share",
];

/// Tagged `source: session`: the runtime's auto mode skips untagged asks.
fn ask_rule(permission: &str, pattern: &Value) -> Value {
    json!({ "permission": permission, "action": "ask", "pattern": pattern, "source": "session" })
}

/// Does glob `a` match everything glob `b` does?
fn covers(a: &[u8], b: &[u8]) -> bool {
    match (a.first(), b.first()) {
        (None, None) => true,
        (Some(b'*'), _) => covers(&a[1..], b) || (!b.is_empty() && covers(a, &b[1..])),
        (Some(b'?'), Some(y)) if *y != b'*' => covers(&a[1..], &b[1..]),
        (Some(x), Some(y)) if x == y => covers(&a[1..], &b[1..]),
        _ => false,
    }
}

/// Is there a name both globs match?
fn meet(a: &[u8], b: &[u8]) -> bool {
    match (a.first(), b.first()) {
        (None, None) => true,
        (Some(b'*'), _) => meet(&a[1..], b) || (!b.is_empty() && meet(a, &b[1..])),
        (_, Some(b'*')) => meet(a, &b[1..]) || (!a.is_empty() && meet(&a[1..], b)),
        (Some(x), Some(y)) if x == y || *x == b'?' || *y == b'?' => meet(&a[1..], &b[1..]),
        _ => false,
    }
}

/// The rules a cap adds after `base`. The last matching rule wins in the runtime, so this is every
/// `base` rule again, with an ask behind each one that is not a deny and reaches a [`CAP_TOOLS`]
/// tool. A deny stays a deny, and nothing `base` asks for is let through.
fn cap_block(base: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = CAP_TOOLS.iter().map(|t| ask_rule(t, &json!("*"))).collect();
    for rule in base {
        out.push(rule.clone());
        if rule["action"] == "deny" {
            continue;
        }
        let permission = rule["permission"].as_str().unwrap_or("*");
        for tool in CAP_TOOLS {
            if covers(permission.as_bytes(), tool.as_bytes()) {
                out.push(ask_rule(tool, &rule["pattern"]));
            } else if meet(permission.as_bytes(), tool.as_bytes()) {
                out.push(ask_rule(permission, &rule["pattern"]));
            }
        }
    }
    out
}

/// A session's rules without what a cap added.
fn without_cap(rules: &[Value]) -> Vec<Value> {
    let first = ask_rule(CAP_TOOLS[0], &json!("*"));
    let Some(at) = rules.iter().position(|r| *r == first) else { return rules.to_vec() };
    let (base, added) = rules.split_at(at);
    if added == cap_block(base).as_slice() {
        return base.to_vec();
    }
    // Something was written after the cap's rules: keep it, and drop only the cap's own asks.
    base.iter().chain(added.iter().filter(|r| !(r["action"] == "ask" && r["source"] == "session"))).cloned().collect()
}

/// A session's rules with the cap on top. Applying it twice changes nothing.
pub(crate) fn with_cap(rules: &[Value]) -> Vec<Value> {
    let mut base = without_cap(rules);
    let added = cap_block(&base);
    base.extend(added);
    base
}

const NOT_APPLIED: &str = "This bot's seat asks you first, and that couldn't be set for this conversation, so nothing was run. Try again.";
const ELSEWHERE: &str = "This bot's seat asks you first, but it works in its own app or terminal, where Allternit can't make it ask. A person has to lift the seat's limit before it can work there.";

/// The bots whose turn may run in a session, the acting one first: the session's own bot, everyone
/// in a group room, and the bot of the thread it belongs to.
fn session_bots(conn: &Connection, session_id: &str, acting: Option<&str>) -> rusqlite::Result<Vec<String>> {
    let mut bots: Vec<String> = acting.map(str::to_string).into_iter().collect();
    let bag: Option<String> =
        conn.query_row("SELECT metadata FROM session_metadata WHERE session_id = ?1", params![session_id], |r| r.get(0)).optional()?;
    let bag: Value = bag.and_then(|b| serde_json::from_str(&b).ok()).unwrap_or(Value::Null);
    let room = bag["isGroupChat"] == true;
    if room || bag["isBot"] == true {
        bots.extend(["agentId", "botCanonicalFor", "botThreadOf"].iter().filter_map(|k| bag[*k].as_str()).map(str::to_string));
    }
    if room {
        bots.extend(bag["botIds"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    }
    let mut threads = conn.prepare_cached("SELECT bot_id FROM bot_threads WHERE current_session_id = ?1")?;
    for bot in threads.query_map(params![session_id], |r| r.get::<_, String>(0))? {
        bots.push(bot?);
    }
    let mut seen = std::collections::HashSet::new();
    bots.retain(|b| !b.is_empty() && seen.insert(b.clone()));
    Ok(bots)
}

fn held_bots(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT bot_id FROM bot_seat_cap_sessions WHERE session_id = ?1")?
        .query_map(params![session_id], |r| r.get(0))?
        .collect()
}

/// Who adds a bot that `bot_id`'s session asked for. In a room any member may have asked, so when
/// another bot there is capped nobody can say who it was, and the new bot gets the tightest limits
/// (`new_bot_limits`). The same when the caps can't be read.
pub(crate) fn adder_in_session(db: &DbHandle, session_id: &str, bot_id: &str) -> AddedBy {
    let others_capped = || -> rusqlite::Result<bool> {
        let conn = db.connect()?;
        let mut bots = session_bots(&conn, session_id, None)?;
        bots.extend(held_bots(&conn, session_id)?);
        Ok(bots.iter().any(|b| b != bot_id && effective(&conn, b).is_some()))
    };
    match others_capped() {
        Ok(false) => AddedBy::Bot(bot_id.to_string()),
        _ => AddedBy::Unknown,
    }
}

/// Call before a turn starts. When a bot in the session is capped, the runtime session gets the
/// cap's asks first; `Err` (why, in plain words) means the turn must not run. A room is held when
/// any bot in it is capped. With no capped bot this only reads the database.
///
/// `session_id` is the app's session, `runtime_session` the one the turn runs in (a chat's can
/// differ), `acting` the bot this turn runs as, when the caller knows it.
pub(crate) async fn hold_turn(db: &DbHandle, session_id: &str, runtime_session: &str, acting: Option<&str>) -> Result<(), String> {
    let look = || -> rusqlite::Result<(Option<String>, Vec<String>, bool)> {
        let conn = db.connect()?;
        let bots = session_bots(&conn, session_id, acting)?;
        let runner = bots.first().cloned();
        let capped = bots.into_iter().filter(|b| effective(&conn, b).is_some()).collect();
        let was_held = !held_bots(&conn, runtime_session)?.is_empty();
        Ok((runner, capped, was_held))
    };
    let (runner, capped, was_held) = look().map_err(|e| {
        tracing::warn!(error = %e, session_id, "seat caps can't be read; turn refused");
        NOT_APPLIED.to_string()
    })?;
    if capped.is_empty() {
        if was_held {
            release(db, runtime_session).await;
        }
        return Ok(());
    }
    if runner.is_some_and(|b| crate::bot_routing::terminal_binding(db, &b).is_some()) || crate::gateway_runner::is_vendor_session(db, session_id) {
        return Err(ELSEWHERE.into());
    }
    restrict(db, runtime_session, &capped).await.map_err(|e| {
        tracing::warn!(error = %e, session_id, runtime_session, "couldn't put a seat cap on the session; turn refused");
        NOT_APPLIED.to_string()
    })
}

/// Rewrite the tool rules of one runtime session, here or on the server it is placed on.
async fn change_rules(db: &DbHandle, session: &str, change: fn(&[Value]) -> Vec<Value>) -> Result<(), String> {
    let list = |v: &Value| match v {
        Value::Null => Ok(Vec::new()),
        Value::Array(rules) => Ok(rules.clone()),
        _ => Err("the session's tool rules can't be read".to_string()),
    };
    let id = urlencoding::encode(session);
    if let Some(target) = crate::placement::session_target(db, session) {
        let path = format!("/agent-sessions/{id}");
        let info = crate::placement::call(&target, reqwest::Method::GET, &path, None).await?;
        let now = list(&info["metadata"]["permission"])?;
        let next = change(&now);
        if next != now {
            crate::placement::call(&target, reqwest::Method::PATCH, &path, Some(json!({ "metadata": { "permission": next } }))).await?;
        }
        return Ok(());
    }
    let info = crate::agent_session_routes::gizzi_value(db, session, reqwest::Method::GET, &format!("/v1/session/{id}"), None).await?;
    let now = list(&info["permission"])?;
    let next = change(&now);
    if next != now {
        crate::agent_session_routes::restrict_session(session, Value::Array(next)).await?;
    }
    Ok(())
}

async fn restrict(db: &DbHandle, session: &str, bots: &[String]) -> Result<(), String> {
    change_rules(db, session, with_cap).await?;
    // `bypassPermissions` skips every ask. (A placed session's mode is its own server's to read.)
    if crate::placement::session_target(db, session).is_none() {
        let path = format!("/permission/mode/{}", urlencoding::encode(session));
        let mode = crate::agent_session_routes::gizzi_value(db, session, reqwest::Method::GET, &path, None).await?;
        if mode["mode"] == "bypassPermissions" {
            crate::agent_session_routes::gizzi_value(db, session, reqwest::Method::PUT, &path, Some(json!({ "mode": "default" }))).await?;
        }
    }
    let conn = db.connect().map_err(|e| e.to_string())?;
    for bot in bots {
        conn.execute(
            "INSERT OR IGNORE INTO bot_seat_cap_sessions (session_id, bot_id, held_at) VALUES (?1,?2,?3)",
            params![session, bot, crate::agent_gateway_routes::now()],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Take the cap's asks off again. Best effort: a session that can't be reached keeps asking, and
/// its next turn tries again.
async fn release(db: &DbHandle, session: &str) {
    match change_rules(db, session, without_cap).await {
        Ok(()) => {
            let _ = db.connect().and_then(|c| c.execute("DELETE FROM bot_seat_cap_sessions WHERE session_id = ?1", params![session]));
        }
        Err(e) => tracing::warn!(error = %e, session, "couldn't take a lifted seat cap off a session"),
    }
}

/// After a cap changed: put it on (or take it off) the bot's live sessions, so a running
/// conversation follows without waiting for its next turn.
pub(crate) async fn refresh_sessions(db: &DbHandle, bot_id: &str) {
    let look = || -> rusqlite::Result<Vec<(String, Vec<String>)>> {
        let conn = db.connect()?;
        let sessions: Vec<String> = conn
            .prepare(
                "SELECT current_session_id FROM bot_threads WHERE bot_id = ?1 AND current_session_id IS NOT NULL AND status NOT IN ('done','failed')
                 UNION SELECT session_id FROM bot_seat_cap_sessions WHERE bot_id = ?1",
            )?
            .query_map(params![bot_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        sessions
            .into_iter()
            .map(|s| {
                let mut bots = session_bots(&conn, &s, Some(bot_id))?;
                bots.extend(held_bots(&conn, &s)?.into_iter().filter(|b| b != bot_id));
                bots.retain(|b| effective(&conn, b).is_some());
                Ok((s, bots))
            })
            .collect()
    };
    let sessions = match look() {
        Ok(s) => s,
        Err(e) => return tracing::warn!(error = %e, bot_id, "couldn't list a bot's sessions for its seat cap"),
    };
    if crate::bot_routing::terminal_binding(db, bot_id).is_some() {
        return;
    }
    for (session, capped) in sessions {
        if crate::gateway_runner::is_vendor_session(db, &session) {
            continue;
        }
        if capped.is_empty() {
            release(db, &session).await;
        } else if let Err(e) = restrict(db, &session, &capped).await {
            // Its next turn is held or refused by `hold_turn`.
            tracing::warn!(error = %e, session, "couldn't put a seat cap on a live session");
        }
    }
}

pub(crate) fn refresh_sessions_bg(db: &DbHandle, bot_id: &str) {
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        let (db, bot) = (db.clone(), bot_id.to_string());
        h.spawn(async move { refresh_sessions(&db, &bot).await });
    }
}

// ---------------------------------------------------------------- catalog connectors

/// What a call that passed [`connector_gate`] used up; [`Held::settle`] it once the call ends.
#[derive(Debug, Default)]
pub(crate) struct Held {
    approvals: Vec<String>,
    spend: Option<String>,
}

pub(crate) enum Gate {
    Open(Held),
    /// The JSON-RPC answer to give instead.
    Refused(Value),
}

impl Held {
    pub(crate) async fn settle(self, db: &DbHandle, outcome: seat_money::Outcome) {
        if self.approvals.is_empty() && self.spend.is_none() {
            return;
        }
        let db = db.clone();
        let done = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
            let conn = db.connect()?;
            if let Some(id) = &self.spend {
                seat_money::settle(&conn, id, outcome)?;
            }
            // A yes is for one call. Only a call that never ran gives it back.
            crate::team_rules::settle_claims(&conn, &self.approvals, outcome != seat_money::Outcome::Failed)
        })
        .await;
        if !matches!(done, Ok(Ok(()))) {
            tracing::warn!("a capped bot's call could not be settled; its reservation keeps counting");
        }
    }
}

/// How a proxied `tools/call` ended. A JSON-RPC error is refused before the action runs; a tool
/// error or a lost connection may have gone through.
pub(crate) fn outcome_of(answer: Option<&Value>) -> seat_money::Outcome {
    match answer {
        Some(v) if v.get("error").is_some_and(|e| !e.is_null()) => seat_money::Outcome::Failed,
        Some(v) if v["result"]["isError"] != true => seat_money::Outcome::Done,
        _ => seat_money::Outcome::Unknown,
    }
}

/// Tools that need no ask here: reads, and tools that already ask on their own (`autonomy` for the
/// bot's mail and phone, an approval for every text from the person's own phone or Mac).
fn needs_no_ask(name: &str, args: &Value, bot_id: &str) -> bool {
    if ["list_apps", "search_actions", "get_action_guide", "read_action"].contains(&name) {
        return true;
    }
    if let Some(mail) = name.strip_prefix("allternit_mail.") {
        // Mail goes out under the policy of the bot named in the call, so another bot's name asks here.
        return mail != "send" || args["agent_id"].as_str() == Some(bot_id);
    }
    if let Some(meeting) = name.strip_prefix(crate::meetings_mcp::PREFIX) {
        return meeting.starts_with("list_") || meeting.starts_with("get_");
    }
    crate::phone_outbound::is_tool(name)
        || crate::phone_messages::is_tool(name)
        || crate::people::is_tool(name)
        || crate::platform_tools::is_tool(name)
        || crate::messages_mac::is_tool(name)
}

enum Caller {
    Capped(String),
    /// A bot session, and no bot in it is capped.
    Free,
    /// Not a bot session we know: a person's chat, or a sub-agent's session.
    Unknown,
}

fn caller(db: &DbHandle, session: &str) -> rusqlite::Result<Caller> {
    let conn = db.connect()?;
    let mut bots = session_bots(&conn, session, None)?;
    bots.extend(held_bots(&conn, session)?);
    Ok(match (bots.is_empty(), bots.into_iter().find(|b| effective(&conn, b).is_some())) {
        (_, Some(bot)) => Caller::Capped(bot),
        (true, None) => Caller::Unknown,
        (false, None) => Caller::Free,
    })
}

/// The capped bot behind a runtime session, through the sessions that started it: a sub-agent
/// works for its bot.
async fn capped_caller(db: &DbHandle, session: &str) -> Result<Option<String>, String> {
    let mut session = session.to_string();
    for _ in 0..8 {
        match caller(db, &session).map_err(|e| e.to_string())? {
            Caller::Capped(bot) => return Ok(Some(bot)),
            Caller::Free => return Ok(None),
            Caller::Unknown => {}
        }
        let path = format!("/v1/session/{}", urlencoding::encode(&session));
        // A session this computer's runtime doesn't have is not one of its bots' turns.
        let Ok(info) = crate::agent_session_routes::gizzi_value(db, &session, reqwest::Method::GET, &path, None).await else { return Ok(None) };
        match info["parentID"].as_str().filter(|p| !p.is_empty()) {
            Some(parent) => session = parent.to_string(),
            None => return Ok(None),
        }
    }
    Err("too many nested sessions".into())
}

/// The cap on a `tools/call` to `/connectors/mcp` and `/internal/connectors/mcp`. These calls never
/// reach `team_rules::gate_call`. A write by a capped bot needs its owner's approval of exactly that
/// call (the routed asks of `team_rules`); the bot makes the same call again once it is approved.
/// Under a `limit` cap a listed money tool inside its amounts passes. Any other caller passes.
pub(crate) async fn connector_gate(db: &DbHandle, user_id: &str, body: &Value) -> Gate {
    let open = || Gate::Open(Held::default());
    let params = &body["params"];
    let (Some(name), Some(session)) =
        (params["name"].as_str(), params["_meta"][crate::platform_tools::SESSION_META].as_str().map(str::trim).filter(|s| !s.is_empty()))
    else {
        return open();
    };
    if body["method"] != "tools/call" {
        return open();
    }
    let any_cap = db.connect().and_then(|c| {
        c.query_row("SELECT EXISTS(SELECT 1 FROM bot_seat_caps WHERE owner = ?1 AND mode <> 'none')", params![user_id], |r| r.get::<_, bool>(0))
    });
    if matches!(any_cap, Ok(false)) {
        return open();
    }
    let refused = |code: &str, message: &str, approval: Option<&str>| {
        let text = json!({ "error": code, "message": message, "approval_id": approval }).to_string();
        Gate::Refused(json!({
            "jsonrpc": "2.0", "id": body["id"],
            "result": { "content": [{ "type": "text", "text": text }], "isError": true },
        }))
    };
    const UNREADABLE: &str = "This bot's limit could not be checked, so nothing was run. Try again.";
    let bot = match capped_caller(db, session).await {
        Ok(Some(bot)) => bot,
        Ok(None) => return open(),
        Err(e) => {
            tracing::warn!(error = %e, session, "seat cap: caller can't be read; call refused");
            return refused("seat_cap_unavailable", UNREADABLE, None);
        }
    };
    let args = params.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
    if needs_no_ask(name, &args, &bot) {
        return open();
    }
    let (db, user, name) = (db.clone(), user_id.to_string(), name.to_string());
    let decided = tokio::task::spawn_blocking(move || decide(&db, &user, &bot, &name, &args)).await;
    match decided {
        Ok(Ok(Decided::Pass(held))) => Gate::Open(held),
        Ok(Ok(Decided::Ask { approval_id, message })) => refused("owner_approval_required", &message, Some(&approval_id)),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "seat cap: call can't be checked; refused");
            refused("seat_cap_unavailable", UNREADABLE, None)
        }
        Err(_) => refused("seat_cap_unavailable", UNREADABLE, None),
    }
}

enum Decided {
    Pass(Held),
    Ask { approval_id: String, message: String },
}

fn decide(db: &DbHandle, user_id: &str, bot_id: &str, name: &str, args: &Value) -> rusqlite::Result<Decided> {
    use crate::team_rules::{self, Decision, GateCall};
    let conn = db.connect()?;
    // `execute_action` names the real tool in its input.
    let full = if name == "execute_action" { args["actionId"].as_str().unwrap_or(name) } else { name };
    let (app, tool) = full.split_once('.').unwrap_or(("allternit", full));
    if name == "execute_action" {
        if let Some(id) = seat_money::reserve_call(&conn, user_id, bot_id, app, tool, &args["input"])? {
            return Ok(Decided::Pass(Held { approvals: Vec::new(), spend: Some(id) }));
        }
    }
    let call = GateCall {
        user_id,
        bot_id: Some(bot_id),
        app_kind: crate::team_store::AppKind::Connector,
        app_ref: app,
        app_name: app,
        tool,
        tool_read_only: false,
        args,
        input_schema: None,
        approval_ids: &[],
        job_id: None,
        self_confirmed: false,
        held_for_confirmation: false,
    };
    match team_rules::gate_seat_write(&conn, &call)? {
        Decision::NeedsOwner { approval_id, approver_user_id, approver_name, .. } => {
            crate::runtime_events::record_user_event(
                &conn,
                &approver_user_id,
                "approval.requested",
                None,
                &json!({ "approvalId": approval_id, "source": team_rules::ROUTED_SOURCE }),
                Some(&format!("approval:{approval_id}:requested")),
            )?;
            let who = approver_name.as_deref().unwrap_or("your owner");
            let message = format!(
                "Not run yet: {who} has to approve this first, and the request is waiting for them. Once it is approved, make exactly the same call again. To only read, use read_action."
            );
            Ok(Decided::Ask { approval_id, message })
        }
        Decision::AllowClaimed(approvals) => Ok(Decided::Pass(Held { approvals, spend: None })),
        // The cap was lifted a moment ago.
        _ => Ok(Decided::Pass(Held::default())),
    }
}

#[cfg(test)]
#[path = "seat_caps_tests.rs"]
mod tests;
