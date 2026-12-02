//! `GET/PUT /channels/card-prefs` (served as `/api/v1/channels/card-prefs`): the owner's
//! per-provider answer-card preference, `rich` (native card) or `text` (plain). Contract:
//! `handoffs/openui-channels-2026-12-01/CONTRACT.md` §8. The prefs are server state in
//! `runtime_settings` (see [`crate::channel_cards::card_prefs`]), not per device.
//!
//! The route is `/channels/:provider` (one param segment) and answers 404 for any name but
//! `card-prefs`. A literal `/channels/card-prefs` would sit beside `/channels/:provider/targets`
//! and `/channels/:provider/start` in `channel_start`, and axum 0.7's router refuses a static
//! segment next to a param one at build time. It sits behind the same auth layer as those routes
//! (`Extension<AuthUser>`): a caller only ever reads and writes its own prefs.

use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::answer_contract::{CardPref, ChannelCardPrefs, ChannelProvider};
use crate::auth::AuthUser;
use crate::AppState;

const ROUTE_NAME: &str = "card-prefs";

pub fn channel_card_prefs_router() -> Router<Arc<AppState>> {
    Router::new().route("/channels/:provider", get(get_h).put(put_h))
}

/// The map a PUT body means: known providers only, `text` is text, anything else (a bad value,
/// `null`, a number) is `rich`, the default. A body that is not an object is an empty map.
pub fn prefs_from_body(body: &Value) -> ChannelCardPrefs {
    let mut prefs = ChannelCardPrefs::new();
    for (key, value) in body.as_object().into_iter().flatten() {
        let Some(provider) = ChannelProvider::parse(key) else {
            continue;
        };
        let pref = if value.as_str() == Some("text") {
            CardPref::Text
        } else {
            CardPref::Rich
        };
        prefs.insert(provider, pref);
    }
    prefs
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response()
}

async fn get_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(name): Path<String>,
) -> Response {
    if name != ROUTE_NAME {
        return not_found();
    }
    let Ok(conn) = state.db.connect() else {
        return internal();
    };
    Json(crate::channel_cards::card_prefs(&conn, &user.user_id)).into_response()
}

async fn put_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if name != ROUTE_NAME {
        return not_found();
    }
    let Ok(conn) = state.db.connect() else {
        return internal();
    };
    let prefs = prefs_from_body(&body);
    if crate::channel_cards::save_card_prefs(&conn, &user.user_id, &prefs).is_err() {
        return internal();
    }
    Json(crate::channel_cards::card_prefs(&conn, &user.user_id)).into_response()
}

fn internal() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "internal_error" })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_with_no_entry_is_rich_and_text_is_kept() {
        let prefs = prefs_from_body(&json!({ "slack": "text", "teams": "rich" }));
        assert_eq!(
            crate::answer_contract::card_pref(&prefs, ChannelProvider::Slack),
            CardPref::Text
        );
        assert_eq!(
            crate::answer_contract::card_pref(&prefs, ChannelProvider::Teams),
            CardPref::Rich
        );
        assert_eq!(
            crate::answer_contract::card_pref(&prefs, ChannelProvider::Telegram),
            CardPref::Rich,
            "missing = rich"
        );
        assert!(prefs_from_body(&json!(null)).is_empty());
    }

    #[test]
    fn a_bad_value_is_rich_and_unknown_providers_are_dropped() {
        let prefs = prefs_from_body(
            &json!({ "slack": "fancy", "discord": 3, "whatsapp": null, "myspace": "text" }),
        );
        for p in [
            ChannelProvider::Slack,
            ChannelProvider::Discord,
            ChannelProvider::Whatsapp,
        ] {
            assert_eq!(crate::answer_contract::card_pref(&prefs, p), CardPref::Rich);
        }
        assert_eq!(prefs.len(), 3, "no entry for an unknown provider");
    }

    #[tokio::test]
    async fn the_saved_map_round_trips_and_defaults_to_empty() {
        let dir =
            std::env::temp_dir().join(format!("allternit-cardprefs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let conn = st.db.connect().unwrap();
        assert!(
            crate::channel_cards::card_prefs(&conn, "u1").is_empty(),
            "default: nothing stored, every provider rich"
        );
        crate::channel_cards::save_card_prefs(
            &conn,
            "u1",
            &prefs_from_body(&json!({ "slack": "text", "teams": "bogus" })),
        )
        .unwrap();
        let got = crate::channel_cards::card_prefs(&conn, "u1");
        assert_eq!(
            serde_json::to_value(&got).unwrap(),
            json!({ "slack": "text", "teams": "rich" })
        );
        assert!(
            crate::channel_cards::card_prefs(&conn, "u2").is_empty(),
            "prefs are per owner"
        );
    }
}
