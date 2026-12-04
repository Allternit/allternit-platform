//! Item mapper for runtime sessions (contract §B events). A port of
//! `src/lib/runtimes/session-pack.ts` (allternit-ai #1606, `modePackItems`):
//! the child gizzi session's transcript becomes the card's `items`.
//!
//! Input: gizzi messages `{ info: { id, role, time }, parts: [...] }`. A user
//! message becomes one `user` item. An assistant message becomes its tool
//! steps first (in part order), then its reply text, the same order the pack
//! adapter used ("the reply text follows its steps"). A tool part with no tool
//! name matches nothing and is skipped, and a message with no text and no
//! steps yields nothing. Item `seq` is the 1-based position in the mapped
//! list, so it stays the same across reads while the transcript only grows.

use serde_json::{json, Value};

const SUMMARY_MAX: usize = 200;
/// Input keys that name what a tool worked on, most telling first.
const ARG_KEYS: [&str; 6] = ["file_path", "path", "command", "pattern", "url", "query"];

fn summarize(value: &Value) -> String {
    let text = match value {
        Value::Null => return String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if text.chars().count() > SUMMARY_MAX {
        let head: String = text.chars().take(SUMMARY_MAX - 3).collect();
        format!("{head}...")
    } else {
        text
    }
}

fn arg_of(input: &Value) -> String {
    if let Some(obj) = input.as_object() {
        for key in ARG_KEYS {
            if let Some(s) = obj.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return summarize(&json!(s));
            }
        }
    }
    summarize(input)
}

/// One tool part as a `step` item; `None` when the part names no tool.
fn step(part: &Value, seq: usize) -> Option<Value> {
    let tool = part["tool"].as_str().filter(|t| !t.is_empty())?;
    let state = &part["state"];
    let status = match state["status"].as_str() {
        Some("completed") => "done",
        Some("error") => "error",
        _ => "running",
    };
    let result = match status {
        "error" => {
            let e = summarize(&state["error"]);
            Some(if e.is_empty() { "failed".to_string() } else { e })
        }
        "done" => Some(summarize(&state["output"])),
        _ => None,
    };
    Some(json!({ "seq": seq, "kind": "step", "tool": tool, "arg": arg_of(&state["input"]), "result": result, "status": status }))
}

fn text_of(parts: &[Value]) -> String {
    parts
        .iter()
        .filter(|p| p["type"] == "text" && p["synthetic"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Gizzi messages to card items, in transcript order.
pub fn items_from_messages(messages: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for message in messages {
        let parts = message["parts"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let text = text_of(parts);
        let text = text.trim();
        if message["info"]["role"] == "user" {
            if !text.is_empty() {
                out.push(json!({ "seq": out.len() + 1, "kind": "user", "text": text }));
            }
            continue;
        }
        for part in parts.iter().filter(|p| p["type"] == "tool") {
            if let Some(item) = step(part, out.len() + 1) {
                out.push(item);
            }
        }
        if !text.is_empty() {
            let done = !message["info"]["time"]["completed"].is_null();
            out.push(json!({ "seq": out.len() + 1, "kind": "text", "text": text, "final": done }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_session_items_text_only() {
        let messages = vec![
            json!({ "info": { "id": "u1", "role": "user" }, "parts": [{ "type": "text", "text": "fix the bot header" }] }),
            json!({ "info": { "id": "a1", "role": "assistant", "time": { "completed": 5 } },
                   "parts": [{ "type": "text", "text": "Done. The header has one capsule now." }] }),
        ];
        assert_eq!(
            items_from_messages(&messages),
            vec![
                json!({ "seq": 1, "kind": "user", "text": "fix the bot header" }),
                json!({ "seq": 2, "kind": "text", "text": "Done. The header has one capsule now.", "final": true }),
            ]
        );
    }

    #[test]
    fn runtime_session_items_tool_steps_before_reply_text() {
        let messages = vec![
            json!({ "info": { "id": "u1", "role": "user" }, "parts": [{ "type": "text", "text": "list files" }] }),
            json!({ "info": { "id": "a1", "role": "assistant", "time": { "completed": 9 } }, "parts": [
                { "type": "text", "text": "Here they are." },
                { "type": "tool", "tool": "Bash", "callID": "t1", "state": { "status": "completed", "input": { "cmd": "ls" }, "output": "a.txt" } },
                { "type": "tool", "tool": "Read", "callID": "t2", "state": { "status": "error", "input": { "file_path": "x" }, "error": "denied" } },
            ] }),
        ];
        let items = items_from_messages(&messages);
        let seqs: Vec<_> = items.iter().map(|i| (i["seq"].as_u64().unwrap(), i["kind"].as_str().unwrap())).collect();
        assert_eq!(seqs, vec![(1, "user"), (2, "step"), (3, "step"), (4, "text")]);
        assert_eq!(items[1], json!({ "seq": 2, "kind": "step", "tool": "Bash", "arg": "{\"cmd\":\"ls\"}", "result": "a.txt", "status": "done" }));
        assert_eq!(items[2]["tool"], "Read");
        assert_eq!(items[2]["arg"], "x");
        assert_eq!(items[2]["result"], "denied");
        assert_eq!(items[2]["status"], "error");
        assert_eq!(items[3]["final"], true);
    }

    #[test]
    fn runtime_session_items_unmatched_tool_call() {
        // A tool part that names no tool matches nothing; an empty message yields nothing.
        let empty = vec![json!({ "info": { "id": "a2", "role": "assistant" }, "parts": [{ "type": "tool", "callID": "gone" }] })];
        assert_eq!(items_from_messages(&empty), Vec::<Value>::new());
        // A named call with no state yet is a running step with no result.
        let pending = vec![json!({ "info": { "id": "a3", "role": "assistant" }, "parts": [{ "type": "tool", "tool": "Grep", "callID": "t9" }] })];
        let items = items_from_messages(&pending);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["status"], "running");
        assert!(items[0]["result"].is_null());
    }

    #[test]
    fn runtime_session_items_long_values_are_cut() {
        let long = "x".repeat(300);
        let messages = vec![json!({ "info": { "role": "assistant" }, "parts": [
            { "type": "tool", "tool": "Bash", "state": { "status": "completed", "input": { "command": long }, "output": "ok" } }] })];
        let arg = items_from_messages(&messages)[0]["arg"].as_str().unwrap().to_string();
        assert_eq!(arg.chars().count(), 200);
        assert!(arg.ends_with("..."));
    }
}
