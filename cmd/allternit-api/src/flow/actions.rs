//! What a step would do, in the exact form a person approves (contract sections 6.1 and 6.2).
//!
//! The same code makes the action when the person is asked and again when it is about to go out,
//! so a hash that differs means that something changed in between.

use super::engine::{Covered, Item, Job};
use super::errors::FlowError;
use super::store::Result;
use super::types::{CallStep, IphoneStep, Kind, TextStep};
use super::{app_write, canon, iphone, phone, replay, validate};
use crate::{mail_connector_bridge as mail, AppState};
use serde_json::{json, Value};
use std::sync::Arc;

/// One outside action of one step.
#[derive(Debug, Clone)]
pub struct Go {
    /// `text`, `call` or `app`.
    pub kind: &'static str,
    /// The `forEach` value it was made for.
    pub value: Option<Value>,
    pub action: Value,
    pub hash: String,
    /// `{fromLabel, recipients}`: for the eye only, not part of the hash.
    pub display: Value,
}

fn go(kind: &'static str, item: &Item, action: Value, label: &str, recipients: Value) -> Go {
    Go {
        kind,
        value: item.value.clone(),
        hash: canon::action_hash(&action),
        action,
        display: json!({ "fromLabel": label, "recipients": recipients }),
    }
}

fn bad(code: &str, message: String) -> FlowError {
    FlowError {
        message,
        ..FlowError::new(code)
    }
}

fn number(to: &Value) -> Result<&str> {
    to.as_str()
        .filter(|s| validate::is_e164(s))
        .ok_or_else(|| bad("bad_reference", format!("{to} isn't a phone number.")))
}

/// Who the action reaches. The name is only what the task's own list says.
fn person(item: &Item, address: &str) -> Value {
    let name = item.value.as_ref().and_then(|v| v["name"].as_str());
    match name.filter(|n| !n.trim().is_empty()) {
        Some(name) => json!([{ "name": name, "address": address }]),
        None => json!([{ "address": address }]),
    }
}

async fn text(state: &Arc<AppState>, job: &Job, item: &Item, step: &TextStep) -> Result<Vec<Go>> {
    let own_phone = step.from != "bot_number";
    let max = if own_phone { 4000 } else { 1600 };
    if step.body.trim().is_empty() || step.body.chars().count() > max {
        let message = format!("A text needs 1 to {max} characters. Nothing was sent.");
        return Err(bad("step_failed", message));
    }
    let from = phone::sender(state, &job.owner, &item.kind).await?;
    let id = if own_phone { "phoneId" } else { "numberId" };
    let one = |key: &str, to: &str| {
        let mut action = json!({ "type": "text", "from": step.from, "body": step.body });
        action[id] = json!(from.id);
        action[key] = json!(to);
        // A chat is only an id. Who it is with comes from the phone, never from the task's list.
        let who = match key {
            "chatId" => json!([{ "address": to }]),
            _ => person(item, to),
        };
        go("text", item, action, &from.label, who)
    };
    if let Some(chat) = &step.chat_id {
        return Ok(vec![one("chatId", chat)]);
    }
    match &step.to {
        Some(Value::Array(all)) if all.len() > 25 => Err(bad(
            "too_many_items",
            "That's more than 25 people in one text step. Nothing was sent.".into(),
        )),
        Some(Value::Array(all)) => all
            .iter()
            .map(|to| number(to).map(|to| one("to", to)))
            .collect(),
        Some(to) => Ok(vec![one("to", number(to)?)]),
        None => Err(FlowError::new("bad_reference")),
    }
}

async fn call(state: &Arc<AppState>, job: &Job, item: &Item, step: &CallStep) -> Result<Go> {
    let to = json!(step.to);
    let to = number(&to)?;
    let from = phone::sender(state, &job.owner, &item.kind).await?;
    let action = json!({
        "type": "call", "botId": step.from_bot, "numberId": from.id, "to": to,
        "purpose": step.purpose, "maxMinutes": step.max_minutes, "tries": step.tries,
    });
    Ok(go("call", item, action, &from.label, person(item, to)))
}

/// An iPhone action or shortcut has no app of its own to name, so `connectorId` is `iphone`. `phone`
/// is the one iPhone it is for.
fn on_iphone(state: &AppState, job: &Job, item: &Item, step: &IphoneStep) -> Result<Go> {
    let (label, phone) = iphone::sender(&state.db, &job.owner)?;
    let mut args = json!({ "app": step.app });
    if let Some(params) = &step.params {
        args["params"] = json!(params);
    }
    let tool = match (&step.action, &step.shortcut) {
        (Some(action), _) => action.as_str(),
        (None, shortcut) => {
            args["shortcut"] = json!(shortcut);
            "shortcut"
        }
    };
    let action = json!({
        "type": "app", "connectorId": iphone::CONNECTOR, "tool": tool, "args": args,
        "phone": phone,
    });
    Ok(go("app", item, action, &label, json!([])))
}

/// Every outside action of these items, in order. A text to a list is one action per person.
pub async fn of(state: &Arc<AppState>, job: &Job, items: &[Item]) -> Result<Vec<Go>> {
    let mut all = Vec::with_capacity(items.len());
    for item in items {
        match &item.kind {
            Kind::Text(step) => all.extend(text(state, job, item, step).await?),
            Kind::Call(step) => all.push(call(state, job, item, step).await?),
            Kind::App(step) => {
                let (label, account) =
                    app_write::sender(&state.db, &job.owner, &step.connector_id)?;
                let mut action = json!({
                    "type": "app", "connectorId": step.connector_id, "tool": step.tool,
                    "args": step.args,
                });
                if let Some(account) = account {
                    action["account"] = account;
                }
                let args = if app_write::freeze(state, job, &mut action).await? {
                    &action["args"][mail::APPROVED_REPLY]
                } else {
                    &action["args"]
                };
                let to = recipients(args);
                all.push(go("app", item, action, &label, to));
            }
            Kind::Iphone(step) => all.push(on_iphone(state, job, item, step)?),
            Kind::Replay(step) => {
                let action = replay::action(state, job, step).await?;
                let label = replay::label(&action);
                all.push(go("app", item, action, label, json!([])));
            }
            _ => return Err(FlowError::new("internal")),
        }
    }
    Ok(all)
}

/// The one place that can refuse before a person is asked. It never asks and never allows more
/// than asking.
pub async fn allowed(state: &Arc<AppState>, job: &Job, go: &Go) -> Result<()> {
    match go.kind {
        "app" if go.action["connectorId"] == iphone::CONNECTOR => iphone::allowed(&go.action),
        // It refused what it may not do when it made the action.
        "app" if go.action["connectorId"] == replay::CONNECTOR => Ok(()),
        "app" => app_write::allowed(state, &job.owner, &go.action).await,
        _ => phone::allowed(state, job, &go.action).await,
    }
}

// ─── What the review screen says ───────────────────────────────────────────

/// The people an app action names, whatever the app calls the field. The screen shows `args` in
/// full as well, so a field this doesn't know is still seen.
fn recipients(args: &Value) -> Value {
    fn add(value: &Value, out: &mut Vec<Value>) {
        match value {
            // A quoted name can hold a comma: then the whole line is shown as it is.
            Value::String(line) if line.contains(',') && !line.contains('"') => {
                line.split(',').for_each(|one| add(&json!(one), out))
            }
            Value::String(one) => {
                let one = one.trim();
                let named = one
                    .strip_suffix('>')
                    .and_then(|o| o.rsplit_once('<'))
                    .filter(|(name, _)| !name.trim().is_empty());
                match named {
                    Some((name, address)) => out.push(json!({
                        "name": name.trim().trim_matches('"'), "address": address.trim()
                    })),
                    None if !one.is_empty() => out.push(json!({ "address": one })),
                    None => {}
                }
            }
            Value::Array(all) => all.iter().for_each(|one| add(one, out)),
            Value::Object(one) => {
                let address = ["email", "address", "emailAddress"]
                    .iter()
                    .find_map(|key| one.get(*key)?.as_str());
                if let Some(address) = address {
                    let mut person = json!({ "address": address });
                    if let Some(name) = one.get("name").and_then(Value::as_str) {
                        person["name"] = json!(name);
                    }
                    out.push(person);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for key in ["to", "cc", "bcc", "recipient", "recipients"] {
        add(&args[key], &mut out);
    }
    json!(out)
}

/// Whether an app action writes to people (an email, a post) and not only to a list or a file.
fn goes_out(go: &Go) -> bool {
    const WORDS: &[&str] = &[
        "comment", "email", "forward", "invite", "mail", "message", "post", "publish", "reply",
        "send", "share", "tweet",
    ];
    let tool = go.action["tool"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let named = tool
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| WORDS.contains(&word));
    let people = go.display["recipients"]
        .as_array()
        .is_some_and(|r| !r.is_empty());
    go.kind != "app" || named || people
}

/// The exact lines of contract 6.2.
pub fn notices<'a>(all: impl Iterator<Item = &'a Go> + Clone) -> Vec<&'static str> {
    let mut lines = vec![if all.clone().any(goes_out) {
        "If your computer is off, this yes is kept for 24 hours and it still goes out."
    } else {
        "If your computer is off, this yes is kept for 24 hours and it still happens."
    }];
    if all
        .clone()
        .any(|g| g.kind == "call" && g.action["tries"] == 2)
    {
        lines.push("Up to 2 tries. The second only if nobody answers.");
    }
    if all.clone().any(|g| g.kind == "call") {
        lines.push("If a machine answers, it leaves a short message.");
    }
    lines
}

/// "Send 3 texts". It goes into notifications, so it never holds what a message says.
pub fn title(all: &[(&Covered, Go)]) -> String {
    let count = |kind: &str| all.iter().filter(|(_, g)| g.kind == kind).count();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let (texts, calls) = (count("text"), count("call"));
    if let ([(_, only)], 1) = (all, calls) {
        let who = &only.display["recipients"][0];
        let who = who["name"].as_str().or(who["address"].as_str());
        return format!("Call {}?", who.unwrap_or_default());
    }
    let mut parts: Vec<String> = Vec::new();
    if texts > 0 {
        parts.push(format!("Send {texts} text{}", s(texts)));
    }
    if calls > 0 {
        parts.push(format!("Make {calls} call{}", s(calls)));
    }
    // An app step's own title says best what it does. Steps come one after the other.
    let mut apps: Vec<(&str, &str, usize)> = Vec::new();
    for (step, _) in all.iter().filter(|(_, g)| g.kind == "app") {
        match apps.last_mut() {
            Some(last) if last.0 == step.step_id => last.2 += 1,
            _ => apps.push((&step.step_id, &step.title, 1)),
        }
    }
    for (_, title, n) in apps {
        parts.push(match n {
            1 => title.to_string(),
            n => format!("{title} ({n})"),
        });
    }
    parts.join(", ")
}
