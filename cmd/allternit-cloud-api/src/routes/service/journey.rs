//! Request-scoped service receipts. Only the existing crew approval path can
//! release held texts. Never forward the input to a delivery action.
use super::{Result, Scope};
use crate::{
    artifacts::error::ArtifactError as Error,
    routes::delivery::{self, orders, public_track, texts, Role},
    ApiState,
};
use serde_json::{json, Value};
use sqlx::PgConnection;

fn dispatch(s: &Scope) -> bool {
    !s.actor.is_empty() && matches!(s.role.as_str(), "owner" | "dispatcher")
}

fn guest(s: &Scope) -> bool {
    matches!(s.role.as_str(), "customer" | "rep")
}

fn denied() -> Error {
    Error::forbidden("This action is unavailable for this role.")
}

fn delivery_error(e: delivery::DlError) -> Error {
    Error::coded(e.status, e.code, "Unable to update this delivery.")
}

fn boolean(input: &Value, key: &str) -> Result<bool> {
    input[key]
        .as_bool()
        .ok_or_else(|| Error::bad_request(format!("Expected {key} as a boolean.")))
}

fn link(value: &Value, google: bool) -> Option<String> {
    let url = url::Url::parse(value.as_str()?).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || (google
            && !matches!(
                host,
                "g.page"
                    | "search.google.com"
                    | "maps.google.com"
                    | "www.google.com"
                    | "maps.app.goo.gl"
                    | "google.com"
            ))
    {
        return None;
    }
    Some(url.to_string())
}

async fn testimonials(state: &ApiState, s: &Scope) -> Result<Value> {
    let reviews: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('comment',v.comment,'rating',v.rating,'role',v.role)
         FROM svc_reviews v JOIN svc_requests r ON r.id=v.request_id
         JOIN svc_config c ON c.artifact_id=r.artifact_id
         JOIN dl_orders o ON o.id=r.order_id AND o.workspace_id=c.workspace_id
         WHERE c.artifact_id=$1 AND c.workspace_id=$2 AND c.enabled AND o.anonymized_at IS NULL
           AND v.consent AND v.approved AND v.comment <> ''
         ORDER BY v.created_at DESC LIMIT 50",
    )
    .bind(&s.artifact_id)
    .bind(&s.workspace)
    .fetch_all(&state.db)
    .await?;
    Ok(json!({"reviews":reviews}))
}

// Project drafts from committed events, so retries and repeated status reads
// never enqueue messages. Only known event kinds have customer-facing copy.
fn draft(event: &Value) -> Option<Value> {
    let body = match event["kind"].as_str()? {
        "requested" | "submitted" => "We received your request.",
        "quote_approved" => "Your quote is ready to review.",
        "booked" | "slot_booked" => "Your booking is confirmed.",
        "en_route" => "Your delivery crew is on the way.",
        "proof_approved" => "Your delivery proof is ready to review.",
        "link_sent" => "Your payment link is available on your status page.",
        "refunded" => "Your payment has been refunded.",
        "paid" | "payment_received" => "We received your payment.",
        "delivered" => "Your delivery is complete. You can leave feedback on your status page.",
        "issue_received" | "return_requested" => "We received your report for private follow-up.",
        _ => return None,
    };
    Some(json!({"event_id":event["id"],"at":event["at"],"body":body,
        "to_role":event["recipient"],"state":"draft","requires_approval":true}))
}

async fn private_summary(conn: &mut PgConnection, s: &Scope, out: &mut Value) -> Result<()> {
    let details: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(
           'issues', coalesce((SELECT jsonb_agg(jsonb_build_object('id',i.id,'kind',i.kind,
             'comment',i.comment,'role',i.role,'at',i.created_at) ORDER BY i.created_at DESC)
             FROM svc_issues i WHERE i.request_id=r.id),'[]'),
           'reviews', coalesce((SELECT jsonb_agg(jsonb_build_object('id',v.id,'rating',v.rating,
             'recommend',v.recommend,'consent',v.consent,'approved',v.approved,'role',v.role,
             'comment',v.comment,'decided_at',v.decided_at)) FROM svc_reviews v WHERE v.request_id=r.id),'[]'),
           'relationship', (SELECT jsonb_build_object('orders',count(distinct x.id),
             'delivered',count(distinct x.id) FILTER (WHERE x.status='delivered'),
             'ratings',count(v.id),'average_rating',round(avg(v.rating),2),
             'recommendations',count(*) FILTER (WHERE v.recommend),
             'rep_recommendations',count(*) FILTER (WHERE v.role='rep' AND v.recommend),
             'rep_ratings',count(*) FILTER (WHERE v.role='rep'),
             'rep_average_rating',round(avg(v.rating) FILTER (WHERE v.role='rep'),2))
             FROM dl_orders x JOIN svc_requests q ON q.order_id=x.id
             LEFT JOIN svc_reviews v ON v.request_id=q.id AND v.rep_id=x.rep_id
             WHERE x.workspace_id=o.workspace_id AND x.rep_id=o.rep_id
               AND q.artifact_id=r.artifact_id AND x.anonymized_at IS NULL HAVING o.rep_id IS NOT NULL))
         FROM svc_requests r JOIN dl_orders o ON o.id=r.order_id WHERE r.id=$1")
        .bind(&s.request_id).fetch_one(&mut *conn).await?;
    for key in ["issues", "reviews", "relationship"] {
        out[key] = details[key].clone();
    }
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',id,'at',at,'kind',kind,'recipient',
         CASE WHEN kind IN ('proof_approved','issue_received','return_requested') AND actor='rep' THEN 'rep' ELSE 'customer' END)
         FROM (
           SELECT 'service-'||id AS id,at,kind,actor FROM svc_events WHERE request_id=$1
           UNION ALL
           SELECT 'route-'||id,at,'en_route',actor FROM dl_events
           WHERE workspace_id=$2 AND order_id=$3 AND kind='status.en_route'
           UNION ALL
           SELECT 'proof-'||id,at,kind,'rep' FROM svc_events
           WHERE request_id=$1 AND kind='proof_approved' AND EXISTS (SELECT 1 FROM svc_requests WHERE id=$1 AND rep_verified)
           UNION ALL
           SELECT 'payment-'||id,at,payload->>'payment_status',actor FROM dl_events
           WHERE workspace_id=$2 AND order_id=$3 AND kind='delivery.payment.updated' AND public
         ) e ORDER BY at DESC LIMIT 100")
        .bind(&s.request_id).bind(&s.workspace).bind(&s.order_id).fetch_all(conn).await?;
    out["notification_drafts"] = json!(events.iter().filter_map(draft).collect::<Vec<_>>());
    Ok(())
}

pub(super) async fn view(state: &ApiState, scope: &Scope) -> Result<Value> {
    let mut conn = state.db.acquire().await?;
    receipt(&mut conn, scope).await
}

async fn receipt(conn: &mut PgConnection, s: &Scope) -> Result<Value> {
    if !guest(s) && !(dispatch(s) || (s.role == "driver" && !s.actor.is_empty())) {
        return Err(denied());
    }
    let row: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('status',o.status,'requested',r.created_at,
          'approved',jsonb_typeof(r.estimate->'approved_cents')='number',
          'approved_at',(SELECT max(at) FROM svc_events WHERE request_id=r.id AND kind='quote_approved'),
          'paid_at',(SELECT max(at) FROM dl_events WHERE workspace_id=o.workspace_id AND order_id=o.id
            AND public AND kind='delivery.payment.updated' AND payload->>'payment_status'='paid'),
          'started_at',j.started_at,'completed_at',j.completed_at,
          'elapsed_seconds',greatest(0,floor(extract(epoch FROM
            (coalesce(j.completed_at,o.cancelled_at,clock_timestamp())-j.started_at))))::bigint,
          'rep_verified',r.rep_verified,'proof_ids',coalesce(j.proof_ids,'{}'),'proof_at',j.proof_at,
          'paid',o.payment_status='paid','invoice_url',j.invoice_url,'signature_url',j.signature_url,
          'payment_url',(SELECT url FROM dl_payment_links p WHERE p.order_id=o.id
            AND p.square_link_id=o.square_link_id AND p.status='open' AND p.amount_cents=o.price_cents
            AND o.payment_status IN ('none','link_sent') LIMIT 1),
          'eta',coalesce((SELECT st.eta FROM dl_stops st JOIN dl_routes d ON d.id=st.route_id
            WHERE st.order_id=o.id AND d.workspace_id=o.workspace_id AND d.status NOT IN ('done','cancelled')
            AND st.kind IN ('delivery','removal') AND st.status IN ('pending','en_route','arrived')
            ORDER BY st.id=j.stop_id DESC,st.seq LIMIT 1),o.window_start),
          'reviewed',EXISTS(SELECT 1 FROM svc_reviews v WHERE v.request_id=r.id AND v.role=$4),
          'history',(SELECT jsonb_object_agg(e.kind,e.at ORDER BY e.at) FROM dl_events e
            WHERE e.order_id=o.id AND e.workspace_id=o.workspace_id AND e.public
            AND e.kind IN ('status.booked','status.picked_up','status.en_route','status.cancelled','status.delivered')))
         FROM svc_requests r JOIN svc_config c ON c.artifact_id=r.artifact_id
         JOIN dl_orders o ON o.id=r.order_id AND o.workspace_id=c.workspace_id
         LEFT JOIN svc_journeys j ON j.request_id=r.id
         WHERE r.id=$1 AND c.artifact_id=$2 AND c.workspace_id=$3 AND c.enabled
           AND o.id=$5 AND o.anonymized_at IS NULL")
        .bind(&s.request_id).bind(&s.artifact_id).bind(&s.workspace).bind(&s.role)
        .bind(&s.order_id).fetch_optional(&mut *conn).await?.ok_or_else(Error::not_found)?;
    let done = !row["completed_at"].is_null();
    let cancelled = row["status"] == "cancelled";
    let history = &row["history"];
    let mut steps = vec![];
    let mut current = false;
    for (label, at, reached) in [
        ("Requested", &row["requested"], true),
        (
            "Quote approved",
            &row["approved_at"],
            row["approved"] == true,
        ),
        (
            "Booked",
            &history["status.booked"],
            matches!(
                row["status"].as_str(),
                Some("booked" | "picked_up" | "en_route" | "delivered")
            ),
        ),
        (
            "En route",
            &row["started_at"],
            !row["started_at"].is_null() || row["status"] == "en_route",
        ),
        (
            "Proof approved",
            &row["proof_at"],
            !row["proof_at"].is_null(),
        ),
        ("Paid", &row["paid_at"], row["paid"] == true),
        ("Completed", &row["completed_at"], done),
    ] {
        if cancelled && !reached && at.is_null() {
            continue;
        }
        let state = if reached || cancelled {
            "done"
        } else if !current {
            current = true;
            "current"
        } else {
            "pending"
        };
        steps.push(json!({"label":label,"at":at,"state":state}));
    }
    if cancelled {
        steps.push(
            json!({"label":"Cancelled","at":history["status.cancelled"],"state":"cancelled"}),
        );
    }
    let mut out = json!({"steps":steps,"status":row["status"],"paid":row["paid"],
        "elapsed_seconds":row["elapsed_seconds"],"started_at":row["started_at"],
        "completed_at":row["completed_at"],"proof_ids":[],"reviewed":row["reviewed"]});
    if row["status"] == "draft" || row["status"] == "received" {
        out["status"] = json!("requested");
    }
    if s.role != "rep" || row["rep_verified"] == true {
        out["proof_ids"] = row["proof_ids"].clone();
    }
    if !done && !cancelled {
        out["eta"] = row["eta"].clone();
    }
    if (s.role == "customer" || dispatch(s)) && !cancelled {
        if let Some(url) = public_track::current_url(conn, &s.order_id)
            .await
            .map_err(delivery_error)?
        {
            out["tracking_url"] = json!(url);
        }
        for key in ["payment_url", "invoice_url", "signature_url"] {
            if let Some(url) = link(&row[key], false) {
                out[key] = json!(url);
            }
        }
    }
    if done && guest(s) {
        if let Some(url) = link(&s.config["google_review_url"], true) {
            out["google_review_url"] = json!(url);
        }
    }
    if dispatch(s) {
        private_summary(conn, s, &mut out).await?;
    }
    Ok(out)
}

async fn event(conn: &mut PgConnection, s: &Scope, kind: &str) -> Result<()> {
    let actor = if guest(s) { &s.role } else { &s.actor };
    sqlx::query("INSERT INTO svc_events(request_id,kind,actor,payload,at) VALUES($1,$2,$3,'{}',clock_timestamp())")
        .bind(&s.request_id).bind(kind).bind(actor).execute(conn).await?;
    Ok(())
}

async fn feedback(conn: &mut PgConnection, s: &Scope, op: &str, input: &Value) -> Result<Value> {
    let comment = input["comment"].as_str().unwrap_or_default().trim();
    if comment.chars().count() > 2000 || comment.contains('\0') {
        return Err(Error::bad_request(
            "Invalid comment or over 2000 characters.",
        ));
    }
    if op == "issue" {
        let kind = input["kind"].as_str().unwrap_or_default();
        if !matches!(kind, "issue" | "return" | "damage" | "missing" | "other")
            || comment.is_empty()
        {
            return Err(Error::bad_request(
                "Choose an issue kind and add a comment.",
            ));
        }
        // The request lock serializes the limit across concurrent submissions.
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM svc_issues WHERE request_id=$1 AND role=$2")
                .bind(&s.request_id)
                .bind(&s.role)
                .fetch_one(&mut *conn)
                .await?;
        if count >= 20 {
            return Err(Error::bad_request("Report limit reached for this request."));
        }
        let id = delivery::new_id("svi_");
        sqlx::query(
            "INSERT INTO svc_issues(id,request_id,role,kind,comment) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(&id)
        .bind(&s.request_id)
        .bind(&s.role)
        .bind(kind)
        .bind(comment)
        .execute(&mut *conn)
        .await?;
        event(
            conn,
            s,
            if kind == "return" {
                "return_requested"
            } else {
                "issue_received"
            },
        )
        .await?;
        return Ok(json!({"id":id,"state":"received"}));
    }
    if op == "review_publish" {
        let approved = boolean(input, "approved")?;
        let id = input["id"].as_str().ok_or_else(Error::not_found)?;
        let updated = sqlx::query(
            "UPDATE svc_reviews SET approved=$3,decided_by=$4,decided_at=now()
            WHERE id=$1 AND request_id=$2 AND (NOT $3 OR (consent AND comment<>''))",
        )
        .bind(id)
        .bind(&s.request_id)
        .bind(approved)
        .bind(&s.actor)
        .execute(&mut *conn)
        .await?;
        if updated.rows_affected() != 1 {
            return Err(Error::not_found());
        }
        event(
            conn,
            s,
            if approved {
                "review_published"
            } else {
                "review_hidden"
            },
        )
        .await?;
        return Ok(json!({"id":id,"approved":approved}));
    }
    let rating = input["rating"]
        .as_i64()
        .filter(|x| (1..=5).contains(x))
        .ok_or_else(|| Error::bad_request("Rate the service from 1 to 5."))?;
    let id = delivery::new_id("svr_");
    let inserted = sqlx::query(
        "INSERT INTO svc_reviews(id,request_id,role,rep_id,rating,comment,recommend,consent)
        SELECT $1,j.request_id,$3,p.id,$4,$5,$6,$7 FROM svc_journeys j
        JOIN svc_requests r ON r.id=j.request_id JOIN dl_orders o ON o.id=r.order_id
        LEFT JOIN dl_reps p ON p.id=o.rep_id AND p.workspace_id=o.workspace_id
        WHERE j.request_id=$2 AND j.completed_at IS NOT NULL AND o.status='delivered'
        ON CONFLICT(request_id,role) DO NOTHING",
    )
    .bind(&id)
    .bind(&s.request_id)
    .bind(&s.role)
    .bind(rating as i16)
    .bind(comment)
    .bind(boolean(input, "recommend")?)
    .bind(boolean(input, "consent")?)
    .execute(&mut *conn)
    .await?;
    if inserted.rows_affected() != 1 {
        return Err(Error::bad_request(
            "One review per role is available after completion.",
        ));
    }
    event(conn, s, "review_received").await?;
    let mut response = json!({"id":id,"reviewed":true,"approved":false});
    if let Some(url) = link(&s.config["google_review_url"], true) {
        response["google_review_url"] = json!(url);
    }
    Ok(response)
}

// Recheck under a row lock at finish too. A deletion or failed media retry
// between dispatch review and payment must invalidate that proof.
async fn validate_proof(conn: &mut PgConnection, s: &Scope, ids: &[String]) -> Result<()> {
    if ids.is_empty() || ids.len() > 20 {
        return Err(Error::bad_request("Choose 1 to 20 completion photos."));
    }
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM svc_media WHERE artifact_id=$1
        AND (request_id=$2 OR (request_id IS NULL AND order_id=$3))
        AND (order_id=$3 OR order_id IS NULL) AND id=ANY($4)
        AND kind='completion' AND mime LIKE 'image/%' AND state='ready' ORDER BY id FOR SHARE",
    )
    .bind(&s.artifact_id)
    .bind(&s.request_id)
    .bind(&s.order_id)
    .bind(ids)
    .fetch_all(conn)
    .await?;
    if found.len() != ids.len() {
        return Err(Error::bad_request(
            "Choose distinct, ready completion photos for this request.",
        ));
    }
    Ok(())
}

async fn proof_review(conn: &mut PgConnection, s: &Scope, input: &Value) -> Result<()> {
    let approved = boolean(input, "approved")?;
    let ids: Vec<String> = if approved {
        let ids = serde_json::from_value::<Vec<String>>(input["proof_ids"].clone())
            .map_err(|_| Error::bad_request("Provide proof_ids."))?;
        validate_proof(conn, s, &ids).await?;
        ids
    } else {
        Vec::new()
    };
    let result = sqlx::query(
        "UPDATE svc_journeys SET proof_ids=$2,
        proof_by=CASE WHEN $3 THEN $4 END, proof_at=CASE WHEN $3 THEN clock_timestamp() END
        WHERE request_id=$1 AND started_at IS NOT NULL AND completed_at IS NULL",
    )
    .bind(&s.request_id)
    .bind(&ids)
    .bind(approved)
    .bind(&s.actor)
    .execute(&mut *conn)
    .await?;
    if result.rows_affected() != 1 {
        return Err(Error::bad_request(
            "Review proof during an active delivery.",
        ));
    }
    event(
        conn,
        s,
        if approved {
            "proof_approved"
        } else {
            "proof_rejected"
        },
    )
    .await
}

fn require_completion(order: &Value, proof: &[String]) -> Result<()> {
    if order["payment_status"] != "paid" {
        return Err(Error::bad_request(
            "Payment must be confirmed before completion.",
        ));
    }
    if proof.is_empty() {
        return Err(Error::bad_request(
            "Dispatch must approve completion photos first.",
        ));
    }
    Ok(())
}

// Serialize with native stop actions through lock_order's workspace lock.
// Dispatch can also operate a booked service with no route assigned.
async fn move_stop(conn: &mut PgConnection, s: &Scope, op: &str, input: &Value) -> Result<()> {
    let order = orders::lock_order(conn, &s.workspace, &s.order_id)
        .await
        .map_err(delivery_error)?;
    if !order.order["anonymized_at"].is_null() {
        return Err(Error::not_found());
    }
    let start = op == "start_delivery";
    if op == "proof_review" {
        if order.status() != "en_route" {
            return Err(Error::bad_request("Delivery is not active."));
        }
        return proof_review(conn, s, input).await;
    }
    let kind = if order.type_key() == "removal_only" {
        "removal"
    } else {
        "delivery"
    };
    let stops: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT st.id,st.status,$4=ANY(d.driver_ids) FROM dl_stops st JOIN dl_routes d ON d.id=st.route_id
         WHERE st.order_id=$1 AND d.workspace_id=$2 AND st.kind=$3
           AND d.status NOT IN ('done','cancelled') AND st.status IN ('pending','en_route','arrived')
         FOR UPDATE OF st,d")
        .bind(&s.order_id).bind(&s.workspace).bind(kind).bind(&s.actor).fetch_all(&mut *conn).await?;
    if stops.len() > 1 || (s.role == "driver" && !stops.first().is_some_and(|x| x.2)) {
        return Err(denied());
    }
    let stop = stops.first().map(|x| x.0.as_str());
    let journey: Option<(Option<String>, Vec<String>, bool, bool)> = sqlx::query_as(
        "SELECT stop_id,proof_ids,started_at IS NOT NULL,completed_at IS NOT NULL
         FROM svc_journeys WHERE request_id=$1 FOR UPDATE",
    )
    .bind(&s.request_id)
    .fetch_optional(&mut *conn)
    .await?;
    let (bound, proof, started, finished) = journey.unwrap_or_default();
    // A failed attempt can return an order to the booking flow. Start a
    // fresh timer only after that transition, never on an in-flight retry.
    if finished || (started && start && order.status() == "en_route") || (!start && !started) {
        return Err(Error::bad_request(
            "Delivery timer is not in the expected state.",
        ));
    }
    let target = if start { "en_route" } else { "delivered" };
    if start {
        if order.type_key() == "transfer" || stops.first().is_some_and(|x| x.1 == "arrived") {
            return Err(Error::bad_request("Cannot start this delivery stop."));
        }
        sqlx::query("INSERT INTO svc_journeys(request_id,stop_id,started_at) VALUES($1,$2,clock_timestamp())
            ON CONFLICT(request_id) DO UPDATE SET started_at=excluded.started_at,stop_id=excluded.stop_id,
                proof_ids='{}',proof_at=NULL,proof_by=NULL")
            .bind(&s.request_id).bind(stop).execute(&mut *conn).await?;
    } else {
        if order.status() != "en_route"
            || bound.as_deref() != stop
            || stops.first().is_some_and(|x| x.1 == "pending")
        {
            return Err(Error::bad_request("The active stop changed."));
        }
        require_completion(&order.order, &proof)?;
        validate_proof(conn, s, &proof).await?;
        if order.type_key() == "delivery_removal" && input["removals_loaded"] != true {
            let required: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM dl_items WHERE order_id=$1 AND is_removal)",
            )
            .bind(&s.order_id)
            .fetch_one(&mut *conn)
            .await?;
            if required {
                return Err(Error::bad_request("Confirm removals are loaded."));
            }
        }
        sqlx::query("UPDATE svc_journeys SET completed_at=clock_timestamp() WHERE request_id=$1")
            .bind(&s.request_id)
            .execute(&mut *conn)
            .await?;
    }
    if let Some(id) = stop {
        let updated = sqlx::query("UPDATE dl_stops st SET status=CASE WHEN $2 THEN 'en_route' ELSE 'done' END,
            started_at=coalesce(started_at,now()),done_at=CASE WHEN NOT $2 THEN now() END,revision=revision+1
            WHERE st.id=$1 AND (NOT $2 OR NOT EXISTS(SELECT 1 FROM dl_stops other
             WHERE other.route_id=st.route_id AND other.id<>st.id AND other.status='en_route'))")
            .bind(id).bind(start).execute(&mut *conn).await?;
        if updated.rows_affected() != 1 {
            return Err(Error::bad_request("Another stop is already en route."));
        }
    }
    let actor = format!("user:{}", s.actor);
    if order.status() != target {
        orders::check_transition(
            &order.otype["flow"],
            &order.status(),
            target,
            Role::parse(&s.role).ok_or_else(denied)?,
        )
        .map_err(delivery_error)?;
        // Keep the public delivery history and tracking TTL, without firing
        // outbound notifications or accepting inline approvals.
        orders::set_status(
            conn,
            &s.workspace,
            &actor,
            &order.order,
            target,
            &mut Vec::new(),
        )
        .await
        .map_err(delivery_error)?;
    }
    let tracking = public_track::current_url(conn, &s.order_id)
        .await
        .map_err(delivery_error)?;
    texts::create_hold(
        conn,
        &texts::HoldRequest {
            workspace_id: &s.workspace,
            order_id: &s.order_id,
            on: if start { "start" } else { "delivered" },
            actor: &actor,
            track_url: tracking.as_deref(),
            dry_run: false,
        },
    )
    .await
    .map_err(delivery_error)?;
    event(conn, s, target).await
}

pub(super) async fn call(state: &ApiState, scope: &Scope, input: &Value) -> Result<Value> {
    let op = input["op"].as_str().unwrap_or_default();
    match op {
        "testimonials" => return testimonials(state, scope).await,
        "journey" => return view(state, scope).await,
        "service_review" | "issue" if guest(scope) => {}
        "review_publish" | "proof_review" if dispatch(scope) => {}
        "start_delivery" | "finish_delivery"
            if dispatch(scope) || (scope.role == "driver" && !scope.actor.is_empty()) => {}
        _ => return Err(denied()),
    }
    let mut tx = state.db.begin().await?;
    let approved: bool = sqlx::query_scalar(
        "SELECT coalesce(jsonb_typeof(r.estimate->'approved_cents')='number',false)
        FROM svc_requests r JOIN svc_config c ON c.artifact_id=r.artifact_id
        JOIN dl_orders o ON o.id=r.order_id AND o.workspace_id=c.workspace_id
        WHERE r.id=$1 AND r.artifact_id=$2 AND c.workspace_id=$3 AND c.enabled AND o.id=$4
          AND o.anonymized_at IS NULL FOR UPDATE OF r",
    )
    .bind(&scope.request_id)
    .bind(&scope.artifact_id)
    .bind(&scope.workspace)
    .bind(&scope.order_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Error::not_found)?;
    let response = match op {
        "service_review" | "issue" | "review_publish" => {
            feedback(&mut tx, scope, op, input).await?
        }
        _ => {
            if !approved {
                return Err(Error::bad_request("Approve the quote first."));
            }
            move_stop(&mut tx, scope, op, input).await?;
            receipt(&mut tx, scope).await?
        }
    };
    tx.commit().await?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_or_refund_cannot_stop_the_timer_even_with_proof() {
        let proof = vec!["photo".to_string()];
        for status in ["none", "link_sent", "refunded"] {
            assert!(
                require_completion(&json!({"payment_status":status,"paid":true}), &proof).is_err()
            );
        }
        let paid = json!({"payment_status":"paid"});
        assert!(require_completion(&paid, &[]).is_err());
        assert!(require_completion(&paid, &proof).is_ok());
    }

    #[test]
    fn drafts_do_not_copy_private_reports_or_unknown_events() {
        let mut event = json!({"kind":"return_requested","recipient":"rep","id":"service-1",
            "payload":{"comment":"confidential-report-123"},"actor":"actor-456"});
        let message = draft(&event).unwrap();
        assert_eq!(message["to_role"], "rep");
        assert_eq!(message["requires_approval"], true);
        assert!(!message.to_string().contains("confidential-report-123"));
        assert!(!message.to_string().contains("actor-456"));
        event["kind"] = json!("review_received");
        assert!(draft(&event).is_none());
    }

    #[test]
    fn google_link_rejects_lookalikes_and_credentials() {
        for value in [
            "https://g.page.example.org/x",
            "https://user@g.page/x",
            "http://g.page/x",
            "javascript:alert(1)",
        ] {
            assert!(link(&json!(value), true).is_none());
        }
        assert_eq!(
            link(&json!("https://g.page/r/example/review"), true).as_deref(),
            Some("https://g.page/r/example/review")
        );
    }
}
