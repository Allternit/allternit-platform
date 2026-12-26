//! iPhone actions and shortcuts (contract section 5).
//!
//! Two calls to the phone, the ones behind `phone.actions.run` and `phone.shortcuts.run`: what it
//! can do (`device.describe`) and `device.shortcuts.run`. They go through `phone_app::call_app`,
//! which knows whether a request ever reached the phone.
//!
//! - The four send actions are refused here too, and so is naming one of Allternit's own shortcuts
//!   as if it were the person's. A text, call or email step sends.
//! - Only an action the phone lists as `read` or `open`, and that the phone guard would not hold,
//!   runs without a yes. It may be tried again.
//! - Everything else asks, and goes out through `effects::send` alone: [`act`] is called with a
//!   claimed effect and says how it ended. No answer from the phone is `Unknown`.
//! - The phone is part of what is approved ([`sender`]). One that is away is waited for: another
//!   iPhone never does it instead.

use super::effects;
use super::engine::{Covered, Item, Job, Outcome};
use super::errors::{self, FlowError};
use super::phone::{self, Sent};
use super::store::Result;
use super::types::{IphoneStep, Kind};
use super::{approvals, validate};
use crate::db::DbHandle;
use crate::phone_app::{self, AppCallError};
use crate::phone_guard;
use crate::AppState;
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// `connectorId` of these actions in an approval.
pub const CONNECTOR: &str = "iphone";
/// The app id of the actions that Allternit itself gives.
const OWN_APP: &str = "allternit";
const ACTIONS: &str = "phone.actions.run";
const DESCRIBE: &str = "device.describe";
const RUN: &str = "device.shortcuts.run";
/// How long the phone gives a shortcut, in seconds.
const TIME: u64 = 60;
const MESSAGE_MAX: usize = 500;

/// Shortcuts is switched off in the phone's Device Access.
pub const SWITCHED_OFF: &str = "shortcuts_off";
const OFFLINE: &str = "phone_offline";
const MISSING: &str = "shortcut_missing";

/// The iPhone as the screen names it, and as the action holds it: `{id, name}`. It is the one paired
/// last, connected or not, so a yes stays with the phone the person saw.
pub fn sender(db: &DbHandle, owner: &str) -> Result<(String, Value)> {
    let (phone, label) = phone::own_phone(db, owner, "my_iphone")?;
    let name = phone.name.filter(|n| !n.trim().is_empty());
    let name = name.unwrap_or_else(|| "iPhone".into());
    Ok((label, json!({ "id": phone.id, "name": name })))
}

/// Done: `{output}`.
pub async fn run(state: &Arc<AppState>, job: &Job, step: &IphoneStep) -> Result<Outcome> {
    refuse(
        step.app.as_str(),
        step.action.as_deref(),
        step.shortcut.as_deref(),
    )?;
    let item = Item {
        value: None,
        kind: Kind::Iphone(step.clone()),
    };
    if job.approved {
        let sent = effects::send(state, job, &[item], false).await?;
        return Ok(once(sent));
    }
    if let Some(action) = &step.action {
        let (_, bound) = sender(&state.db, &job.owner)?;
        let phone = match ready(&job.owner, &bound).await {
            Ok(phone) => phone,
            Err(reason) => return Ok(effects::held_up(reason)),
        };
        let params = step.params.clone().unwrap_or_default();
        let found = match find(&phone.can, &step.app, action) {
            Ok(found) => found,
            Err(end) => return Ok(read(end)),
        };
        if free(&found, &step.app, action, &params) {
            let input = json!({ "action": action, "params": params });
            let end = shortcut(&job.owner, &phone.id, &found.shortcut, Some(input)).await;
            return Ok(read(end));
        }
    }
    let own = Covered {
        step_id: job.step_id.clone(),
        title: job.title.clone(),
        items: vec![item],
    };
    approvals::request_approval(state, job, &[own]).await
}

/// Before a person is asked, by this step or by an `ask` that covers it.
pub fn allowed(action: &Value) -> Result<()> {
    let args = &action["args"];
    let shortcut = args["shortcut"].as_str();
    let tool = action["tool"].as_str().filter(|_| shortcut.is_none());
    refuse(args["app"].as_str().unwrap_or_default(), tool, shortcut)
}

/// Do an approved action, once. `effects.rs` is the only caller and has claimed it.
pub async fn act(owner: &str, action: &Value) -> Sent {
    if let Err(e) = allowed(action) {
        return Sent::Failed {
            code: e.code,
            message: e.message,
        };
    }
    let phone = match ready(owner, &action["phone"]).await {
        Ok(phone) => phone,
        Err(reason) => return Sent::NotStarted { reason },
    };
    let args = &action["args"];
    if let Some(name) = args["shortcut"].as_str() {
        return shortcut(owner, &phone.id, name.trim(), None).await;
    }
    let (app, tool) = (
        args["app"].as_str().unwrap_or_default(),
        action["tool"].as_str().unwrap_or_default(),
    );
    match find(&phone.can, app, tool) {
        Ok(found) => {
            let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
            let input = json!({ "action": tool, "params": params });
            shortcut(owner, &phone.id, &found.shortcut, Some(input)).await
        }
        Err(end) => end,
    }
}

// ─── What may run ──────────────────────────────────────────────────────────

fn refuse(app: &str, action: Option<&str>, shortcut: Option<&str>) -> Result<()> {
    let mut args = Map::new();
    args.insert("app".into(), json!(app));
    let sends = match (action, shortcut) {
        (Some(action), _) => {
            args.insert("action".into(), json!(action));
            let id = action.trim().to_lowercase();
            validate::SEND_ACTIONS.contains(&id.as_str()) || phone_guard::is_text(ACTIONS, &args)
        }
        // Allternit's own shortcuts take an action from whoever starts them, so by name they would
        // be a way around everything above.
        (None, Some(name)) => name.trim().to_lowercase().starts_with(OWN_APP),
        (None, None) => return Err(FlowError::new("internal")),
    };
    if sends {
        return Err(FlowError::new("send_type_not_allowed"));
    }
    Ok(())
}

/// Whether an action runs without a yes. The contract would let some more of them run; asking for
/// those too is the safe side.
fn free(found: &Found, app: &str, action: &str, params: &Map<String, Value>) -> bool {
    let mut args = Map::new();
    args.insert("app".into(), json!(app));
    args.insert("action".into(), json!(action));
    args.insert("params".into(), json!(params));
    let asked = phone_guard::Action {
        tool: ACTIONS,
        args: &args,
        el: None,
        app: None,
    };
    matches!(found.kind.as_str(), "read" | "open") && phone_guard::classify(&asked, None).is_none()
}

// ─── The phone ─────────────────────────────────────────────────────────────

struct Phone {
    id: String,
    /// Its answer to `device.describe`.
    can: Value,
}

/// Exactly this iPhone (`{id, name}`) if Allternit is open on it, or why it can't be used now.
async fn ready(owner: &str, bound: &Value) -> std::result::Result<Phone, &'static str> {
    let id = bound["id"].as_str().ok_or(OFFLINE)?;
    let answer = phone_app::call_app(owner, id, DESCRIBE, json!({}))
        .await
        .map_err(|_| OFFLINE)?;
    let can = answer["result"]["detail"].clone();
    if can["foreground"] != true {
        return Err(OFFLINE);
    }
    match phone_app::call_ready(owner, id, RUN).await {
        Ok(()) => Ok(Phone {
            id: id.to_string(),
            can,
        }),
        Err(AppCallError::AccessOff) => Err(SWITCHED_OFF),
        Err(_) => Err(OFFLINE),
    }
}

struct Found {
    /// The shortcut that does it.
    shortcut: String,
    /// `create`, `send`, `open`, `search`, `read`, `control` or `other`.
    kind: String,
}

fn find(can: &Value, app: &str, action: &str) -> std::result::Result<Found, Sent> {
    let catalog = &can["catalog"];
    let (from, name) = if app == OWN_APP {
        (Some(&catalog["actions_shortcut"]), "name")
    } else {
        let mut apps = catalog["apps"].as_array().into_iter().flatten();
        (apps.find(|a| a["id"] == app), "shortcut")
    };
    let found = from.and_then(|from| {
        let mut actions = from["action_list"].as_array()?.iter();
        let one = actions.find(|a| a["id"] == action)?;
        Some(Found {
            shortcut: from[name].as_str()?.to_string(),
            kind: one["kind"].as_str().unwrap_or("other").to_string(),
        })
    });
    match found {
        Some(found) if app == OWN_APP && found.kind == "send" => {
            Err(failed("send_type_not_allowed", ""))
        }
        Some(found) => Ok(found),
        None => Err(failed(
            "step_failed",
            "Your iPhone doesn't know this action. Update Allternit on your iPhone.",
        )),
    }
}

/// Start one shortcut and wait for what it says. The phone's own answer decides: only an answer
/// that rules out that anything happened is not `Unknown`.
async fn shortcut(owner: &str, phone: &str, name: &str, input: Option<Value>) -> Sent {
    let mut params = json!({ "name": name, "timeout_s": TIME });
    if let Some(input) = input {
        params["input"] = input;
    }
    let offline = Sent::NotStarted { reason: OFFLINE };
    let answer = match phone_app::call_app(owner, phone, RUN, params).await {
        Ok(answer) => answer,
        Err(e) if e.reached_phone() => return Sent::Unknown,
        Err(AppCallError::AccessOff) => {
            return Sent::NotStarted {
                reason: SWITCHED_OFF,
            }
        }
        Err(AppCallError::BadRequest(why)) => return failed("step_failed", why),
        Err(_) => return offline,
    };
    // The app refused the request itself, before anything started.
    if let Some(why) = answer["error"]["message"].as_str() {
        return failed("step_failed", why);
    }
    let (result, detail) = (&answer["result"], &answer["result"]["detail"]);
    if result["ok"] == true {
        return Sent::Sent {
            external_ref: None,
            result: json!({ "output": detail["output"] }),
        };
    }
    let missing = Sent::NotStarted { reason: MISSING };
    match detail["error"].as_str().unwrap_or_default() {
        "shortcut_not_installed" => missing,
        // The shortcut never came for its request, so it did nothing. Without that word from the
        // phone it may have.
        "timeout" if detail["fetched"] == false => missing,
        "busy" | "shortcuts_unavailable" => offline,
        "bad_params" => failed("step_failed", said(detail)),
        "shortcut_failed" | "cancelled" => {
            let why = said(detail);
            failed(
                "step_failed",
                &format!("{why} Part of it may have been done."),
            )
        }
        _ => Sent::Unknown,
    }
}

fn said(detail: &Value) -> &str {
    let message = detail["message"].as_str().filter(|m| !m.trim().is_empty());
    message.unwrap_or("The shortcut didn't finish.")
}

fn failed(code: &'static str, message: &str) -> Sent {
    let message = if message.is_empty() {
        errors::message(code)
    } else {
        message
    };
    Sent::Failed {
        code,
        message: message.chars().take(MESSAGE_MAX).collect(),
    }
}

// ─── How it ended ──────────────────────────────────────────────────────────

/// A read or an open changed nothing, so it may simply be tried again.
fn read(end: Sent) -> Outcome {
    match end {
        Sent::Sent { result, .. } => Outcome::Done(result),
        Sent::NotStarted { reason } => effects::held_up(reason),
        Sent::Failed { code, message } => Outcome::Failed {
            code,
            message,
            retryable: true,
        },
        Sent::Unknown | Sent::Going { .. } => Outcome::failed("timed_out", true),
    }
}

/// Only a person starts an approved action again, and is asked again then.
fn once(end: Outcome) -> Outcome {
    match end {
        Outcome::Failed { code, message, .. } => Outcome::Failed {
            code,
            message,
            retryable: false,
        },
        other => other,
    }
}
