//! Sending queued gift / recap / thank-you / newsletter emails (contract §6,
//! §10). Rows are queued by the segment job ([`super::activity_segments`]),
//! the admin broadcast ([`queue_broadcast`]) and the newsletter send; this
//! module renders a row for its person and sends it when Eoj approves.
//!
//! A send needs `ALLTERNIT_CUSTOMER_EMAILS=1` AND `ALLTERNIT_GIFT_EMAILS=1`
//! ([`super::customer_emails::gift_send_gates`]) and the link secret
//! `ALLTERNIT_EMAIL_UNSUBSCRIBE_SECRET` (every email carries an unsubscribe
//! link). At send time a person with "Tips by email" off gets `skipped`
//! (for `newsletter`: anyone not opted in). Batches send 1 email per second,
//! one batch at a time, so the `news.allternit.com` sender stays healthy.

use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::PgPool;

use super::customer_emails::{self as mail, Email, Recipient, WeeklyRecap};
use super::product_activity as activity;

/// Kinds this module renders and sends.
pub const KINDS: &[&str] = &[
    "gift_first_bot",
    "gift_code_reviewer",
    "gift_connect_inbox",
    "gift_idle_computer",
    "weekly_recap",
    "thanks_survey",
    "newsletter",
];

/// Base of the public links in emails (contract §6).
const ENV_LINK_BASE: &str = "ALLTERNIT_EMAIL_LINK_BASE";
const DEFAULT_LINK_BASE: &str = "https://api.allternit.com";

fn link_base() -> String {
    std::env::var(ENV_LINK_BASE)
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_LINK_BASE.to_string())
}

pub fn unsubscribe_url(secret: &str, user_id: &str) -> String {
    format!("{}/api/v1/email/unsubscribe?t={}", link_base(), activity::unsubscribe_token(secret, user_id))
}

pub fn newsletter_url(secret: &str, user_id: &str) -> String {
    format!("{}/api/v1/email/newsletter?t={}", link_base(), activity::newsletter_token(secret, user_id))
}

pub fn survey_url(secret: &str, user_id: &str, survey_id: &str) -> String {
    format!(
        "{}/api/v1/survey/{survey_id}?t={}",
        link_base(),
        activity::survey_token(secret, user_id, survey_id)
    )
}

/// The survey a `thanks_survey` row links to: `thanks-<ref>` (ref `2026-12`
/// → `thanks-2026-12`).
pub fn thanks_survey_id(reference: &str) -> String {
    format!("thanks-{reference}")
}

/// One `customer_emails` row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EmailRow {
    pub id: i64,
    pub user_id: String,
    pub kind: String,
    #[sqlx(rename = "ref")]
    pub reference: String,
    pub email: Option<String>,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

pub async fn load_row(db: &PgPool, id: i64) -> Result<Option<EmailRow>, sqlx::Error> {
    sqlx::query_as("SELECT id, user_id, kind, ref, email, status, created_at FROM customer_emails WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await
}

/// The subject a row will go out with (list view; no per-person data).
pub fn subject_for(kind: &str, newsletter_subject: Option<&str>) -> Option<String> {
    let subject = match kind {
        "gift_first_bot" => "Your first bot is ready",
        "gift_code_reviewer" => "A code reviewer for your repo",
        "gift_connect_inbox" => "Lead Qualifier is waiting for leads",
        "gift_idle_computer" => "Your cloud computer was idle this week",
        "weekly_recap" => "Your week with Allternit",
        "thanks_survey" => "Thanks for signing up for Allternit",
        "newsletter" => return newsletter_subject.map(str::to_string),
        _ => return None,
    };
    Some(subject.to_string())
}

/// The ISO week `2026-W48` as [Monday 00:00, next Monday 00:00) UTC.
fn week_bounds(week: &str) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let (year, w) = week.split_once("-W")?;
    let monday = chrono::NaiveDate::from_isoywd_opt(year.parse().ok()?, w.parse().ok()?, chrono::Weekday::Mon)?;
    let start = monday.and_hms_opt(0, 0, 0)?.and_utc();
    Some((start, start + chrono::Duration::days(7)))
}

async fn weekly_recap_counts(db: &PgPool, user_id: &str, week: &str) -> Result<WeeklyRecap, sqlx::Error> {
    let Some((start, end)) = week_bounds(week) else { return Ok(WeeklyRecap::default()) };
    let (bot_runs, approvals, computer_tasks): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE event = 'bot.run')::bigint, \
           COUNT(*) FILTER (WHERE event = 'approval.answered' AND props->>'decision' = 'approve')::bigint, \
           COUNT(*) FILTER (WHERE event = 'aci.task_run')::bigint \
         FROM product_activity WHERE user_id = $1 AND occurred_at >= $2 AND occurred_at < $3",
    )
    .bind(user_id)
    .bind(start)
    .bind(end)
    .fetch_one(db)
    .await?;
    Ok(WeeklyRecap { bot_runs, approvals, computer_tasks })
}

/// A rendered email plus its extra headers.
pub struct Built {
    pub email: Email,
    pub headers: Vec<(&'static str, String)>,
}

/// Render `row` for `recipient`. `secret` = the link secret; `None` (preview
/// without a secret) puts a visible placeholder token in the links.
pub async fn build(db: &PgPool, row: &EmailRow, recipient: &Recipient, secret: Option<&str>) -> Result<Built, String> {
    let secret_or_placeholder = secret.unwrap_or("preview-only-secret-not-set");
    let unsubscribe = unsubscribe_url(secret_or_placeholder, &row.user_id);
    let db_err = |e: sqlx::Error| e.to_string();
    let email = match row.kind.as_str() {
        "gift_first_bot" => mail::gift_first_bot_email(recipient, &unsubscribe),
        "gift_code_reviewer" => {
            let (sessions,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*)::bigint FROM product_activity WHERE user_id = $1 \
                 AND event = 'code.session_started' AND occurred_at > now() - interval '7 days'",
            )
            .bind(&row.user_id)
            .fetch_one(db)
            .await
            .map_err(db_err)?;
            mail::gift_code_reviewer_email(recipient, sessions, &unsubscribe)
        }
        "gift_connect_inbox" => mail::gift_connect_inbox_email(recipient, &unsubscribe),
        "gift_idle_computer" => mail::gift_idle_computer_email(recipient, &unsubscribe),
        "weekly_recap" => {
            let recap = weekly_recap_counts(db, &row.user_id, &row.reference).await.map_err(db_err)?;
            mail::weekly_recap_email(recipient, &row.reference, recap, &unsubscribe)
        }
        "thanks_survey" => mail::thanks_survey_email(
            recipient,
            &survey_url(secret_or_placeholder, &row.user_id, &thanks_survey_id(&row.reference)),
            &newsletter_url(secret_or_placeholder, &row.user_id),
            &unsubscribe,
        ),
        "newsletter" => {
            let issue: Option<(String, String)> =
                sqlx::query_as("SELECT subject, body_md FROM newsletter_issues WHERE ref = $1")
                    .bind(&row.reference)
                    .fetch_optional(db)
                    .await
                    .map_err(db_err)?;
            let (subject, body_md) = issue.ok_or_else(|| format!("no newsletter issue {}", row.reference))?;
            mail::newsletter_email(recipient, &subject, &body_md, &unsubscribe)
        }
        other => return Err(format!("{other} emails are not sent from the admin Emails page")),
    };
    Ok(Built { email, headers: mail::list_unsubscribe_headers(&unsubscribe) })
}

/// Who a row goes to: Clerk's primary email and first name, else the email
/// stored on the row.
pub async fn recipient_for(row: &EmailRow) -> Option<Recipient> {
    if let Some(recipient) = mail::fetch_recipient(&row.user_id).await {
        return Some(recipient);
    }
    row.email
        .as_deref()
        .map(str::trim)
        .filter(|e| e.contains('@'))
        .map(|email| Recipient { email: email.to_string(), first_name: None })
}

/// Why a send cannot start at all: the gates, or no link secret. The 409
/// reason.
pub fn send_blocker() -> Option<String> {
    if let Err(reason) = mail::gift_send_gates() {
        return Some(reason);
    }
    if activity::unsubscribe_secret().is_none() {
        return Some(format!(
            "Sending is off: set {} on cloud-api (every email carries an unsubscribe link).",
            activity::UNSUBSCRIBE_SECRET_ENV
        ));
    }
    None
}

/// What happened to one row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Outcome {
    pub id: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Outcome {
    fn new(id: i64, status: &str, error: Option<String>) -> Self {
        Self { id: id.to_string(), status: status.to_string(), error }
    }
}

/// Whether the person still wants this kind of email.
async fn wanted(db: &PgPool, row: &EmailRow) -> Result<bool, sqlx::Error> {
    if row.kind == "newsletter" {
        activity::newsletter_on(db, &row.user_id).await
    } else {
        Ok(activity::get_prefs(db, &row.user_id).await?.tips_email)
    }
}

/// Send one queued (or failed) row now. The caller checked [`send_blocker`].
/// The row is claimed (`sent`) before sendmail runs, so two approvals of the
/// same row never send twice; a sendmail error turns it `failed`.
pub async fn send_row(db: &PgPool, row: &EmailRow) -> Result<Outcome, sqlx::Error> {
    if !KINDS.contains(&row.kind.as_str()) {
        return Ok(Outcome::new(row.id, &row.status, Some(format!("{} is not sent from here", row.kind))));
    }
    if !matches!(row.status.as_str(), "queued" | "failed") {
        return Ok(Outcome::new(row.id, &row.status, Some(format!("already {}", row.status))));
    }
    if row.kind == "thanks_survey" {
        let survey = thanks_survey_id(&row.reference);
        let open: Option<(String,)> = sqlx::query_as("SELECT status FROM surveys WHERE id = $1")
            .bind(&survey)
            .fetch_optional(db)
            .await?;
        if open.as_ref().map(|(s,)| s.as_str()) != Some("open") {
            // Left queued: the email's survey link would not take answers yet.
            return Ok(Outcome::new(row.id, &row.status, Some(format!("Open the survey {survey} first."))));
        }
    }
    if !wanted(db, row).await? {
        sqlx::query("UPDATE customer_emails SET status = 'skipped' WHERE id = $1 AND status IN ('queued', 'failed')")
            .bind(row.id)
            .execute(db)
            .await?;
        return Ok(Outcome::new(row.id, "skipped", None));
    }
    let fail = |error: String| async move {
        sqlx::query("UPDATE customer_emails SET status = 'failed', error = $2 WHERE id = $1")
            .bind(row.id)
            .bind(&error)
            .execute(db)
            .await?;
        Ok::<_, sqlx::Error>(Outcome::new(row.id, "failed", Some(error)))
    };
    let Some(recipient) = recipient_for(row).await else {
        return fail("no email address for this person".to_string()).await;
    };
    let built = match build(db, row, &recipient, activity::unsubscribe_secret().as_deref()).await {
        Ok(built) => built,
        Err(error) => return fail(error).await,
    };
    let claimed = sqlx::query(
        "UPDATE customer_emails SET status = 'sent', email = $2, error = NULL \
         WHERE id = $1 AND status IN ('queued', 'failed')",
    )
    .bind(row.id)
    .bind(&recipient.email)
    .execute(db)
    .await?;
    if claimed.rows_affected() == 0 {
        return Ok(Outcome::new(row.id, "sent", Some("already handled by another approval".to_string())));
    }
    match mail::sendmail_with_headers(&recipient, &built.email, &built.headers).await {
        Ok(()) => {
            tracing::info!(user_id = %row.user_id, kind = %row.kind, "product email sent");
            Ok(Outcome::new(row.id, "sent", None))
        }
        Err(error) => {
            tracing::error!(user_id = %row.user_id, kind = %row.kind, %error, "product email failed");
            fail(error).await
        }
    }
}

/// One batch sender at a time across the process, so the 1/s limit holds
/// even when two batches are approved together.
fn batch_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Gap between two batch sends.
pub const BATCH_GAP: Duration = Duration::from_secs(1);

/// Send `ids` one per [`BATCH_GAP`]; each row's status is updated as it goes.
pub async fn send_batch(db: &PgPool, ids: &[i64], gap: Duration) -> Vec<Outcome> {
    let _turn = batch_lock().lock().await;
    let mut out = Vec::with_capacity(ids.len());
    for (n, id) in ids.iter().enumerate() {
        if n > 0 {
            tokio::time::sleep(gap).await;
        }
        let outcome = match load_row(db, *id).await {
            Ok(Some(row)) => send_row(db, &row).await,
            Ok(None) => Ok(Outcome::new(*id, "missing", None)),
            Err(error) => Err(error),
        };
        match outcome {
            Ok(outcome) => out.push(outcome),
            Err(error) => {
                tracing::error!(id, %error, "product email batch: row failed");
                out.push(Outcome::new(*id, "failed", Some(error.to_string())));
            }
        }
    }
    out
}

/// [`send_batch`] in the background at 1/s.
pub fn spawn_batch(db: PgPool, ids: Vec<i64>) {
    tokio::spawn(async move {
        let outcomes = send_batch(&db, &ids, BATCH_GAP).await;
        let sent = outcomes.iter().filter(|o| o.status == "sent" && o.error.is_none()).count();
        tracing::info!(total = outcomes.len(), sent, "product email batch done");
    });
}

/// One person a broadcast goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audience {
    pub user_id: String,
    pub email: Option<String>,
}

/// Counts from [`queue_broadcast`].
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastResult {
    /// New rows waiting for approval.
    pub queued: i64,
    /// New rows made `skipped` (tips email off).
    pub skipped: i64,
    /// People who already had a row for this kind and ref (claim-once).
    pub already_queued: i64,
    /// Size of the audience.
    pub total: i64,
    /// Ids of the new `queued` rows (the newsletter send sends these).
    #[serde(skip)]
    pub queued_ids: Vec<i64>,
}

/// One `queued` row per person (claim-once UNIQUE on user, kind, ref). Tips
/// email off → `skipped`, except `newsletter`, whose audience already opted in.
pub async fn queue_broadcast(db: &PgPool, kind: &str, reference: &str, people: &[Audience]) -> Result<BroadcastResult, sqlx::Error> {
    let mut result = BroadcastResult { total: people.len() as i64, ..Default::default() };
    for person in people {
        let row: Option<(i64, String)> = sqlx::query_as(
            "INSERT INTO customer_emails (user_id, kind, ref, email, status) \
             SELECT $1, $2, $3, $4, \
               CASE WHEN $2 = 'newsletter' OR COALESCE(p.tips_email, true) THEN 'queued' ELSE 'skipped' END \
             FROM (SELECT 1) AS one LEFT JOIN user_usage_prefs p ON p.user_id = $1 \
             ON CONFLICT (user_id, kind, ref) DO NOTHING RETURNING id, status",
        )
        .bind(&person.user_id)
        .bind(kind)
        .bind(reference)
        .bind(&person.email)
        .fetch_optional(db)
        .await?;
        match row {
            Some((id, status)) if status == "queued" => {
                result.queued += 1;
                result.queued_ids.push(id);
            }
            Some(_) => result.skipped += 1,
            None => result.already_queued += 1,
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::activity_segments::tests::fixture_db;

    const ENVS: &[&str] = &["ALLTERNIT_CUSTOMER_EMAILS", "ALLTERNIT_GIFT_EMAILS", activity::UNSUBSCRIBE_SECRET_ENV, "ALLTERNIT_SENDMAIL"];

    fn clear_env() {
        for key in ENVS {
            std::env::remove_var(key);
        }
    }

    async fn queued(db: &PgPool, user: &str, kind: &str, reference: &str) -> EmailRow {
        crate::services::activity_segments::queue_email(db, user, kind, reference, Some(&format!("{user}@example.com")), 0)
            .await
            .unwrap();
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM customer_emails WHERE user_id = $1 AND kind = $2")
            .bind(user)
            .bind(kind)
            .fetch_one(db)
            .await
            .unwrap();
        load_row(db, id).await.unwrap().unwrap()
    }

    /// A fake sendmail that writes its stdin (the whole message) to `out`.
    fn fake_sendmail(dir: &std::path::Path, exit: i32) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("sendmail");
        let out = dir.join("message.eml");
        std::fs::write(&script, format!("#!/bin/sh\ncat > '{}'\nexit {exit}\n", out.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (script, out)
    }

    #[test]
    #[serial_test::serial]
    fn gates_off_block_with_the_reason() {
        clear_env();
        let reason = send_blocker().unwrap();
        assert!(reason.contains("ALLTERNIT_CUSTOMER_EMAILS=1") && reason.contains("ALLTERNIT_GIFT_EMAILS=1"), "{reason}");
        std::env::set_var("ALLTERNIT_CUSTOMER_EMAILS", "1");
        std::env::set_var("ALLTERNIT_GIFT_EMAILS", "1");
        assert!(send_blocker().unwrap().contains(activity::UNSUBSCRIBE_SECRET_ENV), "no link secret still blocks");
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, "s");
        assert_eq!(send_blocker(), None);
        clear_env();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn approve_sends_through_sendmail_with_the_unsubscribe_headers() {
        clear_env();
        let db = fixture_db().await;
        let dir = tempfile::tempdir().unwrap();
        let (script, out) = fake_sendmail(dir.path(), 0);
        std::env::set_var("ALLTERNIT_SENDMAIL", &script);
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, "test-send-secret");

        let row = queued(&db, "u_gift", "gift_first_bot", "2026-12-04").await;
        let outcome = send_row(&db, &row).await.unwrap();
        assert_eq!(outcome, Outcome { id: row.id.to_string(), status: "sent".into(), error: None });

        let message = std::fs::read_to_string(&out).unwrap();
        let unsubscribe = unsubscribe_url("test-send-secret", "u_gift");
        assert!(message.contains(&format!("List-Unsubscribe: <{unsubscribe}>")), "{message}");
        assert!(message.contains("List-Unsubscribe-Post: List-Unsubscribe=One-Click"));
        assert!(message.contains("To: u_gift@example.com"));
        assert!(message.contains("Subject: Your first bot is ready"));
        let (status,): (String,) = sqlx::query_as("SELECT status FROM customer_emails WHERE id = $1")
            .bind(row.id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(status, "sent");

        // A second approval of the same row does not send again.
        std::fs::remove_file(&out).unwrap();
        let again = send_row(&db, &load_row(&db, row.id).await.unwrap().unwrap()).await.unwrap();
        assert_eq!(again.error.as_deref(), Some("already sent"));
        assert!(!out.exists());

        // A failing sendmail leaves the row `failed` with the error.
        let (script, _) = fake_sendmail(dir.path(), 75);
        std::env::set_var("ALLTERNIT_SENDMAIL", &script);
        let recap = queued(&db, "u_recap", "weekly_recap", "2026-W48").await;
        let outcome = send_row(&db, &recap).await.unwrap();
        assert_eq!(outcome.status, "failed");
        let (status, error): (String, Option<String>) = sqlx::query_as("SELECT status, error FROM customer_emails WHERE id = $1")
            .bind(recap.id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(status, "failed");
        assert!(error.unwrap().contains("exited"));
        clear_env();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn opted_out_at_send_time_becomes_skipped_and_nothing_sends() {
        clear_env();
        let db = fixture_db().await;
        let dir = tempfile::tempdir().unwrap();
        let (script, out) = fake_sendmail(dir.path(), 0);
        std::env::set_var("ALLTERNIT_SENDMAIL", &script);
        std::env::set_var(activity::UNSUBSCRIBE_SECRET_ENV, "s");
        let row = queued(&db, "u_late_optout", "gift_connect_inbox", "2026-12-04").await;
        activity::set_prefs(&db, "u_late_optout", None, Some(false)).await.unwrap();
        assert_eq!(send_row(&db, &row).await.unwrap().status, "skipped");
        assert!(!out.exists());
        clear_env();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn broadcast_queues_one_row_per_person_and_is_idempotent() {
        let db = fixture_db().await;
        activity::set_prefs(&db, "b3", None, Some(false)).await.unwrap();
        let people: Vec<Audience> = ["b1", "b2", "b3"]
            .iter()
            .map(|id| Audience { user_id: id.to_string(), email: Some(format!("{id}@example.com")) })
            .collect();
        let first = queue_broadcast(&db, "thanks_survey", "2026-12", &people).await.unwrap();
        assert_eq!((first.queued, first.skipped, first.already_queued, first.total), (2, 1, 0, 3));
        let second = queue_broadcast(&db, "thanks_survey", "2026-12", &people).await.unwrap();
        assert_eq!((second.queued, second.skipped, second.already_queued), (0, 0, 3));
        let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*)::bigint FROM customer_emails WHERE kind = 'thanks_survey'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(rows, 3);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn thanks_email_links_a_survey_token_for_that_person_and_survey() {
        let db = fixture_db().await;
        let row = queued(&db, "u_thanks", "thanks_survey", "2026-12").await;
        let recipient = Recipient { email: "u_thanks@example.com".into(), first_name: Some("Ada".into()) };
        let built = build(&db, &row, &recipient, Some("k")).await.unwrap();
        let token = activity::survey_token("k", "u_thanks", "thanks-2026-12");
        assert!(built.email.html.contains(&format!("/api/v1/survey/thanks-2026-12?t={token}")));
        assert!(built.email.body.contains(&newsletter_url("k", "u_thanks")));
        assert!(built.email.html.contains("Unsubscribe"));
        assert_eq!(activity::verify_survey_token("k", &token), Some(("u_thanks".into(), "thanks-2026-12".into())));
    }
}
