//! Public times are generated in crew local time. Capacity is always checked
//! in UTC, against the same busy intervals as the dispatch write guards.
use super::{Result, Scope};
use crate::{
    artifacts::error::ArtifactError,
    routes::delivery::{self, orders, public_track, texts, Ctx, Role},
    ApiState,
};
use axum::http::StatusCode;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgConnection;

type Instant = DateTime<Utc>;
type Window = (Instant, Instant);

fn conflict() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::CONFLICT,
        "slot_unavailable",
        "Refresh availability and select an open time.",
    )
}

fn order_changed() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::CONFLICT,
        "request_changed",
        "The crew changed the order. Refresh the request.",
    )
}

fn invalid() -> ArtifactError {
    ArtifactError::bad_request("Invalid schedule or time window.")
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Options {
    enabled: Option<bool>,
    weekdays: Option<Vec<u32>>,
    closed_dates: Option<Vec<NaiveDate>>,
    truck_ids: Option<Vec<String>>,
    day_start_min: Option<i32>,
    day_end_min: Option<i32>,
    slot_minutes: Option<i32>,
    hold_minutes: Option<i64>,
    lead_minutes: Option<i64>,
    horizon_days: Option<i64>,
}

struct Schedule {
    tz: Tz,
    now: Instant,
    open: i32,
    close: i32,
    step: i32,
    hold: i64,
    lead: i64,
    horizon: i64,
    options: Options,
}

impl Schedule {
    async fn load(db: &mut PgConnection, scope: &Scope, lock: bool) -> Result<Self> {
        if lock {
            sqlx::query("SELECT id FROM dl_workspaces WHERE id=$1 FOR UPDATE")
                .bind(&scope.workspace)
                .execute(&mut *db)
                .await?;
        }
        let sql = "SELECT w.tz,w.day_start_min,w.day_end_min,w.slot_minutes,clock_timestamp(),
                          c.config->'schedule'
                   FROM dl_workspaces w JOIN svc_config c ON c.workspace_id=w.id
                   WHERE w.id=$1 AND c.artifact_id=$2 AND c.enabled AND w.deleted_at IS NULL";
        let locked = format!("{sql} FOR SHARE OF c");
        let (zone, open, close, step, now, config): (
            String,
            i32,
            i32,
            i32,
            Instant,
            Option<Value>,
        ) = sqlx::query_as(if lock { &locked } else { sql })
            .bind(&scope.workspace)
            .bind(&scope.artifact_id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(ArtifactError::not_found)?;
        let schedule = scope
            .config
            .get("schedule")
            .ok_or_else(ArtifactError::not_found)?;
        if config.as_ref() != Some(schedule) {
            return Err(conflict());
        }
        let options: Options = serde_json::from_value(schedule.clone()).map_err(|_| invalid())?;
        if options.enabled == Some(false) {
            return Err(ArtifactError::not_found());
        }
        let s = Self {
            tz: zone.parse().map_err(|_| invalid())?,
            now,
            open: options.day_start_min.unwrap_or(open),
            close: options.day_end_min.unwrap_or(close),
            step: options.slot_minutes.unwrap_or(step),
            hold: options.hold_minutes.unwrap_or(60),
            lead: options.lead_minutes.unwrap_or(0),
            horizon: options.horizon_days.unwrap_or(90),
            options,
        };
        if s.open < 0
            || s.close > 1440
            || s.open >= s.close
            || !(30..=240).contains(&s.step)
            || !(1..=10080).contains(&s.hold)
            || !(0..=525600).contains(&s.lead)
            || !(1..=365).contains(&s.horizon)
            || s.options
                .weekdays
                .iter()
                .flatten()
                .any(|d| !(1..=7).contains(d))
        {
            return Err(invalid());
        }
        Ok(s)
    }

    fn today(&self) -> NaiveDate {
        self.now.with_timezone(&self.tz).date_naive()
    }

    fn windows(&self, date: NaiveDate) -> Vec<Window> {
        let distance = (date - self.today()).num_days();
        if !(0..self.horizon).contains(&distance)
            || self
                .options
                .weekdays
                .as_ref()
                .is_some_and(|days| !days.contains(&date.weekday().number_from_monday()))
            || self
                .options
                .closed_dates
                .as_ref()
                .is_some_and(|days| days.contains(&date))
        {
            return vec![];
        }
        let local = |minute: i32| {
            let wall = date.and_hms_opt(0, 0, 0)? + Duration::minutes(i64::from(minute));
            self.tz
                .from_local_datetime(&wall)
                .single()
                .map(|t| t.with_timezone(&Utc))
        };
        (self.open..=self.close - self.step)
            .step_by(self.step as usize)
            .filter_map(|minute| {
                let start = local(minute)?;
                let end = local(minute + self.step)?;
                // Omit ambiguous/missing wall times and windows crossing a DST jump.
                (start > self.now + Duration::minutes(self.lead)
                    && end - start == Duration::minutes(i64::from(self.step)))
                .then_some((start, end))
            })
            .collect()
    }

    fn validate(&self, slot: &Value) -> Result<Window> {
        let parse = |v: &Value| -> Result<Instant> {
            v.as_str()
                .ok_or_else(invalid)?
                .parse()
                .map_err(|_| invalid())
        };
        let window = (parse(&slot["start"])?, parse(&slot["end"])?);
        if !self
            .windows(window.0.with_timezone(&self.tz).date_naive())
            .contains(&window)
        {
            return Err(conflict());
        }
        Ok(window)
    }

    // One result per requested interval, including nulls when fully occupied.
    async fn trucks(
        &self,
        db: &mut PgConnection,
        scope: &Scope,
        windows: &[Window],
        own: Option<&str>,
        required: Option<&str>,
    ) -> Result<Vec<Option<String>>> {
        let (starts, ends): (Vec<_>, Vec<_>) = windows.iter().copied().unzip();
        let dates: Vec<_> = starts
            .iter()
            .map(|t| t.with_timezone(&self.tz).date_naive())
            .collect();
        if starts.is_empty() {
            return Ok(Vec::new());
        }
        if own.is_some() {
            // Keep dispatch from deactivating an eligible truck during the write.
            sqlx::query(
                "SELECT id FROM dl_trucks WHERE workspace_id=$1 AND active
                         AND ($2::text[] IS NULL OR id=ANY($2))
                         AND ($3::text IS NULL OR id=$3) ORDER BY id FOR SHARE",
            )
            .bind(&scope.workspace)
            .bind(&self.options.truck_ids)
            .bind(required)
            .execute(&mut *db)
            .await?;
        }
        Ok(sqlx::query_scalar(
            "WITH busy AS MATERIALIZED (
                SELECT truck_id,starts_at,ends_at FROM svc_slot_busy WHERE workspace_id=$1
                  AND ($6::text IS NULL OR request_id IS DISTINCT FROM $6)
                  AND starts_at < $9 AND ends_at > $8
             )
             SELECT (SELECT t.id FROM dl_trucks t WHERE t.workspace_id=$1 AND t.active
                AND ($5::text[] IS NULL OR t.id=ANY($5)) AND ($7::text IS NULL OR t.id=$7)
                AND NOT EXISTS (SELECT 1 FROM dl_routes r WHERE r.workspace_id=$1
                    AND r.truck_id=t.id AND r.date=x.day AND r.status IN ('done','cancelled'))
                AND NOT EXISTS (SELECT 1 FROM busy b WHERE (b.truck_id IS NULL OR b.truck_id=t.id)
                    AND b.starts_at<x.hi AND b.ends_at>x.lo)
                ORDER BY t.id LIMIT 1)
             FROM unnest($2::timestamptz[],$3::timestamptz[],$4::date[]) WITH ORDINALITY
                AS x(lo,hi,day,n) ORDER BY x.n",
        )
        .bind(&scope.workspace)
        .bind(starts)
        .bind(ends)
        .bind(dates)
        .bind(&self.options.truck_ids)
        .bind(own)
        .bind(required)
        .bind(windows[0].0)
        .bind(windows[windows.len() - 1].1)
        .fetch_all(db)
        .await?)
    }
}

async fn availability(state: &ApiState, scope: &Scope, input: &Value) -> Result<Value> {
    let mut db = state.db.acquire().await?;
    let s = Schedule::load(&mut db, scope, false).await?;
    let from = match input.get("from") {
        Some(v) => {
            let raw = v.as_str().ok_or_else(invalid)?;
            let date: NaiveDate = raw.parse().map_err(|_| invalid())?;
            if date.to_string() != raw || (date - s.today()).num_days().abs() > 365 {
                return Err(invalid());
            }
            date
        }
        None => s.today(),
    };
    let count = input
        .get("days")
        .map_or(Some(14), Value::as_i64)
        .filter(|n| (1..=31).contains(n))
        .ok_or_else(invalid)?;
    let days: Vec<_> = (0..count)
        .map(|i| {
            let date = from + Duration::days(i);
            (date, s.windows(date))
        })
        .collect();
    let all: Vec<_> = days.iter().flat_map(|(_, w)| w.iter().copied()).collect();
    let mut trucks = s
        .trucks(&mut db, scope, &all, None, None)
        .await?
        .into_iter();
    let days: Vec<_> = days
        .into_iter()
        .map(|(date, windows)| {
            let slots: Vec<_> = windows.into_iter().map(|(start,end)| {
            json!({"start":start,"end":end,"available":trucks.next().flatten().is_some()})
        }).collect();
            json!({"date":date,"slots":slots})
        })
        .collect();
    Ok(json!({"timezone":s.tz.name(),"days":days}))
}

/// Caller holds the request lock and persists the result in the submit transaction.
pub(super) async fn reserve(tx: &mut PgConnection, scope: &Scope, slot: &Value) -> Result<Value> {
    // Request-only intake creates a draft with no capacity claim. A real
    // time selection still goes through the normal conflict checks.
    let schedule = if slot == &json!({"request_only":true}) {
        sqlx::query(
            "SELECT 1 FROM dl_workspaces w JOIN svc_config c ON w.id=c.workspace_id
                     WHERE w.id=$1 AND w.deleted_at IS NULL AND c.artifact_id=$2 AND c.enabled
                     FOR UPDATE OF w FOR SHARE OF c",
        )
        .bind(&scope.workspace)
        .bind(&scope.artifact_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
        None
    } else {
        Some(Schedule::load(tx, scope, true).await?)
    };
    // The parent locked the request, but its joined order snapshot may
    // precede a crew edit. Lock the existing draft before replacing its hold.
    if !scope.order_id.is_empty() {
        let draft = sqlx::query(
            "SELECT 1 FROM svc_requests q JOIN dl_orders o ON o.id=q.order_id
             WHERE q.id=$1 AND q.artifact_id=$2 AND o.workspace_id=$3 AND o.id=$4
             AND o.status='draft' AND o.revision=q.order_revision FOR UPDATE OF o",
        )
        .bind(&scope.request_id)
        .bind(&scope.artifact_id)
        .bind(&scope.workspace)
        .bind(&scope.order_id)
        .fetch_optional(&mut *tx)
        .await?;
        if draft.is_none() {
            return Err(order_changed());
        }
    }
    let Some(s) = schedule else {
        sqlx::query("DELETE FROM svc_slot_holds WHERE request_id=$1 AND workspace_id=$2")
            .bind(&scope.request_id)
            .bind(&scope.workspace)
            .execute(&mut *tx)
            .await?;
        return Ok(json!({"request_only":true}));
    };
    let window @ (start, end) = s.validate(slot)?;
    let truck = s
        .trucks(tx, scope, &[window], Some(&scope.request_id), None)
        .await?
        .into_iter()
        .flatten()
        .next()
        .ok_or_else(conflict)?;
    let expiry = (start - Duration::minutes(s.lead)).min(s.now + Duration::minutes(s.hold));
    sqlx::query("INSERT INTO svc_slot_holds(request_id,workspace_id,truck_id,starts_at,ends_at,expires_at)
        SELECT q.id,$2,$3,$4,$5,$6 FROM svc_requests q WHERE q.id=$1 AND q.artifact_id=$7
        ON CONFLICT(request_id) DO UPDATE SET truck_id=excluded.truck_id,starts_at=excluded.starts_at,
            ends_at=excluded.ends_at,expires_at=excluded.expires_at RETURNING request_id")
        .bind(&scope.request_id).bind(&scope.workspace).bind(&truck).bind(start).bind(end)
        .bind(expiry).bind(&scope.artifact_id).fetch_optional(tx).await?
        .ok_or_else(ArtifactError::not_found)?;
    Ok(json!({"start":start,"end":end,"truck_id":truck,"expires_at":expiry}))
}

fn delivery_error(error: delivery::DlError) -> ArtifactError {
    ArtifactError::coded(
        error.status,
        "booking_failed",
        "The crew must review this order before booking.",
    )
}

async fn book(state: &ApiState, scope: &Scope, input: &Value) -> Result<Value> {
    let actor = match scope.role.as_str() {
        "owner" | "dispatcher"
            if !scope.actor.is_empty()
                && input["order_id"].as_str() == Some(scope.order_id.as_str()) =>
        {
            scope.actor.clone()
        }
        "customer" => "service:customer".to_owned(),
        "rep" => "service:rep".to_owned(),
        _ => {
            return Err(ArtifactError::forbidden(
                "Customer or dispatch access required.",
            ))
        }
    };
    if scope.request_id.is_empty() || scope.order_id.is_empty() {
        return Err(ArtifactError::not_found());
    }
    let revision = input["revision"]
        .as_i64()
        .ok_or_else(|| ArtifactError::bad_request("Revision required."))?;
    let mut tx = state.db.begin().await?;
    let (current, estimate, slot, order_revision): (i64, Value, Value, Option<i32>) = sqlx::query_as(
        "SELECT revision,estimate,slot,order_revision FROM svc_requests WHERE id=$1 AND artifact_id=$2
         AND order_id=$3 AND expires_at>clock_timestamp() AND pending IS NULL FOR UPDATE",
    )
    .bind(&scope.request_id)
    .bind(&scope.artifact_id)
    .bind(&scope.order_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    if scope.role == "rep"
        && !sqlx::query_scalar::<_, bool>("SELECT rep_verified FROM svc_requests WHERE id=$1")
            .bind(&scope.request_id)
            .fetch_one(&mut *tx)
            .await?
    {
        return Err(ArtifactError::forbidden(
            "Rep access requires dispatch approval.",
        ));
    }
    if revision != current || revision != scope.revision {
        return Err(ArtifactError::coded(
            StatusCode::CONFLICT,
            "stale_revision",
            "Refresh the request before booking.",
        ));
    }
    let cents = estimate["approved_cents"]
        .as_i64()
        .filter(|n| (1..=100_000_000).contains(n))
        .ok_or_else(|| {
            ArtifactError::coded(
                StatusCode::CONFLICT,
                "approval_required",
                "The quote needs crew approval.",
            )
        })? as i32;
    let s = Schedule::load(&mut tx, scope, true).await?;
    // Schedule::load holds a share lock on the current config through commit.
    // Read its agreement under that lock, even if the session predates an edit.
    let agreement: Option<Value> = sqlx::query_scalar(
        "SELECT config->'agreement' FROM svc_config WHERE artifact_id=$1 AND workspace_id=$2",
    )
    .bind(&scope.artifact_id)
    .bind(&scope.workspace)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(document) = agreement.filter(|a| a["approved"] == true) {
        let signature = sqlx::query(
            "SELECT 1 FROM svc_signatures
                WHERE request_id=$1 AND revision=$2 AND document=$3::jsonb FOR SHARE",
        )
        .bind(&scope.request_id)
        .bind(current)
        .bind(document)
        .fetch_optional(&mut *tx)
        .await?;
        if signature.is_none() {
            return Err(ArtifactError::coded(
                StatusCode::CONFLICT,
                "signature_required",
                "Sign the current agreement before booking.",
            ));
        }
    }
    let window @ (start, end) = s.validate(&slot)?;
    let truck = slot["truck_id"].as_str().ok_or_else(conflict)?;
    if s.trucks(
        &mut tx,
        scope,
        &[window],
        Some(&scope.request_id),
        Some(truck),
    )
    .await?
    .into_iter()
    .flatten()
    .next()
    .is_none()
    {
        return Err(conflict());
    }
    let date = start.with_timezone(&s.tz).date_naive();
    let ctx = Ctx {
        user_id: actor.clone(),
        workspace_id: scope.workspace.clone(),
        // Only the approved, held window is delegated to the customer.
        role: Role::Dispatcher,
        tz: s.tz.name().to_owned(),
    };
    let mut order = orders::lock_order(&mut tx, &scope.workspace, &scope.order_id)
        .await
        .map_err(delivery_error)?;
    if order_revision.is_none() || order.order["revision"].as_i64() != order_revision.map(i64::from)
    {
        return Err(order_changed());
    }
    // Consume only the original live allocation, never a client-provided truck
    // or a newly free window after expiry. Rollback restores the hold on failure.
    if sqlx::query(
        "DELETE FROM svc_slot_holds WHERE request_id=$1 AND workspace_id=$2
              AND truck_id=$3 AND starts_at=$4 AND ends_at=$5 AND expires_at>clock_timestamp()",
    )
    .bind(&scope.request_id)
    .bind(&scope.workspace)
    .bind(truck)
    .bind(start)
    .bind(end)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        != 1
    {
        return Err(conflict());
    }
    let (mut emits, mut holds) = (Vec::new(), Vec::new());
    if order.status() == "draft" {
        order.order = orders::to_status(
            &mut tx, &ctx, &order, "received", false, None, &mut emits, &mut holds,
        )
        .await
        .map_err(delivery_error)?;
    }
    if order.status() != "received" {
        return Err(conflict());
    }
    order.order = sqlx::query_scalar(
        "UPDATE dl_orders AS o SET booked_date=$2,window_start=$3,window_end=$4,truck_id=$5,price_cents=$7,
           updated_at=now() WHERE id=$1 AND workspace_id=$6 RETURNING to_jsonb(o.*)",
    )
    .bind(&scope.order_id)
    .bind(date)
    .bind(start)
    .bind(end)
    .bind(truck)
    .bind(&scope.workspace)
    .bind(cents)
    .fetch_one(&mut *tx)
    .await?;
    let ttl = sqlx::query_scalar("SELECT token_ttl_days FROM dl_workspaces WHERE id=$1")
        .bind(&scope.workspace)
        .fetch_one(&mut *tx)
        .await?;
    let token = public_track::issue_token(&mut tx, &scope.order_id, ttl)
        .await
        .map_err(delivery_error)?;
    order.order = orders::to_status(
        &mut tx,
        &ctx,
        &order,
        "booked",
        false,
        Some(&token.tracking_url),
        &mut emits,
        &mut holds,
    )
    .await
    .map_err(delivery_error)?;
    place_stops(&mut tx, &ctx, &order, truck, date).await?;
    orders::invalidate_route_plan(&mut tx, &scope.workspace, &scope.order_id)
        .await
        .map_err(delivery_error)?;
    // The order trigger also keeps request revisions in sync on manual moves.
    let next: i64 = sqlx::query_scalar(
        "SELECT revision FROM svc_requests WHERE id=$1 AND revision=$2::bigint+1",
    )
    .bind(&scope.request_id)
    .bind(current)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO svc_events(request_id,kind,actor,payload) VALUES($1,'booked',$2,$3)")
        .bind(&scope.request_id)
        .bind(actor)
        .bind(json!({"revision":next}))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    delivery::fire(&state.db, &scope.workspace, emits);
    texts::fire_holds(&state.db, &scope.workspace, &holds);
    Ok(json!({"revision":next,"status":"booked","slot":{"start":start,"end":end,"booked":true}}))
}

pub(super) async fn call(state: &ApiState, scope: &Scope, input: &Value) -> Result<Value> {
    match input["op"].as_str() {
        Some("availability") => availability(state, scope, input).await,
        Some("book_slot") => book(state, scope, input).await,
        _ => Err(ArtifactError::bad_request("Unknown scheduling operation.")),
    }
}

// delivery::orders::place_stops is private and run_book commits independently.
// Keep its stop kinds and durations here until the shared helper is exposed.
async fn place_stops(
    conn: &mut PgConnection,
    ctx: &Ctx,
    l: &orders::Locked,
    truck_id: &str,
    date: NaiveDate,
) -> Result<()> {
    let order_id = l.id();
    let route_id: String = sqlx::query_scalar(
        "INSERT INTO dl_routes (id,workspace_id,date,truck_id,created_by) VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (workspace_id,date,truck_id) DO UPDATE SET workspace_id=EXCLUDED.workspace_id
         WHERE dl_routes.status NOT IN ('done','cancelled') RETURNING id",
    )
    .bind(delivery::new_id("dlrt_"))
    .bind(&ctx.workspace_id)
    .bind(date)
    .bind(truck_id)
    .bind(ctx.actor())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(conflict)?;
    sqlx::query(
        "DELETE FROM dl_stops WHERE order_id = $1 AND route_id <> $2 AND status = 'pending'",
    )
    .bind(&order_id)
    .bind(&route_id)
    .execute(&mut *conn)
    .await?;
    let (items, removals): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE NOT is_removal), count(*) FILTER (WHERE is_removal) FROM dl_items WHERE order_id = $1",
    )
    .bind(&order_id)
    .fetch_one(&mut *conn)
    .await?;
    let stops = &l.otype["stops"];
    let key = l.type_key();
    let has_removal =
        stops["removal"].as_str() == Some("customer") && (key == "removal_only" || removals > 0);
    let mut kinds: Vec<(&str, i32)> = Vec::new();
    if stops["pickup"].as_str().is_some_and(|p| p != "none") {
        kinds.push(("pickup", 300));
    }
    if stops["delivery"].as_str().is_some_and(|d| d != "none") {
        let extra = (items.max(1) - 1) as i32 * 120 + if has_removal { 900 } else { 0 };
        kinds.push(("delivery", 600 + extra));
    }
    if has_removal {
        kinds.push(("removal", 900));
        kinds.push(("dump", 600));
    }
    for (kind, duration) in kinds {
        let at_customer = kind == "delivery" || kind == "removal";
        sqlx::query(
            "INSERT INTO dl_stops (id, route_id, order_id, kind, seq, window_start, window_end, planned_duration_s) \
             SELECT $1, $2, o.id, $4, (SELECT COALESCE(MAX(seq), 0) + 1 FROM dl_stops WHERE route_id = $2), \
                    CASE WHEN $5 THEN o.window_start END, CASE WHEN $5 THEN o.window_end END, $6 \
             FROM dl_orders o WHERE o.id = $3 \
             ON CONFLICT (route_id, order_id, kind) DO UPDATE SET window_start = EXCLUDED.window_start, \
                    window_end = EXCLUDED.window_end, planned_duration_s = EXCLUDED.planned_duration_s",
        )
        .bind(delivery::new_id("dlsp_"))
        .bind(&route_id)
        .bind(&order_id)
        .bind(kind)
        .bind(at_customer)
        .bind(duration)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_dates_skip_dst_gaps_and_folds_and_reject_forged_ends() {
        let mut schedule = Schedule {
            tz: chrono_tz::America::Chicago,
            now: "2026-03-07T12:00:00Z".parse().unwrap(),
            open: 0,
            close: 240,
            step: 60,
            hold: 30,
            lead: 0,
            horizon: 365,
            options: Options::default(),
        };
        let spring = schedule.windows("2026-03-08".parse().unwrap());
        assert_eq!(spring.len(), 2);
        assert_eq!(spring[1].0.to_rfc3339(), "2026-03-08T08:00:00+00:00");
        assert!(schedule
            .validate(&json!({"start":spring[0].0,"end":spring[1].1}))
            .is_err());
        let fall = schedule.windows("2026-11-01".parse().unwrap());
        assert_eq!(fall.len(), 2);
        assert_eq!(fall[0].0.to_rfc3339(), "2026-11-01T08:00:00+00:00");
        schedule.options.weekdays = Some(vec![1, 2, 3, 4, 5]);
        assert!(schedule.windows("2026-11-01".parse().unwrap()).is_empty());
    }

    #[tokio::test]
    async fn dispatch_cannot_move_into_a_held_or_booked_window() {
        let pool = crate::routes::test_support::test_pool().await;
        let mut db = pool.acquire().await.unwrap();
        sqlx::query("SELECT set_config('search_path',current_schema() || ',public',false)")
            .execute(&mut *db)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/184_delivery.sql"))
            .execute(&mut *db)
            .await
            .unwrap();
        // Minimal upstream columns for this isolated trigger fixture.
        sqlx::raw_sql(r#"
            CREATE TABLE svc_config(artifact_id text PRIMARY KEY,workspace_id text,enabled boolean,config jsonb);
            CREATE TABLE svc_signatures(request_id text,revision bigint,document jsonb);
            CREATE TABLE svc_requests(id text PRIMARY KEY,artifact_id text,order_id text UNIQUE,
                pending jsonb,expires_at timestamptz DEFAULT now()+interval '1 day',
                revision bigint DEFAULT 1,order_revision integer DEFAULT 1,estimate jsonb,slot jsonb,updated_at timestamptz);
            INSERT INTO dl_workspaces(id,name,brand_name,created_by) VALUES ('w','Test','Test','owner');
            INSERT INTO dl_trucks(id,workspace_id,name) VALUES ('t','w','Truck'),('u','w','Other');
            INSERT INTO dl_order_types(id,workspace_id,key,label,flow) VALUES ('type','w','delivery','Delivery','{}');
            INSERT INTO dl_orders(id,workspace_id,type_id,created_by,status)
                VALUES ('a','w','type','owner','received'),('b','w','type','owner','received');
            INSERT INTO svc_config VALUES ('app','w',true,'{"agreement":{"approved":true,"version":2}}');
            INSERT INTO svc_signatures VALUES ('q',1,'{"approved":true,"version":1}'),
                ('q',2,'{"approved":true,"version":2}');
            INSERT INTO svc_requests(id,artifact_id,order_id,estimate)
                VALUES ('q','app','a','{"approved_cents":100}');
        "#).execute(&mut *db).await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations_pg/196_service_slots.sql"))
            .execute(&mut *db)
            .await
            .unwrap();
        // Race a separate dispatch connection against an uncommitted hold.
        use sqlx::Connection;
        let path: String = sqlx::query_scalar("SHOW search_path")
            .fetch_one(&mut *db)
            .await
            .unwrap();
        let mut dispatch = PgConnection::connect_with(&pool.connect_options())
            .await
            .unwrap();
        sqlx::query("SELECT set_config('search_path',$1,false)")
            .bind(path)
            .execute(&mut dispatch)
            .await
            .unwrap();
        let mut submit = db.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO svc_slot_holds VALUES('q','w','t','2099-01-01 10:00Z',
                      '2099-01-01 12:00Z',now()+interval '1 hour')",
        )
        .execute(&mut *submit)
        .await
        .unwrap();
        let move_order = "UPDATE dl_orders SET status='booked',truck_id='t',
            window_start='2099-01-01 11:30Z',window_end='2099-01-01 13:00Z' WHERE id='b'";
        let (moved, committed) =
            tokio::join!(sqlx::query(move_order).execute(&mut dispatch), async {
                tokio::task::yield_now().await;
                submit.commit().await
            });
        committed.unwrap();
        let err = moved.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23P01")
        );
        let confirm = "UPDATE dl_orders SET status='booked',truck_id='t',
            window_start='2099-01-01 10:00Z',window_end='2099-01-01 12:00Z' WHERE id='a'
            RETURNING price_cents";
        let err = sqlx::query(confirm).execute(&mut *db).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        sqlx::query("INSERT INTO svc_signatures SELECT 'q',1,config->'agreement' FROM svc_config")
            .execute(&mut *db)
            .await
            .unwrap();
        sqlx::query("UPDATE svc_requests SET order_revision=0 WHERE id='q'")
            .execute(&mut *db)
            .await
            .unwrap();
        let err = sqlx::query(confirm).execute(&mut *db).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        sqlx::query("UPDATE svc_requests SET order_revision=1 WHERE id='q'")
            .execute(&mut *db)
            .await
            .unwrap();
        let price: i32 = sqlx::query_scalar(confirm)
            .fetch_one(&mut *db)
            .await
            .unwrap();
        assert_eq!(price, 100);
        let saved: (i64, bool, i64) = sqlx::query_as(
            "SELECT revision,(slot->>'booked')::bool,
            (SELECT count(*) FROM svc_slot_holds) FROM svc_requests WHERE id='q'",
        )
        .fetch_one(&mut *db)
        .await
        .unwrap();
        assert_eq!(saved, (2, true, 0));
        let err = sqlx::query(move_order).execute(&mut *db).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23P01")
        );
        sqlx::query(
            "UPDATE dl_orders SET status='booked',truck_id='t',
            window_start='2099-01-01 12:00Z',window_end='2099-01-01 13:00Z' WHERE id='b'",
        )
        .execute(&mut *db)
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO dl_routes(id,workspace_id,truck_id,date,created_by)
            VALUES ('r','w','t','2099-01-01','owner');
            INSERT INTO dl_stops(id,route_id,order_id,kind) VALUES ('s','r','b','delivery')",
        )
        .execute(&mut *db)
        .await
        .unwrap();
        let err = sqlx::query("UPDATE dl_stops SET eta='2099-01-01 11:55Z' WHERE id='s'")
            .execute(&mut *db)
            .await
            .unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23P01")
        );
    }
}
