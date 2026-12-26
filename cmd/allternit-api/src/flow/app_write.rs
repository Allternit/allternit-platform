//! One app action a person approved: an email, a post, any tool that changes something
//! (contract sections 4.3 and 5).
//!
//! `effects.rs` is the only caller of [`run`] and has claimed the effect. The approval is the yes,
//! so nothing here asks again, in this or any other inbox. The team map and the person's own
//! blocks can still refuse. What an app says decides how it ended:
//! - it was never reached: `NotStarted`, and the same yes may be used again;
//! - it said no: `Failed`;
//! - no answer, or one that doesn't tell (a timeout, a 5xx): `Unknown`, never tried again.

use super::driver::{curated_call, find_app, take, tool_output, App};
use super::errors::FlowError;
use super::phone::Sent;
use super::store::Result;
use crate::connector_routes as connectors;
use crate::db::DbHandle;
use crate::mail_connector_bridge as mail;
use crate::mcp_apps::{allow_private_hosts, Connector};
use crate::mcp_user_proxy as proxy;
use crate::open_connector_proxy as sidecar;
use crate::team_store::AppKind;
use crate::tool_policy_routes::{load_user_tool_policies, normalize_tool_id, ToolPolicyValue};
use crate::AppState;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::sync::Arc;

const SIGN_IN: &str = "sign_in";
const UNREACHED: &str = "unreached";
const MESSAGE_MAX: usize = 500;

fn failed(message: impl Into<String>) -> Sent {
    let message: String = message.into();
    Sent::Failed {
        code: "step_failed",
        message: message.chars().take(MESSAGE_MAX).collect(),
    }
}

fn sent(output: Value) -> Sent {
    Sent::Sent {
        external_ref: None,
        result: json!({ "output": output }),
    }
}

fn not_started(reason: &'static str) -> Sent {
    Sent::NotStarted { reason }
}

/// The app as the screen names it, "Gmail (mia@example.com)", and the account it works for. The
/// account is part of what is approved: another default after the yes must not send as someone else.
pub fn sender(db: &DbHandle, owner: &str, id: &str) -> Result<(String, Option<Value>)> {
    let conn = db.connect()?;
    let own_server: Option<String> = conn
        .query_row(
            "SELECT name FROM mcp_connectors WHERE id = ?1 AND user_id = ?2",
            params![id, owner],
            |r| r.get(0),
        )
        .optional()?;
    let name = own_server
        .or_else(|| connectors::connector_name(id))
        .unwrap_or_else(|| id.to_string());
    let accounts = connectors::load_accounts(&conn, id, owner)?;
    let Ok(Some(account)) = connectors::pick_account(&accounts, None, None) else {
        return Ok((name, None));
    };
    let label = if account.account.is_empty() {
        name
    } else {
        format!("{name} ({})", account.display())
    };
    Ok((
        label,
        Some(json!({ "id": account.id, "name": account.account })),
    ))
}

/// Why this person's rules don't let the action happen at all. Reads only: unlike the gate of a
/// chat turn it opens no ask for anybody.
fn blocked(
    db: &DbHandle,
    owner: &str,
    ids: &[&str],
    tool: &str,
    args: &Value,
) -> Result<Option<&'static str>> {
    let conn = db.connect()?;
    let policies = load_user_tool_policies(&conn, owner)?;
    for id in ids {
        for kind in ["connectors", "mcps"] {
            let app = format!("{kind}:{id}");
            let tool = normalize_tool_id(&app, tool);
            if policies.iter().any(|p| {
                p.policy == ToolPolicyValue::Block && p.owner_id == app && p.tool_id == tool
            }) {
                return Ok(Some("You blocked this app action, so nothing was done."));
            }
        }
        // An app step acts as the person, not as a bot. A rule that names the person as the
        // approver is met by the approval itself.
        let rules = crate::team_rules::preview_call(
            &conn,
            owner,
            None,
            AppKind::Connector,
            id,
            tool,
            false,
            args,
        )?;
        if rules.denied.is_some() || rules.matches.iter().any(|(_, who)| who != owner) {
            return Ok(Some(
                "Your team's rules need someone else's OK for this, so a task can't do it. \
                 Nothing was done.",
            ));
        }
    }
    Ok(None)
}

/// Before the person is asked.
pub async fn allowed(state: &Arc<AppState>, owner: &str, action: &Value) -> Result<()> {
    let (id, tool) = names(action);
    let app = find_app(state, owner, id).await;
    let mut why =
        blocked(&state.db, owner, &ids(id, &app), tool, &action["args"])?.map(String::from);
    let gated = mail::service(id).filter(|_| why.is_none() && matches!(app, App::Service));
    if let Some(service) = gated {
        let bare = tool.rsplit('.').next().unwrap_or_default();
        let account = action["account"]["id"].as_str();
        let access = mail::task_access(
            &state.db,
            owner,
            service,
            bare,
            &action["args"],
            account,
            false,
        );
        why = access.await.err().map(|e| e.message);
    }
    match why {
        None => Ok(()),
        Some(message) => Err(FlowError {
            message,
            ..FlowError::new("step_failed")
        }),
    }
}

fn names(action: &Value) -> (&str, &str) {
    let name = |key: &str| action[key].as_str().unwrap_or_default();
    (name("connectorId"), name("tool"))
}

/// Rules may name the app or the server behind it.
fn ids<'a>(id: &'a str, app: &'a App) -> Vec<&'a str> {
    match app {
        App::Mcp(server) if server.id != id => vec![id, server.id.as_str()],
        _ => vec![id],
    }
}

/// Do exactly `action` (`{type: "app", connectorId, tool, args, account?}`), once.
pub async fn run(state: &Arc<AppState>, owner: &str, action: &Value) -> Sent {
    let (id, tool) = names(action);
    let args = action["args"].clone();
    let app = find_app(state, owner, id).await;
    match blocked(&state.db, owner, &ids(id, &app), tool, &args) {
        Ok(None) => {}
        Ok(Some(why)) => return failed(why),
        Err(_) => return not_started(UNREACHED),
    }
    match sender(&state.db, owner, id) {
        Ok((_, now)) if now.as_ref() == action.get("account") => {}
        Ok(_) => {
            return Sent::Failed {
                code: "approval_changed",
                message: "This app now uses another account than the one you said yes to. \
                          Nothing was sent."
                    .into(),
            }
        }
        Err(_) => return not_started(UNREACHED),
    }
    let account = action["account"]["id"].as_str();
    match app {
        App::Mcp(server) => by_server(state, owner, &server, tool, args).await,
        App::Curated => {
            let body = json!({ "tool": tool, "input": args, "connection_id": account });
            match curated_call(state, owner, id, body).await {
                Ok((_, answer)) => curated_ended(answer),
                Err(e) => failed(e),
            }
        }
        App::Service => by_service(state, owner, id, account, tool, args).await,
    }
}

async fn by_server(
    state: &Arc<AppState>,
    owner: &str,
    server: &Connector,
    tool: &str,
    args: Value,
) -> Sent {
    let (answer, handed_over) =
        proxy::call_approved(state, owner, server, tool, args, allow_private_hosts()).await;
    match answer {
        Ok(result) => match tool_output(result) {
            Ok(output) => sent(output),
            Err((_, message)) => failed(format!("The app said no: {message}")),
        },
        Err(e) if !handed_over => match e.code {
            "connector_unauthorized" => not_started(SIGN_IN),
            "connector_timeout"
            | "connector_unreachable"
            | "connector_unavailable"
            | "connector_http_error" => not_started(UNREACHED),
            _ => failed(e.message),
        },
        // An error in the protocol's own form is the server's answer to this very call.
        Err(e) if e.code == "connector_error" => failed(e.message),
        Err(e) if e.code == "connector_unauthorized" => failed(RECONNECT),
        Err(_) => Sent::Unknown,
    }
}

const RECONNECT: &str = "The app refused the sign-in. Connect it again, then try again.";

/// How a request through one of our own connections ended (`connector_routes::execute_connector`).
fn curated_ended(mut answer: Value) -> Sent {
    let words = |v: &Value| v["message"].as_str().unwrap_or_default().to_string();
    match answer["error"].as_str() {
        None => {}
        // The provider was asked. Only a connection that was never made is certain.
        Some("provider_request_failed") if answer["not_sent"] == json!(true) => {
            return not_started(UNREACHED)
        }
        Some("provider_request_failed") => return Sent::Unknown,
        Some("execute_needs_tool_or_path" | "managed_use_mcp") => return failed(words(&answer)),
        // Everything else is about the account, from before the request was made.
        Some(_) => return not_started(SIGN_IN),
    }
    match answer["provider_status"].as_u64() {
        Some(200..=299) => sent(take(&mut answer, "result")),
        Some(401) => failed(RECONNECT),
        Some(status @ 400..=499) if status != 408 => failed(format!(
            "The app said no ({status}): {}",
            words(&answer["result"])
        )),
        _ => Sent::Unknown,
    }
}

async fn by_service(
    state: &Arc<AppState>,
    owner: &str,
    id: &str,
    account: Option<&str>,
    tool: &str,
    args: Value,
) -> Sent {
    let provider = match sidecar::get_provider(id).await {
        Ok(provider) => provider,
        Err(e) if e.status == 404 => return failed("This app isn't available any more."),
        Err(_) => return not_started(UNREACHED),
    };
    let Ok(name) = connectors::resolve_action_id(id, &sidecar::sidecar_id(id), tool, &provider)
    else {
        return failed(format!("There is no {tool} in this app."));
    };
    let answer = if let Some(service) = mail::service(id) {
        let bare = name.rsplit('.').next().unwrap_or_default();
        let access = mail::task_access(&state.db, owner, service, bare, &args, account, false);
        let (alias, wait) = match access.await {
            Ok(access) => access,
            Err(e) if e.status.is_server_error() => return not_started(UNREACHED),
            Err(e) if e.code == "account_not_found" => return not_started(SIGN_IN),
            Err(e) => return failed(e.message),
        };
        let answer = sidecar::execute_within(&name, &alias, args, wait).await;
        // Mail can go out although the answer is an error: only a clear no counts as one.
        if mail::Ended::of(&answer) == mail::Ended::Unclear {
            return Sent::Unknown;
        }
        answer
    } else {
        let Ok(alias) = connectors::sidecar_alias(&state.db, owner, id, account, None).await else {
            return not_started(SIGN_IN);
        };
        sidecar::execute(&name, &alias, args).await
    };
    match answer {
        Ok(answer) if answer["success"] == json!(false) => {
            let why = answer["message"].as_str().unwrap_or_default();
            failed(format!("The app said no: {why}"))
        }
        Ok(mut answer) => sent(take(&mut answer, "data")),
        Err(e) => service_refused(e.status, &e.message, e.unreachable),
    }
}

/// The service answers 4xx when an action was refused, and 500 for every other end, a provider
/// that gave no answer among them.
fn service_refused(status: u16, message: &str, unreachable: bool) -> Sent {
    // The error carries the service's whole answer; the person needs its `message`.
    let words = message
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&message[at..]).ok())
        .and_then(|answer| answer["message"].as_str().map(str::to_string));
    let words = words.unwrap_or_else(|| status.to_string());
    let account = [
        "connection_not_found",
        "oauth_token_expired",
        "oauth_refresh_unavailable",
    ];
    match status {
        _ if unreachable => Sent::Unknown,
        408 => Sent::Unknown,
        // It had no account to call the app with.
        400..=499 if account.iter().any(|code| message.contains(code)) => not_started(SIGN_IN),
        400..=499 => failed(format!("The app said no: {words}")),
        _ => Sent::Unknown,
    }
}
