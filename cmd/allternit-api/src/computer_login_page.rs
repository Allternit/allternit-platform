//! The page a saved login would go to, read from the bot's own Chrome.
//!
//! A run on a Linux cloud computer has its own Chrome (`computer_agent_display`), started with a
//! DevTools port that only the computer itself can reach. [`host`] asks that Chrome which page is in
//! front and whether its focused field takes this kind of secret. [`fill`] asks again and writes the
//! value in the same uninterrupted call, so the page can't change in between. Both run
//! `assets/guest_login_page.py` over the exec channel the API already uses, so neither needs a new
//! driver or image.
//!
//! No answer means unknown, and unknown asks the owner: a shared desktop, a Mac, Windows, an image
//! without the launcher, another browser, two windows, a frame, plain http, or a busy page.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use crate::computer_toolset::{guest_exec_timed, Target};

const SCRIPT: &str = include_str!("../assets/guest_login_page.py");
const TIMEOUT: Duration = Duration::from_secs(12);

/// The run whose Chrome is asked, and what is being filled.
#[derive(Clone, Copy)]
pub(crate) struct Fill<'a> {
    pub target: &'a Target,
    pub computer_id: &'a str,
    pub run_id: &'a str,
    /// The `use_credential` input.
    pub input: &'a Value,
}

/// The https host of the page in front, when its focused field can take the secret.
pub(crate) async fn host(fill: Fill<'_>) -> Option<String> {
    let seen = ask(fill, json!({})).await?;
    let host = seen["host"].as_str().filter(|h| !h.is_empty())?;
    (seen["ok"] == true).then(|| host.to_string())
}

/// Write the value into the focused field, only if the page in front is still `host`.
pub(crate) async fn fill(fill: Fill<'_>, host: &str, value: &str) -> bool {
    ask(fill, json!({ "host": host, "value": value }))
        .await
        .is_some_and(|seen| seen["filled"] == true)
}

async fn ask(fill: Fill<'_>, mut question: Value) -> Option<Value> {
    let Target::Guest {
        os,
        agent_display: Some(display),
        ..
    } = fill.target
    else {
        return None;
    };
    let run = crate::computer_agent_display::display_of(fill.run_id)
        .filter(|r| r.computer_id == fill.computer_id && &r.display == display)?;
    if os == "windows" {
        return None;
    }
    question["port"] = json!(run.cdp_port?);
    // A password goes only into a password field: a text field may be one everybody can read.
    question["types"] = if fill.input["kind"] == "totp" {
        json!(["text", "tel", "number", "password"])
    } else {
        json!(["password"])
    };
    // The error is dropped, not logged: it could repeat the command.
    let answer = guest_exec_timed(fill.target, &command(&question), TIMEOUT)
        .await
        .ok()?;
    serde_json::from_str(answer.trim()).ok()
}

fn command(question: &Value) -> String {
    format!(
        "printf %s '{}' | python3 -I -c \"$(printf %s '{}' | base64 -d)\"",
        B64.encode(question.to_string()),
        B64.encode(SCRIPT)
    )
}
