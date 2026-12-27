//! Who gave the order for a job (`docs/contracts/CONTRACT-job-facts.md`).
//!
//! The answer comes from the request's credential, or from what the server
//! already knows (the bot whose session made a tool call, the routine that
//! ran). It never comes from a request body or an order header, so a bot can't
//! sign its work as a person's.
//!
//! The code that knows the caller wraps the start in [`scope`]; the places that
//! store a job (`thread_routes::create`, the coordinator's plan, the Factory
//! proxy) read [`current`]. A start nobody wrapped is stored as not recorded.
//! A spawned task does not inherit the scope: carry the value and wrap again.

use std::future::Future;

use allternit_authority::CallerKind;
use axum::http::HeaderMap;
use rusqlite::params;

pub use allternit_factory_engine::core::order::{OrderKind, OrderedBy, ORDER_HEADER};

use crate::auth::AuthUser;
use crate::authority::routes::machine_marker;
use crate::db::DbHandle;
use crate::enterprise_auth::CredentialContext;
use crate::mcp_board_tools::Caller;
use crate::AppState;

tokio::task_local! {
    static ORDER: OrderedBy;
}

/// Run `fut` with `order` as the source of every job it starts.
pub async fn scope<F: Future>(order: OrderedBy, fut: F) -> F::Output {
    ORDER.scope(order, fut).await
}

/// The order this task is working on; unknown outside a [`scope`].
pub fn current() -> OrderedBy {
    ORDER.try_with(Clone::clone).unwrap_or_default()
}

/// [`current`], or `fallback` when nobody upstream named the order.
pub fn current_or(fallback: OrderedBy) -> OrderedBy {
    let order = current();
    if order == OrderedBy::default() {
        fallback
    } else {
        order
    }
}

/// The column value: NULL when there is nothing to record.
pub fn to_stored(order: &OrderedBy) -> Option<String> {
    (*order != OrderedBy::default()).then(|| serde_json::to_string(order).ok()).flatten()
}

/// The column value read back. NULL, or a value that does not parse, is unknown.
pub fn from_stored(raw: Option<&str>) -> OrderedBy {
    raw.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// The person `user_id`, acting themselves or through something they set up.
pub fn person(db: &DbHandle, user_id: &str, via: Option<&str>) -> OrderedBy {
    let name = lookup(db, "SELECT name FROM users WHERE id = ?1", params![user_id]);
    OrderedBy { kind: OrderKind::Person, id: Some(user_id.to_string()), name, via: via.map(str::to_string) }
}

/// One of `owner`'s bots. An id that is not theirs is still a bot, without a name or id.
pub fn bot(db: &DbHandle, owner: &str, bot_id: &str, via: Option<&str>) -> OrderedBy {
    let id = lookup(db, "SELECT id FROM agents WHERE id = ?1 AND user_id = ?2", params![bot_id, owner]);
    let name = lookup(
        db,
        "SELECT COALESCE(json_extract(config, '$.botProfile.displayName'), name) FROM agents WHERE id = ?1 AND user_id = ?2",
        params![bot_id, owner],
    );
    OrderedBy { kind: OrderKind::Bot, id, name, via: via.map(str::to_string) }
}

fn lookup(db: &DbHandle, sql: &str, args: &[&dyn rusqlite::ToSql]) -> Option<String> {
    let conn = db.connect().ok()?;
    let found = conn.query_row(sql, args, |r| r.get::<_, Option<String>>(0)).ok()?;
    found.filter(|s| !s.trim().is_empty())
}

/// Who a request comes from, by its credential. `via` is how a person or a bot
/// gives orders on this route.
///
/// - A vendor-bot key, or the header the runtime puts on a bot's own calls: that bot.
/// - Any other run or worker credential: a bot nobody can name.
/// - An API key, access token or MCP client: an outside app; which person or
///   bot is behind it is not known.
/// - A person's session (web, phone, or a request the Desktop window marked): that person.
/// - Anything else, such as the runtime token Desktop and gizzi share: unknown.
pub async fn from_request(state: &AppState, headers: &HeaderMap, user: &AuthUser, credential: Option<&CredentialContext>, via: Option<&str>) -> OrderedBy {
    if let Caller::Bot(id) = Caller::from_request(headers, credential) {
        return bot(&state.db, &user.user_id, &id, via);
    }
    match machine_marker(headers, credential.is_some(), &user.user_id) {
        Some((CallerKind::Run, _)) => {
            return OrderedBy { kind: OrderKind::Bot, via: via.map(str::to_string), ..Default::default() };
        }
        // allternit-api calling itself: whoever asked for it is not on the request.
        Some(_) if credential.is_none() && !is_outside_app(headers) => return OrderedBy::default(),
        Some(_) => return OrderedBy::unknown_via("outside_app"),
        None => {}
    }
    match crate::subscription_routes::person_proof(state, headers, &user.user_id).await {
        Ok(_) => {
            let mut order = person(&state.db, &user.user_id, via);
            if let Some(name) = user.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                order.name = Some(name.to_string());
            }
            order
        }
        Err(_) => OrderedBy::default(),
    }
}

/// An access token or an MCP client, told apart from the internal service token.
fn is_outside_app(headers: &HeaderMap) -> bool {
    let access_token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|t| t.trim().starts_with("at-"));
    access_token || headers.contains_key(crate::mcp_edge_relay::CLIENT_HEADER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn setup(tag: &str) -> std::sync::Arc<AppState> {
        let dir = std::env::temp_dir().join(format!("allternit-order-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = crate::test_helpers::app_state(&dir).await;
        let c = state.db.connect().unwrap();
        c.execute("INSERT INTO users (id, email, name) VALUES ('user-a', 'ann@x.test', 'Ann')", []).unwrap();
        for (id, owner) in [("bot-mia", "user-a"), ("bot-other", "user-b")] {
            c.execute(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES (?1, ?2, 'mia', 'm', 'p', 1, '{\"botProfile\":{\"displayName\":\"Mia\"}}')",
                params![id, owner],
            )
            .unwrap();
        }
        state
    }

    fn ann() -> AuthUser {
        AuthUser { user_id: "user-a".into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs.iter().map(|(k, v)| (axum::http::HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    #[tokio::test]
    async fn the_credential_decides_and_a_bot_never_reads_as_a_person() {
        let state = setup("credential").await;
        let proof = crate::subscription_routes::test_desktop_proof();
        let person_claim = json!({ "kind": "person", "id": "user-a", "name": "Ann", "via": "chat" }).to_string();
        let of = |pairs: Vec<(&'static str, String)>, key: Option<CredentialContext>| {
            let state = state.clone();
            async move {
                let h = headers(&pairs.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>());
                serde_json::to_value(from_request(&state, &h, &ann(), key.as_ref(), Some("chat")).await).unwrap()
            }
        };
        let person = json!({ "kind": "person", "id": "user-a", "name": "Ann", "via": "chat" });
        let mia = json!({ "kind": "bot", "id": "bot-mia", "name": "Mia", "via": "chat" });
        let nobody = json!({ "kind": "unknown", "id": null, "name": null, "via": null });
        let outside = json!({ "kind": "unknown", "id": null, "name": null, "via": "outside_app" });

        assert_eq!(of(vec![("x-allternit-human-proof", proof.clone())], None).await, person);
        // The bot also holds the person's proof and sends an order header: still the bot.
        assert_eq!(
            of(vec![("x-allternit-agent-id", "bot-mia".into()), ("x-allternit-human-proof", proof), (ORDER_HEADER, person_claim.clone())], None).await,
            mia
        );
        // Naming someone else's bot gives away nothing about it.
        assert_eq!(of(vec![("x-allternit-agent-id", "bot-other".into())], None).await, json!({ "kind": "bot", "id": null, "name": null, "via": "chat" }));
        assert_eq!(of(vec![("authorization", "Bearer atok_1".into())], None).await["kind"], "bot");

        let key = |scope: &str| Some(CredentialContext { credential_id: "k1".into(), kind: "access_token", scopes: vec![scope.into()] });
        assert_eq!(of(vec![], key("vendor-bot:bot-mia")).await, mia);
        assert_eq!(of(vec![], key("*")).await, outside);
        assert_eq!(of(vec![("authorization", "Bearer at-1".into())], None).await, outside);
        // The token Desktop and gizzi share proves nobody, whatever the header claims.
        assert_eq!(of(vec![("authorization", "Bearer rt-1".into()), (ORDER_HEADER, person_claim)], None).await, nobody);
        assert_eq!(of(vec![("x-allternit-internal-token", "t".into())], None).await, nobody);
    }

    #[tokio::test]
    async fn a_scope_covers_its_own_work_and_nothing_after_it() {
        let order = OrderedBy::unknown_via("phone");
        assert_eq!(scope(order.clone(), async { current() }).await, order);
        assert_eq!(scope(order.clone(), async { current_or(OrderedBy::unknown_via("outside_app")) }).await, order);
        assert_eq!(current(), OrderedBy::default());
        assert_eq!(current_or(order.clone()), order);
        assert_eq!((to_stored(&OrderedBy::default()), from_stored(None), from_stored(Some("not json"))), (None, OrderedBy::default(), OrderedBy::default()));
        assert_eq!(from_stored(to_stored(&order).as_deref()), order);
    }
}
