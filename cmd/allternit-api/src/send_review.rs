//! Reviewing a held email, text or call before it goes out
//! (`docs/contracts/CONTRACT-need-you.md` sections 2 and 3).
//!
//! A held send is approved only from a screen that shows all of it: every recipient, the full
//! text and the attachment names ([`email`], [`of_approval`]), with the `contentHash` that
//! screen showed ([`gate`]). Deny needs neither. Both approve paths for a held email
//! (`inbox_needs::approve`, `rails::mail_decide`) and the inbox path for texts and calls ask
//! here, so the rule is one place.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// Channels whose posts are texts to a person. A Slack or Discord post keeps its approve on the row.
const TEXT_PROVIDERS: [&str; 4] = ["sms", "imessage", "whatsapp", "whatsapp-personal"];

const FULL_TEXT_MISSING: &str = "This email was held before Allternit kept the whole message, so it can't be reviewed or sent. Deny it and ask the bot to send it again.";

/// Why a held send was not approved. Nothing was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a full review surface, or no hash of what was shown.
    ReviewRequired,
    /// The hash is not the content's.
    Changed { current: String },
    /// An email held before the whole message was kept: there is nothing to review.
    FullTextMissing,
}

impl Refusal {
    pub fn into_response_for(self, id: &str) -> Response {
        let body = match self {
            Self::ReviewRequired => json!({ "error": "review_required", "code": "REVIEW_REQUIRED", "message": "Open the full review to approve this. If you don't see one, update the app. You can deny it from here.", "id": id }),
            Self::Changed { current } => json!({ "error": "changed", "code": "CHANGED", "id": id, "contentHash": current }),
            Self::FullTextMissing => json!({ "error": "full_text_missing", "code": "FULL_TEXT_MISSING", "message": FULL_TEXT_MISSING, "id": id }),
        };
        (StatusCode::CONFLICT, Json(body)).into_response()
    }
}

/// May this approve go ahead? `surface` must be a full review surface
/// (`phone_messages::FULL_REVIEW_SURFACES`) and `sent` the hash of the content as it is now.
pub fn gate(surface: Option<&str>, sent: Option<&str>, current: &str) -> Result<(), Refusal> {
    let Some(sent) = sent.filter(|s| !s.is_empty()) else { return Err(Refusal::ReviewRequired) };
    if !crate::phone_messages::ApprovalSurface::parse(surface.unwrap_or("")).may_approve_text() {
        return Err(Refusal::ReviewRequired);
    }
    if sent != current {
        return Err(Refusal::Changed { current: current.to_string() });
    }
    Ok(())
}

/// `review: null` for an email with no full text on file.
pub fn unavailable() -> Value {
    json!({ "code": "full_text_missing", "message": FULL_TEXT_MISSING })
}

fn to(name: Option<&str>, address: &str) -> Value {
    json!([{ "role": "to", "name": name.filter(|n| !n.is_empty()), "address": address }])
}

fn review(kind: &str, recipients: Value, body: &str, purpose: Option<&str>) -> Value {
    json!({ "kind": kind, "from": null, "recipients": recipients, "subject": null, "body": body, "bodyHtml": null, "purpose": purpose, "attachments": [] })
}

/// The review of a pending `gateway_approvals` row that would text or call someone, or `None`
/// when it does neither (a tool, a Slack post, a vendor's own approval).
pub fn of_approval(authority: &str, action: &str, detail: &Value) -> Option<Value> {
    if authority != "allternit" {
        return None;
    }
    let text = detail["text"].as_str();
    if action == crate::phone_messages::ACTION {
        return (detail["kind"] == "text_send").then(|| review("text", to(detail["conversationTitle"].as_str(), ""), text.unwrap_or(""), None));
    }
    if action == crate::messages_mac::ACTION {
        return text.map(|t| review("text", to(detail["toName"].as_str(), detail["to"].as_str().unwrap_or("")), t, None));
    }
    if let Some(provider) = action.strip_prefix("post to ") {
        return text.filter(|_| TEXT_PROVIDERS.contains(&provider)).map(|t| review("text", to(None, detail["channel"].as_str().unwrap_or("")), t, None));
    }
    // A bot's own number (`platform_tools`, `phone_outbound`): `text <to>` and `call <to>`.
    if let Some(n) = action.strip_prefix("text ").filter(|n| detail["to"].as_str() == Some(*n)) {
        return Some(review("text", to(None, n), text.unwrap_or(""), None));
    }
    if let Some(n) = action.strip_prefix("call ").filter(|n| detail["to"].as_str() == Some(*n)) {
        return Some(review("call", to(None, n), "", detail["purpose"].as_str()));
    }
    // A phone the bot drives: `phone_guard` keeps `to` only for a text or a call. A text sealed
    // for the Desktop's own review carries no `to` and is shown there.
    let p = &detail["phone"];
    let n = p["to"].as_str().filter(|_| action.starts_with("phone."))?;
    Some(match p["text"].as_str() {
        Some(t) => review("text", to(None, n), t, None),
        None => review("call", to(None, n), "", p["goal"].as_str().or(p["intent"].as_str())),
    })
}

/// The review of a held email from its stored message (`agent_email_routes::held_message`).
/// With no plain text part `body` is the HTML source, so a client that ignores `bodyHtml`
/// still shows what goes out.
pub fn email(from_name: &str, m: &Value) -> Value {
    let mut recipients = Vec::new();
    for role in ["to", "cc", "bcc"] {
        for (name, address) in addresses(m[role].as_str().unwrap_or("")) {
            recipients.push(json!({ "role": role, "name": name, "address": address }));
        }
    }
    json!({
        "kind": "email",
        "from": { "name": Some(from_name).filter(|n| !n.is_empty()), "address": m["from"] },
        "recipients": recipients,
        "subject": m["subject"],
        "body": m["text"].as_str().or(m["html"].as_str()).unwrap_or(""),
        "bodyHtml": m["html"],
        "purpose": null,
        "attachments": m["attachments"],
    })
}

/// Split an address header on commas and semicolons outside quotes and angle brackets:
/// `(display name, address)`. Nothing is dropped: a part with no `<…>` is the address as written.
fn addresses(raw: &str) -> Vec<(Option<String>, String)> {
    let (mut parts, mut cur, mut quoted, mut angle) = (Vec::new(), String::new(), false, false);
    for c in raw.chars() {
        match c {
            '"' => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            _ => {}
        }
        if matches!(c, ',' | ';') && !quoted && !angle {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| match p.strip_suffix('>').and_then(|x| x.rsplit_once('<')) {
            Some((name, address)) => (Some(name.trim().trim_matches('"').to_string()).filter(|n| !n.is_empty()), address.trim().to_string()),
            None => (None, p.to_string()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approve_needs_a_full_review_surface_and_the_current_hash() {
        assert_eq!(gate(Some("web_inbox"), Some("h1"), "h1"), Ok(()));
        for surface in [None, Some("app"), Some("notification"), Some("widget"), Some("list_row"), Some("siri")] {
            assert_eq!(gate(surface, Some("h1"), "h1"), Err(Refusal::ReviewRequired), "{surface:?}");
        }
        assert_eq!(gate(Some("web_inbox"), None, "h1"), Err(Refusal::ReviewRequired));
        assert_eq!(gate(Some("web_inbox"), Some("h0"), "h1"), Err(Refusal::Changed { current: "h1".into() }));
    }

    #[test]
    fn every_recipient_is_listed_with_its_role() {
        let m = json!({ "from": "mia@x.test", "to": "\"Lee, Ann\" <ann@x.test>, bo@x.test", "cc": "cy@x.test", "bcc": "Di <di@x.test>", "subject": "Hi", "text": null, "html": "<b>Hi</b>", "attachments": [] });
        let r = email("Mia", &m);
        assert_eq!(
            r["recipients"],
            json!([
                { "role": "to", "name": "Lee, Ann", "address": "ann@x.test" },
                { "role": "to", "name": null, "address": "bo@x.test" },
                { "role": "cc", "name": null, "address": "cy@x.test" },
                { "role": "bcc", "name": "Di", "address": "di@x.test" },
            ])
        );
        assert_eq!((r["body"].as_str(), r["bodyHtml"].as_str()), (Some("<b>Hi</b>"), Some("<b>Hi</b>")), "an HTML-only email is never shown as empty");
    }

    #[test]
    fn texts_and_calls_need_a_review_and_other_approvals_do_not() {
        let kind = |authority: &str, action: &str, d: Value| of_approval(authority, action, &d).map(|r| r["kind"].as_str().unwrap().to_string());
        assert_eq!(kind("allternit", "post to sms", json!({ "text": "hi", "channel": "+1555" })).as_deref(), Some("text"));
        assert_eq!(kind("allternit", "post to whatsapp", json!({ "text": "hi" })).as_deref(), Some("text"));
        assert_eq!(kind("allternit", "text +1555", json!({ "to": "+1555", "text": "hi" })).as_deref(), Some("text"));
        assert_eq!(kind("allternit", "call +1555", json!({ "to": "+1555", "purpose": "book" })).as_deref(), Some("call"));
        assert_eq!(kind("allternit", "phone.call.dial", json!({ "phone": { "to": "+1555" } })).as_deref(), Some("call"));
        assert_eq!(kind("allternit", "phone.sms.send", json!({ "phone": { "to": "", "text": "hi" } })).as_deref(), Some("text"), "a text with no recipient still needs a look");
        assert_eq!(kind("allternit", "post to slack", json!({ "text": "hi" })), None);
        assert_eq!(kind("allternit", "phone.tap", json!({ "phone": { "intent": "tap Pay" } })), None);
        assert_eq!(kind("vendor", "call the search tool", json!({ "to": "the search tool" })), None, "a vendor's approval is its own");
    }
}
