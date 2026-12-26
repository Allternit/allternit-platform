//! What a bot may do when no signed-in person added it.
//!
//! The bot runtime signs in with the owner's token, so a limited bot could add a second bot
//! with no limits and work through that one. A bot row that a person did not add
//! ([`crate::autonomy::by_person`]) therefore starts limited; the person can loosen it later:
//!
//! * **Envelope:** `act_after_approval` (Ask first) at most. When it is known which bot added
//!   it (the `bot_create` tool), that bot's own envelope at most.
//! * **Spend limit:** no higher than the adding bot's; when that isn't known, no higher than
//!   the lowest limit among the owner's bots, recently deleted ones included.
//! * **App access and bot rules:** apps the adding bot (or, when unknown, any of the owner's
//!   bots) was refused or held to a lower level on, and the approval rules set on it.
//! * **Seat cap:** the adding bot's, or when unknown the tightest among the owner's bots,
//!   recently deleted ones included (`seat_caps::copy_to_new_bot`).
//!
//! It never refuses the bot and never gives it more than it asked for. Rows that aren't a bot
//! somebody added are left alone: a project's own workers, Factory bots, the Companion, inline
//! cloud agents, and Platform agents (whose owner is `platform:…`).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::team_store::{self, AppAccess, AppKind, BotKind, GrantLevel};

/// Who added a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AddedBy {
    /// A signed-in person: the bot is what they made it.
    Person,
    /// This bot, through a tool that knows its session.
    Bot(String),
    /// The owner's token with no person's proof: a bot, a script or an older app.
    Unknown,
}

impl AddedBy {
    pub(crate) fn person_or_unknown(by_person: bool) -> Self {
        if by_person {
            AddedBy::Person
        } else {
            AddedBy::Unknown
        }
    }
}

/// Run `insert` (which writes the agent row and returns its id) and limit the new row, or do
/// neither.
pub(crate) fn add_limited(
    conn: &Connection,
    owner: &str,
    by: &AddedBy,
    insert: impl FnOnce() -> rusqlite::Result<String>,
) -> rusqlite::Result<String> {
    team_store::atomically(conn, "new_bot_limits", || {
        let id = insert()?;
        limit_new_bot(conn, owner, &id, by)?;
        Ok(id)
    })
}

/// Tighten the agent row `bot_id`, just inserted, to what `by` may add.
fn limit_new_bot(conn: &Connection, owner: &str, bot_id: &str, by: &AddedBy) -> rusqlite::Result<()> {
    let adder = match by {
        AddedBy::Person => return Ok(()),
        AddedBy::Bot(id) => Some(id.as_str()),
        AddedBy::Unknown => None,
    };
    limit_config(conn, owner, bot_id, adder)?;
    limit_apps(conn, owner, bot_id, adder)?;
    copy_rules(conn, owner, bot_id, adder)?;
    crate::seat_caps::copy_to_new_bot(conn, owner, bot_id, adder)
}

fn parsed(raw: Option<String>) -> Value {
    raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn limit_config(conn: &Connection, owner: &str, bot_id: &str, adder: Option<&str>) -> rusqlite::Result<()> {
    let config_of = |id: &str| -> rusqlite::Result<Option<Value>> {
        conn.query_row("SELECT config FROM agents WHERE id = ?1 AND user_id = ?2", params![id, owner], |r| r.get(0)).optional().map(|c| c.map(parsed))
    };
    let mut config = config_of(bot_id)?.filter(Value::is_object).unwrap_or_else(|| json!({}));
    let adder_config = adder.map(config_of).transpose()?.flatten();

    let most = match &adder_config {
        Some(c) => crate::autonomy::envelope_in(c),
        None => "act_after_approval",
    };
    let mut changed = false;
    if crate::autonomy::envelope_rank(crate::autonomy::envelope_in(&config)) > crate::autonomy::envelope_rank(most) {
        config["envelope"] = json!(most);
        changed = true;
    }
    let limit = match &adder_config {
        Some(c) => crate::spend_limits::limit_in(c),
        None => lowest_spend_limit(conn, owner, bot_id)?,
    };
    if let Some(limit) = limit {
        if crate::spend_limits::limit_in(&config).map_or(true, |own| own > limit) {
            config["spendLimit"] = json!({ "monthlyUsd": limit });
            changed = true;
        }
    }
    if changed {
        conn.execute("UPDATE agents SET config = ?1 WHERE id = ?2 AND user_id = ?3", params![config.to_string(), bot_id, owner])?;
    }
    Ok(())
}

/// The lowest monthly limit among the owner's other bots, and those in Recently deleted, so
/// deleting the limited bot first changes nothing.
fn lowest_spend_limit(conn: &Connection, owner: &str, bot_id: &str) -> rusqlite::Result<Option<f64>> {
    let mut live = conn.prepare("SELECT config FROM agents WHERE user_id = ?1 AND id <> ?2")?;
    let mut configs: Vec<Value> = live.query_map(params![owner, bot_id], |r| r.get(0))?.map(|c| c.map(parsed)).collect::<rusqlite::Result<_>>()?;
    let mut trashed = conn.prepare("SELECT undo FROM trash_items WHERE owner_id = ?1 AND kind = 'bot'")?;
    for undo in trashed.query_map(params![owner], |r| r.get(0))? {
        for step in parsed(undo?).as_array().into_iter().flatten().filter(|s| s["table"] == "agents") {
            configs.push(parsed(step["row"]["config"].as_str().map(str::to_string)));
        }
    }
    Ok(configs.iter().filter_map(crate::spend_limits::limit_in).min_by(f64::total_cmp))
}

/// Carry over refusals and lower levels, app by app. Grant rows outlive their bot, so a deleted
/// bot's still count (`granted_by` names the owner when the agent row is gone).
fn limit_apps(conn: &Connection, owner: &str, bot_id: &str, adder: Option<&str>) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT g.bot_id, g.app_kind, g.app_ref
           FROM bot_app_grants g LEFT JOIN agents a ON a.id = g.bot_id
          WHERE g.bot_kind = 'agent' AND g.bot_id <> ?2 AND (?3 IS NULL OR g.bot_id = ?3)
            AND COALESCE(a.user_id, g.granted_by) = ?1",
    )?;
    let set: Vec<(String, String, String)> =
        stmt.query_map(params![owner, bot_id, adder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    for (other, app_kind, app_ref) in set {
        let Some(app_kind) = AppKind::parse(&app_kind) else { continue };
        let theirs = team_store::get_live_grant(conn, BotKind::Agent, &other, app_kind, &app_ref)?.map(|g| g.level);
        // Compare with what the new bot has so far, so the lowest of several wins and an app it
        // is already refused on is never opened.
        let now = match team_store::app_access(conn, owner, BotKind::Agent, bot_id, app_kind, &app_ref)? {
            AppAccess::Refused => continue,
            AppAccess::Level(level) => level,
            AppAccess::Open => GrantLevel::Full,
        };
        match theirs {
            Some(level) if level >= now => {}
            Some(level) => {
                team_store::upsert_grant(conn, BotKind::Agent, bot_id, app_kind, &app_ref, level, owner)?;
            }
            None => {
                // A removed grant is what refuses.
                team_store::upsert_grant(conn, BotKind::Agent, bot_id, app_kind, &app_ref, GrantLevel::Browser, owner)?;
                team_store::revoke_grant(conn, BotKind::Agent, bot_id, app_kind, &app_ref)?;
            }
        }
    }
    Ok(())
}

/// Copy the approval rules set on the adding bot (or on any of the owner's bots).
fn copy_rules(conn: &Connection, owner: &str, bot_id: &str, adder: Option<&str>) -> rusqlite::Result<()> {
    let to = BotKind::Agent.node_ref(bot_id);
    let from = adder.map(|id| BotKind::Agent.node_ref(id));
    conn.execute(
        "INSERT INTO approval_rules (id, org_id, owner_user_id, scope_kind, scope_ref, app_kind, app_ref, tool, field, op,
                                     value_json, unit_label, approver_kind, approver_user_id, enabled, created_by)
         SELECT 'arl_' || lower(hex(randomblob(16))), org_id, owner_user_id, 'bot', ?2, app_kind, app_ref, tool, field, op,
                value_json, unit_label, approver_kind, approver_user_id, 1, ?1
           FROM (SELECT DISTINCT org_id, owner_user_id, app_kind, app_ref, tool, field, op, value_json, unit_label, approver_kind, approver_user_id
                   FROM approval_rules
                  WHERE scope_kind = 'bot' AND enabled = 1 AND scope_ref LIKE 'b:%' AND scope_ref <> ?2
                    AND (owner_user_id = ?1 OR scope_ref IN (SELECT 'b:' || id FROM agents WHERE user_id = ?1))
                    AND (?3 IS NULL OR scope_ref = ?3))",
        params![owner, to, from],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = crate::db::DbHandle::new_memory().expect("migrated db").connect().expect("connect");
        for u in ["u1", "u2"] {
            conn.execute("INSERT OR IGNORE INTO users (id, email) VALUES (?1, ?1 || '@x.test')", params![u]).unwrap();
        }
        conn
    }

    fn insert(conn: &Connection, owner: &str, id: &str, config: Value) -> rusqlite::Result<String> {
        conn.execute(
            "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1, ?2, 'B', 'm', 'p', 1, ?3)",
            params![id, owner, config.to_string()],
        )?;
        Ok(id.to_string())
    }

    /// Add a bot and return its stored config.
    fn add(conn: &Connection, id: &str, config: Value, by: AddedBy) -> Value {
        add_limited(conn, "u1", &by, || insert(conn, "u1", id, config)).unwrap();
        conn.query_row("SELECT config FROM agents WHERE id = ?1", params![id], |r| r.get(0)).map(parsed).unwrap()
    }

    #[test]
    fn a_limited_bot_cannot_add_a_wider_one() {
        let conn = db();
        insert(&conn, "u1", "draft", json!({ "envelope": "draft", "spendLimit": { "monthlyUsd": 20 } })).unwrap();
        insert(&conn, "u2", "other", json!({ "spendLimit": { "monthlyUsd": 1 } })).unwrap();
        let wide = json!({ "isBot": true, "envelope": "act_within_scope", "spendLimit": { "monthlyUsd": 500 } });

        assert_eq!(add(&conn, "p", wide.clone(), AddedBy::Person), wide, "a person's bot is what they made it");
        let by_bot = add(&conn, "b", wide.clone(), AddedBy::Bot("draft".into()));
        assert_eq!((&by_bot["envelope"], by_bot["spendLimit"]["monthlyUsd"].as_f64()), (&json!("draft"), Some(20.0)));
        let unknown = add(&conn, "x", json!({ "isBot": true }), AddedBy::Unknown);
        assert_eq!((&unknown["envelope"], unknown["spendLimit"]["monthlyUsd"].as_f64()), (&json!("act_after_approval"), Some(20.0)));
        let tighter = json!({ "envelope": "read_only", "spendLimit": { "monthlyUsd": 5 } });
        assert_eq!(add(&conn, "t", tighter.clone(), AddedBy::Unknown), tighter, "never loosened");
    }

    #[test]
    fn a_bot_with_no_limits_adds_bots_with_no_limits() {
        let conn = db();
        insert(&conn, "u1", "main", json!({})).unwrap();
        insert(&conn, "u1", "limited", json!({ "envelope": "read_only", "spendLimit": { "monthlyUsd": 5 } })).unwrap();
        assert_eq!(add(&conn, "w", json!({ "isBot": true }), AddedBy::Bot("main".into())), json!({ "isBot": true }));
        // Somebody else's bot can't vouch for one of ours.
        insert(&conn, "u2", "theirs", json!({})).unwrap();
        assert_eq!(add(&conn, "z", json!({}), AddedBy::Bot("theirs".into()))["envelope"], "act_after_approval");
    }

    #[test]
    fn deleting_the_limited_bot_first_changes_nothing() {
        let conn = db();
        insert(&conn, "u1", "old", json!({ "spendLimit": { "monthlyUsd": 7 } })).unwrap();
        team_store::upsert_grant(&conn, BotKind::Agent, "old", AppKind::Connector, "stripe", GrantLevel::App, "u1").unwrap();
        team_store::revoke_grant(&conn, BotKind::Agent, "old", AppKind::Connector, "stripe").unwrap();
        let undo = crate::trash::take_tree(&conn, "agents", "id = ?1", params!["old"]).unwrap();
        crate::trash::put(&conn, crate::trash::Entry { kind: "bot".into(), id: "old".into(), owner: "u1".into(), name: "B".into(), undo, ..Default::default() }).unwrap();

        assert_eq!(add(&conn, "new", json!({}), AddedBy::Unknown)["spendLimit"]["monthlyUsd"].as_f64(), Some(7.0));
        assert_eq!(team_store::app_access(&conn, "u1", BotKind::Agent, "new", AppKind::Connector, "stripe").unwrap(), AppAccess::Refused);
    }

    #[test]
    fn app_limits_and_rules_carry_over() {
        let conn = db();
        let access = |bot: &str, app: &str| team_store::app_access(&conn, "u1", BotKind::Agent, bot, AppKind::Connector, app).unwrap();
        for bot in ["a", "b"] {
            insert(&conn, "u1", bot, json!({})).unwrap();
        }
        team_store::upsert_grant(&conn, BotKind::Agent, "a", AppKind::Connector, "gmail", GrantLevel::App, "u1").unwrap();
        team_store::upsert_grant(&conn, BotKind::Agent, "b", AppKind::Connector, "gmail", GrantLevel::Full, "u1").unwrap();
        team_store::upsert_grant(&conn, BotKind::Agent, "b", AppKind::Connector, "slack", GrantLevel::Browser, "u1").unwrap();
        conn.execute(
            "INSERT INTO approval_rules (id, owner_user_id, scope_kind, scope_ref, tool, op, approver_kind, created_by) VALUES ('arl_1', 'u1', 'bot', 'b:a', '*', 'always', 'owner', 'u1')",
            [],
        )
        .unwrap();
        let rules = |bot: &str| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM approval_rules WHERE scope_ref = 'b:' || ?1 AND enabled = 1", params![bot], |r| r.get(0)).unwrap()
        };

        add(&conn, "from-a", json!({}), AddedBy::Bot("a".into()));
        assert_eq!((access("from-a", "gmail"), access("from-a", "slack"), rules("from-a")), (AppAccess::Level(GrantLevel::App), AppAccess::Open, 1));
        add(&conn, "from-b", json!({}), AddedBy::Bot("b".into()));
        assert_eq!((access("from-b", "gmail"), rules("from-b")), (AppAccess::Open, 0));
        add(&conn, "unknown", json!({}), AddedBy::Unknown);
        assert_eq!((access("unknown", "gmail"), access("unknown", "slack")), (AppAccess::Level(GrantLevel::App), AppAccess::Level(GrantLevel::Browser)));
        assert_eq!(rules("unknown"), 1, "the same rule on two bots is copied once");
    }
}
