//! Words to a definition, for `POST /flows/draft` (contract section 10.1). It never saves.
//!
//! The model only proposes. This file sets everything the server decides, adds the "You say yes"
//! step to a text or call that has none, and runs what a save runs. An answer that doesn't pass
//! gets one more try with what was wrong; after that the person gets `draft_failed`, and never the
//! answer itself. The task being changed is somebody's text: the model reads it as information.
//!
//! The route has proved that a person asked for this, so a brain on their plan may be used.

use super::driver::{brain_rule, BrainRule, OWN_PROGRAM};
use super::errors::FlowError;
use super::from_routine::reads_for;
use super::store::Result;
use super::types::{self, Definition, Kind, Problem, Reads};
use super::{refs, routes, validate};
use crate::usage_ledger::{self, LedgerCtx};
use crate::{gizzi_completion, open_connector_proxy, phone_replay, structured_output, AppState};
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Words {
    pub words: String,
    /// The definition being changed, if there is one.
    pub current: Option<Value>,
    pub brain: Option<String>,
}

/// The first answer and one repair.
const TRIES: usize = 2;
const LINES_MAX: usize = 20;
const LINE_MAX: usize = 200;
const APPS_MAX: usize = 12;
const TOOLS_MAX: usize = 60;
const LISTED: usize = 50;
/// What a change never touches; a new task gets these when it is saved.
const KEPT: &[&str] = &[
    "id",
    "version",
    "enabled",
    "runsOn",
    "brain",
    "limits",
    "migratedFrom",
];

/// The whole format in words (contract sections 2.2 to 2.5).
const FORMAT: &str = r#"You turn what a person says into an automatic task: a start and steps.
Answer with one JSON object {"name", "start", "inputs", "steps", "changes"}.

name: a few words. changes: what the task does, or what you changed, in short plain sentences for the person; also name anything they still have to fill in.

start, exactly one:
{"kind":"ask"} started by hand, by voice or by a shortcut
{"kind":"time","schedule":{"type":"cron","expression":"0 8 * * 4","timezone":"America/Chicago"}} type is cron (5 fields), interval, or once (a date and time with its offset)
{"kind":"event","source":"allternit","event":E} E: call.ended, bot.needs_you, bot.message_received, bot.run_completed, task.failed, computer.offline, spend.alert, reminder.due
{"kind":"event","source":"github","repo":"owner/name","event":"issues.opened"}
{"kind":"event","source":"iphone","event":E} E: alarm_stopped, arrived, left, focus_on, message_received, app_opened, nfc_tag, carplay_connected, charging

inputs: up to 10 of {"name","required","default"?}, asked for when the task starts. Use an input for a phone number or anything else you were not told. Never make up a number, an address or an id.

steps: 1 to 50. Each has "id" (a-z, 0-9 and _, starts with a letter), "kind", "title" (what it does, a few words), "after" (ids of the steps that must end first, [] for the first) and may have "branch":{"of":ID,"is":"yes"|"no"} where ID is an "if" step in its "after". By kind:
bot: "botId","instructions","reads","outputFields"? (names) - one of the person's bots thinks, reads and writes text; it can't send. Gives text and its output fields
code: the same as bot, for work on code
plan: "goal","reads","maxHelpers"? (1-6),"maxMinutes"? (1-120) - bigger research or thinking with helpers; it can't send. Gives result
app: "connectorId","tool","args","forEach"? - one action in a connected app. Gives output
if: "decide":"gizzi"|"me"|"rule","question","rule"? ({"path":"steps.a.output.total","op":eq|ne|gt|gte|lt|lte|contains|exists|empty,"value"?} for "rule"). Gives answer yes or no
all: "pass":"all"|"any" - joins branches
wait: "forSeconds" (60-604800) or "event":{"type":"reply","ofStep":ID}
ask: "covers":[ids],"ifNoAnswer":"wait"|"stop","question"? - the person says yes. covers names the text, call or app steps after it that wait for that yes, or is [] for a plain question
text: "from":"bot_number" with "botId", or "my_iphone" or "my_android"; "to" (+15551234567),"body","forEach"?
draft: "for":"text"|"email"|"post","to","body","subject"?,"forEach"? - only written down, never sent
call: "fromBot","to","purpose","maxMinutes"? (1-30),"tries"? (1-2),"forEach"?
iphone: "app":"allternit","action","params"? or "app","shortcut" (one of the person's own shortcuts by name). It never sends a message, email or call
replay: "source":"teach"|"phone_skill","skillId","inputs"?
command: "command","env"? - a shell command, without references in it

reads, on every bot, code and plan step, is what it can read, never both: "apps" for mail, calendar, files, drive or any other connected app; "web" for research, news and web pages. A step can't have "web" when it uses {{start...}} of an event, or the result of an app, wait, call, iphone, replay or command step, of a step with "apps", or of a draft made from those. If work needs both, do the research in a step before, with "web", and use its result in a step with "apps".

An earlier step's result is used as {{steps.ID.field}}, an input as {{inputs.name}}, what started the task as {{start.field}}. forEach is one reference to a list; inside the step {{item}} is the element.

Rules: every text and call has one ask step before it that covers it, and that ask comes after every step whose result the text or call uses. Use only bots, apps, tools and skills from the lists you get. If something isn't there, use a bot step to prepare it or a draft step to write it down, and say so in changes. Add only what the person asked for. When you change a task, keep every step you don't have to change exactly as it is, with its id."#;

/// Returns `{definition, changes, problems}`.
pub async fn draft(state: &Arc<AppState>, owner: &str, words: &Words) -> Result<Value> {
    let current = words.current.as_ref().and_then(Value::as_object);
    let brain = brain(state, owner, words, current)?;
    let schema = schema();
    let mut prompt = prompt(state, owner, words, current).await?;
    for _ in 0..TRIES {
        let asked =
            gizzi_completion::complete_decision(&prompt, &[], Some(FORMAT), Some(&brain), &schema);
        let answer = usage_ledger::scope(LedgerCtx::surface("internal"), asked).await;
        let text = match answer {
            Ok((text, _)) => text,
            Err(why) => {
                tracing::warn!(%why, "no answer to a task in words");
                return Err(FlowError::new("draft_failed"));
            }
        };
        let wrong = match structured_output::parse_text(&text, &schema, "automation_draft") {
            None => vec!["It wasn't one JSON object of the form asked for.".to_string()],
            Some(said) => match checked(state, owner, said, current)? {
                Ok(done) => return Ok(done),
                Err(problems) => problems.iter().map(line).collect(),
            },
        };
        prompt.push_str("\n\nThis answer can't be used:\n");
        prompt.push_str(&refs::as_data("your answer", &text));
        prompt.push_str("\nWhat is wrong with it:\n");
        prompt.push_str(&wrong.join("\n"));
        prompt.push_str("\nGive the whole answer again with that put right.");
    }
    Err(FlowError::new("draft_failed"))
}

fn line(p: &Problem) -> String {
    let at = p.step_id.as_deref().unwrap_or("task");
    format!("- {at}, {}: {}", p.field, p.message)
}

/// The person's choice, else the task's, else this computer's.
fn brain(
    state: &AppState,
    owner: &str,
    words: &Words,
    current: Option<&Map<String, Value>>,
) -> Result<(String, String)> {
    let named = |b: &str| Some(b.trim().to_string()).filter(|b| !b.is_empty());
    let theirs = words.brain.as_deref().and_then(named);
    let of_task = || {
        current
            .and_then(|c| c.get("brain")?.as_str())
            .and_then(named)
    };
    let (provider, model) = match theirs.or_else(of_task) {
        Some(brain) => {
            let (provider, model) = brain
                .split_once('/')
                .ok_or_else(|| FlowError::new("no_brain"))?;
            let model = model.strip_prefix(&format!("{provider}/")).unwrap_or(model);
            (provider.to_string(), model.to_string())
        }
        None => crate::default_model(),
    };
    if provider.is_empty() || model.is_empty() {
        return Err(FlowError::new("no_brain"));
    }
    match brain_rule(&state.db, owner, &format!("{provider}/{model}")) {
        // The person tapped Create, which is what a plan's brain asks for.
        BrainRule::Fine | BrainRule::NeedsConsent => Ok((provider, model)),
        BrainRule::ChatOnly => Err(FlowError::new("brain_chat_only")),
        // Fine for writing a draft while the person waits; its own steps can't use it.
        BrainRule::OwnProgram if crate::cli_catalog::find(&provider).is_some() => {
            Ok((provider, model))
        }
        BrainRule::OwnProgram => Err(FlowError {
            message: OWN_PROGRAM.into(),
            ..FlowError::new("draft_failed")
        }),
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "start": { "type": "object" },
            "inputs": { "type": "array", "items": { "type": "object" } },
            "steps": { "type": "array", "minItems": 1, "items": { "type": "object" } },
            "changes": { "type": "array", "items": { "type": "string" } },
        },
        "required": ["name", "start", "steps", "changes"],
    })
}

// ─── What the model gets ───────────────────────────────────────────────────

async fn prompt(
    state: &Arc<AppState>,
    owner: &str,
    words: &Words,
    current: Option<&Map<String, Value>>,
) -> Result<String> {
    let zone = current
        .and_then(|c| c.get("start")?["schedule"]["timezone"].as_str())
        .map_or_else(this_zone, str::to_string);
    let now = chrono::Local::now()
        .format("%A %Y-%m-%d %H:%M %:z")
        .to_string();
    let mut text = format!("{}\n\nNow: {now}. Time zone: {zone}.", refs::DATA_NOTE);
    let theirs = theirs(state, owner).await?;
    text.push_str("\n\nWhat this person has:\n");
    text.push_str(&refs::as_data("lists", &theirs));
    match current {
        Some(current) => {
            let mut shown = current.clone();
            for key in KEPT {
                shown.remove(*key);
            }
            text.push_str("\n\nThe task as it is now:\n");
            text.push_str(&refs::as_data("task", &Value::Object(shown).to_string()));
            text.push_str("\n\nHow the person wants to change it:\n");
        }
        None => text.push_str("\n\nThe task the person wants:\n"),
    }
    text.push_str(words.words.trim());
    Ok(text)
}

/// Bots, connected apps with their tools, and taught skills. Names are other people's text.
async fn theirs(state: &Arc<AppState>, owner: &str) -> Result<String> {
    let (bots, apps, taught) = {
        let conn = state.db.connect()?;
        let list = |sql: &str| -> Result<Vec<(String, String)>> {
            let mut query = conn.prepare(sql)?;
            let rows = query.query_map(params![owner, LISTED as i64], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        };
        (
            list("SELECT id, name FROM agents WHERE user_id = ?1 AND is_bot = 1 LIMIT ?2")?,
            list(
                "SELECT DISTINCT connector_id, connector_id FROM connector_connections
                 WHERE user_id = ?1 AND status = 'connected' LIMIT ?2",
            )?,
            list(
                "SELECT id, json_extract(body_json, '$.title') FROM teach_skills
                 WHERE user_id = ?1 AND json_valid(body_json) LIMIT ?2",
            )?,
        )
    };
    let mut out = String::from("Bots (botId: name):\n");
    let mut add = |id: &str, name: &str| out.push_str(&format!("- {id}: {name}\n"));
    bots.iter().for_each(|(id, name)| add(id, name));
    out.push_str("Connected apps (connectorId: tools):\n");
    for (id, _) in apps.iter().take(APPS_MAX) {
        let tools = tools_of(id).await;
        out.push_str(&format!("- {id}: {}\n", tools.join(", ")));
    }
    out.push_str("Taught skills (source, skillId: name):\n");
    for (id, name) in &taught {
        out.push_str(&format!("- teach, {id}: {name}\n"));
    }
    for skill in phone_replay::list(&state.data_dir).iter().take(LISTED) {
        let inputs = skill.inputs.join(", ");
        out.push_str(&format!("- phone_skill, {}: inputs {inputs}\n", skill.name));
    }
    Ok(out)
}

/// The tools an app offers. An app that can't say so now is listed without.
async fn tools_of(app: &str) -> Vec<String> {
    let Ok(found) = open_connector_proxy::get_provider(app).await else {
        return Vec::new();
    };
    let actions = found["actions"].as_array().into_iter().flatten();
    actions
        .filter_map(|a| a["name"].as_str().map(str::to_string))
        .take(TOOLS_MAX)
        .collect()
}

/// The time zone of this computer, by name.
fn this_zone() -> String {
    let set = std::env::var("TZ").ok();
    let linked = || {
        let link = std::fs::read_link("/etc/localtime").ok()?;
        let path = link.to_str()?;
        path.split_once("zoneinfo/").map(|(_, z)| z.to_string())
    };
    set.filter(|z| z.contains('/'))
        .or_else(linked)
        .unwrap_or_else(|| "UTC".into())
}

// ─── What comes back ───────────────────────────────────────────────────────

/// The answer as the client gets it, or everything a save would refuse.
fn checked(
    state: &AppState,
    owner: &str,
    mut said: Value,
    current: Option<&Map<String, Value>>,
) -> Result<std::result::Result<Value, Vec<Problem>>> {
    let mut fields = Map::new();
    fields.insert("format".into(), json!(1));
    for key in ["name", "start", "inputs", "steps"] {
        let value = said[key].take();
        if !value.is_null() {
            fields.insert(key.into(), value);
        }
    }
    if !fields.contains_key("inputs") {
        fields.insert("inputs".into(), json!([]));
    }
    match current {
        Some(current) => {
            for key in KEPT {
                if let Some(value) = current.get(*key) {
                    fields.insert((*key).into(), value.clone());
                }
            }
        }
        None => {
            fields.insert("enabled".into(), json!(true));
            fields.insert("runsOn".into(), Value::Null);
            fields.insert("brain".into(), Value::Null);
            let limits = json!({ "maxRunsPerDay": 20, "maxStepsPerRun": 100 });
            fields.insert("limits".into(), limits);
        }
    }
    keep_trigger(&mut fields, current);

    let mut lines: Vec<String> = Vec::new();
    for one in said["changes"].as_array().into_iter().flatten() {
        let one = one.as_str().unwrap_or_default().trim();
        if !one.is_empty() && lines.len() < LINES_MAX {
            lines.push(one.chars().take(LINE_MAX).collect());
        }
    }
    if let Some(Value::Array(steps)) = fields.get_mut("steps") {
        for title in ask_first(steps) {
            lines.push(format!("You say yes before \"{title}\"."));
        }
    }

    let value = routes::complete(fields.clone());
    let def = match types::parse(&value) {
        Ok(def) => def,
        Err(problems) => return Ok(Err(problems)),
    };
    let mut problems = validate::problems(&def);
    problems.extend(routes::owned_parts(
        &state.db,
        &state.db.connect()?,
        owner,
        &def,
    ));
    if !problems.is_empty() {
        return Ok(Err(problems));
    }
    choose_reads(&mut fields, &def, current);
    Ok(Ok(json!({
        "definition": fields, "changes": lines, "problems": [],
    })))
}

/// Say what every new bot, code and plan step reads where the model left it out. A step that didn't
/// change stays as the person has it.
fn choose_reads(
    fields: &mut Map<String, Value>,
    def: &Definition,
    current: Option<&Map<String, Value>>,
) {
    let had = current.and_then(|c| c.get("steps")?.as_array());
    let steps = fields.get_mut("steps").and_then(Value::as_array_mut);
    for said in steps.into_iter().flatten() {
        let Some(step) = said["id"].as_str().and_then(|id| def.step(id)) else {
            continue;
        };
        let words = match &step.kind {
            Kind::Bot(s) | Kind::Code(s) => &s.instructions,
            Kind::Plan(s) => &s.goal,
            _ => continue,
        };
        if step.kind.reads().is_some() || had.is_some_and(|had| had.contains(said)) {
            continue;
        }
        let reads = if def.takes_outside_data(step) {
            Reads::Apps
        } else {
            reads_for(words)
        };
        said["reads"] = json!(reads.as_str());
    }
}

/// A webhook's id comes from the server. The model can't make one up or point at another.
fn keep_trigger(fields: &mut Map<String, Value>, current: Option<&Map<String, Value>>) {
    let had = current.and_then(|c| c.get("start"));
    let Some(Value::Object(start)) = fields.get_mut("start") else {
        return;
    };
    start.remove("triggerId");
    let same = had.filter(|had| Some(&had["source"]) == start.get("source"));
    if let Some(id) = same.and_then(|had| had.get("triggerId")) {
        start.insert("triggerId".into(), id.clone());
    }
}

/// Put a "You say yes" step before every text and call that no step covers. Returns their titles.
fn ask_first(steps: &mut Vec<Value>) -> Vec<String> {
    let mut titles = Vec::new();
    let mut at = 0;
    while at < steps.len() {
        let id = steps[at]["id"].as_str().unwrap_or_default().to_string();
        let sends = matches!(steps[at]["kind"].as_str(), Some("text" | "call"));
        let covered = steps.iter().any(|s| {
            let mut covers = s["covers"].as_array().into_iter().flatten();
            s["kind"] == "ask" && covers.any(|c| *c == id)
        });
        if !sends || covered || id.is_empty() {
            at += 1;
            continue;
        }
        let taken = |name: &str| steps.iter().any(|s| s["id"] == name);
        let Some(yes) = (1..=99).map(|n| format!("yes_{n}")).find(|n| !taken(n)) else {
            return titles;
        };
        // It takes the step's place: it waits for the same steps, on the same branch.
        let mut ask = json!({
            "id": yes, "kind": "ask", "title": "You say yes", "after": [], "covers": [id],
            "ifNoAnswer": "wait",
        });
        let Some(step) = steps[at].as_object_mut() else {
            return titles;
        };
        if let Some(after) = step.insert("after".into(), json!([yes])) {
            ask["after"] = after;
        }
        if let Some(branch) = step.remove("branch") {
            ask["branch"] = branch;
        }
        titles.push(step["title"].as_str().unwrap_or("this").to_string());
        steps.insert(at, ask);
        at += 2;
    }
    titles
}
