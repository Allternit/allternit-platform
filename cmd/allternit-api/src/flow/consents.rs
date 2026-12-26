//! Whether a person accepted how their plan is used by tasks (contract section 7).
//!
//! The account keeps the answers. The row here is the last copy it gave, for when it can't be
//! reached. Nothing but an account's answer writes it, so somebody without an account, or whose
//! account this computer isn't paired with, has accepted nothing.

use super::errors::FlowError;
use super::store::{self, Result};
use super::validate;
use crate::account_sync::{AccountCloud, SignedAccountCloud};
use crate::db::DbHandle;
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::time::Duration;

const KEY: &str = "plan.consents";
const PATH: &str = "/api/v1/account-automations/plan-consents";
/// How long a step or a save waits for the account before it goes by the copy.
const PATIENCE: Duration = Duration::from_secs(5);
/// ChatGPT signed in directly on this computer.
const CHATGPT: &str = "chatgpt";

/// Whose plan pays for a brain: one id per vendor, whichever of its programs runs. `None` for a
/// brain that is paid per use (Allternit Cloud, a key).
fn vendor(brain: &str) -> Option<&'static str> {
    let provider = brain.split('/').next().unwrap_or_default();
    if provider == CHATGPT {
        return Some(CHATGPT);
    }
    let program = crate::cli_catalog::find(provider)?;
    if program.sign_in != "subscription" {
        // A key of the person's own, or a model on this computer.
        return None;
    }
    Some(match program.id.as_str() {
        "claude-cli" => "claude",
        "codex-cli" => CHATGPT,
        "antigravity" | "gemini-cli" => "gemini",
        "kimi-cli" => "kimi",
        "qwen-cli" => "qwen",
        "cursor-agent" => "cursor",
        other => other,
    })
}

pub(super) fn on_a_plan(brain: &str) -> bool {
    vendor(brain).is_some()
}

/// Nothing to accept, or accepted. Anything that can't be read is a no.
pub(super) fn accepted(db: &DbHandle, owner: &str, brain: &str) -> bool {
    let Some(vendor) = vendor(brain) else {
        return true;
    };
    let copy = db.connect().and_then(|conn| {
        conn.query_row(
            "SELECT value FROM flow_cache WHERE owner = ?1 AND key = ?2",
            params![owner, KEY],
            |r| r.get::<_, String>(0),
        )
        .optional()
    });
    copy.ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .is_some_and(|vendors| vendors.iter().any(|v| v == vendor))
}

/// The rule for a routine or a saved choice that has no step rules to keep to: the contract's
/// error code when this brain may not work with nobody there.
pub(crate) fn refused(db: &DbHandle, owner: &str, brain: &str) -> Option<&'static str> {
    if validate::chat_only(Some(brain)) || brain.starts_with("subs-") {
        return Some("brain_chat_only");
    }
    (!accepted(db, owner, brain)).then_some("plan_consent_required")
}

/// Take over the account's whole answer: what is not in it is withdrawn.
fn keep(db: &DbHandle, owner: &str, answer: &Value) -> Result<()> {
    let vendors: Vec<&str> = answer["consents"]
        .as_array()
        .ok_or_else(|| FlowError::new("internal"))?
        .iter()
        .filter(|c| c["acceptedAt"].as_str().is_some_and(|at| !at.is_empty()))
        .filter_map(|c| c["vendor"].as_str())
        .collect();
    let mut conn = db.connect()?;
    let tx = store::begin(&mut conn)?;
    // This computer belongs to one account at a time.
    tx.execute(
        "DELETE FROM flow_cache WHERE key = ?1 AND owner <> ?2",
        params![KEY, owner],
    )?;
    tx.execute(
        "INSERT INTO flow_cache (owner, key, value, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(owner, key) DO UPDATE SET value = excluded.value,
                                               updated_at = excluded.updated_at",
        params![
            owner,
            KEY,
            json!(vendors).to_string(),
            store::stamp(Utc::now())
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// Fetch the answers of `owner`, whose account this computer is paired with. On an error the copy
/// stays as it was.
pub(super) async fn refresh(
    db: &DbHandle,
    cloud: &dyn AccountCloud,
    owner: &str,
) -> std::result::Result<(), String> {
    let (status, answer) = cloud.send("GET", PATH, Vec::new()).await?;
    if status != 200 {
        return Err(format!("GET {PATH}: {status}"));
    }
    let answer: Value = serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
    keep(db, owner, &answer).map_err(|e| e.message)
}

/// Ask the account right before a brain is checked, so a plan accepted a moment ago works and one
/// taken back doesn't. Offline, the copy decides.
pub(crate) async fn look(db: &DbHandle, owner: &str, brain: Option<&str>) {
    if !brain.is_some_and(on_a_plan)
        || crate::relay_auth::process_secret()
            .paired_owner()
            .as_deref()
            != Some(owner)
    {
        return;
    }
    let asked = tokio::time::timeout(PATIENCE, refresh(db, &SignedAccountCloud, owner)).await;
    if !matches!(asked, Ok(Ok(()))) {
        tracing::debug!("plan consents were not read from the account; its last answer counts");
    }
}

/// Mark a turn whose brain was chosen and passed the rules above: the runtime doesn't switch it to
/// another one, and lets ChatGPT's own sign-in answer.
pub(crate) fn pin(mut marker: Value, brain: &str) -> Value {
    marker["brain_pinned"] = json!(true);
    if brain.split('/').next() == Some(CHATGPT) {
        marker["plan_consent"] = json!(CHATGPT);
    }
    marker
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> DbHandle {
        let dir = std::env::temp_dir().join(format!("flow-consents-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        DbHandle::new(dir.join("test.db")).expect("test db")
    }

    fn said(vendors: &[&str]) -> Value {
        let all: Vec<Value> = vendors
            .iter()
            .map(|v| json!({ "vendor": v, "acceptedAt": "2026-12-25T10:00:00Z" }))
            .collect();
        json!({ "consents": all })
    }

    #[test]
    fn a_plan_needs_the_accounts_word_and_loses_it_when_taken_back() {
        let db = db();
        let plan = Some("plan_consent_required");
        assert_eq!(refused(&db, "ann", "chatgpt/gpt-6.1-sol"), plan);
        assert_eq!(refused(&db, "ann", "claude-cli/claude-opus-5-5"), plan);
        assert_eq!(refused(&db, "ann", "allternit/fast"), None);
        assert_eq!(refused(&db, "ann", "ollama-cli/default"), None);

        keep(&db, "ann", &said(&["chatgpt"])).unwrap();
        assert_eq!(refused(&db, "ann", "chatgpt/gpt-6.1-sol"), None);
        assert_eq!(refused(&db, "ann", "codex-cli/default"), None);
        assert_eq!(refused(&db, "ann", "claude-cli/claude-opus-5-5"), plan);
        assert_eq!(refused(&db, "bob", "chatgpt/gpt-6.1-sol"), plan);

        // An answer that can't be read changes nothing; an empty one takes it back.
        assert!(keep(&db, "ann", &json!({ "error": {} })).is_err());
        assert_eq!(refused(&db, "ann", "chatgpt/gpt-6.1-sol"), None);
        keep(&db, "ann", &said(&[])).unwrap();
        assert_eq!(refused(&db, "ann", "chatgpt/gpt-6.1-sol"), plan);
    }

    #[test]
    fn a_plan_that_goes_through_our_servers_stays_chat_only_whatever_was_accepted() {
        let db = db();
        keep(&db, "ann", &said(&["claude", "copilot", "chatgpt"])).unwrap();
        for brain in [
            "plan/claude/sonnet",
            "copilot/gpt-5",
            "copilot-plan/gpt-5",
            "linked/claude/opus",
            "claude-org/opus",
            "subs-chatgpt/auto",
        ] {
            assert_eq!(
                refused(&db, "ann", brain),
                Some("brain_chat_only"),
                "{brain}"
            );
        }
    }

    #[test]
    fn only_chatgpt_carries_the_word_to_the_runtime() {
        let pinned = pin(json!({}), "chatgpt/gpt-6.1-sol");
        assert_eq!(pinned["plan_consent"], "chatgpt");
        let pinned = pin(json!({}), "claude-cli/claude-opus-5-5");
        assert_eq!(pinned["brain_pinned"], true);
        assert!(pinned.get("plan_consent").is_none());
    }
}
