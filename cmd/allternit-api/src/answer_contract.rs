//! Data-only answer contract shared with the workspace and cloud artifact API.
//! Schema is generated from allternit-ai/src/lib/openui/answer-contract.ts.
use serde_json::Value;
use std::sync::OnceLock;

pub const BODY_FORMAT: &str = "application/vnd.allternit.answer+json";
pub const MAX_BYTES: usize = 65536;
pub const SCHEMA: &str = include_str!("answer_contract.schema.json");
pub const MANUAL: &str = include_str!("answer_contract.manual.md");
/// Where the catalog part of MANUAL starts (allternit-ai `CATALOG_MANUAL_HEADING`).
const CATALOG_HEADING: &str = "\n### Catalog templates";

/// The manual for one gateway turn: the envelope, core templates and rules
/// always; from the catalog only the line for the template the policy picked.
/// When the manual has no catalog heading, or the picked template has no line
/// in either part, the whole manual goes (never a turn missing its template).
pub fn manual_for(template: Option<&str>) -> std::borrow::Cow<'static, str> {
    let Some((core, catalog)) = MANUAL.split_once(CATALOG_HEADING) else {
        return MANUAL.into();
    };
    let core = core.trim_end();
    let Some(id) = template else {
        return core.into();
    };
    let mut lines = catalog.lines();
    let heading = lines.next().unwrap_or_default();
    let prefix = format!("{id}: ");
    match lines.find(|line| line.starts_with(&prefix)) {
        Some(line) => format!("{core}\n\n{}{heading}\n{line}", CATALOG_HEADING.trim_start()).into(),
        None if core.contains(&format!("{id}: {{")) => core.into(),
        None => MANUAL.into(),
    }
}

/// The persistence boundary knows the artifact kind even when the caller
/// deliberately sends the old MIME type or omits the template entirely.
pub fn validate_write(kind: &str, format: &str, body: &str) -> Result<(), String> {
    if kind == "card" || format == BODY_FORMAT || format == "application/vnd.allternit.openui" {
        if format != BODY_FORMAT {
            return Err(format!(
                "New cards require {BODY_FORMAT}; saved legacy cards remain readable."
            ));
        }
        validate(body)?;
    }
    Ok(())
}

pub fn validate(code: &str) -> Result<Value, String> {
    if code.len() > MAX_BYTES {
        return Err("Answer exceeds 64 KiB.".into());
    }
    let value: Value = serde_json::from_str(code)
        .map_err(|_| "Expected a versioned answer template with JSON data.")?;
    static VALIDATOR: OnceLock<jsonschema::Validator> = OnceLock::new();
    let validator = VALIDATOR.get_or_init(|| {
        let schema: Value = serde_json::from_str(SCHEMA).expect("checked-in answer schema");
        jsonschema::options()
            .offline()
            .should_validate_formats(true)
            .build(&schema)
            .expect("valid offline answer schema")
    });
    let mut pending = vec![(&value, 0)];
    let mut count = 0;
    while let Some((v, depth)) = pending.pop() {
        count += 1;
        if count > 10000 || depth > 32 {
            return Err("Answer data is too deeply nested or too complex.".into());
        }
        match v {
            Value::Array(a) => {
                for child in a {
                    pending.push((child, depth + 1));
                }
            }
            Value::Object(o) => {
                for (key, child) in o {
                    if matches!(key.as_str(), "__proto__" | "prototype" | "constructor") {
                        return Err("Reserved data key.".into());
                    }
                    pending.push((child, depth + 1));
                }
            }
            _ => {}
        }
    }
    if !validator.is_valid(&value) {
        return Err("Answer data does not match a supported template and version.".into());
    }
    EnvelopeExtras::from_envelope(&value)?.validate()?;
    let template = value["template"].as_str().unwrap_or_default();
    let data = &value["data"];
    let array = |key: &str| data[key].as_array().expect("validated array");
    match template {
        "chart" => {
            if array("labels").len() != array("values").len() {
                return Err("Chart labels and values must have the same length.".into());
            }
            if data["kind"] == "pie"
                && array("values")
                    .iter()
                    .any(|v| v.as_f64().is_some_and(|n| n < 0.0))
            {
                return Err("Pie values must not be negative.".into());
            }
        }
        "table" => {
            if array("rows").iter().any(|row| {
                row.as_array()
                    .is_some_and(|r| r.len() != array("headers").len())
            }) {
                return Err("Every table row must match its headers.".into());
            }
        }
        "plan" => {
            if data["checked"]
                .as_array()
                .is_some_and(|checked| checked.iter().any(|v| !array("items").contains(v)))
            {
                return Err("Checked items must belong to the plan.".into());
            }
        }
        "form" | "calculator" => {
            let fields = array(if template == "form" {
                "fields"
            } else {
                "inputs"
            });
            let mut ids = std::collections::HashSet::new();
            for field in fields {
                if !ids.insert(field["id"].as_str().unwrap_or_default()) {
                    return Err("Input IDs must be unique.".into());
                }
                if let (Some(min), Some(max)) = (field["min"].as_f64(), field["max"].as_f64()) {
                    if min > max {
                        return Err("Minimum exceeds maximum.".into());
                    }
                }
                if let Some(n) = field["value"].as_f64() {
                    if field["min"].as_f64().is_some_and(|min| n < min)
                        || field["max"].as_f64().is_some_and(|max| n > max)
                    {
                        return Err("Input value is outside its bounds.".into());
                    }
                }
                if field["type"] == "select"
                    && !field["options"]
                        .as_array()
                        .expect("validated options")
                        .contains(&field["value"])
                {
                    return Err("Selected value is not an option.".into());
                }
            }
            if template == "calculator" {
                for result in array("results") {
                    let mut refs = vec![&result["value"]];
                    while let Some(v) = refs.pop() {
                        if v.get("op").is_some() {
                            refs.extend([&v["left"], &v["right"]]);
                        } else if v
                            .get("input")
                            .and_then(Value::as_str)
                            .is_some_and(|name| !ids.contains(name))
                        {
                            return Err("Calculation refers to an unknown input.".into());
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(value)
}

/// A safe channel fallback. Never exposes query arguments or executes a tool.
pub fn as_text(code: &str) -> String {
    let Ok(answer) = validate(code) else {
        return "This card could not be shown because its data did not match a supported template."
            .into();
    };
    fn scalar(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Null => "—".into(),
            _ => v.to_string(),
        }
    }
    fn bullets(v: &Value) -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|v| format!("- {}", scalar(v)))
            .collect()
    }
    fn calc(v: &Value, inputs: &Value) -> Result<f64, &'static str> {
        if let Some(n) = v.as_f64() {
            return Ok(n);
        }
        if let Some(id) = v.get("input").and_then(Value::as_str) {
            return inputs
                .as_array()
                .into_iter()
                .flatten()
                .find(|i| i["id"].as_str() == Some(id))
                .and_then(|i| i["value"].as_f64())
                .ok_or("Unknown input");
        }
        let left = calc(&v["left"], inputs)?;
        let right = calc(&v["right"], inputs)?;
        let n = match v["op"].as_str().unwrap_or_default() {
            "add" => left + right,
            "subtract" => left - right,
            "multiply" => left * right,
            "divide" if right == 0.0 => return Err("Cannot divide by zero"),
            "divide" => left / right,
            _ => return Err("Invalid calculation"),
        };
        if n.is_finite() {
            Ok(n)
        } else {
            Err("Result is outside the supported numeric range")
        }
    }
    /// A number as people write it: `21`, not `21.0`.
    fn num(v: &Value) -> String {
        match v.as_f64() {
            Some(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", n as i64),
            Some(n) => format!("{n}"),
            None => scalar(v),
        }
    }
    /// `Credit: …`, with the credit link when the card has one.
    fn credit(d: &Value) -> Option<String> {
        let text = d["credit"].as_str()?;
        Some(match d["creditUrl"].as_str() {
            Some(url) => format!("Credit: {text} ({url})"),
            None => format!("Credit: {text}"),
        })
    }
    /// The present string fields of `v`, in order, joined with ` · `.
    fn joined(v: &Value, keys: &[&str]) -> String {
        keys.iter()
            .filter_map(|k| v[*k].as_str().filter(|s| !s.is_empty()))
            .collect::<Vec<_>>()
            .join(" · ")
    }
    let d = &answer["data"];
    let mut out = vec![scalar(&answer["title"])];
    if let Some(s) = answer["summary"].as_str() {
        out.push(s.into());
    }
    match answer["template"].as_str().unwrap_or_default() {
        "quick-answer" => out.push(scalar(&d["text"])),
        "comparison" => {
            for column in d["columns"].as_array().into_iter().flatten() {
                out.push(scalar(&column["title"]));
                out.extend(bullets(&column["points"]));
            }
            if let Some(s) = d["recommendation"].as_str() {
                out.push(s.into());
            }
        }
        "decision" => {
            out.push(scalar(&d["question"]));
            out.extend(bullets(&d["options"]));
            if let Some(s) = d["recommendation"].as_str() {
                out.push(s.into());
            }
        }
        "plan" => {
            for item in d["items"].as_array().into_iter().flatten() {
                let checked = d["checked"]
                    .as_array()
                    .is_some_and(|items| items.contains(item));
                out.push(format!(
                    "[{}] {}",
                    if checked { "x" } else { " " },
                    scalar(item)
                ));
            }
        }
        "how-to" => {
            out.extend(bullets(&d["steps"]));
            out.push(format!("Verify: {}", scalar(&d["verification"])));
        }
        "troubleshooting" => {
            out.push(format!("Cause: {}", scalar(&d["cause"])));
            out.extend(bullets(&d["fix"]));
            out.push(format!("Verify: {}", scalar(&d["verify"])));
        }
        "status-report" => {
            for (key, label) in [
                ("done", "Done"),
                ("inProgress", "In progress"),
                ("blocked", "Blocked"),
                ("next", "Next"),
            ] {
                out.push(format!("{label}:"));
                let rows = bullets(&d[key]);
                if rows.is_empty() {
                    out.push("None reported.".into());
                } else {
                    out.extend(rows);
                }
            }
        }
        "research-brief" => {
            for finding in d["findings"].as_array().into_iter().flatten() {
                out.push(format!(
                    "- {} ({})",
                    scalar(&finding["text"]),
                    scalar(&finding["url"])
                ));
            }
            out.push("Open questions:".into());
            out.extend(bullets(&d["openQuestions"]));
        }
        "table" => {
            out.push(
                d["headers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(scalar)
                    .collect::<Vec<_>>()
                    .join(" | "),
            );
            for row in d["rows"].as_array().into_iter().flatten() {
                out.push(
                    row.as_array()
                        .into_iter()
                        .flatten()
                        .map(scalar)
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
            }
            if d.get("query").is_some() {
                out.push("Open in Allternit for current connected records.".into());
            }
            out.push(format!("Source: {}", scalar(&d["source"])));
        }
        "chart" => {
            for (label, value) in d["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .zip(d["values"].as_array().into_iter().flatten())
            {
                out.push(format!("{}: {}", scalar(label), scalar(value)));
            }
            out.push(format!("Source: {}", scalar(&d["source"])));
        }
        "form" => {
            for field in d["fields"].as_array().into_iter().flatten() {
                out.push(format!(
                    "{}: {}",
                    scalar(&field["label"]),
                    scalar(&field["value"])
                ));
            }
            out.push("Open in Allternit to fill in this form.".into());
        }
        "calculator" => {
            for result in d["results"].as_array().into_iter().flatten() {
                let value = match calc(&result["value"], &d["inputs"]) {
                    Ok(n) => match result["format"].as_str().unwrap_or("number") {
                        "currency" => format!(
                            "{} {:.2}",
                            result["unit"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("USD"),
                            n
                        ),
                        "percent" => format!("{n}%"),
                        _ => format!(
                            "{n}{}",
                            result["unit"]
                                .as_str()
                                .map(|u| format!(" {u}"))
                                .unwrap_or_default()
                        ),
                    },
                    Err(reason) => reason.into(),
                };
                out.push(format!(
                    "{}: {} ({})",
                    scalar(&result["label"]),
                    value,
                    scalar(&result["note"])
                ));
            }
        }
        "weather" => {
            let unit = d["unit"].as_str().unwrap_or("C");
            out.push(format!("{} · {}", scalar(&d["location"]), scalar(&d["observedAt"])));
            out.push(format!("{}°{unit}, {}", num(&d["temperature"]), scalar(&d["conditions"])));
            out.push(format!("Humidity {}% · Wind {}", num(&d["humidity"]), scalar(&d["wind"])));
            let forecast = d["forecast"].as_array().into_iter().flatten().collect::<Vec<_>>();
            if !forecast.is_empty() {
                out.push("Forecast:".into());
                for day in forecast {
                    let mut row = format!(
                        "- {}: {}°/{}°{unit}, {}",
                        scalar(&day["day"]),
                        num(&day["high"]),
                        num(&day["low"]),
                        scalar(&day["conditions"])
                    );
                    if let Some(p) = day["precipitation"].as_str() {
                        row.push_str(&format!(", {p}"));
                    }
                    out.push(row);
                }
            }
            out.push(format!("Source: {}", scalar(&d["source"])));
            out.extend(credit(d));
        }
        "image-gallery" => {
            for image in d["images"].as_array().into_iter().flatten() {
                let label = image["caption"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| image["alt"].as_str().unwrap_or_default());
                out.push(format!("- {label}: {}", scalar(&image["url"])));
                let mut about = Vec::new();
                if let Some(c) = image["credit"].as_str() {
                    about.push(format!("Credit: {c}"));
                }
                if let Some(l) = image["license"].as_str() {
                    about.push(format!("License: {l}"));
                }
                if let Some(u) = image["sourceUrl"].as_str() {
                    about.push(format!("Source: {u}"));
                }
                if !about.is_empty() {
                    out.push(format!("  {}", about.join(" · ")));
                }
            }
        }
        "time-zones" => {
            out.push(scalar(&d["reference"]));
            for zone in d["zones"].as_array().into_iter().flatten() {
                out.push(format!(
                    "- {} ({}): {}, {} · {}",
                    scalar(&zone["place"]),
                    scalar(&zone["zone"]),
                    scalar(&zone["time"]),
                    scalar(&zone["date"]),
                    scalar(&zone["offset"])
                ));
            }
            out.extend(credit(d));
        }
        "conversion" => {
            let (from, to) = (&d["from"], &d["to"]);
            out.push(format!(
                "{} {} = {} {}",
                num(&from["value"]),
                scalar(&from["unit"]),
                num(&to["value"]),
                scalar(&to["unit"])
            ));
            let mut rate = Vec::new();
            if d.get("rate").is_some() {
                rate.push(format!(
                    "Rate: 1 {} = {} {}",
                    scalar(&from["unit"]),
                    num(&d["rate"]),
                    scalar(&to["unit"])
                ));
            }
            if let Some(as_of) = d["asOf"].as_str() {
                rate.push(format!("As of {as_of}"));
            }
            if !rate.is_empty() {
                out.push(rate.join(" · "));
            }
            let also = d["also"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| format!("{} {}", num(&v["value"]), scalar(&v["unit"])))
                .collect::<Vec<_>>();
            if !also.is_empty() {
                out.push(format!("Also: {}", also.join(", ")));
            }
            out.extend(credit(d));
        }
        "link-preview" => {
            let head = joined(d, &["title", "siteName"]);
            out.push(head);
            if let Some(desc) = d["description"].as_str().filter(|s| !s.trim().is_empty()) {
                out.push(desc.into());
            }
            out.push(scalar(&d["url"]));
            if let Some(p) = d["published"].as_str() {
                out.push(format!("Published: {p}"));
            }
            out.extend(credit(d));
        }
        "places" => {
            let near = d["near"].as_str().map(|n| format!(" near {n}")).unwrap_or_default();
            out.push(format!("{}{near}", scalar(&d["query"])));
            let places = d["places"].as_array().into_iter().flatten().collect::<Vec<_>>();
            if places.is_empty() {
                out.push("No places found.".into());
            }
            for place in places {
                let mut row = format!("- {}", joined(place, &["name", "address", "category", "distance"]));
                if let Some(url) = place["url"].as_str() {
                    row.push_str(&format!(" ({url})"));
                }
                out.push(row);
            }
            out.extend(credit(d));
        }
        // A draft to read and copy. It never tells the reader to send anything:
        // the card has no send action, and neither does its channel text.
        "writing" => {
            if let Some(to) = d["to"].as_str() {
                out.push(format!("To: {to}"));
            }
            if let Some(subject) = d["subject"].as_str() {
                out.push(format!("Subject: {subject}"));
            }
            out.push(String::new());
            out.push(scalar(&d["body"]));
            for alt in d["alternatives"].as_array().into_iter().flatten() {
                out.push(String::new());
                out.push(format!("{}:", scalar(&alt["label"])));
                out.push(scalar(&alt["body"]));
            }
        }
        _ => {
            fn lines(value: &Value, prefix: &str, out: &mut Vec<String>) {
                match value {
                    Value::Object(map) => for (key, child) in map {
                        if key == "query" || key == "args" { continue; }
                        lines(child, &if prefix.is_empty() { key.clone() } else { format!("{prefix} · {key}") }, out);
                    },
                    Value::Array(items) => for (i, child) in items.iter().enumerate() { lines(child, &format!("{prefix} {}", i+1), out); },
                    _ => out.push(format!("{prefix}: {}", scalar(value))),
                }
            }
            lines(d, "", &mut out);
        }
    }
    out.join("\n")
}

// ---------------------------------------------------------------------------------------------
// Envelope v1 additive fields and the channel-card contract (OpenUI channels program).
// Spec: handoffs/openui-channels-2026-12-01/CONTRACT.md. TS mirror: allternit-ai
// src/lib/openui/answer-contract.ts (and its gizzi-code copy). Every field is optional, so
// envelopes saved before these fields still parse; the JSON field names match the TS ones.
// ---------------------------------------------------------------------------------------------

/// App region height in CSS pixels: 160–480, absent = 280.
pub const APP_HEIGHT_MIN: u32 = 160;
pub const APP_HEIGHT_MAX: u32 = 480;
pub const APP_HEIGHT_DEFAULT: u32 = 280;
pub const MAX_ACTIONS: usize = 4;
pub const MAX_PRIMARY_ACTIONS: usize = 1;
pub const MAX_ACTION_LABEL_CHARS: usize = 40;
pub const MAX_ANSWER_LINE_CHARS: usize = 240;
/// WhatsApp: Card(text, buttons ≤3, footer?); labels clip at 20 characters; no edits (results
/// go out as a follow-up message); text only outside the 24-hour customer-service window.
pub const WHATSAPP_MAX_BUTTONS: usize = 3;
pub const WHATSAPP_BUTTON_LABEL_MAX_CHARS: usize = 20;
pub const WHATSAPP_SESSION_WINDOW_HOURS: i64 = 24;
/// Telegram `callback_data` limit. The `ca:` id is used on every provider (one parser).
pub const TELEGRAM_CALLBACK_MAX_BYTES: usize = 64;
pub const CHANNEL_CALLBACK_PREFIX: &str = "ca";
pub const CARD_ID_PREFIX_CHARS: usize = 8;
/// Reserved action ids for the buttons the runtime adds. Never valid envelope ids (they hold a dot).
pub const CHANNEL_ACTION_ALLOW: &str = "ca.allow";
pub const CHANNEL_ACTION_CANCEL: &str = "ca.cancel";
pub const CHANNEL_ACTION_SUBMIT: &str = "ca.submit";
/// Callback tokens: `0`–`3` = actions[n]; `y` Allow, `x` Cancel, `s` form submit.
pub const CALLBACK_TOKEN_ALLOW: &str = "y";
pub const CALLBACK_TOKEN_CANCEL: &str = "x";
pub const CALLBACK_TOKEN_SUBMIT: &str = "s";
/// Reserved `$state` keys for the Allow step; the compiler reads them.
pub const STATE_KEY_PENDING: &str = "$ca_pending";
pub const STATE_KEY_STAGE: &str = "$ca_stage";
pub const STATE_KEY_NOTE: &str = "$ca_note";
/// Env for the spawned `gizzi channel-card render`: set these, and remove the listed names.
pub const CHANNEL_COMPILER_ENV: &[(&str, &str)] = &[("DO_NOT_TRACK", "1")];
pub const CHANNEL_COMPILER_ENV_REMOVE: &[&str] = &["OPENUI_RUNTIME_TELEMETRY_ENABLED"];

/// An MCP App (`ui://` resource) shown inside the card. Channels show "Open in Allternit" instead.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerAppRegion {
    pub server_id: String,
    pub resource_uri: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_input: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
}

impl AnswerAppRegion {
    /// The height to draw: absent = 280, always within 160–480.
    pub fn height_px(&self) -> u32 {
        clamp_app_height(self.height)
    }
}

pub fn clamp_app_height(height: Option<f64>) -> u32 {
    match height {
        Some(h) if h.is_finite() => {
            h.round()
                .clamp(APP_HEIGHT_MIN as f64, APP_HEIGHT_MAX as f64) as u32
        }
        _ => APP_HEIGHT_DEFAULT,
    }
}

pub fn validate_app(app: &AnswerAppRegion) -> Result<(), String> {
    let rest = app.resource_uri.strip_prefix("ui://").unwrap_or_default();
    if rest.is_empty() || rest.chars().any(char::is_whitespace) {
        return Err("The app region must name a ui:// resource.".into());
    }
    if app.server_id.trim().is_empty() {
        return Err("The app region must name its server.".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerActionRole {
    Primary,
    Later,
    Dismiss,
    Edit,
    Open,
}

/// `mutation` calls `server_id`/`tool` and always goes through Allow (inbox approve path,
/// pinned by `content_hash`); `reply` sends the label as the next user turn; `inbox` acts
/// on the card's inbox item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnswerActionKind {
    Mutation,
    Reply,
    Inbox,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerAction {
    pub id: String,
    pub label: String,
    pub role: AnswerActionRole,
    pub kind: AnswerActionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
}

/// Mirrors `answerActionProblems` in answer-contract.ts.
pub fn validate_actions(actions: &[AnswerAction]) -> Result<(), String> {
    if actions.len() > MAX_ACTIONS {
        return Err(format!("At most {MAX_ACTIONS} actions."));
    }
    let primaries = actions
        .iter()
        .filter(|a| a.role == AnswerActionRole::Primary)
        .count();
    if primaries > MAX_PRIMARY_ACTIONS {
        return Err("At most one primary action.".into());
    }
    let mut ids = std::collections::HashSet::new();
    for a in actions {
        if !ids.insert(a.id.as_str()) {
            return Err("Action IDs must be unique.".into());
        }
        let chars = a.label.chars().count();
        if chars == 0 || chars > MAX_ACTION_LABEL_CHARS {
            return Err(format!(
                "{}: label must be 1–{MAX_ACTION_LABEL_CHARS} characters.",
                a.id
            ));
        }
        let is_mutation = a.kind == AnswerActionKind::Mutation;
        if is_mutation && (a.server_id.is_none() || a.tool.is_none()) {
            return Err(format!("{}: a mutation names its serverId and tool.", a.id));
        }
        if !is_mutation && (a.tool.is_some() || a.args.is_some()) {
            return Err(format!("{}: only a mutation carries a tool or args.", a.id));
        }
    }
    Ok(())
}

/// The additive envelope fields, read from a full envelope (other keys are ignored here).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeExtras {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AnswerAppRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<AnswerAction>>,
}

impl EnvelopeExtras {
    pub fn from_envelope(envelope: &Value) -> Result<Self, String> {
        let mut picked = serde_json::Map::new();
        for key in ["app", "answerLine", "actions"] {
            if let Some(v) = envelope.get(key) {
                picked.insert(key.into(), v.clone());
            }
        }
        serde_json::from_value(Value::Object(picked))
            .map_err(|_| "The card's app, answer line or actions are malformed.".to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(app) = &self.app {
            validate_app(app)?;
        }
        if let Some(line) = &self.answer_line {
            let chars = line.chars().count();
            if chars == 0 || chars > MAX_ANSWER_LINE_CHARS {
                return Err("The answer line must be 1–240 characters.".into());
            }
        }
        validate_actions(self.actions.as_deref().unwrap_or_default())
    }
}

/// WhatsApp keeps at most 3 buttons: `edit` goes first, then non-primary actions from the end.
/// Order is kept. Mirrors `whatsappActions` in answer-contract.ts.
pub fn whatsapp_actions(actions: &[AnswerAction]) -> Vec<AnswerAction> {
    let mut kept = actions.to_vec();
    for pass in [true, false] {
        let mut i = kept.len();
        while i > 0 && kept.len() > WHATSAPP_MAX_BUTTONS {
            i -= 1;
            let drop = if pass {
                kept[i].role == AnswerActionRole::Edit
            } else {
                kept[i].role != AnswerActionRole::Primary
            };
            if drop {
                kept.remove(i);
            }
        }
    }
    kept.truncate(WHATSAPP_MAX_BUTTONS);
    kept
}

/// Clip a label to `max` characters, ending with "…" when cut. Mirrors `clipLabel`.
pub fn clip_label(label: &str, max: usize) -> String {
    if label.chars().count() <= max {
        return label.to_string();
    }
    let mut out: String = label.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ChannelProvider {
    Slack,
    Teams,
    Discord,
    Telegram,
    Whatsapp,
}

impl ChannelProvider {
    pub const ALL: [ChannelProvider; 5] = [
        ChannelProvider::Slack,
        ChannelProvider::Teams,
        ChannelProvider::Discord,
        ChannelProvider::Telegram,
        ChannelProvider::Whatsapp,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ChannelProvider::Slack => "slack",
            ChannelProvider::Teams => "teams",
            ChannelProvider::Discord => "discord",
            ChannelProvider::Telegram => "telegram",
            ChannelProvider::Whatsapp => "whatsapp",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }

    /// WhatsApp cannot edit a sent message: results go out as a follow-up.
    pub fn edits_messages(self) -> bool {
        self != ChannelProvider::Whatsapp
    }
}

/// Per provider: `rich` = compiled card, `text` = plain fallback. A missing provider is rich.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum CardPref {
    #[default]
    Rich,
    Text,
}

/// Body of `GET/PUT /api/v1/channels/card-prefs`.
pub type ChannelCardPrefs = std::collections::BTreeMap<ChannelProvider, CardPref>;

pub fn card_pref(prefs: &ChannelCardPrefs, provider: ChannelProvider) -> CardPref {
    prefs.get(&provider).copied().unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelActor {
    pub platform_user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// One button press or control change, normalized from any provider's webhook.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAction {
    /// Always 1.
    pub v: u8,
    pub provider: ChannelProvider,
    pub binding_id: String,
    pub conversation_id: String,
    pub message_id: String,
    /// The full channel_cards.card_id the press resolved to.
    pub card_id: String,
    /// An envelope action id, or CHANNEL_ACTION_ALLOW / _CANCEL / _SUBMIT.
    pub action_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<serde_json::Map<String, Value>>,
    pub actor: ChannelActor,
    pub is_owner: bool,
}

impl ChannelAction {
    pub const VERSION: u8 = 1;

    pub fn is_supported(&self) -> bool {
        self.v == Self::VERSION
    }
}

/// First 8 characters of the card id, dashes removed, lowercase.
pub fn card_id_prefix(card_id: &str) -> String {
    card_id
        .chars()
        .filter(|c| *c != '-')
        .take(CARD_ID_PREFIX_CHARS)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// `ca:<cardId8>:<token>`, used as Slack action_id, Discord custom_id, Telegram
/// callback_data, Teams `data.ca` and the WhatsApp reply id.
pub fn channel_callback_id(card_id: &str, token: &str) -> String {
    format!(
        "{CHANNEL_CALLBACK_PREFIX}:{}:{token}",
        card_id_prefix(card_id)
    )
}

/// `(cardId8, token)` from a `ca:` callback id; None for anything else (e.g. Telegram `fa:`).
pub fn parse_channel_callback_id(raw: &str) -> Option<(String, String)> {
    let rest = raw.strip_prefix("ca:")?;
    let (card, token) = rest.split_once(':')?;
    let card_ok = !card.is_empty()
        && card.len() <= CARD_ID_PREFIX_CHARS
        && card
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase());
    let token_ok = matches!(token, "0" | "1" | "2" | "3" | "y" | "x" | "s");
    (card_ok && token_ok).then(|| (card.to_string(), token.to_string()))
}

/// The callback token for an engine actionMap key: `a2` → `2`, `allow` → `y`.
pub fn channel_callback_token(lang_key: &str) -> Option<&'static str> {
    match lang_key {
        "allow" => Some(CALLBACK_TOKEN_ALLOW),
        "cancel" => Some(CALLBACK_TOKEN_CANCEL),
        "submit" => Some(CALLBACK_TOKEN_SUBMIT),
        "a0" => Some("0"),
        "a1" => Some("1"),
        "a2" => Some("2"),
        "a3" => Some("3"),
        _ => None,
    }
}

/// The ChannelAction.action_id a token stands for, given the card's envelope actions.
pub fn channel_action_id_for_token(token: &str, actions: &[AnswerAction]) -> Option<String> {
    match token {
        CALLBACK_TOKEN_ALLOW => Some(CHANNEL_ACTION_ALLOW.into()),
        CALLBACK_TOKEN_CANCEL => Some(CHANNEL_ACTION_CANCEL.into()),
        CALLBACK_TOKEN_SUBMIT => Some(CHANNEL_ACTION_SUBMIT.into()),
        "0" | "1" | "2" | "3" => actions
            .get(token.parse::<usize>().ok()?)
            .map(|a| a.id.clone()),
        _ => None,
    }
}

/// `GET /api/v1/inbox?scope=ready` counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadyCounts {
    pub count: u32,
    pub newest_seq: i64,
    pub seen_seq: i64,
}

impl ReadyCounts {
    /// Show the sequence only when something new arrived since the last skip or all-answered.
    pub fn should_show(&self) -> bool {
        self.count > 0 && self.newest_seq > self.seen_seq
    }
}

/// `GET /api/v1/inbox?scope=ready` body. `T` is the runtime's inbox item.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ReadyInboxResponse<T = Value> {
    pub items: Vec<T>,
    pub ready: ReadyCounts,
}

/// `POST /api/v1/inbox/ready/seen` body. The stored marker only moves forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadySeenRequest {
    pub seq: i64,
}

/// The engine interaction, keyed by Lang actionMap key (not the callback token).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCardInteraction {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch: Option<serde_json::Map<String, Value>>,
}

/// stdin of `gizzi channel-card render --provider <p>`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChannelCardRenderInput {
    pub envelope: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interaction: Option<ChannelCardInteraction>,
    /// Web app base URL for the "Open in Allternit" link; the compiler defaults to https://ai.allternit.com.
    #[serde(default, rename = "webUrl", skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// One chart request (@openuidev/channels ChartSpec). allternit-api draws the PNG.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelChartSpec {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub labels: Vec<String>,
    pub values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_label: Option<String>,
}

/// stdout of `gizzi channel-card render`: the engine's RenderResult plus the Lang source.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCardRenderOutput {
    /// The provider payload (Block Kit blocks, Components V2, Adaptive Card, Telegram
    /// message, WhatsApp interactive).
    pub output: Value,
    /// Plain fallback text (notifications and the `text` card pref).
    pub text: String,
    /// Lang key -> `{kind:"action",plan}` | `{kind:"input",target}`.
    #[serde(default)]
    pub action_map: serde_json::Map<String, Value>,
    #[serde(default)]
    pub charts: Vec<ChannelChartSpec>,
    /// Form id -> FormSpec.
    #[serde(default)]
    pub forms: serde_json::Map<String, Value>,
    #[serde(default)]
    pub state: serde_json::Map<String, Value>,
    pub lang_source: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gateway_manual_carries_only_the_picked_template() {
        let core = manual_for(None);
        assert!(core.starts_with("## Enforced answer templates"));
        assert!(core.contains("tagged `openui`"));
        assert!(core.contains("calculator: {inputs:"));
        assert!(!core.contains("### Catalog templates"));
        assert!(core.len() < MANUAL.len() / 2);
        assert_eq!(manual_for(Some("comparison")), core);
        let weather = manual_for(Some("weather"));
        assert!(weather.starts_with(&*core));
        assert!(weather.contains("\nweather: "));
        assert!(!weather.contains("\nfaq: "));
        // Unknown template: the whole manual, never a turn without its template.
        assert_eq!(manual_for(Some("no-such-template")), MANUAL);
        // Every catalog template has its own line (the split never falls back for a real one).
        let examples: Vec<Value> = serde_json::from_str(include_str!("answer_catalog.examples.json")).unwrap();
        for example in examples {
            let id = example["template"].as_str().unwrap();
            assert_ne!(manual_for(Some(id)), MANUAL, "{id}");
        }
    }

    #[test]
    fn every_catalog_example_passes_server_validation_and_has_readable_channel_content() {
        let examples: Vec<Value> = serde_json::from_str(include_str!("answer_catalog.examples.json")).unwrap();
        for example in examples {
            let code = example.to_string();
            assert!(validate(&code).is_ok(), "{}", example["template"]);
            assert!(as_text(&code).lines().count() > 1, "{}", example["template"]);
        }
    }

    #[test]
    fn accepts_data_and_refuses_layouts_versions_and_bad_rows() {
        let good = json!({"version":1,"template":"table","title":"Records","data":{"headers":["Name"],"rows":[["A"]],"source":"User input"}});
        assert!(validate(&good.to_string()).is_ok());
        let mut bad = good.clone();
        bad["data"]["rows"] = json!([["A", "B"]]);
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = good.clone();
        bad["version"] = json!(2);
        assert!(validate(&bad.to_string()).is_err());
        let mut bad = good;
        bad["html"] = json!("<script>danger()</script>");
        assert!(validate(&bad.to_string()).is_err());
        assert!(validate("root = Answer(\"Bypass\", [Text(\"x\")])").is_err());
    }

    #[test]
    fn refuses_bad_dimensions_references_and_bounds() {
        assert!(validate(&json!({"version":1,"template":"chart","title":"Chart","data":{"kind":"bar","labels":["A"],"values":[],"source":"User"}}).to_string()).is_err());
        let mut calc = json!({"version":1,"template":"calculator","title":"Calc","data":{"inputs":[{"id":"a","label":"A","value":1,"min":0,"max":2}],"results":[{"label":"Result","value":{"input":"missing"},"note":"Input"}]}});
        assert!(validate(&calc.to_string()).is_err());
        calc["data"]["results"][0]["value"] = json!({"input":"a"});
        assert!(validate(&calc.to_string()).is_ok());
        calc["data"]["inputs"][0]["min"] = json!(3);
        assert!(validate(&calc.to_string()).is_err());
    }

    #[test]
    fn fallback_hides_query_arguments() {
        let body = json!({"version":1,"template":"table","title":"Deals","data":{"headers":["Title"],"rows":[],"source":"CRM","query":{"tool":"crm__list","args":{"private":"do not show"}}}}).to_string();
        assert!(as_text(&body).contains("Deals"));
        assert!(!as_text(&body).contains("do not show"));
    }

    #[test]
    fn write_gate_cannot_be_bypassed_with_a_legacy_or_unrelated_mime() {
        assert!(validate_write("card", "text/plain", "bypass").is_err());
        assert!(validate_write(
            "card",
            "application/vnd.allternit.openui",
            "root = Answer()"
        )
        .is_err());
        assert!(validate_write("page", BODY_FORMAT, "not JSON").is_err());
        assert!(validate_write("page", "text/html", "<p>A requested page</p>").is_ok());
    }

    #[test]
    fn channel_calculators_report_the_result_and_never_fabricate_zero_on_division_errors() {
        let mut answer = json!({"version":1,"template":"calculator","title":"Bill","data":{"inputs":[{"id":"people","label":"People","value":4,"min":0,"max":12}],"results":[{"label":"Each pays","value":{"op":"divide","left":120,"right":{"input":"people"}},"format":"currency","unit":"USD","note":"Your inputs"}]}});
        assert!(as_text(&answer.to_string()).contains("Each pays: USD 30.00 (Your inputs)"));
        answer["data"]["inputs"][0]["value"] = json!(0);
        assert!(as_text(&answer.to_string()).contains("Cannot divide by zero"));
    }

    #[test]
    fn channel_forms_show_labelled_values_instead_of_schema_internals() {
        let answer = json!({"version":1,"template":"form","title":"Contact","data":{"fields":[{"id":"private_id","label":"Name","type":"text","value":"Eoj"}],"submitLabel":"Continue"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("Name: Eoj"));
        assert!(!text.contains("private_id"));
    }

    #[test]
    fn channel_weather_shows_the_forecast_and_credit() {
        let answer = json!({"version":1,"template":"weather","title":"Chicago now","data":{"location":"Chicago, IL","observedAt":"2:00 PM","temperature":21,"unit":"C","conditions":"Partly cloudy","humidity":46,"wind":"NE 11 km/h","source":"MET Norway","forecast":[{"day":"Mon","high":23,"low":14,"conditions":"Sunny","precipitation":"0 mm"},{"day":"Tue","high":19.5,"low":12,"conditions":"Showers"}],"credit":"MET Norway (CC BY 4.0)","creditUrl":"https://api.met.no/"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("21°C, Partly cloudy"), "{text}");
        assert!(text.contains("Humidity 46% · Wind NE 11 km/h"), "{text}");
        assert!(text.contains("- Mon: 23°/14°C, Sunny, 0 mm"), "{text}");
        assert!(text.contains("- Tue: 19.5°/12°C, Showers"), "{text}");
        assert!(text.contains("Credit: MET Norway (CC BY 4.0) (https://api.met.no/)"), "{text}");
        // Without a forecast there is no empty "Forecast:" heading.
        let mut bare = answer.clone();
        bare["data"].as_object_mut().unwrap().remove("forecast");
        assert!(!as_text(&bare.to_string()).contains("Forecast:"));
    }

    #[test]
    fn channel_image_gallery_keeps_credit_license_and_source() {
        let answer = json!({"version":1,"template":"image-gallery","title":"Lake","data":{"images":[{"url":"https://img.example/1.jpg","alt":"A pier","caption":"Morning pier","credit":"Jane Doe","license":"CC BY 4.0","sourceUrl":"https://commons.example/1"},{"url":"https://img.example/2.jpg","alt":"A skyline","caption":""}]}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("- Morning pier: https://img.example/1.jpg"), "{text}");
        assert!(text.contains("  Credit: Jane Doe · License: CC BY 4.0 · Source: https://commons.example/1"), "{text}");
        assert!(text.contains("- A skyline: https://img.example/2.jpg"), "{text}");
    }

    #[test]
    fn channel_time_zones_list_every_zone() {
        let answer = json!({"version":1,"template":"time-zones","title":"Your call","data":{"reference":"When it is 9:00 AM in Chicago","zones":[{"place":"Chicago","zone":"America/Chicago","time":"9:00 AM","date":"Tue, Nov 17","offset":"UTC-06:00"},{"place":"Tokyo","zone":"Asia/Tokyo","time":"12:00 AM","date":"Wed, Nov 18","offset":"UTC+09:00"}],"credit":"IANA time zone database"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("When it is 9:00 AM in Chicago"), "{text}");
        assert!(text.contains("- Tokyo (Asia/Tokyo): 12:00 AM, Wed, Nov 18 · UTC+09:00"), "{text}");
        assert!(text.contains("Credit: IANA time zone database"), "{text}");
    }

    #[test]
    fn channel_conversion_states_the_result_rate_and_credit() {
        let answer = json!({"version":1,"template":"conversion","title":"USD to EUR","data":{"kind":"currency","from":{"value":100,"unit":"USD"},"to":{"value":92.4,"unit":"EUR"},"rate":0.924,"asOf":"Nov 16, 2026","also":[{"value":78.9,"unit":"GBP"},{"value":15410,"unit":"JPY"}],"credit":"Frankfurter (ECB)"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("100 USD = 92.4 EUR"), "{text}");
        assert!(text.contains("Rate: 1 USD = 0.924 EUR · As of Nov 16, 2026"), "{text}");
        assert!(text.contains("Also: 78.9 GBP, 15410 JPY"), "{text}");
        assert!(text.contains("Credit: Frankfurter (ECB)"), "{text}");
        let unit = json!({"version":1,"template":"conversion","title":"Miles","data":{"kind":"unit","from":{"value":5,"unit":"mi"},"to":{"value":8.04672,"unit":"km"},"credit":"Local maths"}});
        let text = as_text(&unit.to_string());
        assert!(text.contains("5 mi = 8.04672 km") && !text.contains("Rate:"), "{text}");
    }

    #[test]
    fn channel_link_preview_shows_the_page_and_its_url() {
        let answer = json!({"version":1,"template":"link-preview","title":"Shared article","data":{"url":"https://example.com/notes","title":"Field notes","siteName":"Example Journal","description":"A calm summary.","published":"Nov 12, 2026","credit":"Preview from example.com"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("Field notes · Example Journal"), "{text}");
        assert!(text.contains("A calm summary."), "{text}");
        assert!(text.contains("https://example.com/notes"), "{text}");
        assert!(text.contains("Published: Nov 12, 2026"), "{text}");
        assert!(text.contains("Credit: Preview from example.com"), "{text}");
    }

    #[test]
    fn channel_places_list_name_address_and_link() {
        let answer = json!({"version":1,"template":"places","title":"Coffee","data":{"query":"Coffee","near":"Riverwalk","places":[{"name":"Harbor Beans","address":"120 Example Ave","category":"Cafe","distance":"250 m","url":"https://example.com/map/1"},{"name":"Alder","address":"9 Alder Ct"}],"credit":"© OpenStreetMap contributors","creditUrl":"https://www.openstreetmap.org/copyright"}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("Coffee near Riverwalk"), "{text}");
        assert!(text.contains("- Harbor Beans · 120 Example Ave · Cafe · 250 m (https://example.com/map/1)"), "{text}");
        assert!(text.contains("- Alder · 9 Alder Ct"), "{text}");
        assert!(text.contains("Credit: © OpenStreetMap contributors (https://www.openstreetmap.org/copyright)"), "{text}");
        let empty = json!({"version":1,"template":"places","title":"Coffee","data":{"query":"Coffee","places":[],"credit":"OSM"}});
        assert!(as_text(&empty.to_string()).contains("No places found."));
    }

    #[test]
    fn channel_writing_is_the_draft_with_subject_and_to_and_never_a_send_instruction() {
        let answer = json!({"version":1,"template":"writing","title":"Reply to Maya","data":{"variant":"email","to":"Maya Chen","subject":"Re: Friday","body":"Hi Maya,\n\nFriday at 2 PM works.\n\nThanks,\nJordan","alternatives":[{"label":"Shorter","body":"Friday at 2 works."}]}});
        let text = as_text(&answer.to_string());
        assert!(text.contains("To: Maya Chen\nSubject: Re: Friday\n\nHi Maya,\n\nFriday at 2 PM works."), "{text}");
        assert!(text.contains("Shorter:\nFriday at 2 works."), "{text}");
        assert!(!text.to_lowercase().contains("send"), "{text}");
        let note = json!({"version":1,"template":"writing","title":"Note","data":{"variant":"note","body":"Buy milk."}});
        let text = as_text(&note.to_string());
        assert!(text.contains("Buy milk.") && !text.contains("To:") && !text.contains("Subject:"), "{text}");
        assert!(!text.to_lowercase().contains("send"), "{text}");
    }

    fn card() -> Value {
        json!({"version":1,"template":"quick-answer","title":"ALT-218","data":{"text":"Needs an owner."},
        "app":{"serverId":"linear","resourceUri":"ui://linear/issue","title":"ALT-218"},
        "answerLine":"Assign Dana and set Thursday?",
        "actions":[
            {"id":"apply","label":"Apply changes","role":"primary","kind":"mutation","serverId":"linear","tool":"update_issue","args":{"id":"ALT-218"}},
            {"id":"later","label":"Later","role":"later","kind":"inbox"}
        ]})
    }

    #[test]
    fn envelope_extras_parse_and_old_cards_still_validate() {
        let good = card();
        assert!(validate(&good.to_string()).is_ok());
        let extras = EnvelopeExtras::from_envelope(&good).unwrap();
        assert_eq!(extras.app.as_ref().unwrap().height_px(), APP_HEIGHT_DEFAULT);
        let actions = extras.actions.unwrap();
        assert_eq!(actions[0].role, AnswerActionRole::Primary);
        assert_eq!(actions[0].kind, AnswerActionKind::Mutation);
        assert_eq!(actions[1].kind, AnswerActionKind::Inbox);
        // Serializes back with the TS field names and no empty optionals.
        let round = serde_json::to_value(&actions[1]).unwrap();
        assert_eq!(
            round,
            json!({"id":"later","label":"Later","role":"later","kind":"inbox"})
        );
        let old = json!({"version":1,"template":"quick-answer","title":"Old","data":{"text":"Hi"}});
        assert!(validate(&old.to_string()).is_ok());
        assert_eq!(
            EnvelopeExtras::from_envelope(&old).unwrap(),
            EnvelopeExtras::default()
        );
    }

    #[test]
    fn envelope_extras_refuse_bad_actions_and_non_ui_apps() {
        let later = json!({"id":"later","label":"Later","role":"later","kind":"inbox"});
        let five: Vec<Value> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| {
                let mut a = later.clone();
                a["id"] = json!(id);
                a
            })
            .collect();
        let mut two_primary = card();
        two_primary["actions"][1]["role"] = json!("primary");
        let mut dup = card();
        dup["actions"][1]["id"] = json!("apply");
        let mut toolless = card();
        toolless["actions"][0]
            .as_object_mut()
            .unwrap()
            .remove("tool");
        let mut reply_tool = card();
        reply_tool["actions"][1]["tool"] = json!("x");
        let mut web_app = card();
        web_app["app"]["resourceUri"] = json!("https://evil.example");
        let mut many = card();
        many["actions"] = json!(five);
        for bad in [two_primary, dup, toolless, reply_tool, web_app, many] {
            assert!(validate(&bad.to_string()).is_err(), "{bad}");
        }
    }

    #[test]
    fn app_height_clamps_and_callback_ids_fit_telegram() {
        assert_eq!(clamp_app_height(None), 280);
        assert_eq!(clamp_app_height(Some(1000.0)), 480);
        assert_eq!(clamp_app_height(Some(10.0)), 160);
        assert_eq!(clamp_app_height(Some(f64::NAN)), 280);
        let id = channel_callback_id("3F2A9C1E-0000-4000-8000-000000000000", "3");
        assert_eq!(id, "ca:3f2a9c1e:3");
        assert!(id.len() <= TELEGRAM_CALLBACK_MAX_BYTES);
        assert_eq!(
            parse_channel_callback_id(&id),
            Some(("3f2a9c1e".into(), "3".into()))
        );
        assert_eq!(parse_channel_callback_id("fa:approve:1"), None);
        assert_eq!(parse_channel_callback_id("ca:3f2a9c1e:9"), None);
        assert_eq!(channel_callback_token("a2"), Some("2"));
        assert_eq!(channel_callback_token("allow"), Some("y"));
        assert_eq!(channel_callback_token("el_0"), None);
        let actions = EnvelopeExtras::from_envelope(&card())
            .unwrap()
            .actions
            .unwrap();
        assert_eq!(
            channel_action_id_for_token("1", &actions).as_deref(),
            Some("later")
        );
        assert_eq!(
            channel_action_id_for_token("y", &[]).as_deref(),
            Some(CHANNEL_ACTION_ALLOW)
        );
        assert_eq!(channel_action_id_for_token("3", &actions), None);
    }

    #[test]
    fn whatsapp_keeps_three_buttons_dropping_edit_first_and_clips_labels() {
        let make = |roles: &[&str]| -> Vec<AnswerAction> {
            roles
                .iter()
                .enumerate()
                .map(|(i, role)| {
                    serde_json::from_value(
                        json!({"id":format!("a{i}"),"label":"L","role":role,"kind":"reply"}),
                    )
                    .unwrap()
                })
                .collect()
        };
        let roles = |v: Vec<AnswerAction>| -> Vec<AnswerActionRole> {
            v.into_iter().map(|a| a.role).collect()
        };
        use AnswerActionRole::*;
        assert_eq!(
            roles(whatsapp_actions(&make(&[
                "primary", "edit", "later", "dismiss"
            ]))),
            vec![Primary, Later, Dismiss]
        );
        assert_eq!(
            roles(whatsapp_actions(&make(&[
                "later", "primary", "dismiss", "open"
            ]))),
            vec![Later, Primary, Dismiss]
        );
        assert_eq!(
            clip_label(
                "Apply all the suggested changes",
                WHATSAPP_BUTTON_LABEL_MAX_CHARS
            )
            .chars()
            .count(),
            20
        );
        assert_eq!(clip_label("Later", 20), "Later");
    }

    #[test]
    fn channel_types_use_the_ts_json_names() {
        let action: ChannelAction = serde_json::from_value(json!({
            "v":1,"provider":"whatsapp","bindingId":"b1","conversationId":"c1","messageId":"m1",
            "cardId":"3f2a9c1e00004000","actionId":"ca.allow",
            "actor":{"platformUserId":"u1","name":"Dana"},"isOwner":true
        }))
        .unwrap();
        assert!(action.is_supported());
        assert_eq!(action.provider, ChannelProvider::Whatsapp);
        assert!(!action.provider.edits_messages());
        let prefs: ChannelCardPrefs = serde_json::from_value(json!({"slack":"text"})).unwrap();
        assert_eq!(card_pref(&prefs, ChannelProvider::Slack), CardPref::Text);
        assert_eq!(card_pref(&prefs, ChannelProvider::Teams), CardPref::Rich);
        assert_eq!(
            serde_json::to_value(&prefs).unwrap(),
            json!({"slack":"text"})
        );
        let ready: ReadyInboxResponse = serde_json::from_value(
            json!({"items":[],"ready":{"count":2,"newestSeq":9,"seenSeq":7}}),
        )
        .unwrap();
        assert!(ready.ready.should_show());
        assert!(!ReadyCounts {
            count: 2,
            newest_seq: 7,
            seen_seq: 7
        }
        .should_show());
        let out: ChannelCardRenderOutput = serde_json::from_value(json!({
            "output":{"blocks":[]},"text":"ALT-218","actionMap":{"a0":{"kind":"action","plan":{}}},
            "charts":[{"id":"c0","type":"bar","labels":["A"],"values":[1],"xLabel":"Day"}],
            "forms":{},"state":{"$ca_stage":"confirm"},"langSource":"root = Root([])"
        }))
        .unwrap();
        assert_eq!(out.charts[0].kind, "bar");
        assert_eq!(out.charts[0].x_label.as_deref(), Some("Day"));
        let input: ChannelCardRenderInput =
            serde_json::from_value(json!({"envelope":card(),"interaction":{"actionId":"a0"}}))
                .unwrap();
        assert_eq!(input.interaction.unwrap().action_id.as_deref(), Some("a0"));
    }
}
