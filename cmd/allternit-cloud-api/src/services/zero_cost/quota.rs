//! Daily quota for zero company cost requests (migration 173).
//!
//! Every opted-in request reserves one request and an estimated token count
//! before it is dispatched. [`reserve_at`] does that in one transaction whose
//! conditional `UPDATE … WHERE used + reserved + new <= limit` takes the window
//! row lock, so concurrent reserves under READ COMMITTED never pass the limit.
//!
//! The returned [`QuotaGuard`] owns the reservation until it ends:
//! - [`QuotaGuard::reconcile`] turns the hold into real usage (`RECONCILED`);
//! - [`QuotaGuard::release`] gives the units back (`RELEASED`);
//! - dropping it before either: a reservation that was never dispatched is
//!   released; a dispatched one becomes `UNKNOWN` and keeps its hold until the
//!   UTC day rolls (ADR-0045: the upstream may have done the work).
//!
//! Every state change is guarded with `WHERE state IN (…)`, so running one twice
//! (a retry, a drop after a finished reconcile) changes nothing. Rows hold token
//! counts only, never prompt or response text.

use std::pin::Pin;
use std::task::{Context, Poll};

use axum::{body::Bytes, response::Response};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use hyper::body::{Body as HttpBody, Frame};
use serde_json::Value;
use sqlx::PgPool;
use tracing::{error, warn};
use uuid::Uuid;

use super::errors::{ReservationState, ZeroCostError};
use crate::error::ApiError;
use crate::services::inference_settlement::SseUsageScanner;

/// Daily request cap when `ZERO_COST_DAILY_REQUESTS` is unset or invalid.
pub const DEFAULT_DAILY_REQUESTS: i64 = 500;
/// Daily token cap when `ZERO_COST_DAILY_TOKENS` is unset or invalid.
pub const DEFAULT_DAILY_TOKENS: i64 = 2_000_000;

/// Same ceiling `inference_settlement::meter_json_response` buffers to.
const MAX_BUFFERED_JSON_BODY: usize = 32 * 1024 * 1024;

/// Upper bound for one request's token count before it is written, so a bogus
/// upstream number cannot overflow the BIGINT counters.
const MAX_TOKENS_PER_REQUEST: i64 = 1 << 40;

/// Per user, per UTC day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub daily_requests: i64,
    pub daily_tokens: i64,
}

/// `ZERO_COST_DAILY_REQUESTS` (default 500) and `ZERO_COST_DAILY_TOKENS`
/// (default 2,000,000). A value that does not parse, or is zero or negative,
/// falls back to the default.
pub fn limits_from_env() -> Limits {
    Limits {
        daily_requests: parse_limit(
            std::env::var("ZERO_COST_DAILY_REQUESTS").ok().as_deref(),
            DEFAULT_DAILY_REQUESTS,
        ),
        daily_tokens: parse_limit(
            std::env::var("ZERO_COST_DAILY_TOKENS").ok().as_deref(),
            DEFAULT_DAILY_TOKENS,
        ),
    }
}

fn parse_limit(raw: Option<&str>, default: i64) -> i64 {
    raw.and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

/// 00:00 UTC on the day after `window_day`, when its holds and counts stop
/// applying.
fn next_reset(window_day: NaiveDate) -> DateTime<Utc> {
    let next = window_day + Duration::days(1);
    Utc.from_utc_datetime(&next.and_hms_opt(0, 0, 0).expect("midnight is a valid time"))
}

fn clamp_tokens(tokens: i64) -> i64 {
    tokens.clamp(0, MAX_TOKENS_PER_REQUEST)
}

fn tokens_from_u64(tokens: u64) -> i64 {
    clamp_tokens(i64::try_from(tokens).unwrap_or(i64::MAX))
}

fn is_open(state: ReservationState) -> bool {
    matches!(
        state,
        ReservationState::Reserved | ReservationState::Dispatched
    )
}

/// Reserve one request and `est_tokens` for `user_id` in the UTC day of `now`.
///
/// - The same `(user_id, idempotency_key)` a second time returns
///   [`ZeroCostError::DuplicateRequest`] with the first reservation's state and
///   reserves nothing.
/// - Over either daily limit returns [`ZeroCostError::QuotaExhausted`] naming
///   the dimension that ran out; nothing is written.
#[allow(clippy::too_many_arguments)]
pub async fn reserve_at(
    db: &PgPool,
    user_id: &str,
    idempotency_key: &str,
    route_id: &str,
    billing_class: &str,
    model: &str,
    est_tokens: i64,
    limits: Limits,
    now: DateTime<Utc>,
) -> Result<QuotaGuard, ZeroCostError> {
    let est_tokens = clamp_tokens(est_tokens);
    let window_day = now.date_naive();
    let id = format!("zcr_{}", Uuid::new_v4().simple());

    let mut tx = db.begin().await?;

    // A concurrent insert of the same key waits here for the other
    // transaction, then sees its row (or inserts, if that one rolled back).
    let inserted: Option<String> = sqlx::query_scalar(
        "INSERT INTO zero_cost_reservations \
             (id, user_id, idempotency_key, route_id, billing_class, model, window_day, est_tokens, \
              company_cost_micro_usd, state) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0, 'RESERVED') \
         ON CONFLICT (user_id, idempotency_key) DO NOTHING \
         RETURNING id",
    )
    .bind(&id)
    .bind(user_id)
    .bind(idempotency_key)
    .bind(route_id)
    .bind(billing_class)
    .bind(model)
    .bind(window_day)
    .bind(est_tokens)
    .fetch_optional(&mut *tx)
    .await?;

    if inserted.is_none() {
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM zero_cost_reservations WHERE user_id = $1 AND idempotency_key = $2",
        )
        .bind(user_id)
        .bind(idempotency_key)
        .fetch_optional(&mut *tx)
        .await?;
        tx.rollback().await?;
        let state = state
            .as_deref()
            .and_then(ReservationState::parse)
            .unwrap_or(ReservationState::Unknown);
        return Err(ZeroCostError::DuplicateRequest { state });
    }

    // Make sure the window row exists without racing: a concurrent first
    // insert waits for the other transaction and then does nothing.
    sqlx::query(
        "INSERT INTO zero_cost_quota_windows (user_id, window_day) VALUES ($1, $2) \
         ON CONFLICT (user_id, window_day) DO NOTHING",
    )
    .bind(user_id)
    .bind(window_day)
    .execute(&mut *tx)
    .await?;

    // The row lock makes this the serialization point: a waiting UPDATE
    // re-checks its WHERE against the committed counters.
    let held: Option<String> = sqlx::query_scalar(
        "UPDATE zero_cost_quota_windows \
         SET requests_reserved = requests_reserved + 1, \
             tokens_reserved = tokens_reserved + $3, \
             updated_at = now() \
         WHERE user_id = $1 AND window_day = $2 \
           AND requests_used + requests_reserved + 1 <= $4 \
           AND tokens_used + tokens_reserved + $3 <= $5 \
         RETURNING user_id",
    )
    .bind(user_id)
    .bind(window_day)
    .bind(est_tokens)
    .bind(limits.daily_requests)
    .bind(limits.daily_tokens)
    .fetch_optional(&mut *tx)
    .await?;

    if held.is_none() {
        let counted: Option<(i64, i64)> = sqlx::query_as(
            "SELECT requests_used + requests_reserved, tokens_used + tokens_reserved \
             FROM zero_cost_quota_windows WHERE user_id = $1 AND window_day = $2",
        )
        .bind(user_id)
        .bind(window_day)
        .fetch_optional(&mut *tx)
        .await?;
        tx.rollback().await?;
        let (requests, _tokens) = counted.unwrap_or((0, 0));
        let (dimension, limit) = if requests + 1 > limits.daily_requests {
            ("requests", limits.daily_requests)
        } else {
            ("tokens", limits.daily_tokens)
        };
        return Err(ZeroCostError::QuotaExhausted {
            dimension,
            limit,
            resets_at: next_reset(window_day),
        });
    }

    tx.commit().await?;

    Ok(QuotaGuard {
        db: db.clone(),
        id,
        user_id: user_id.to_string(),
        window_day,
        est_tokens,
        state: ReservationState::Reserved,
    })
}

/// Owns one open reservation. End it with [`QuotaGuard::reconcile`] or
/// [`QuotaGuard::release`]; dropping it releases (never dispatched) or marks
/// it `UNKNOWN` and keeps the hold (dispatched).
pub struct QuotaGuard {
    db: PgPool,
    id: String,
    user_id: String,
    window_day: NaiveDate,
    est_tokens: i64,
    state: ReservationState,
}

impl std::fmt::Debug for QuotaGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuotaGuard")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("window_day", &self.window_day)
            .field("est_tokens", &self.est_tokens)
            .field("state", &self.state)
            .finish()
    }
}

impl QuotaGuard {
    /// The `zero_cost_reservations.id`.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn window_day(&self) -> NaiveDate {
        self.window_day
    }

    pub fn est_tokens(&self) -> i64 {
        self.est_tokens
    }

    /// State as this guard last wrote it.
    pub fn state(&self) -> ReservationState {
        self.state
    }

    /// Mark the reservation sent upstream. Call right before dispatch: from
    /// here on a drop keeps the hold (`UNKNOWN`) instead of releasing it. On an
    /// error the row stays `RESERVED`, so the caller should release and not
    /// dispatch.
    pub async fn dispatched(&mut self) -> Result<(), ZeroCostError> {
        if self.state != ReservationState::Reserved {
            return Ok(());
        }
        sqlx::query(
            "UPDATE zero_cost_reservations SET state = 'DISPATCHED', updated_at = now() \
             WHERE id = $1 AND state = 'RESERVED'",
        )
        .bind(&self.id)
        .execute(&self.db)
        .await?;
        self.state = ReservationState::Dispatched;
        Ok(())
    }

    /// Turn the hold into usage: one request and `input + output` tokens. A
    /// reservation that already ended is left alone. On an error the guard's
    /// drop still runs (dispatched: `UNKNOWN`, hold kept).
    pub async fn reconcile(
        mut self,
        input_tokens: i64,
        output_tokens: i64,
    ) -> Result<(), ZeroCostError> {
        if !is_open(self.state) {
            return Ok(());
        }
        reconcile_reservation(&self.db, &self.id, input_tokens, output_tokens).await?;
        self.state = ReservationState::Reconciled;
        Ok(())
    }

    /// Give the reserved request and tokens back (upstream error, non-2xx,
    /// nothing sent). A reservation that already ended is left alone.
    pub async fn release(mut self) -> Result<(), ZeroCostError> {
        if !is_open(self.state) {
            return Ok(());
        }
        release_reservation(&self.db, &self.id).await?;
        self.state = ReservationState::Released;
        Ok(())
    }
}

impl Drop for QuotaGuard {
    fn drop(&mut self) {
        let dispatched = match self.state {
            ReservationState::Reserved => false,
            ReservationState::Dispatched => true,
            _ => return,
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            warn!(
                "zero-cost reservation {} dropped with no runtime; left {}",
                self.id,
                self.state.as_str()
            );
            return;
        };
        let db = self.db.clone();
        let id = std::mem::take(&mut self.id);
        handle.spawn(async move {
            let result = if dispatched {
                mark_unknown(&db, &id).await
            } else {
                release_reservation(&db, &id).await.map(|_| ())
            };
            if let Err(e) = result {
                error!("zero-cost reservation {id}: drop follow-up failed: {e}");
            }
        });
    }
}

/// RESERVED/DISPATCHED → RECONCILED and move the hold into used, in one
/// transaction. Returns false (and changes nothing) when the reservation had
/// already ended.
async fn reconcile_reservation(
    db: &PgPool,
    id: &str,
    input_tokens: i64,
    output_tokens: i64,
) -> Result<bool, sqlx::Error> {
    let input = clamp_tokens(input_tokens);
    let output = clamp_tokens(output_tokens);
    let mut tx = db.begin().await?;
    let row: Option<(String, NaiveDate, i64)> = sqlx::query_as(
        "UPDATE zero_cost_reservations \
         SET state = 'RECONCILED', actual_input_tokens = $2, actual_output_tokens = $3, updated_at = now() \
         WHERE id = $1 AND state IN ('RESERVED', 'DISPATCHED') \
         RETURNING user_id, window_day, est_tokens",
    )
    .bind(id)
    .bind(input)
    .bind(output)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((user_id, window_day, est_tokens)) = row else {
        tx.rollback().await?;
        return Ok(false);
    };
    sqlx::query(
        "UPDATE zero_cost_quota_windows \
         SET requests_reserved = requests_reserved - 1, \
             requests_used = requests_used + 1, \
             tokens_reserved = tokens_reserved - $3, \
             tokens_used = tokens_used + $4, \
             updated_at = now() \
         WHERE user_id = $1 AND window_day = $2",
    )
    .bind(&user_id)
    .bind(window_day)
    .bind(est_tokens)
    .bind(input + output)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// RESERVED/DISPATCHED → RELEASED and return the held units, in one
/// transaction. Returns false (and changes nothing) when the reservation had
/// already ended.
async fn release_reservation(db: &PgPool, id: &str) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    let row: Option<(String, NaiveDate, i64)> = sqlx::query_as(
        "UPDATE zero_cost_reservations SET state = 'RELEASED', updated_at = now() \
         WHERE id = $1 AND state IN ('RESERVED', 'DISPATCHED') \
         RETURNING user_id, window_day, est_tokens",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((user_id, window_day, est_tokens)) = row else {
        tx.rollback().await?;
        return Ok(false);
    };
    sqlx::query(
        "UPDATE zero_cost_quota_windows \
         SET requests_reserved = requests_reserved - 1, \
             tokens_reserved = tokens_reserved - $3, \
             updated_at = now() \
         WHERE user_id = $1 AND window_day = $2",
    )
    .bind(&user_id)
    .bind(window_day)
    .bind(est_tokens)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// DISPATCHED → UNKNOWN. The counters are not touched: the hold stays until
/// the UTC day rolls.
async fn mark_unknown(db: &PgPool, id: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE zero_cost_reservations SET state = 'UNKNOWN', updated_at = now() \
         WHERE id = $1 AND state = 'DISPATCHED'",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

/// Wrap a streaming (SSE) response so the reservation reconciles when the
/// stream ends. Every chunk passes through unchanged. Usage comes from the
/// final `usage` frame; without one, input is `prompt_estimate` and output is
/// the streamed content chars / 4 (the same fallback
/// `inference_settlement::meter_stream_response` uses). A body dropped before
/// its end drops the guard (dispatched: `UNKNOWN`, hold kept).
pub fn guard_stream(resp: Response, guard: QuotaGuard, prompt_estimate: u64) -> Response {
    let (parts, body) = resp.into_parts();
    Response::from_parts(
        parts,
        axum::body::Body::new(QuotaGuardBody {
            inner: Box::pin(body),
            scanner: SseUsageScanner::default(),
            guard: Some(guard),
            prompt_estimate,
        }),
    )
}

struct QuotaGuardBody {
    inner: Pin<Box<axum::body::Body>>,
    scanner: SseUsageScanner,
    guard: Option<QuotaGuard>,
    prompt_estimate: u64,
}

impl QuotaGuardBody {
    /// At end of stream: reconcile on the runtime; the stream is never held up
    /// by accounting.
    fn finish(&mut self) {
        let Some(guard) = self.guard.take() else {
            return;
        };
        let (input, output) = match self.scanner.usage {
            Some((prompt, completion)) => (prompt, completion),
            None => (
                self.prompt_estimate,
                (self.scanner.completion_chars / 4) as u64,
            ),
        };
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            // No runtime to write on: the guard's drop logs it.
            drop(guard);
            return;
        };
        handle.spawn(async move {
            let id = guard.id().to_string();
            if let Err(e) = guard
                .reconcile(tokens_from_u64(input), tokens_from_u64(output))
                .await
            {
                error!("zero-cost reservation {id}: stream reconcile failed: {e}");
            }
        });
    }
}

impl HttpBody for QuotaGuardBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_frame(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.scanner.push(data);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            // An upstream error ends the stream with no usage: the guard
            // drops with the body (dispatched: UNKNOWN, hold kept).
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error))),
            Poll::Ready(None) => {
                this.finish();
                Poll::Ready(None)
            }
        }
    }
}

/// Non-streaming: buffer the body, read `usage.prompt_tokens` /
/// `usage.completion_tokens`, reconcile (fallback: input `prompt_estimate`,
/// output 0), and rebuild the response with identical status, headers and
/// body. A non-2xx response releases the hold. An accounting failure is logged
/// and the response still goes out: the upstream already answered.
pub async fn reconcile_json(
    resp: Response,
    guard: QuotaGuard,
    prompt_estimate: u64,
) -> Result<Response, ApiError> {
    let (parts, body) = resp.into_parts();
    let bytes = axum::body::to_bytes(body, MAX_BUFFERED_JSON_BODY)
        .await
        .map_err(|error| {
            ApiError::Internal(format!("Failed to buffer the upstream response: {error}"))
        })?;
    // (On that error the guard drops here: dispatched → UNKNOWN, hold kept.)

    let id = guard.id().to_string();
    if parts.status.is_success() {
        let parsed = serde_json::from_slice::<Value>(&bytes).ok();
        let usage = parsed.as_ref().and_then(|value| {
            let usage = &value["usage"];
            let prompt = usage["prompt_tokens"].as_u64();
            let completion = usage["completion_tokens"].as_u64();
            (prompt.is_some() || completion.is_some())
                .then(|| (prompt.unwrap_or(0), completion.unwrap_or(0)))
        });
        let (input, output) = usage.unwrap_or((prompt_estimate, 0));
        if let Err(e) = guard
            .reconcile(tokens_from_u64(input), tokens_from_u64(output))
            .await
        {
            error!("zero-cost reservation {id}: reconcile failed: {e}");
        }
    } else if let Err(e) = guard.release().await {
        error!(
            "zero-cost reservation {id}: release after {} failed: {e}",
            parts.status
        );
    }

    Ok(Response::from_parts(parts, axum::body::Body::from(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use sqlx::Connection;

    const MIGRATION: &str = include_str!("../../../migrations_pg/173_zero_cost_quota.sql");

    #[test]
    fn limits_fall_back_on_bad_values() {
        assert_eq!(parse_limit(None, 500), 500);
        assert_eq!(parse_limit(Some("abc"), 500), 500);
        assert_eq!(parse_limit(Some("0"), 500), 500);
        assert_eq!(parse_limit(Some("-3"), 500), 500);
        assert_eq!(parse_limit(Some(" 42 "), 500), 42);
    }

    #[test]
    fn resets_at_next_utc_midnight() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(next_reset(day).to_rfc3339(), "2027-01-01T00:00:00+00:00");
    }

    /// Schema-per-test pool with migration 173 applied. None (test skipped)
    /// when `TEST_DATABASE_URL` is not set or cannot be reached.
    async fn test_pool() -> Option<PgPool> {
        let url = std::env::var("TEST_DATABASE_URL").ok()?;
        let schema = format!("test_zc_{}", Uuid::new_v4().simple());
        // Create the schema once, so concurrent pool connections only set
        // their search_path.
        let mut admin = sqlx::PgConnection::connect(&url).await.ok()?;
        sqlx::query(&format!("CREATE SCHEMA {schema}"))
            .execute(&mut admin)
            .await
            .ok()?;
        admin.close().await.ok()?;
        let hook = schema.clone();
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .after_connect(move |conn, _meta| {
                let schema = hook.clone();
                Box::pin(async move {
                    sqlx::query(&format!("SET search_path TO {schema}"))
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect(&url)
            .await
            .ok()?;
        sqlx::raw_sql(MIGRATION).execute(&pool).await.unwrap();
        Some(pool)
    }

    fn user() -> String {
        format!("user_zc_{}", Uuid::new_v4().simple())
    }

    fn limits(requests: i64, tokens: i64) -> Limits {
        Limits {
            daily_requests: requests,
            daily_tokens: tokens,
        }
    }

    async fn reserve(
        db: &PgPool,
        user_id: &str,
        key: &str,
        est: i64,
        limits: Limits,
    ) -> Result<QuotaGuard, ZeroCostError> {
        reserve_at(
            db,
            user_id,
            key,
            "user_byok:openai",
            "user_byok",
            "gpt-test",
            est,
            limits,
            Utc::now(),
        )
        .await
    }

    /// (requests_used, requests_reserved, tokens_used, tokens_reserved)
    async fn window(db: &PgPool, user_id: &str) -> (i64, i64, i64, i64) {
        sqlx::query_as(
            "SELECT requests_used, requests_reserved, tokens_used, tokens_reserved \
             FROM zero_cost_quota_windows WHERE user_id = $1",
        )
        .bind(user_id)
        .fetch_one(db)
        .await
        .unwrap()
    }

    async fn state_of(db: &PgPool, id: &str) -> String {
        sqlx::query_scalar("SELECT state FROM zero_cost_reservations WHERE id = $1")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    /// Drop and end-of-stream follow-ups run on a spawned task.
    async fn wait_for_state(db: &PgPool, id: &str, want: &str) -> String {
        for _ in 0..150 {
            let state = state_of(db, id).await;
            if state == want {
                return state;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        state_of(db, id).await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_reserves_never_pass_the_limit() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let mut tasks = Vec::new();
        for i in 0..20 {
            let db = db.clone();
            let user_id = user_id.clone();
            tasks.push(tokio::spawn(async move {
                reserve(
                    &db,
                    &user_id,
                    &format!("key-{i}"),
                    100,
                    limits(5, 1_000_000),
                )
                .await
            }));
        }
        let mut held = Vec::new();
        let mut exhausted = 0;
        for task in tasks {
            match task.await.unwrap() {
                Ok(guard) => held.push(guard),
                Err(ZeroCostError::QuotaExhausted {
                    dimension: "requests",
                    limit: 5,
                    ..
                }) => exhausted += 1,
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }
        assert_eq!(held.len(), 5);
        assert_eq!(exhausted, 15);
        assert_eq!(window(&db, &user_id).await, (0, 5, 0, 500));
        let rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM zero_cost_reservations WHERE user_id = $1")
                .bind(&user_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(rows, 5, "refused reserves leave no row");
        for guard in held {
            guard.release().await.unwrap();
        }
        assert_eq!(window(&db, &user_id).await, (0, 0, 0, 0));
    }

    #[tokio::test]
    async fn token_limit_names_tokens() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let _first = reserve(&db, &user_id, "a", 800, limits(10, 1_000))
            .await
            .unwrap();
        match reserve(&db, &user_id, "b", 300, limits(10, 1_000)).await {
            Err(ZeroCostError::QuotaExhausted {
                dimension: "tokens",
                limit: 1_000,
                ..
            }) => {}
            other => panic!("expected a token limit, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn duplicate_key_keeps_one_row() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let _first = reserve(&db, &user_id, "same", 100, limits(10, 10_000))
            .await
            .unwrap();
        match reserve(&db, &user_id, "same", 100, limits(10, 10_000)).await {
            Err(ZeroCostError::DuplicateRequest {
                state: ReservationState::Reserved,
            }) => {}
            other => panic!("expected DuplicateRequest, got {other:?}"),
        }
        let rows: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM zero_cost_reservations WHERE user_id = $1")
                .bind(&user_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(rows, 1);
        assert_eq!(
            window(&db, &user_id).await,
            (0, 1, 0, 100),
            "the duplicate reserved nothing"
        );
    }

    #[tokio::test]
    async fn release_returns_the_units() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let first = reserve(&db, &user_id, "a", 100, limits(1, 10_000))
            .await
            .unwrap();
        assert!(matches!(
            reserve(&db, &user_id, "b", 100, limits(1, 10_000)).await,
            Err(ZeroCostError::QuotaExhausted {
                dimension: "requests",
                ..
            })
        ));
        let id = first.id().to_string();
        first.release().await.unwrap();
        assert_eq!(state_of(&db, &id).await, "RELEASED");
        assert_eq!(window(&db, &user_id).await, (0, 0, 0, 0));
        let again = reserve(&db, &user_id, "c", 100, limits(1, 10_000))
            .await
            .unwrap();
        again.release().await.unwrap();
    }

    #[tokio::test]
    async fn dropped_after_dispatch_is_unknown_and_keeps_the_hold() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let mut guard = reserve(&db, &user_id, "a", 250, limits(10, 10_000))
            .await
            .unwrap();
        guard.dispatched().await.unwrap();
        let id = guard.id().to_string();
        drop(guard);
        assert_eq!(wait_for_state(&db, &id, "UNKNOWN").await, "UNKNOWN");
        assert_eq!(window(&db, &user_id).await, (0, 1, 0, 250));
    }

    #[tokio::test]
    async fn dropped_before_dispatch_releases() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let guard = reserve(&db, &user_id, "a", 250, limits(10, 10_000))
            .await
            .unwrap();
        let id = guard.id().to_string();
        drop(guard);
        assert_eq!(wait_for_state(&db, &id, "RELEASED").await, "RELEASED");
        assert_eq!(window(&db, &user_id).await, (0, 0, 0, 0));
    }

    #[tokio::test]
    async fn reconcile_twice_changes_nothing_the_second_time() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let mut guard = reserve(&db, &user_id, "a", 100, limits(10, 10_000))
            .await
            .unwrap();
        guard.dispatched().await.unwrap();
        let id = guard.id().to_string();
        guard.reconcile(30, 20).await.unwrap();
        assert_eq!(state_of(&db, &id).await, "RECONCILED");
        assert_eq!(window(&db, &user_id).await, (1, 0, 50, 0));

        assert!(!reconcile_reservation(&db, &id, 999, 999).await.unwrap());
        assert!(!release_reservation(&db, &id).await.unwrap());
        assert_eq!(window(&db, &user_id).await, (1, 0, 50, 0));
        let actual: (Option<i64>, Option<i64>) =
            sqlx::query_as("SELECT actual_input_tokens, actual_output_tokens FROM zero_cost_reservations WHERE id = $1")
                .bind(&id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(actual, (Some(30), Some(20)));
    }

    #[tokio::test]
    async fn stream_passes_chunks_through_and_reconciles_with_usage() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let mut guard = reserve(&db, &user_id, "a", 500, limits(10, 10_000))
            .await
            .unwrap();
        guard.dispatched().await.unwrap();
        let id = guard.id().to_string();
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\n\
                   data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\n\
                   data: [DONE]\n\n";
        let upstream = Response::builder()
            .header("content-type", "text/event-stream")
            .body(axum::body::Body::from(sse))
            .unwrap();
        let wrapped = guard_stream(upstream, guard, 40);
        assert_eq!(wrapped.headers()["content-type"], "text/event-stream");
        let body = axum::body::to_bytes(wrapped.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], sse.as_bytes());
        assert_eq!(wait_for_state(&db, &id, "RECONCILED").await, "RECONCILED");
        assert_eq!(window(&db, &user_id).await, (1, 0, 10, 0));
    }

    #[tokio::test]
    async fn json_reconciles_and_non_2xx_releases() {
        let Some(db) = test_pool().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set");
            return;
        };
        let user_id = user();
        let mut guard = reserve(&db, &user_id, "ok", 500, limits(10, 10_000))
            .await
            .unwrap();
        guard.dispatched().await.unwrap();
        let json = r#"{"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":4}}"#;
        let resp = reconcile_json(Response::new(axum::body::Body::from(json)), guard, 40)
            .await
            .unwrap();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], json.as_bytes());
        assert_eq!(window(&db, &user_id).await, (1, 0, 15, 0));

        let mut guard = reserve(&db, &user_id, "bad", 500, limits(10, 10_000))
            .await
            .unwrap();
        guard.dispatched().await.unwrap();
        let id = guard.id().to_string();
        let failed = Response::builder()
            .status(502)
            .body(axum::body::Body::from("upstream down"))
            .unwrap();
        let resp = reconcile_json(failed, guard, 40).await.unwrap();
        assert_eq!(resp.status(), 502);
        assert_eq!(state_of(&db, &id).await, "RELEASED");
        assert_eq!(window(&db, &user_id).await, (1, 0, 15, 0));
    }
}
