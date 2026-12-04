//! Nightly segment job (contract §8; migration 176).
//!
//! Every night at 03:00 UTC (and on `POST /api/v1/admin/segments/run`) it:
//! 1. writes `user_activity_rollup.counts_7d` (`{"<event>": <count>}` over the
//!    last 7 days) and `segments` for everyone who signed up or sent events;
//! 2. queues gift / recap emails in `customer_emails` as `queued` (or
//!    `skipped` when the person turned "Tips by email" off). Nothing sends
//!    from the job: Eoj approves on the admin Emails page;
//! 3. deletes raw `product_activity` rows older than 180 days.
//!
//! Segment rules:
//! - `no_first_chat_48h`: signed up 48 h-14 d ago, no `chat.sent` ever.
//! - `heavy_coder`: 10+ `code.session_started` in 7 days.
//! - `sales_bot_no_inbox`: `bot.created` with `lead-qualifier` or
//!   `outreach-writer`, no `connector.connected` for gmail/outlook.
//! - `idle_computer_7d`: paid plan with a paid computer at least 7 days old,
//!   no `computer.started` / `aci.task_run` / `bot.run` in 7 days.
//! - `weekly_recap`: 1+ `bot.run` in the last full ISO week (Mon-Sun UTC
//!   before today), so the recap counts a finished week.
//! - `power_free`: no paid plan, active on 5 of the last 7 days (tag only).
//!
//! Gift emails (`gift_*`) are queued at most once per person per kind every
//! 30 days, so a person who stays in a segment is not queued every night;
//! `ref` is the segment date (`2026-12-04`). `weekly_recap` uses the ISO week
//! (`2026-W48`) as `ref`, once per week.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc, Weekday};
use serde::Serialize;
use sqlx::PgPool;

use crate::ApiState;

pub const NO_FIRST_CHAT: &str = "no_first_chat_48h";
pub const HEAVY_CODER: &str = "heavy_coder";
pub const SALES_BOT_NO_INBOX: &str = "sales_bot_no_inbox";
pub const IDLE_COMPUTER: &str = "idle_computer_7d";
pub const WEEKLY_RECAP: &str = "weekly_recap";
pub const POWER_FREE: &str = "power_free";

/// Raw activity kept this long.
pub const RETENTION_DAYS: i64 = 180;
/// A gift email of one kind is queued at most once per person in this window.
pub const GIFT_REPEAT_DAYS: i64 = 30;
const RUN_HOUR_UTC: u32 = 3;

/// Segment → the email it queues.
pub const SEGMENT_EMAILS: &[(&str, &str)] = &[
    (NO_FIRST_CHAT, "gift_first_bot"),
    (HEAVY_CODER, "gift_code_reviewer"),
    (SALES_BOT_NO_INBOX, "gift_connect_inbox"),
    (IDLE_COMPUTER, "gift_idle_computer"),
    (WEEKLY_RECAP, "weekly_recap"),
];

/// One sign-up (from Clerk).
#[derive(Debug, Clone, PartialEq)]
pub struct SignupUser {
    pub user_id: String,
    pub email: Option<String>,
    pub signed_up_at: Option<DateTime<Utc>>,
}

impl SignupUser {
    /// From a Clerk user object (API shape).
    pub fn from_clerk(user: &serde_json::Value) -> Option<Self> {
        Some(Self {
            user_id: user["id"].as_str()?.to_string(),
            email: super::customer_emails::recipient_from_clerk_user(user).map(|r| r.email),
            signed_up_at: user["created_at"].as_i64().and_then(|ms| Utc.timestamp_millis_opt(ms).single()),
        })
    }
}

/// Per-user aggregates the rules read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Aggregates {
    pub chats_ever: i64,
    pub code_sessions_7d: i64,
    pub sales_bot: bool,
    pub inbox_connected: bool,
    pub compute_7d: i64,
    pub bot_runs_last_week: i64,
    pub active_days_7d: i64,
}

/// The last full ISO week before `now`: (`2026-W48`, Monday 00:00, next Monday 00:00).
pub fn last_full_week(now: DateTime<Utc>) -> (String, DateTime<Utc>, DateTime<Utc>) {
    let day = now.date_naive() - Duration::days(7);
    let iso = day.iso_week();
    let monday = NaiveDate::from_isoywd_opt(iso.year(), iso.week(), Weekday::Mon).unwrap_or(day);
    let start = monday.and_hms_opt(0, 0, 0).map(|t| t.and_utc()).unwrap_or(now);
    (format!("{:04}-W{:02}", iso.year(), iso.week()), start, start + Duration::days(7))
}

/// The segment ids one person is in.
pub fn segments_for(
    agg: &Aggregates,
    signed_up_at: Option<DateTime<Utc>>,
    paid: bool,
    has_old_computer: bool,
    now: DateTime<Utc>,
) -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Some(at) = signed_up_at {
        if at <= now - Duration::hours(48) && at >= now - Duration::days(14) && agg.chats_ever == 0 {
            out.push(NO_FIRST_CHAT);
        }
    }
    if agg.code_sessions_7d >= 10 {
        out.push(HEAVY_CODER);
    }
    if agg.sales_bot && !agg.inbox_connected {
        out.push(SALES_BOT_NO_INBOX);
    }
    if paid && has_old_computer && agg.compute_7d == 0 {
        out.push(IDLE_COMPUTER);
    }
    if agg.bot_runs_last_week >= 1 {
        out.push(WEEKLY_RECAP);
    }
    if !paid && agg.active_days_7d >= 5 {
        out.push(POWER_FREE);
    }
    out
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    /// People with a rollup row written this run.
    pub users: usize,
    pub segments: BTreeMap<String, i64>,
    /// New rows by kind (`queued` and `skipped` both count here).
    pub queued: BTreeMap<String, i64>,
    /// Of those, rows made `skipped` because tips email is off.
    pub skipped: i64,
    pub pruned: u64,
}

type AggRow = (String, i64, i64, bool, bool, i64, i64, i64);

async fn aggregates(db: &PgPool, now: DateTime<Utc>) -> Result<HashMap<String, Aggregates>, sqlx::Error> {
    let (_, week_start, week_end) = last_full_week(now);
    let rows: Vec<AggRow> = sqlx::query_as(
        "SELECT user_id, \
           COUNT(*) FILTER (WHERE event = 'chat.sent')::bigint, \
           COUNT(*) FILTER (WHERE event = 'code.session_started' AND occurred_at > $1 - interval '7 days')::bigint, \
           COALESCE(bool_or(event = 'bot.created' AND props->>'template_id' IN ('lead-qualifier', 'outreach-writer')), false), \
           COALESCE(bool_or(event = 'connector.connected' AND props->>'connector_id' IN ('gmail', 'outlook')), false), \
           COUNT(*) FILTER (WHERE event IN ('computer.started', 'aci.task_run', 'bot.run') AND occurred_at > $1 - interval '7 days')::bigint, \
           COUNT(*) FILTER (WHERE event = 'bot.run' AND occurred_at >= $2 AND occurred_at < $3)::bigint, \
           COUNT(DISTINCT (occurred_at AT TIME ZONE 'UTC')::date) FILTER (WHERE occurred_at > $1 - interval '7 days')::bigint \
         FROM product_activity WHERE occurred_at <= $1 GROUP BY user_id",
    )
    .bind(now)
    .bind(week_start)
    .bind(week_end)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(user, chats_ever, code_sessions_7d, sales_bot, inbox_connected, compute_7d, bot_runs_last_week, active_days_7d)| {
            (
                user,
                Aggregates {
                    chats_ever,
                    code_sessions_7d,
                    sales_bot,
                    inbox_connected,
                    compute_7d,
                    bot_runs_last_week,
                    active_days_7d,
                },
            )
        })
        .collect())
}

/// `{"<event>": <count>}` over the 7 days before `now`, per user (JSON text).
async fn counts_7d(db: &PgPool, now: DateTime<Utc>) -> Result<HashMap<String, String>, sqlx::Error> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT user_id, jsonb_object_agg(event, n)::text FROM ( \
           SELECT user_id, event, COUNT(*)::bigint AS n FROM product_activity \
           WHERE occurred_at > $1 - interval '7 days' AND occurred_at <= $1 GROUP BY user_id, event \
         ) per_event GROUP BY user_id",
    )
    .bind(now)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

async fn paid_users(db: &PgPool) -> Result<HashSet<String>, sqlx::Error> {
    let rows: Vec<(String,)> = sqlx::query_as(&format!(
        "SELECT DISTINCT user_id FROM billing_subscriptions \
         WHERE status IN ('active', 'trialing', 'past_due') AND {}",
        crate::routes::admin_customers::PLAN_ROWS
    ))
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(u,)| u).collect())
}

async fn users_with_old_computer(db: &PgPool, now: DateTime<Utc>) -> Result<HashSet<String>, sqlx::Error> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT DISTINCT user_id FROM provisioned_instances \
         WHERE tier = 'paid' AND status <> 'deleted' AND replaced_by IS NULL AND created_at <= $1 - interval '7 days'",
    )
    .bind(now)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(u,)| u).collect())
}

/// Insert one `queued` row (or `skipped` when tips email is off). `false` =
/// already there (claim-once UNIQUE, or a gift of this kind in the last
/// [`GIFT_REPEAT_DAYS`]). Returns the status written.
pub async fn queue_email(
    db: &PgPool,
    user_id: &str,
    kind: &str,
    reference: &str,
    email: Option<&str>,
    repeat_guard_days: i64,
) -> Result<Option<String>, sqlx::Error> {
    let row: Option<(String,)> = sqlx::query_as(
        "INSERT INTO customer_emails (user_id, kind, ref, email, status) \
         SELECT $1, $2, $3, $4, CASE WHEN COALESCE(p.tips_email, true) THEN 'queued' ELSE 'skipped' END \
         FROM (SELECT 1) AS one LEFT JOIN user_usage_prefs p ON p.user_id = $1 \
         WHERE $5::bigint <= 0 OR NOT EXISTS ( \
           SELECT 1 FROM customer_emails c WHERE c.user_id = $1 AND c.kind = $2 \
             AND c.created_at > now() - make_interval(days => $5::int)) \
         ON CONFLICT (user_id, kind, ref) DO NOTHING \
         RETURNING status",
    )
    .bind(user_id)
    .bind(kind)
    .bind(reference)
    .bind(email)
    .bind(repeat_guard_days)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(status,)| status))
}

/// One run of the job for `users` (every sign-up) at `now`.
pub async fn run(db: &PgPool, users: &[SignupUser], now: DateTime<Utc>) -> Result<RunSummary, sqlx::Error> {
    let aggs = aggregates(db, now).await?;
    let counts = counts_7d(db, now).await?;
    let paid = paid_users(db).await?;
    let computers = users_with_old_computer(db, now).await?;

    let by_id: HashMap<&str, &SignupUser> = users.iter().map(|u| (u.user_id.as_str(), u)).collect();
    let mut ids: Vec<&str> = users.iter().map(|u| u.user_id.as_str()).collect();
    ids.extend(aggs.keys().map(String::as_str).filter(|id| !by_id.contains_key(id)));
    ids.sort_unstable();
    ids.dedup();

    let empty = Aggregates::default();
    let today = now.format("%Y-%m-%d").to_string();
    let (week_ref, _, _) = last_full_week(now);
    let mut summary = RunSummary::default();
    let (mut roll_ids, mut roll_counts, mut roll_segments) = (Vec::new(), Vec::new(), Vec::new());
    let mut to_queue: Vec<(&str, &'static str, Option<&str>)> = Vec::new();

    for id in ids {
        let user = by_id.get(id);
        let segments = segments_for(
            aggs.get(id).unwrap_or(&empty),
            user.and_then(|u| u.signed_up_at),
            paid.contains(id),
            computers.contains(id),
            now,
        );
        let count_json = counts.get(id).cloned().unwrap_or_else(|| "{}".to_string());
        if segments.is_empty() && count_json == "{}" {
            continue;
        }
        for segment in &segments {
            *summary.segments.entry(segment.to_string()).or_default() += 1;
            if let Some((_, kind)) = SEGMENT_EMAILS.iter().find(|(s, _)| s == segment) {
                to_queue.push((id, *kind, user.and_then(|u| u.email.as_deref())));
            }
        }
        roll_ids.push(id.to_string());
        roll_counts.push(count_json);
        roll_segments.push(segments.join(","));
    }

    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO user_activity_rollup (user_id, counts_7d, segments, updated_at) \
         SELECT u, c::jsonb, string_to_array(s, ','), now() FROM UNNEST($1::text[], $2::text[], $3::text[]) AS t(u, c, s) \
         ON CONFLICT (user_id) DO UPDATE SET counts_7d = EXCLUDED.counts_7d, segments = EXCLUDED.segments, updated_at = now()",
    )
    .bind(&roll_ids)
    .bind(&roll_counts)
    .bind(&roll_segments)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE user_activity_rollup SET counts_7d = '{}'::jsonb, segments = '{}', updated_at = now() \
         WHERE NOT (user_id = ANY($1::text[])) AND (counts_7d <> '{}'::jsonb OR segments <> '{}')",
    )
    .bind(&roll_ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    summary.users = roll_ids.len();

    for (user_id, kind, email) in to_queue {
        let (reference, guard) = if kind == "weekly_recap" { (week_ref.as_str(), 0) } else { (today.as_str(), GIFT_REPEAT_DAYS) };
        if let Some(status) = queue_email(db, user_id, kind, reference, email, guard).await? {
            *summary.queued.entry(kind.to_string()).or_default() += 1;
            if status == "skipped" {
                summary.skipped += 1;
            }
        }
    }

    summary.pruned = sqlx::query("DELETE FROM product_activity WHERE occurred_at < $1 - make_interval(days => $2::int)")
        .bind(now)
        .bind(RETENTION_DAYS)
        .execute(db)
        .await?
        .rows_affected();
    Ok(summary)
}

/// Every Clerk sign-up, then [`run`]. Used by the nightly task and the admin
/// `POST /api/v1/admin/segments/run`.
pub async fn run_now(db: &PgPool) -> Result<RunSummary, crate::error::ApiError> {
    let users: Vec<SignupUser> = crate::routes::admin_customers::clerk_users()
        .await?
        .iter()
        .filter_map(SignupUser::from_clerk)
        .collect();
    Ok(run(db, &users, Utc::now()).await?)
}

/// Runs [`run_now`] every day at 03:00 UTC.
pub fn start_nightly_segment_task(state: Arc<ApiState>) {
    tokio::spawn(async move {
        loop {
            let now = Utc::now();
            let mut next = now
                .with_hour(RUN_HOUR_UTC)
                .and_then(|t| t.with_minute(0))
                .and_then(|t| t.with_second(0))
                .unwrap_or(now);
            if next <= now {
                next += Duration::days(1);
            }
            let wait = (next - now).to_std().unwrap_or(std::time::Duration::from_secs(3600));
            tokio::time::sleep(wait).await;
            match run_now(&state.db).await {
                Ok(summary) => tracing::info!(?summary, "segment job done"),
                Err(error) => tracing::error!("segment job failed: {}", error),
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::routes::test_support::test_pool;

    /// Migration 176 on a fresh test schema, plus the slices of the
    /// billing / computer / email tables the job reads.
    pub(crate) async fn fixture_db() -> PgPool {
        let db = test_pool().await;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS customer_emails (id bigserial PRIMARY KEY, user_id text NOT NULL, \
               kind text NOT NULL, ref text NOT NULL DEFAULT '', email text, status text NOT NULL, error text, \
               created_at timestamptz NOT NULL DEFAULT now(), UNIQUE (user_id, kind, ref)); \
             CREATE TABLE IF NOT EXISTS billing_subscriptions (user_id text, plan_id text, status text, \
               stripe_subscription_id text, provider text, stripe_customer_id text, updated_at timestamptz DEFAULT now()); \
             CREATE TABLE IF NOT EXISTS provisioned_instances (user_id text, tier text, status text, \
               replaced_by text, created_at timestamptz DEFAULT now());",
        )
        .execute(&db)
        .await
        .unwrap();
        let sql = include_str!("../../migrations_pg/176_product_activity.sql").replace("public.", "");
        sqlx::raw_sql(&sql).execute(&db).await.expect("migration 176");
        db
    }

    async fn event(db: &PgPool, user: &str, event: &str, props: serde_json::Value, at: DateTime<Utc>) {
        sqlx::query("INSERT INTO product_activity (user_id, event, surface, props, occurred_at) VALUES ($1, $2, 'web', $3, $4)")
            .bind(user)
            .bind(event)
            .bind(props)
            .bind(at)
            .execute(db)
            .await
            .unwrap();
    }

    fn signup(id: &str, at: DateTime<Utc>) -> SignupUser {
        SignupUser { user_id: id.into(), email: Some(format!("{id}@example.com")), signed_up_at: Some(at) }
    }

    async fn segments_of(db: &PgPool, user: &str) -> Vec<String> {
        sqlx::query_as::<_, (Vec<String>,)>("SELECT segments FROM user_activity_rollup WHERE user_id = $1")
            .bind(user)
            .fetch_optional(db)
            .await
            .unwrap()
            .map(|(s,)| s)
            .unwrap_or_default()
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn segment_sql_puts_each_fixture_user_in_the_right_segments() {
        let db = fixture_db().await;
        // Thursday 2026-12-03 04:00 UTC; the last full ISO week is 2026-W48.
        let now = DateTime::parse_from_rfc3339("2026-12-03T04:00:00Z").unwrap().with_timezone(&Utc);
        let day = |n: i64| now - Duration::days(n);

        // no_first_chat_48h: signed up 3 days ago, opened the app, never chatted.
        event(&db, "u_new", "app.opened", serde_json::json!({}), day(2)).await;
        // Signed up 3 days ago but chatted: not in it. Signed up 1 day ago: too early.
        event(&db, "u_chatted", "chat.sent", serde_json::json!({}), day(2)).await;

        // heavy_coder: 10 sessions in 7 days; u_light has 9 (plus 3 older ones).
        for i in 0..10 {
            event(&db, "u_coder", "code.session_started", serde_json::json!({"harness": "gizzi"}), day(1) - Duration::minutes(i)).await;
        }
        for i in 0..9 {
            event(&db, "u_light", "code.session_started", serde_json::json!({}), day(1) - Duration::minutes(i)).await;
        }
        for i in 0..3 {
            event(&db, "u_light", "code.session_started", serde_json::json!({}), day(9) - Duration::minutes(i)).await;
        }

        // sales_bot_no_inbox vs. a sales bot with Gmail connected.
        event(&db, "u_sales", "bot.created", serde_json::json!({"template_id": "lead-qualifier"}), day(3)).await;
        event(&db, "u_sales_ok", "bot.created", serde_json::json!({"template_id": "outreach-writer"}), day(3)).await;
        event(&db, "u_sales_ok", "connector.connected", serde_json::json!({"connector_id": "gmail"}), day(2)).await;

        // idle_computer_7d: paid + 10-day-old computer + no compute events; u_busy ran a bot.
        for user in ["u_idle", "u_busy"] {
            sqlx::query("INSERT INTO billing_subscriptions (user_id, plan_id, status, stripe_subscription_id) VALUES ($1, 'plus', 'active', 'sub_' || $1)")
                .bind(user).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO provisioned_instances (user_id, tier, status, created_at) VALUES ($1, 'paid', 'running', $2)")
                .bind(user).bind(day(10)).execute(&db).await.unwrap();
        }
        event(&db, "u_busy", "bot.run", serde_json::json!({"template_id": "site-monitor"}), day(1)).await;

        // weekly_recap: a bot run in W48 (Mon 11-23 .. Sun 11-29).
        let w48 = DateTime::parse_from_rfc3339("2026-11-25T12:00:00Z").unwrap().with_timezone(&Utc);
        event(&db, "u_recap", "bot.run", serde_json::json!({}), w48).await;

        // power_free: active on 5 distinct days, free plan.
        for n in 1..=5 {
            event(&db, "u_power", "app.opened", serde_json::json!({}), day(n)).await;
        }

        // Old raw rows get pruned.
        event(&db, "u_old", "app.opened", serde_json::json!({}), day(200)).await;

        let users = vec![
            signup("u_new", day(3)),
            signup("u_chatted", day(3)),
            signup("u_fresh", day(1)),
            signup("u_idle", day(60)),
            signup("u_busy", day(60)),
        ];
        let summary = run(&db, &users, now).await.unwrap();

        assert_eq!(segments_of(&db, "u_new").await, vec![NO_FIRST_CHAT]);
        assert!(segments_of(&db, "u_chatted").await.is_empty());
        assert!(segments_of(&db, "u_fresh").await.is_empty());
        assert_eq!(segments_of(&db, "u_coder").await, vec![HEAVY_CODER]);
        assert!(segments_of(&db, "u_light").await.is_empty());
        assert_eq!(segments_of(&db, "u_sales").await, vec![SALES_BOT_NO_INBOX]);
        assert!(segments_of(&db, "u_sales_ok").await.is_empty());
        assert_eq!(segments_of(&db, "u_idle").await, vec![IDLE_COMPUTER]);
        assert!(!segments_of(&db, "u_busy").await.contains(&IDLE_COMPUTER.to_string()));
        assert_eq!(segments_of(&db, "u_recap").await, vec![WEEKLY_RECAP]);
        assert_eq!(segments_of(&db, "u_power").await, vec![POWER_FREE]);

        // counts_7d is {"<event>": <count>} over 7 days.
        let (counts,): (String,) = sqlx::query_as("SELECT counts_7d::text FROM user_activity_rollup WHERE user_id = 'u_light'")
            .fetch_one(&db).await.unwrap();
        let counts: serde_json::Value = serde_json::from_str(&counts).unwrap();
        assert_eq!(counts, serde_json::json!({"code.session_started": 9}));

        // One queued row per emailing segment, with the right refs.
        let rows: Vec<(String, String, String, String)> =
            sqlx::query_as("SELECT user_id, kind, ref, status FROM customer_emails ORDER BY user_id")
                .fetch_all(&db).await.unwrap();
        assert_eq!(
            rows,
            vec![
                ("u_coder".into(), "gift_code_reviewer".into(), "2026-12-03".into(), "queued".into()),
                ("u_idle".into(), "gift_idle_computer".into(), "2026-12-03".into(), "queued".into()),
                ("u_new".into(), "gift_first_bot".into(), "2026-12-03".into(), "queued".into()),
                ("u_recap".into(), "weekly_recap".into(), "2026-W48".into(), "queued".into()),
                ("u_sales".into(), "gift_connect_inbox".into(), "2026-12-03".into(), "queued".into()),
            ]
        );
        assert_eq!(summary.skipped, 0);
        assert_eq!(summary.pruned, 1);

        // The next night: same people, no new gift rows (30-day guard), and
        // the recap for the same week is not queued twice.
        let summary = run(&db, &users, now + Duration::days(1)).await.unwrap();
        assert!(summary.queued.get("gift_code_reviewer").is_none());
        assert!(summary.queued.get("weekly_recap").is_none());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn tips_email_off_queues_the_row_as_skipped() {
        let db = fixture_db().await;
        let now = Utc::now();
        crate::services::product_activity::set_prefs(&db, "u_optout", None, Some(false)).await.unwrap();
        let summary = run(&db, &[signup("u_optout", now - Duration::days(3))], now).await.unwrap();
        let (status,): (String,) =
            sqlx::query_as("SELECT status FROM customer_emails WHERE user_id = 'u_optout' AND kind = 'gift_first_bot'")
                .fetch_one(&db).await.unwrap();
        assert_eq!(status, "skipped");
        assert_eq!(summary.skipped, 1);
    }

    #[test]
    fn last_full_week_is_the_iso_week_before_this_one() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let (week, start, end) = last_full_week(at("2026-12-07T03:00:00Z"));
        assert_eq!(week, "2026-W49");
        assert_eq!(start, at("2026-11-30T00:00:00Z"));
        assert_eq!(end, at("2026-12-07T00:00:00Z"));
        assert_eq!(last_full_week(at("2026-01-02T03:00:00Z")).0, "2025-W52");
    }
}
