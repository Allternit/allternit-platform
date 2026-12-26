//! Canonical JSON and the action and approval hashes (contract section 6.3). Only allternit-api
//! computes these; cloud-api signs them and clients echo them.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Keys sorted by code point, no spaces, only the escapes JSON requires, RFC 8785 numbers.
pub fn canonical(value: &Value) -> String {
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

pub fn sha256(text: &str) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(text.as_bytes())))
}

pub fn action_hash(action: &Value) -> String {
    sha256(&canonical(action))
}

/// `items` are `(effectId, stepId, actionHash)` in the order the review screen shows them.
pub fn approval_hash(
    approval_id: &str,
    run_id: &str,
    items: &[(String, String, String)],
) -> String {
    let items: Vec<Value> =
        items.iter().map(|(effect, step, hash)| json!({ "effectId": effect, "stepId": step, "actionHash": hash })).collect();
    sha256(&canonical(
        &json!({ "v": 1, "approvalId": approval_id, "runId": run_id, "items": items }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without serde_json's `float_roundtrip`, reading each of these back from the database gives
    /// its neighbour, and a yes to exactly what was shown was `approval_changed`. cloud-api tests
    /// the same list.
    #[test]
    fn a_long_decimal_keeps_its_hash_when_it_is_stored_and_read() {
        for f in [
            1234.5678901234567_f64,
            1.7976931348623157,
            9.204938554384977,
            0.0009522444552911937,
        ] {
            let action = json!({ "args": { "amount": f } });
            for text in [action.to_string(), canonical(&action)] {
                let read: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(action_hash(&read), action_hash(&action), "{text}");
            }
        }
    }
}
