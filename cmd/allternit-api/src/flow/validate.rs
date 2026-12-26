//! The validator (contract section 2.5): runs on every save and again before every run.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

use super::errors::FlowError;
use super::refs::{self, Ref, Root};
use super::types::*;

/// Step fields whose text may hold references. Everywhere else `{{` is refused.
const TEMPLATE_FIELDS: &[&str] = &[
    "instructions",
    "args",
    "env",
    "question",
    "to",
    "chatId",
    "body",
    "subject",
    "purpose",
    "params",
    "inputs",
    "goal",
    "forEach",
];
/// iPhone actions that send by themselves: a text, call or email step does that, with its own yes.
pub(super) const SEND_ACTIONS: &[&str] =
    &["messages.send", "mail.send", "phone.call", "facetime.call"];
/// Names a step may not set for its command: they change which program runs or what it loads.
const LOCKED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "SHELL",
    "ENV",
    "BASH_ENV",
    "ZDOTDIR",
    "IFS",
    "SHELLOPTS",
    "BASHOPTS",
    "PS4",
    "NODE_OPTIONS",
    "PERL5OPT",
    "RUBYOPT",
];
const LOCKED_ENV_PREFIXES: &[&str] = &["LD_", "DYLD_", "GIT_", "PYTHON"];
const IPHONE_EVENTS: &[&str] = &[
    "alarm_stopped",
    "arrived",
    "left",
    "focus_on",
    "message_received",
    "app_opened",
    "nfc_tag",
    "carplay_connected",
    "charging",
];
const ALLTERNIT_EVENTS: &[&str] = &[
    "call.ended",
    "bot.needs_you",
    "bot.message_received",
    "bot.run_completed",
    "task.failed",
    "computer.offline",
    "spend.alert",
    "reminder.due",
];
pub const MAX_BYTES: usize = 256 * 1024;
const MAX_INTERVAL_SECONDS: i64 = 366 * 24 * 60 * 60;

/// Read and check a definition in one go; the error is ready to answer with.
pub fn check(value: &Value) -> Result<Definition, FlowError> {
    if value.to_string().len() > MAX_BYTES {
        return Err(refuse(&[Problem::new(
            None,
            "definition",
            "This is over 256 KB. Shorten some steps.",
        )]));
    }
    let def = parse(value).map_err(|p| refuse(&p))?;
    let found = problems(&def);
    if found.is_empty() {
        Ok(def)
    } else {
        Err(refuse(&found))
    }
}

/// A problem's own code wins only when it is the only kind of problem there is.
pub fn refuse(problems: &[Problem]) -> FlowError {
    let own = problems
        .first()
        .and_then(|p| p.code)
        .filter(|c| problems.iter().all(|p| p.code == Some(*c)));
    FlowError::new(own.unwrap_or("invalid_definition")).details(json!({ "problems": problems }))
}

struct Check<'a> {
    def: &'a Definition,
    ancestors: HashMap<&'a str, HashSet<String>>,
    out: Vec<Problem>,
}

pub fn problems(def: &Definition) -> Vec<Problem> {
    let mut out = Vec::new();
    top(def, &mut out);
    // Ancestor walks need known, unique ids and no cycles.
    if !graph(def, &mut out) {
        return out;
    }
    let ancestors = def
        .steps
        .iter()
        .map(|s| (s.id.as_str(), def.ancestors(&s.id)))
        .collect();
    let mut check = Check {
        def,
        ancestors,
        out,
    };
    for step in &def.steps {
        check.step(step);
    }
    check.out
}

/// At least `min` characters that aren't blank, at most `max` in all.
fn chars(text: &str, min: usize, max: usize) -> bool {
    text.trim().chars().count() >= min && text.chars().count() <= max
}

fn top(def: &Definition, out: &mut Vec<Problem>) {
    let mut bad = |field: &str, why: &str| out.push(Problem::new(None, field, why));
    if !chars(&def.name, 1, 80) {
        bad("name", "The name must be 1 to 80 characters.");
    }
    if def.name.contains("{{") {
        bad("name", "A name can't hold a reference.");
    }
    if !(1..=500).contains(&def.limits.max_runs_per_day) {
        bad("limits.maxRunsPerDay", "Runs per day must be 1 to 500.");
    }
    if !(1..=200).contains(&def.limits.max_steps_per_run) {
        bad("limits.maxStepsPerRun", "Steps per run must be 1 to 200.");
    }
    if def.inputs.len() > 10 {
        bad("inputs", "There can be at most 10 inputs.");
    }
    let mut names = HashSet::new();
    for input in &def.inputs {
        if !refs::valid_id(&input.name) || !names.insert(&input.name) {
            bad("inputs", "Every input needs its own short lowercase name.");
        }
    }
    if chat_only(def.brain.as_deref()) {
        out.push(Problem::new(None, "brain", "").code("brain_chat_only"));
    }
    start(&def.start, out);
}

/// Brains that go through our servers with a person's plan stay chat only (section 7).
pub(super) fn chat_only(brain: Option<&str>) -> bool {
    brain.is_some_and(|b| {
        [
            "plan/",
            "copilot/",
            "copilot-plan/",
            "linked/claude/",
            "claude-org/",
        ]
        .iter()
        .any(|p| b.starts_with(p))
    })
}

fn start(start: &Start, out: &mut Vec<Problem>) {
    let mut bad = |field: &str, why: &str| out.push(Problem::new(None, field, why));
    match start {
        Start::Ask => {}
        Start::Time(s) => {
            if s.timezone.parse::<chrono_tz::Tz>().is_err() {
                bad("start.schedule.timezone", "That time zone isn't known.");
            }
            let ok = s.expression.len() <= 120
                && match s.kind.as_str() {
                    "once" => chrono::DateTime::parse_from_rfc3339(&s.expression).is_ok(),
                    "interval" => crate::automation_routes::parse_interval_seconds(&s.expression)
                        .is_some_and(|secs| (60..=MAX_INTERVAL_SECONDS).contains(&secs)),
                    "cron" => crate::cron_lite::validate(&s.expression).is_ok(),
                    _ => false,
                };
            if !ok {
                bad("start.schedule", "That schedule can't be read.");
            }
        }
        Start::Event { source, fields } => {
            let text = |key: &str| fields.get(key).and_then(Value::as_str).unwrap_or("");
            let (allowed, needed): (&[&str], &[&str]) = match source.as_str() {
                "allternit" => (&["event"], &["event"]),
                "app" => (
                    &["connectorId", "event", "filter"],
                    &["connectorId", "event"],
                ),
                "github" => (&["repo", "event", "label"], &["repo", "event"]),
                // The server gives the trigger its id after the first save.
                "webhook" => (&["triggerId"], &[]),
                "iphone" => (&["event", "detail"], &["event"]),
                _ => return bad("start.source", "That start isn't known."),
            };
            if fields.keys().any(|k| !allowed.contains(&k.as_str())) {
                bad("start", "The start has a field that isn't known.");
            }
            if needed.iter().any(|k| text(k).trim().is_empty()) {
                bad("start", "The start is missing something.");
            }
            let known = match source.as_str() {
                "allternit" => ALLTERNIT_EVENTS.contains(&text("event")),
                "iphone" => {
                    IPHONE_EVENTS.contains(&text("event")) && text("detail").chars().count() <= 80
                }
                "github" => is_repo(text("repo")),
                _ => true,
            };
            if !known {
                bad("start", "That event isn't known.");
            }
            if let Some(filter) = fields.get("filter").filter(|f| !f.is_null()) {
                let read: Result<Vec<crate::mcp_wake::WhenFilter>, _> =
                    serde_json::from_value(filter.clone());
                if !read.is_ok_and(|f| crate::mcp_wake::validate_when(&f).is_ok()) {
                    bad("start.filter", "That filter can't be read.");
                }
            }
        }
    }
}

/// `owner/name`
pub fn is_repo(repo: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with('.')
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// Ids, `after` and cycles. False when the graph can't be walked.
fn graph(def: &Definition, out: &mut Vec<Problem>) -> bool {
    let before = out.len();
    if !(1..=50).contains(&def.steps.len()) {
        out.push(Problem::new(None, "steps", "There must be 1 to 50 steps."));
    }
    let mut seen = HashSet::new();
    for step in &def.steps {
        if !refs::valid_id(&step.id) {
            out.push(Problem::new(
                Some(&step.id),
                "id",
                "A step id must be short, lowercase and start with a letter.",
            ));
        }
        if !seen.insert(step.id.as_str()) {
            out.push(Problem::new(
                Some(&step.id),
                "id",
                "Two steps have the same id.",
            ));
        }
    }
    for step in &def.steps {
        for id in &step.after {
            if id == &step.id || !seen.contains(id.as_str()) {
                out.push(Problem::new(
                    Some(&step.id),
                    "after",
                    "This step comes after a step that isn't there.",
                ));
            }
        }
    }
    if out.len() == before {
        // Kahn: take away steps whose `after` is all taken; anything left is in a cycle.
        let mut taken: HashSet<&str> = HashSet::new();
        loop {
            let ready: Vec<&str> = def
                .steps
                .iter()
                .filter(|s| {
                    !taken.contains(s.id.as_str())
                        && s.after.iter().all(|a| taken.contains(a.as_str()))
                })
                .map(|s| s.id.as_str())
                .collect();
            if ready.is_empty() {
                break;
            }
            taken.extend(ready);
        }
        for step in def.steps.iter().filter(|s| !taken.contains(s.id.as_str())) {
            out.push(Problem::new(
                Some(&step.id),
                "after",
                "These steps wait for each other.",
            ));
        }
    }
    out.len() == before
}

impl<'a> Check<'a> {
    fn bad(&mut self, step: &Step, field: &str, why: &str) {
        self.out.push(Problem::new(Some(&step.id), field, why));
    }

    fn is_ancestor(&self, of: &str, id: &str) -> bool {
        self.ancestors.get(of).is_some_and(|a| a.contains(id))
    }

    fn limit(&mut self, step: &Step, field: &str, text: &str, min: usize, max: usize) {
        if !chars(text, min, max) {
            self.bad(
                step,
                field,
                &format!("This must be {min} to {max} characters."),
            );
        }
    }

    fn step(&mut self, step: &'a Step) {
        self.limit(step, "title", &step.title, 1, 80);
        if step
            .timeout_minutes
            .is_some_and(|m| !(1..=10080).contains(&m))
        {
            self.bad(
                step,
                "timeoutMinutes",
                "The time limit must be 1 to 10080 minutes.",
            );
        }
        if let Some(branch) = &step.branch {
            let of_if = self
                .def
                .step(&branch.of)
                .is_some_and(|s| matches!(s.kind, Kind::If(_)));
            if !of_if
                || !step.after.contains(&branch.of)
                || !["yes", "no"].contains(&branch.is.as_str())
            {
                self.bad(
                    step,
                    "branch",
                    "A branch must name a question this step comes after.",
                );
            }
        }
        self.on_fail(step);
        self.kind(step);
        self.references(step);
        self.approval(step);
    }

    fn on_fail(&mut self, step: &Step) {
        let f = &step.on_fail;
        if !(1..=10).contains(&f.max_tries) {
            self.bad(step, "onFail.maxTries", "Tries must be 1 to 10.");
        }
        if let Some(to) = &f.go_to {
            if f.action != FailAction::Retry || (to != &step.id && !self.is_ancestor(&step.id, to))
            {
                self.bad(
                    step,
                    "onFail.goTo",
                    "Going back works only with retry, to this step or one before it.",
                );
            }
        }
        // A covered app or iPhone step is a write. One that isn't covered may be a read, which
        // nobody knows until the app is asked; the runner never repeats a write either way.
        let writes = step.kind.sends() || self.def.asker_of(&step.id).is_some();
        if f.action == FailAction::Retry && writes {
            self.bad(
                step,
                "onFail.do",
                "A step that sends or changes something can't retry by itself.",
            );
        }
    }

    fn kind(&mut self, step: &Step) {
        match &step.kind {
            Kind::Bot(b) | Kind::Code(b) => {
                self.need(step, "botId", &b.bot_id);
                self.limit(step, "instructions", &b.instructions, 1, 8000);
                self.brain(step, b.brain.as_deref());
                self.reads(step);
                let mut names = HashSet::new();
                let good = |n: &String| {
                    // Both are in the result already.
                    !["text", "reads"].contains(&n.as_str())
                        && !n.is_empty()
                        && n.len() <= 64
                        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                };
                if b.output_fields.len() > 10
                    || !b.output_fields.iter().all(|n| good(n) && names.insert(n))
                {
                    self.bad(
                        step,
                        "outputFields",
                        "Up to 10 different one-word names, not \"text\" or \"reads\".",
                    );
                }
            }
            Kind::App(a) => {
                self.need(step, "connectorId", &a.connector_id);
                self.need(step, "tool", &a.tool);
                if Value::Object(a.args.clone()).to_string().len() > 32 * 1024 {
                    self.bad(step, "args", "This is over 32 KB.");
                }
            }
            Kind::Command(c) => {
                self.limit(step, "command", &c.command, 1, 4000);
                if c.env.len() > 20 {
                    self.bad(step, "env", "At most 20 values.");
                }
                if let Some(name) = c.env.keys().find(|n| !env_name_ok(n)) {
                    self.bad(
                        step,
                        "env",
                        &format!(
                            "The name \"{}\" can't be used here.",
                            name.chars().take(40).collect::<String>()
                        ),
                    );
                }
            }
            Kind::If(i) => {
                self.limit(step, "question", &i.question, 1, 500);
                self.brain(step, i.brain.as_deref());
                match (&i.rule, i.decide) {
                    (Some(rule), Decide::Rule) => {
                        let needs_value = !matches!(rule.op, Op::Exists | Op::Empty);
                        if needs_value && rule.value.is_none() {
                            self.bad(
                                step,
                                "rule.value",
                                "The rule needs a value to compare with.",
                            );
                        }
                        match refs::parse_path(&rule.path) {
                            Some(r) => self.reference(step, "rule.path", &r),
                            None => self.bad(step, "rule.path", "The rule doesn't name a result."),
                        }
                    }
                    (None, Decide::Rule) => self.bad(step, "rule", "Add the rule to check."),
                    _ => {}
                }
            }
            Kind::All(_) => {
                if step.after.is_empty() {
                    self.bad(step, "after", "This needs steps before it.");
                }
            }
            Kind::Wait(w) => self.wait(step, w),
            Kind::Ask(a) => self.ask(step, a),
            Kind::Text(t) => {
                let own_phone = matches!(t.from.as_str(), "my_iphone" | "my_android");
                if !own_phone && t.from != "bot_number" {
                    self.bad(step, "from", "Pick the number this text comes from.");
                }
                if t.from == "bot_number" {
                    self.need(step, "botId", t.bot_id.as_deref().unwrap_or(""));
                }
                if t.to.is_some() == t.chat_id.is_some() || (t.chat_id.is_some() && !own_phone) {
                    self.bad(
                        step,
                        "to",
                        "Pick who gets this: a number, or a chat on your phone.",
                    );
                }
                match &t.to {
                    Some(Value::Array(list))
                        if list.is_empty() || list.len() > 25 || !list.iter().all(is_number) =>
                    {
                        self.bad(step, "to", "1 to 25 phone numbers, each starting with +.");
                    }
                    Some(one) if !one.is_array() && !is_number(one) => {
                        self.bad(step, "to", "A phone number must start with +.")
                    }
                    _ => {}
                }
                self.limit(
                    step,
                    "body",
                    &t.body,
                    1,
                    if own_phone { 4000 } else { 1600 },
                );
            }
            Kind::Draft(d) => {
                if !["text", "email", "post"].contains(&d.target.as_str()) {
                    self.bad(step, "for", "A draft is for a text, an email or a post.");
                }
                self.limit(step, "to", &d.to, 1, 320);
                self.limit(step, "body", &d.body, 1, 8000);
                if let Some(subject) = &d.subject {
                    self.limit(step, "subject", subject, 1, 200);
                    if d.target != "email" {
                        self.bad(step, "subject", "Only an email has a subject.");
                    }
                }
            }
            Kind::Call(c) => {
                self.need(step, "fromBot", &c.from_bot);
                self.limit(step, "purpose", &c.purpose, 1, 500);
                if !is_number(&Value::String(c.to.clone())) {
                    self.bad(step, "to", "A phone number must start with +.");
                }
                if !(1..=30).contains(&c.max_minutes) {
                    self.bad(step, "maxMinutes", "A call can be 1 to 30 minutes.");
                }
                if !(1..=2).contains(&c.tries) {
                    self.bad(step, "tries", "A call can be tried once or twice.");
                }
            }
            Kind::Iphone(i) => {
                self.need(step, "app", &i.app);
                if i.action.is_some() == i.shortcut.is_some()
                    || (i.params.is_some() && i.action.is_none())
                {
                    self.bad(step, "action", "Pick one action or one shortcut.");
                }
                if let Some(name) = &i.shortcut {
                    self.limit(step, "shortcut", name, 1, 80);
                }
                if i.action
                    .as_deref()
                    .is_some_and(|a| SEND_ACTIONS.contains(&a))
                {
                    self.out.push(
                        Problem::new(Some(&step.id), "action", "").code("send_type_not_allowed"),
                    );
                }
            }
            Kind::Replay(r) => {
                if !["teach", "phone_skill"].contains(&r.source.as_str()) {
                    self.bad(step, "source", "Pick a skill you taught.");
                }
                self.need(step, "skillId", &r.skill_id);
            }
            Kind::Plan(p) => {
                self.limit(step, "goal", &p.goal, 1, 2000);
                self.brain(step, p.brain.as_deref());
                self.reads(step);
                if !(1..=6).contains(&p.max_helpers) {
                    self.bad(step, "maxHelpers", "1 to 6 helpers.");
                }
                if !(1..=120).contains(&p.max_minutes) {
                    self.bad(step, "maxMinutes", "1 to 120 minutes.");
                }
            }
        }
    }

    fn need(&mut self, step: &Step, field: &str, value: &str) {
        if value.trim().is_empty() || value.len() > 200 {
            self.bad(step, field, "This is missing.");
        }
    }

    fn brain(&mut self, step: &Step, brain: Option<&str>) {
        if chat_only(brain) {
            self.out
                .push(Problem::new(Some(&step.id), "brain", "").code("brain_chat_only"));
        }
    }

    /// Words from outside could make a turn that opens web pages tell somebody what it knows.
    fn reads(&mut self, step: &Step) {
        if step.kind.reads() == Some(Reads::Web) && self.def.takes_outside_data(step) {
            self.out
                .push(Problem::new(Some(&step.id), "reads", "").code("web_with_outside_data"));
        }
    }

    fn wait(&mut self, step: &Step, w: &WaitStep) {
        match (w.for_seconds, &w.event) {
            (Some(secs), None) => {
                if !(60..=604_800).contains(&secs) {
                    self.bad(step, "forSeconds", "A wait can be 1 minute to 7 days.");
                }
            }
            (None, Some(e)) => {
                let ok = match e.kind.as_str() {
                    "reply" => {
                        e.repo.is_none()
                            && e.git_ref.is_none()
                            && e.of_step.as_deref().is_some_and(|of| {
                                self.is_ancestor(&step.id, of)
                                    && self
                                        .def
                                        .step(of)
                                        .is_some_and(|s| matches!(s.kind, Kind::Text(_)))
                            })
                    }
                    "github_checks" => {
                        e.of_step.is_none()
                            && e.repo.as_deref().is_some_and(is_repo)
                            && e.git_ref
                                .as_deref()
                                .is_some_and(|r| !r.trim().is_empty() && r.len() <= 250)
                    }
                    _ => false,
                };
                if !ok {
                    self.bad(step, "event", "Wait for replies to a text before this step, or for a pull request's checks.");
                }
            }
            _ => self.bad(step, "forSeconds", "Pick a time or something to wait for."),
        }
    }

    fn ask(&mut self, step: &Step, a: &AskStep) {
        if !(1..=168).contains(&a.stop_after_hours) {
            self.bad(step, "stopAfterHours", "1 to 168 hours.");
        }
        if let Some(q) = &a.question {
            self.limit(step, "question", q, 1, 500);
        }
        if a.send_back_to
            .as_deref()
            .is_some_and(|to| !self.is_ancestor(&step.id, to))
        {
            self.bad(
                step,
                "sendBackTo",
                "Send back works only to a step before this one.",
            );
        }
        for id in &a.covers {
            let kind_ok = self.def.step(id).is_some_and(|s| {
                matches!(
                    s.kind,
                    Kind::Text(_) | Kind::Call(_) | Kind::App(_) | Kind::Iphone(_)
                )
            });
            if !kind_ok || !self.is_ancestor(id, &step.id) {
                self.bad(
                    step,
                    "covers",
                    "This can only cover sending steps that come after it.",
                );
            }
        }
    }

    /// Every text and call needs exactly one ask before it; no other step may have two.
    fn approval(&mut self, step: &Step) {
        let id = step.id.as_str();
        let covers =
            |s: &&Step| matches!(&s.kind, Kind::Ask(a) if a.covers.iter().any(|c| c == id));
        let asks: Vec<&str> = self
            .def
            .steps
            .iter()
            .filter(covers)
            .map(|s| s.id.as_str())
            .collect();
        let covered = matches!(asks.as_slice(), [one] if self.is_ancestor(id, one));
        if step.kind.sends() && !covered {
            self.out
                .push(Problem::new(Some(id), "covers", "").code("approval_step_missing"));
        } else if asks.len() > 1 {
            self.bad(step, "covers", "Two steps ask about this one.");
        }
    }

    fn references(&mut self, step: &Step) {
        for (field, value) in &step.raw {
            let mut texts = Vec::new();
            strings(value, &mut texts);
            for text in texts {
                let allowed = TEMPLATE_FIELDS.contains(&field.as_str());
                if !allowed {
                    if text.contains("{{") {
                        let why = if field == "command" {
                            "A command can't hold a reference. Put it in a value (env) and use \"$NAME\"."
                        } else {
                            "This can't hold a reference."
                        };
                        self.bad(step, field, why);
                    }
                    continue;
                }
                match refs::scan(text) {
                    Err(piece) => self.bad(
                        step,
                        field,
                        &format!("\"{piece}\" isn't a result this step can use."),
                    ),
                    Ok(found) => {
                        if field == "forEach" {
                            let whole = matches!(found.as_slice(), [(range, _)] if *range == (0..text.len()));
                            if !whole || found.iter().any(|(_, r)| r.root == Root::Item) {
                                self.bad(
                                    step,
                                    field,
                                    "This must be one list from an earlier step.",
                                );
                            }
                        }
                        for (_, r) in &found {
                            self.reference(step, field, r);
                        }
                    }
                }
            }
        }
    }

    fn reference(&mut self, step: &Step, field: &str, r: &Ref) {
        match &r.root {
            Root::Start => {}
            Root::Item => {
                if step.kind.for_each().is_none() {
                    self.bad(
                        step,
                        field,
                        "\"item\" works only in a step that runs for each one.",
                    );
                }
            }
            Root::Input(name) => {
                // `text` is always there: Siri and "run with text" fill it in.
                if name != "text" && !self.def.inputs.iter().any(|i| &i.name == name) {
                    self.bad(step, field, "This uses an input that isn't set up.");
                }
            }
            Root::Step(id) => {
                if !self.is_ancestor(&step.id, id) {
                    self.bad(step, field, "This uses a step that doesn't come before it.");
                    return;
                }
                // What you say yes to must be fixed before you are asked.
                let asker = self.def.asker_of(&step.id).map(|a| a.id.clone());
                if asker.is_some_and(|ask| !self.is_ancestor(&ask, id)) {
                    self.bad(step, field, "This uses a result that comes after your yes.");
                }
            }
        }
    }
}

/// An E.164 number, or a text with a reference that is checked once it is filled in.
fn is_number(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.contains("{{") || is_e164(s))
}

pub fn is_e164(s: &str) -> bool {
    s.strip_prefix('+').is_some_and(|d| {
        (7..=15).contains(&d.len()) && !d.starts_with('0') && d.bytes().all(|b| b.is_ascii_digit())
    })
}

pub fn env_name_ok(name: &str) -> bool {
    let shape = name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let upper = name.to_ascii_uppercase();
    shape
        && !LOCKED_ENV.contains(&upper.as_str())
        && !LOCKED_ENV_PREFIXES.iter().any(|p| upper.starts_with(p))
}
