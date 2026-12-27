//! The hashes of contract section 6.3, worked out exactly as allternit-api does
//! (`cmd/allternit-api/src/flow/canon.rs`: change both or neither). Both sides
//! are tested against the same fixtures.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Left out of [`shown_hash`]: the account sets it, or it changes with the
/// answer, or (`expiresAt`) the computer goes by its own.
const NOT_SHOWN: [&str; 6] = [
    "state",
    "decidedAt",
    "validUntil",
    "note",
    "runtimeId",
    "expiresAt",
];

/// Keys sorted by code point, no spaces, only the escapes JSON requires, RFC 8785 numbers.
fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write(value, &mut out);
    out
}

fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => out.push_str(&i.to_string()),
            (_, Some(u), _) => out.push_str(&u.to_string()),
            (_, _, Some(f)) => out.push_str(&float(f)),
            _ => out.push_str(&n.to_string()),
        },
        Value::String(s) => string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            // UTF-8 byte order is code point order.
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                string(key, out);
                out.push(':');
                write(&map[key.as_str()], out);
            }
            out.push('}');
        }
    }
}

/// serde_json escapes exactly what RFC 8785 asks for: `"`, `\`, and control characters.
fn string(s: &str, out: &mut String) {
    out.push_str(&Value::String(s.to_string()).to_string());
}

/// The JavaScript number form: shortest digits, exponent only below 1e-6 or from 1e21.
fn float(f: f64) -> String {
    if f == 0.0 {
        return "0".to_string();
    }
    let size = f.abs();
    if (1e-6..1e21).contains(&size) {
        return format!("{f}");
    }
    let text = format!("{f:e}");
    match text.split_once('e') {
        Some((digits, exp)) if !exp.starts_with('-') => format!("{digits}e+{exp}"),
        _ => text,
    }
}

fn sha256(text: &str) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())))
}

pub(super) fn action_hash(action: &Value) -> String {
    sha256(&canonical(action))
}

/// `items` are `{effectId, stepId, actionHash}` in the order of the approval.
pub(super) fn approval_hash(approval_id: &Value, run_id: &Value, items: &[Value]) -> String {
    sha256(&canonical(
        &json!({ "v": 1, "approvalId": approval_id, "runId": run_id, "items": items }),
    ))
}

/// Everything the person reads that `hash` does not cover: names, the title,
/// the notices, whether it is only a test. It is signed with the answer, and
/// the computer compares it with the approval it made itself.
pub(super) fn shown_hash(approval: &Value) -> String {
    let mut shown = approval.clone();
    if let Some(fields) = shown.as_object_mut() {
        fields.retain(|key, _| !NOT_SHOWN.contains(&key.as_str()));
    }
    sha256(&canonical(&shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same line as `canonical_json_sorts_and_escapes` in allternit-api.
    #[test]
    fn canonical_json_is_the_one_of_the_computer() {
        let value = json!({ "b": [1, 1.5, 1e21, null], "a": "é/\"\n", "A": true });
        assert_eq!(
            canonical(&value),
            "{\"A\":true,\"a\":\"é/\\\"\\n\",\"b\":[1,1.5,1e+21,null]}"
        );
    }

    /// Without serde_json's `float_roundtrip`, reading each of these gives its neighbour, and a
    /// report that holds one was refused because its hash didn't fit. Same list as allternit-api.
    #[test]
    fn a_long_decimal_from_the_computer_keeps_its_hash() {
        for f in [
            1234.5678901234567_f64,
            1.7976931348623157,
            9.204938554384977,
            0.0009522444552911937,
        ] {
            let action = json!({ "args": { "amount": f } });
            let read: Value = serde_json::from_str(&action.to_string()).unwrap();
            assert_eq!(action_hash(&read), action_hash(&action), "{f}");
        }
    }
}
