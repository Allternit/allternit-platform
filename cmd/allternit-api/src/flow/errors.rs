//! Error codes of CONTRACT-automation-tasks.md section 13, and the `/api/v1` error envelope.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// `(code, status, message)`.
const CODES: &[(&str, u16, &str)] = &[
    ("usage", 400, "That request is missing something."),
    (
        "invalid_definition",
        422,
        "Some steps need fixing before this can be saved.",
    ),
    (
        "approval_step_missing",
        422,
        "A text or call needs a \"You say yes\" step before it.",
    ),
    (
        "send_type_not_allowed",
        422,
        "Use a text, call or email step to send.",
    ),
    (
        "draft_failed",
        422,
        "I couldn't turn that into steps. Say it another way, or add the steps by hand.",
    ),
    (
        "brain_chat_only",
        422,
        "This plan works in chat only. Pick another brain for tasks.",
    ),
    (
        "bad_reference",
        422,
        "A step is asking for something an earlier step didn't give.",
    ),
    (
        "too_many_items",
        422,
        "That's more than 50 items. Nothing was sent.",
    ),
    (
        "plan_consent_required",
        403,
        "Read and accept how your plan is used first.",
    ),
    (
        "forbidden_caller",
        403,
        "Approve it yourself in the Allternit app.",
    ),
    (
        "not_from_a_run",
        403,
        "A running task can't create or change tasks.",
    ),
    ("not_found", 404, "That task or run isn't there."),
    ("task_off", 409, "This task is turned off."),
    (
        "stale_version",
        409,
        "This changed somewhere else. Reload and try again.",
    ),
    (
        "approval_changed",
        409,
        "This changed since you saw it. Review it again.",
    ),
    ("already_resolved", 409, "This was already answered."),
    (
        "already_claimed",
        409,
        "Another computer is already doing this.",
    ),
    (
        "not_retryable",
        409,
        "This may already have gone out, so it can't be sent again.",
    ),
    ("no_brain", 409, "Connect a brain to do this."),
    (
        "recipient_unnamed",
        409,
        "Only your phone can say who this chat is with. Open Allternit on it, then review this again.",
    ),
    (
        "needs_person",
        403,
        "This task runs on another computer. Change it yourself in the Allternit app.",
    ),
    (
        "web_with_outside_data",
        422,
        "This step reads outside data, so it can't open web pages. Do the research in a step before it.",
    ),
    (
        "phone_not_chosen",
        422,
        "Several phones are connected, and this skill doesn't say which one it is for. Connect only that phone, or save the skill again from a run on it.",
    ),
    (
        "approval_expired",
        410,
        "That yes is more than 24 hours old. Review it again.",
    ),
    ("daily_limit", 429, "This has run as often as it can today."),
    (
        "computer_offline",
        503,
        "Your computer is off. Turn it on and try again.",
    ),
    (
        "computer_timeout",
        504,
        "Your computer didn't answer. Check the run before trying again.",
    ),
    (
        "no_consent",
        422,
        "This person hasn't texted or called that number yet.",
    ),
    (
        "opted_out",
        422,
        "This person replied STOP. Nothing was sent.",
    ),
    (
        "sms_not_active",
        422,
        "This number isn't registered for US texts yet.",
    ),
    (
        "draft_only",
        403,
        "This bot can only draft. The draft is saved.",
    ),
    ("phone_offline", 409, "Open Allternit on your iPhone."),
    (
        "shortcut_missing",
        409,
        "Add this shortcut to your iPhone first.",
    ),
    (
        "result_unknown",
        409,
        "We lost contact, so we can't tell if it happened. Check before doing it again.",
    ),
    ("step_failed", 422, "This step didn't work."),
    ("timed_out", 422, "This step took too long."),
    (
        "not_available",
        501,
        "Allternit on this computer can't do this yet. Update it and try again.",
    ),
    (
        "internal",
        500,
        "Something went wrong on this computer. Try again.",
    ),
];

fn row(code: &str) -> (&'static str, u16, &'static str) {
    CODES.iter().copied().find(|c| c.0 == code).unwrap_or((
        "internal",
        500,
        "Something went wrong on this computer. Try again.",
    ))
}

/// The contract's message for a code.
pub fn message(code: &str) -> &'static str {
    row(code).2
}

#[derive(Debug, Clone)]
pub struct FlowError {
    pub code: &'static str,
    pub status: u16,
    pub message: String,
    pub details: Option<Value>,
}

impl FlowError {
    pub fn new(code: &str) -> Self {
        let (code, status, message) = row(code);
        Self {
            code,
            status,
            message: message.to_string(),
            details: None,
        }
    }

    pub fn details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn body(&self) -> Value {
        let mut error = json!({ "code": self.code, "message": self.message });
        if let Some(d) = &self.details {
            error["details"] = d.clone();
        }
        json!({ "error": error })
    }
}

impl From<rusqlite::Error> for FlowError {
    fn from(e: rusqlite::Error) -> Self {
        tracing::warn!(error = %e, "automation store error");
        Self::new("internal")
    }
}

impl IntoResponse for FlowError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(self.body())).into_response()
    }
}
