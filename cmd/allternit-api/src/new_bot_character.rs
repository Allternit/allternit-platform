//! The character a new bot gets when nobody picked a look.
//!
//! The pool, the rule and the test cases live in
//! `contracts/new-bot-character.json`, shared with web, iOS and Android.
//! An avatar somebody sent, Gizzi included, is never replaced, and rows that
//! already exist are never touched: only the paths that insert a new bot
//! (`POST /agents`, `persist_agent` and Factory's `ensure_bot`) call [`assign`].

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;
use tracing::{debug, warn};

const CONTRACT: &str = include_str!("../../../contracts/new-bot-character.json");

/// The A:// bot keeps its own orb.
const PRIMARY_TEMPLATE: &str = "primary-a";
/// The web's default accent (`DEFAULT_ACCENT` in avatar-config.ts).
const DEFAULT_ACCENT: &str = "#B08D6E";

#[derive(Debug, Deserialize)]
pub(crate) struct Character {
    pub id: String,
    #[serde(rename = "sheetUrl")]
    pub sheet_url: String,
}

#[derive(Deserialize)]
struct Contract {
    pool: Vec<Character>,
}

fn pool() -> &'static [Character] {
    static POOL: OnceLock<Vec<Character>> = OnceLock::new();
    POOL.get_or_init(|| {
        serde_json::from_str::<Contract>(CONTRACT)
            .expect("contracts/new-bot-character.json is valid")
            .pool
    })
}

/// Compared by path ending, so `https://host/avatar-packs/...` counts too.
fn wears(sprite_url: &str, character: &Character) -> bool {
    let path = sprite_url.split(['?', '#']).next().unwrap_or(sprite_url);
    path.ends_with(character.sheet_url.as_str())
}

/// The character worn by the fewest bots; ties go to the earliest in the pool.
/// `preferred` (a template's look) wins only when it is among the least worn.
/// `None` only for an empty pool.
pub(crate) fn pick(worn: &[String], preferred: Option<&str>) -> Option<&'static Character> {
    let counted: Vec<(usize, &'static Character)> = pool()
        .iter()
        .map(|c| (worn.iter().filter(|url| wears(url, c)).count(), c))
        .collect();
    let fewest = counted.iter().map(|(n, _)| *n).min()?;
    let mut least_worn = counted.into_iter().filter(|(n, _)| *n == fewest).map(|(_, c)| c);
    let first = least_worn.next()?;
    match preferred {
        Some(url) if !wears(url, first) => Some(least_worn.find(|c| wears(url, c)).unwrap_or(first)),
        _ => Some(first),
    }
}

/// What the web saves for a pack character (`buildAvatarConfigFromEditor`,
/// "packs"), plus `assigned`: nobody chose it, so a vendor's own look still wins.
pub(crate) fn avatar_json(character: &Character, accent: &str) -> Value {
    json!({
        "type": "mascot",
        "mascotTemplate": "pet",
        "colors": { "primary": accent, "secondary": "#ffffff", "glow": accent },
        "pet": {
            "spriteUrl": character.sheet_url,
            "frameWidth": 192,
            "frameHeight": 208,
            "columns": 8,
            "rows": 9,
        },
        "assigned": true,
    })
}

pub(crate) fn is_subagent(agent_type: Option<&str>, mode: Option<&str>, parent_agent_id: Option<&str>) -> bool {
    matches!(agent_type, Some("subagent" | "sub-agent"))
        || mode == Some("subagent")
        || parent_agent_id.is_some_and(|p| !p.trim().is_empty())
}

/// Sheets worn by the owner's live bots. `config.avatar` wins over the
/// `avatar` column, as it does in the apps.
fn worn_sheets(conn: &Connection, owner: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT config, avatar FROM agents
         WHERE user_id = ?1 AND COALESCE(status, '') <> 'archived'
           AND (is_bot = 1
                OR json_extract(CASE WHEN json_valid(config) THEN config END, '$.isBot') = 1)",
    )?;
    let rows = stmt.query_map(params![owner], |row| {
        Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let parse = |text: Option<String>| text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let mut worn = Vec::new();
    for row in rows {
        let (config, column) = row?;
        let avatar = parse(config)
            .and_then(|c| c.get("avatar").filter(|a| !a.is_null()).cloned())
            .or_else(|| parse(column));
        if let Some(url) = avatar.as_ref().and_then(|a| a.pointer("/pet/spriteUrl")).and_then(Value::as_str) {
            worn.push(url.to_string());
        }
    }
    Ok(worn)
}

/// Give a bot that is about to be inserted a character, in both places the
/// apps read: the `avatar` column (a JSON string) and `config.avatar`. Does
/// nothing for a non-bot, a subagent, the A:// bot, or when an avatar was sent.
/// Never fails: with an unreadable roster it picks at random.
pub(crate) fn assign(
    conn: &Connection,
    owner: &str,
    is_bot: bool,
    subagent: bool,
    avatar: &mut Option<String>,
    config: &mut Option<Value>,
) {
    let field = |key: &str| config.as_ref().and_then(|c| c.get(key)).filter(|v| !v.is_null());
    let is_bot = is_bot || field("isBot").and_then(Value::as_bool) == Some(true);
    let sent = avatar.as_deref().is_some_and(|a| !a.trim().is_empty()) || field("avatar").is_some();
    if !is_bot || subagent || sent || field("templateId").and_then(Value::as_str) == Some(PRIMARY_TEMPLATE) {
        return;
    }
    let accent = field("botProfile")
        .and_then(|p| p.get("accentColor"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .unwrap_or(DEFAULT_ACCENT)
        .to_string();

    let picked = match worn_sheets(conn, owner) {
        Ok(worn) => pick(&worn, None),
        Err(e) => {
            // Always taking the first would make every such bot the same one.
            warn!("new bot character: roster unreadable, picking at random: {}", e);
            let pool = pool();
            let seed = uuid::Uuid::new_v4().as_u128() % pool.len().max(1) as u128;
            pool.get(seed as usize)
        }
    };
    let Some(character) = picked else { return };
    let look = avatar_json(character, &accent);
    let Some(map) = config.get_or_insert_with(|| json!({})).as_object_mut() else { return };
    debug!("new bot character: {}", character.id);
    *avatar = Some(look.to_string());
    map.insert("avatar".to_string(), look);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_routes::{agent_router, create_agent_json};
    use crate::beta_session_routes::tests as beta_test;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::Router;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[derive(Deserialize)]
    struct Case {
        name: String,
        worn: Vec<String>,
        preferred: Option<String>,
        expect: String,
    }

    #[test]
    fn picks_what_every_contract_case_expects() {
        let contract: Value = serde_json::from_str(CONTRACT).unwrap();
        let cases: Vec<Case> = serde_json::from_value(contract["cases"].clone()).unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let got = pick(&case.worn, case.preferred.as_deref()).unwrap();
            assert_eq!(got.id, case.expect, "{}", case.name);
        }
    }

    #[test]
    fn an_unreadable_roster_still_gives_a_character() {
        // No `agents` table at all.
        let conn = Connection::open_in_memory().unwrap();
        let (mut avatar, mut config) = (None, Some(json!({ "isBot": true })));
        assign(&conn, "user-a", true, false, &mut avatar, &mut config);
        let column: Value = serde_json::from_str(&avatar.unwrap()).unwrap();
        assert_eq!(column["assigned"], true);
        assert_eq!(config.unwrap()["avatar"], column);
    }

    fn bot_body(name: &str) -> Value {
        json!({
            "name": name,
            "description": "A bot used by route tests",
            "type": "worker",
            "model": "kimi-k2",
            "provider": "allternit",
            "harness_config": { "mode": "local" },
            "enabled_modes": ["chat"],
            "trust_tier": "standard",
            "is_bot": true,
        })
    }

    async fn call(router: &Router, method: &str, path: &str, body: &Value, user: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .extension(beta_test::test_user(user))
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// Create through the route, then read the stored agent back.
    async fn create(router: &Router, body: &Value, user: &str) -> Value {
        let (status, created) = call(router, "POST", "/agents", body, user).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["agent"]["id"].as_str().unwrap();
        let (status, got) = call(router, "GET", &format!("/agents/{id}"), &json!({}), user).await;
        assert_eq!(status, StatusCode::OK, "{got}");
        got["agent"].clone()
    }

    fn sheet(agent: &Value) -> &str {
        agent["config"]["avatar"]["pet"]["spriteUrl"].as_str().unwrap_or_default()
    }

    const GOLDIE: &str = "/avatar-packs/gizzi-youtube/goldie-sheet.webp";
    const RIMRAF: &str = "/avatar-packs/gizzi-youtube/rimraf-sheet.webp";

    #[tokio::test]
    async fn new_bots_without_an_avatar_get_different_characters() {
        let temp = beta_test::temp_dir("new-bot-character");
        let state = beta_test::test_app_state(&temp).await;
        let router = agent_router().with_state(state.clone());

        let mut body = bot_body("First Bot");
        body["bot_profile"] = json!({ "displayName": "First", "accentColor": "#112233" });
        let first = create(&router, &body, "user-a").await;
        let look = json!({
            "type": "mascot",
            "mascotTemplate": "pet",
            "colors": { "primary": "#112233", "secondary": "#ffffff", "glow": "#112233" },
            "pet": { "spriteUrl": GOLDIE, "frameWidth": 192, "frameHeight": 208, "columns": 8, "rows": 9 },
            "assigned": true,
        });
        assert_eq!(first["config"]["avatar"], look);
        assert_eq!(first["config"]["botProfile"]["displayName"], "First");
        // The column holds the same look as a JSON string.
        let column: Value = serde_json::from_str(first["avatar"].as_str().unwrap()).unwrap();
        assert_eq!(column, look);

        let second = create(&router, &bot_body("Second Bot"), "user-a").await;
        assert_eq!(sheet(&second), RIMRAF);

        // An archived bot no longer holds its character.
        state
            .db
            .connect()
            .unwrap()
            .execute("UPDATE agents SET status = 'archived' WHERE id = ?1", params![first["id"].as_str().unwrap()])
            .unwrap();
        let third = create(&router, &bot_body("Third Bot"), "user-a").await;
        assert_eq!(sheet(&third), GOLDIE);
    }

    #[tokio::test]
    async fn a_sent_gizzi_avatar_is_kept() {
        let temp = beta_test::temp_dir("new-bot-character-gizzi");
        let state = beta_test::test_app_state(&temp).await;
        let router = agent_router().with_state(state);

        let gizzi = json!({ "type": "mascot", "mascotTemplate": "gizzi", "currentEmotion": "pleased" });
        let mut body = bot_body("Gizzi Bot");
        body["avatar"] = json!(gizzi.to_string());
        body["config"] = json!({ "avatar": gizzi });
        let agent = create(&router, &body, "user-a").await;
        assert_eq!(agent["avatar"], json!(gizzi.to_string()));
        assert_eq!(agent["config"]["avatar"], gizzi);

        // Sent in config only: the column stays empty, as before.
        let mut body = bot_body("Config Gizzi Bot");
        body["config"] = json!({ "avatar": gizzi });
        let agent = create(&router, &body, "user-a").await;
        assert!(agent["avatar"].is_null(), "{agent}");
        assert_eq!(agent["config"]["avatar"], gizzi);
    }

    #[tokio::test]
    async fn another_users_bots_do_not_count() {
        let temp = beta_test::temp_dir("new-bot-character-owner");
        let state = beta_test::test_app_state(&temp).await;
        let router = agent_router().with_state(state);

        assert_eq!(sheet(&create(&router, &bot_body("Bot Of A"), "user-a").await), GOLDIE);
        assert_eq!(sheet(&create(&router, &bot_body("Bot Of B"), "user-b").await), GOLDIE);
    }

    #[tokio::test]
    async fn non_bots_subagents_the_primary_bot_and_vendor_bots_get_none() {
        let temp = beta_test::temp_dir("new-bot-character-none");
        let state = beta_test::test_app_state(&temp).await;
        let router = agent_router().with_state(state.clone());

        let mut plain = bot_body("Plain Agent");
        plain["is_bot"] = json!(false);
        let mut subagent = bot_body("Sub Agent");
        subagent["mode"] = json!("subagent");
        let mut primary = bot_body("Primary Bot");
        primary["config"] = json!({ "templateId": "primary-a" });
        for body in [plain, subagent, primary] {
            let agent = create(&router, &body, "user-a").await;
            assert!(agent["avatar"].is_null(), "{agent}");
            assert!(agent["config"].get("avatar").is_none(), "{agent}");
        }

        // The gateway's vendor bots opt out, even when the vendor has no avatar.
        let mut vendor = bot_body("Vendor Bot");
        vendor["avatar"] = Value::Null;
        let (status, created) = create_agent_json(state, beta_test::test_user("user-a"), vendor, crate::new_bot_limits::AddedBy::Unknown, false).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["agent"]["id"].as_str().unwrap();
        let (_, got) = call(&router, "GET", &format!("/agents/{id}"), &json!({}), "user-a").await;
        assert!(got["agent"]["avatar"].is_null(), "{got}");
        assert!(got["agent"]["config"].get("avatar").is_none(), "{got}");
    }
}
