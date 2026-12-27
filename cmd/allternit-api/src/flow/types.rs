//! The definition file (contract section 2). The JSON the client saved is what is stored and
//! returned; these types are the read of it that the validator and the runner use. Unknown
//! fields are refused everywhere.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

use super::refs::{self, Root};

/// One thing wrong with a definition, in the shape of `details.problems`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    pub field: String,
    pub message: String,
    /// The error code this problem answers with when it has its own.
    #[serde(skip)]
    pub code: Option<&'static str>,
}

impl Problem {
    pub fn new(step_id: Option<&str>, field: &str, message: impl Into<String>) -> Self {
        Self {
            step_id: step_id.map(str::to_string),
            field: field.to_string(),
            message: message.into(),
            code: None,
        }
    }

    pub fn code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self.message = super::errors::message(code).to_string();
        self
    }
}

#[derive(Debug, Clone)]
pub struct Definition {
    pub id: String,
    pub name: String,
    pub version: i64,
    pub enabled: bool,
    pub runs_on: Option<String>,
    pub brain: Option<String>,
    pub start: Start,
    pub inputs: Vec<Input>,
    pub limits: Limits,
    pub steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Top {
    format: i64,
    id: String,
    name: String,
    version: i64,
    enabled: bool,
    runs_on: Option<String>,
    brain: Option<String>,
    start: Value,
    #[serde(default)]
    inputs: Vec<Input>,
    limits: Limits,
    steps: Vec<Value>,
    #[allow(dead_code)]
    migrated_from: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Input {
    pub name: String,
    #[serde(default)]
    pub required: bool,
    pub default: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    #[serde(default = "default_runs")]
    pub max_runs_per_day: i64,
    #[serde(default = "default_steps")]
    pub max_steps_per_run: i64,
}

fn default_runs() -> i64 {
    20
}
fn default_steps() -> i64 {
    100
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    #[serde(rename = "type")]
    pub kind: String,
    pub expression: String,
    pub timezone: String,
}

#[derive(Debug, Clone)]
pub enum Start {
    Time(Schedule),
    /// `source` with the rest of the start as saved.
    Event {
        source: String,
        fields: Map<String, Value>,
    },
    Ask,
}

impl Start {
    pub fn is_iphone(&self) -> bool {
        matches!(self, Start::Event { source, .. } if source == "iphone")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub of: String,
    pub is: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FailAction {
    Retry,
    Ask,
    #[default]
    Stop,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnFail {
    #[serde(rename = "do")]
    pub action: FailAction,
    pub go_to: Option<String>,
    #[serde(default = "default_tries")]
    pub max_tries: i64,
}

fn default_tries() -> i64 {
    3
}

impl Default for OnFail {
    fn default() -> Self {
        Self {
            action: FailAction::Stop,
            go_to: None,
            max_tries: default_tries(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Step {
    pub id: String,
    pub title: String,
    pub after: Vec<String>,
    pub branch: Option<Branch>,
    pub timeout_minutes: Option<i64>,
    pub on_fail: OnFail,
    pub kind: Kind,
    /// The step as saved, for the validator's walk over its text fields.
    pub raw: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Common {
    id: String,
    title: String,
    after: Vec<String>,
    branch: Option<Branch>,
    timeout_minutes: Option<i64>,
    on_fail: Option<OnFail>,
}

const COMMON: &[&str] = &["id", "title", "after", "branch", "timeoutMinutes", "onFail"];

#[derive(Debug, Clone)]
pub enum Kind {
    Bot(BotStep),
    Code(BotStep),
    App(AppStep),
    Command(CommandStep),
    If(IfStep),
    All(AllStep),
    Wait(WaitStep),
    Ask(AskStep),
    Text(TextStep),
    Draft(DraftStep),
    Call(CallStep),
    Iphone(IphoneStep),
    Replay(ReplayStep),
    Plan(PlanStep),
}

/// What a bot's turn may read besides its own files: web pages or the person's apps. Never both,
/// because words that came in from outside could make it put what it read into a web address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reads {
    Web,
    Apps,
}

impl Reads {
    pub fn as_str(self) -> &'static str {
        match self {
            Reads::Web => "web",
            Reads::Apps => "apps",
        }
    }

    /// What the person is told the step went without.
    pub fn off(self) -> &'static str {
        match self {
            Reads::Web => "Your apps were off for this step.",
            Reads::Apps => "Web was off for this step.",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BotStep {
    pub bot_id: String,
    pub instructions: String,
    pub brain: Option<String>,
    pub workdir: Option<String>,
    #[serde(default)]
    pub output_fields: Vec<String>,
    pub reads: Option<Reads>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppStep {
    pub connector_id: String,
    pub tool: String,
    pub args: Map<String, Value>,
    pub for_each: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandStep {
    pub command: String,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    pub workdir: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decide {
    Gizzi,
    Rule,
    Me,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub path: String,
    pub op: Op,
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
    Contains,
    Exists,
    Empty,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IfStep {
    pub decide: Decide,
    pub question: String,
    pub rule: Option<Rule>,
    pub brain: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pass {
    All,
    Any,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllStep {
    pub pass: Pass,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitStep {
    pub for_seconds: Option<i64>,
    pub event: Option<WaitEvent>,
}

/// `{type: "reply", ofStep}` or `{type: "github_checks", repo, ref}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub of_step: Option<String>,
    pub repo: Option<String>,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoAnswer {
    Wait,
    Stop,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AskStep {
    pub covers: Vec<String>,
    pub send_back_to: Option<String>,
    pub if_no_answer: NoAnswer,
    #[serde(default = "default_hours")]
    pub stop_after_hours: i64,
    pub question: Option<String>,
}

fn default_hours() -> i64 {
    72
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextStep {
    pub from: String,
    pub bot_id: Option<String>,
    /// One number, a list, or a reference to either.
    pub to: Option<Value>,
    pub chat_id: Option<String>,
    pub body: String,
    pub for_each: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftStep {
    #[serde(rename = "for")]
    pub target: String,
    pub to: String,
    pub body: String,
    pub subject: Option<String>,
    pub for_each: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallStep {
    pub from_bot: String,
    pub to: String,
    pub purpose: String,
    #[serde(default = "default_call_minutes")]
    pub max_minutes: i64,
    #[serde(default = "default_call_tries")]
    pub tries: i64,
    pub for_each: Option<String>,
}

fn default_call_minutes() -> i64 {
    5
}
fn default_call_tries() -> i64 {
    1
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IphoneStep {
    pub app: String,
    pub action: Option<String>,
    pub params: Option<Map<String, Value>>,
    pub shortcut: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplayStep {
    pub source: String,
    pub skill_id: String,
    pub inputs: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanStep {
    pub goal: String,
    #[serde(default = "default_helpers")]
    pub max_helpers: i64,
    #[serde(default = "default_plan_minutes")]
    pub max_minutes: i64,
    pub bot_id: Option<String>,
    pub brain: Option<String>,
    pub reads: Option<Reads>,
}

fn default_helpers() -> i64 {
    6
}
fn default_plan_minutes() -> i64 {
    30
}

impl Kind {
    pub fn for_each(&self) -> Option<&str> {
        match self {
            Kind::App(s) => s.for_each.as_deref(),
            Kind::Text(s) => s.for_each.as_deref(),
            Kind::Draft(s) => s.for_each.as_deref(),
            Kind::Call(s) => s.for_each.as_deref(),
            _ => None,
        }
    }

    /// Most items one `forEach` may have.
    pub fn max_items(&self) -> usize {
        if matches!(self, Kind::Call(_)) {
            10
        } else {
            50
        }
    }

    /// Uses a lot of this computer: only a few of these run side by side.
    pub fn heavy(&self) -> bool {
        matches!(
            self,
            Kind::Bot(_) | Kind::Code(_) | Kind::Command(_) | Kind::Plan(_)
        )
    }

    /// Always sends something to another person.
    pub fn sends(&self) -> bool {
        matches!(self, Kind::Text(_) | Kind::Call(_))
    }

    /// The choice saved on a step that a model works on.
    pub fn reads(&self) -> Option<Reads> {
        match self {
            Kind::Bot(s) | Kind::Code(s) => s.reads,
            Kind::Plan(s) => s.reads,
            _ => None,
        }
    }

    pub fn is_ask(&self) -> bool {
        matches!(self, Kind::Ask(_))
    }
}

impl Step {
    pub fn timeout(&self) -> chrono::Duration {
        let default = match self.kind {
            // A call has its own limits (`maxMinutes`, `tries`); this is only the outer one.
            Kind::Wait(_) | Kind::Text(_) | Kind::Call(_) | Kind::Iphone(_) | Kind::Replay(_) => {
                1440
            }
            // Its own limit, `maxMinutes`, may be longer than the usual one.
            Kind::Plan(ref p) => p.max_minutes.max(30),
            _ => 30,
        };
        chrono::Duration::minutes(self.timeout_minutes.unwrap_or(default))
    }
}

impl Definition {
    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Every step that must end before `id`, directly or through others.
    pub fn ancestors(&self, id: &str) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut todo: Vec<&str> = self
            .step(id)
            .map(|s| s.after.iter().map(String::as_str).collect())
            .unwrap_or_default();
        while let Some(next) = todo.pop() {
            if seen.insert(next.to_string()) {
                todo.extend(
                    self.step(next)
                        .into_iter()
                        .flat_map(|s| s.after.iter().map(String::as_str)),
                );
            }
        }
        seen
    }

    /// `id` and every step that comes after it: what a "go back to" runs again.
    pub fn with_descendants(&self, id: &str) -> Vec<String> {
        self.steps
            .iter()
            .filter(|s| s.id == id || self.ancestors(&s.id).contains(id))
            .map(|s| s.id.clone())
            .collect()
    }

    /// The `ask` step that covers `id`, if any.
    pub fn asker_of(&self, id: &str) -> Option<&Step> {
        self.steps
            .iter()
            .find(|s| matches!(&s.kind, Kind::Ask(a) if a.covers.iter().any(|c| c == id)))
    }

    /// Whether words from outside are filled into this step: from whatever event started the task,
    /// or from the result of a step that brings such words in or passes them on.
    pub fn takes_outside_data(&self, step: &Step) -> bool {
        self.takes(step, &mut HashSet::new())
    }

    /// `seen`: steps already looked at. They gave nothing, or this wouldn't still be looking.
    fn takes<'a>(&'a self, step: &'a Step, seen: &mut HashSet<&'a str>) -> bool {
        seen.insert(&step.id);
        let mut texts = Vec::new();
        step.raw.values().for_each(|v| strings(v, &mut texts));
        let found = texts.into_iter().filter_map(|t| refs::scan(t).ok());
        found.flatten().any(|(_, r)| match &r.root {
            Root::Start => matches!(self.start, Start::Event { .. }),
            Root::Step(id) => self.step(id).is_some_and(|from| self.gives(from, seen)),
            Root::Input(_) | Root::Item => false,
        })
    }

    fn gives<'a>(&'a self, from: &'a Step, seen: &mut HashSet<&'a str>) -> bool {
        match &from.kind {
            Kind::App(_)
            | Kind::Wait(_)
            | Kind::Iphone(_)
            | Kind::Replay(_)
            | Kind::Command(_)
            // What the other person said.
            | Kind::Call(_) => true,
            Kind::Bot(_) | Kind::Code(_) | Kind::Plan(_) if from.kind.reads().is_some() => {
                from.kind.reads() == Some(Reads::Apps)
            }
            // A draft gives back the words that were filled into it.
            Kind::Bot(_) | Kind::Code(_) | Kind::Plan(_) | Kind::Draft(_) => {
                !seen.contains(from.id.as_str()) && self.takes(from, seen)
            }
            Kind::If(_) | Kind::All(_) | Kind::Ask(_) | Kind::Text(_) => false,
        }
    }

    /// What a turn of this step reads: the person's choice, but never the web together with words
    /// from outside. `again`: it runs again with a note, which may be what a later step printed.
    pub fn reads(&self, step: &Step, again: bool) -> Reads {
        let sent_back_by = |s: &Step| {
            s.on_fail.action == FailAction::Retry
                && s.id != step.id
                && s.on_fail.go_to.as_deref() == Some(step.id.as_str())
                && self.gives(s, &mut HashSet::new())
        };
        let outside =
            || self.takes_outside_data(step) || again && self.steps.iter().any(sent_back_by);
        if step.kind.reads() == Some(Reads::Apps) || outside() {
            Reads::Apps
        } else {
            Reads::Web
        }
    }

    /// Steps the person sees as work; added "You say yes" steps don't count.
    pub fn step_count(&self) -> usize {
        self.steps.iter().filter(|s| !s.kind.is_ask()).count()
    }
}

/// Every text in a value, at any depth.
pub(super) fn strings<'v>(value: &'v Value, out: &mut Vec<&'v str>) {
    match value {
        Value::String(s) => out.push(s),
        Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// serde's words name the field; its position is noise here.
fn plain(e: serde_json::Error) -> String {
    let text = e.to_string();
    text.split(" at line ").next().unwrap_or(&text).to_string()
}

fn read<T: DeserializeOwned>(fields: Map<String, Value>) -> Result<T, String> {
    serde_json::from_value(Value::Object(fields)).map_err(plain)
}

fn parse_start(value: Value) -> Result<Start, String> {
    let Value::Object(mut fields) = value else {
        return Err("start must be an object".into());
    };
    match fields.remove("kind").as_ref().and_then(Value::as_str) {
        Some("time") => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Time {
                schedule: Schedule,
            }
            read::<Time>(fields).map(|t| Start::Time(t.schedule))
        }
        Some("ask") => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Ask {
                #[allow(dead_code)]
                phrase: Option<String>,
            }
            read::<Ask>(fields).map(|_| Start::Ask)
        }
        Some("event") => {
            let source = fields
                .remove("source")
                .and_then(|s| s.as_str().map(str::to_string))
                .ok_or("an event start needs a source")?;
            Ok(Start::Event { source, fields })
        }
        _ => Err("start.kind must be time, event or ask".into()),
    }
}

fn parse_kind(kind: &str, own: Map<String, Value>) -> Result<Kind, String> {
    Ok(match kind {
        "bot" => Kind::Bot(read(own)?),
        "code" => Kind::Code(read(own)?),
        "app" => Kind::App(read(own)?),
        "command" => Kind::Command(read(own)?),
        "if" => Kind::If(read(own)?),
        "all" => Kind::All(read(own)?),
        "wait" => Kind::Wait(read(own)?),
        "ask" => Kind::Ask(read(own)?),
        "text" => Kind::Text(read(own)?),
        "draft" => Kind::Draft(read(own)?),
        "call" => Kind::Call(read(own)?),
        "iphone" => Kind::Iphone(read(own)?),
        "replay" => Kind::Replay(read(own)?),
        "plan" => Kind::Plan(read(own)?),
        other => {
            return Err(format!(
                "unknown step kind \"{}\"",
                other.chars().take(40).collect::<String>()
            ))
        }
    })
}

fn parse_step(value: Value) -> Result<Step, Problem> {
    let Value::Object(raw) = value else {
        return Err(Problem::new(None, "steps", "every step must be an object"));
    };
    let id = raw.get("id").and_then(Value::as_str).map(str::to_string);
    let bad = |field: &str, why: String| Problem::new(id.as_deref(), field, why);
    let (mut common, mut own) = (Map::new(), Map::new());
    for (key, value) in &raw {
        if key == "kind" {
            continue;
        }
        let side = if COMMON.contains(&key.as_str()) {
            &mut common
        } else {
            &mut own
        };
        side.insert(key.clone(), value.clone());
    }
    let common: Common = read(common).map_err(|e| bad("step", e))?;
    let kind = raw
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("kind", "kind is missing".into()))?;
    let kind = parse_kind(kind, own).map_err(|e| bad("step", e))?;
    Ok(Step {
        id: common.id,
        title: common.title,
        after: common.after,
        branch: common.branch,
        timeout_minutes: common.timeout_minutes,
        on_fail: common.on_fail.unwrap_or_default(),
        kind,
        raw,
    })
}

/// Read a definition. This only checks its shape; [`super::validate::problems`] checks the rest.
pub fn parse(value: &Value) -> Result<Definition, Vec<Problem>> {
    let top: Top = serde_json::from_value(value.clone())
        .map_err(|e| vec![Problem::new(None, "definition", plain(e))])?;
    let mut problems = Vec::new();
    if top.format != 1 {
        problems.push(Problem::new(None, "format", "format must be 1"));
    }
    let start = parse_start(top.start)
        .map_err(|e| problems.push(Problem::new(None, "start", e)))
        .ok();
    let mut steps = Vec::new();
    for step in top.steps {
        match parse_step(step) {
            Ok(step) => steps.push(step),
            Err(problem) => problems.push(problem),
        }
    }
    match start {
        Some(start) if problems.is_empty() => Ok(Definition {
            id: top.id,
            name: top.name,
            version: top.version,
            enabled: top.enabled,
            runs_on: top.runs_on,
            brain: top.brain,
            start,
            inputs: top.inputs,
            limits: top.limits,
            steps,
        }),
        _ => Err(problems),
    }
}
