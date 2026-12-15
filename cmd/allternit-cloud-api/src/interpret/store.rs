use super::{
    policy::{Grant, Policy},
    types::*,
};
use axum::http::HeaderMap;
use chrono::{Datelike, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

pub async fn caller(db: &PgPool, h: &HeaderMap) -> Result<String> {
    // Guest bearers never act as an account: only caller_in admits them, and
    // only for their own session.
    if super::guest::guest_bearer(h).is_some() {
        return Err(Error::new(
            401,
            "unauthorized",
            "A guest link works only inside its own conversation.",
        ));
    }
    if h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("Bearer alt_"))
        .unwrap_or(false)
    {
        return Err(Error::new(
            403,
            "forbidden",
            "Interpret requires a personal Allternit session or inference-scoped token.",
        ));
    }
    let user = crate::auth::resolve_user_scoped(db, h, "inference")
        .await
        .map_err(|e| match e {
            crate::ApiError::Forbidden(_) => {
                Error::new(403, "forbidden", "This key needs inference permission.")
            }
            crate::ApiError::DatabaseError(_) => Error::new(
                503,
                "storage-unavailable",
                "Account storage is unavailable.",
            ),
            _ => Error::new(401, "unauthorized", "Sign in to Allternit."),
        })?;
    let active: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM users WHERE id=$1 AND status='inactive')",
    )
    .bind(&user.id)
    .fetch_one(db)
    .await?;
    if !active {
        return Err(Error::new(403, "forbidden", "Account is inactive."));
    }
    Ok(user.id)
}
/// The caller of a guest-enabled session route: a guest bearer resolves to its
/// track-b principal (`guest:<id>`) for this session only, fail closed;
/// anything else is an account caller.
pub async fn caller_in(db: &PgPool, h: &HeaderMap, sid: Uuid) -> Result<String> {
    match super::guest::guest_bearer(h) {
        Some(token) => Ok(super::guest::authenticate_guest(db, token, sid)
            .await?
            .principal_id),
        None => caller(db, h).await,
    }
}
pub async fn lock_owner(tx: &mut Transaction<'_, Postgres>, owner: &str) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,183))")
        .bind(owner)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
pub async fn access(db: &PgPool, sid: Uuid, user: &str) -> Result<(String, Value)> {
    let r:Option<(String,Value)>=sqlx::query_as("SELECT s.owner_user_id,s.data FROM interpret_sessions s WHERE s.id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND (s.owner_user_id=$2 OR EXISTS(SELECT 1 FROM interpret_participants p WHERE p.session_id=s.id AND p.user_id=$2 AND p.active))").bind(sid).bind(user).fetch_optional(db).await?;
    r.ok_or_else(missing)
}
pub async fn participant(
    db: &PgPool,
    sid: Uuid,
    user: &str,
    track_name: &str,
) -> Result<(Uuid, i64)> {
    track(track_name)?;
    let enabled:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_sessions WHERE id=$1 AND assistance_state NOT IN ('human','ending'))").bind(sid).fetch_one(db).await?;
    if !enabled {
        return Err(Error::new(
            409,
            "track-in-use",
            "AI audio is paused for the human interpreter.",
        ));
    }
    sqlx::query_as("SELECT id,epoch FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track=$3 AND active").bind(sid).bind(user).bind(track_name).fetch_optional(db).await?.ok_or_else(||Error::new(403,"forbidden","This track belongs to another participant."))
}
pub async fn session(db: &PgPool, sid: Uuid, user: &str) -> Result<Value> {
    let (_, mut v) = access(db, sid, user).await?;
    let (revision, seq): (i64, i64) =
        sqlx::query_as("SELECT revision,seq FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(db)
            .await?;
    let tracks: Vec<(Uuid, String, String, i64)> = sqlx::query_as(
        "SELECT id,user_id,track,epoch FROM interpret_participants WHERE session_id=$1 AND active",
    )
    .bind(sid)
    .fetch_all(db)
    .await?;
    v["revision"] = json!(revision);
    v["lastSeq"] = json!(seq);
    if let Some(a) = v["tracks"].as_array_mut() {
        for t in a {
            let found = tracks
                .iter()
                .find(|r| t["track"].as_str() == Some(r.2.as_str()));
            t["participantId"] = found.map(|r| json!(r.0)).unwrap_or(Value::Null);
            t["epoch"] = json!(found.map(|r| r.3).unwrap_or(0));
        }
    }
    let contexts: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM interpret_contexts WHERE session_id=$1 ORDER BY created_at,id",
    )
    .bind(sid)
    .fetch_all(db)
    .await?;
    v["contextIds"] = json!(contexts);
    v["assistance"] = assistance(db, sid).await?;
    Ok(v)
}
async fn assistance(db: &PgPool, sid: Uuid) -> Result<Value> {
    let state: String =
        sqlx::query_scalar("SELECT assistance_state FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(db)
            .await?;
    let job:Option<Uuid>=sqlx::query_scalar("SELECT id FROM interpret_reviews WHERE session_id=$1 AND (state IN ('queued','assigned','human') OR room_cleanup_pending) ORDER BY created_at DESC LIMIT 1").bind(sid).fetch_optional(db).await?;
    Ok(json!({"state":state,"requestId":job}))
}
pub async fn idem(
    tx: &mut Transaction<'_, Postgres>,
    user: &str,
    scope: &str,
    h: &HeaderMap,
    request: &Value,
) -> Result<Option<(u16, Value)>> {
    let key = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or_else(|| bad("Idempotency-Key must be a UUID."))?;
    let digest = hash(&serde_json::to_vec(request)?);
    sqlx::query("INSERT INTO interpret_idempotency(owner_user_id,scope,idem_key,request_hash) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(user).bind(scope).bind(key).bind(&digest).execute(&mut **tx).await?;
    let (saved,status,response):(String,i32,Option<Value>)=sqlx::query_as("SELECT request_hash,status,response FROM interpret_idempotency WHERE owner_user_id=$1 AND scope=$2 AND idem_key=$3 FOR UPDATE").bind(user).bind(scope).bind(key).fetch_one(&mut **tx).await?;
    if saved != digest {
        return Err(Error::new(
            409,
            "idempotency-conflict",
            "This key already identifies different input.",
        ));
    }
    if status == 410 && response.is_none() {
        return Err(Error::new(
            410,
            "context-expired",
            "This request remains consumed after content erasure.",
        ));
    }
    let response = match response {
        Some(mut v) => {
            if let Some(id) = v
                .get("connectionId")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                v["ticket"] = json!(derived_ticket("connection", id, user)?);
            }
            if let Some(id) = v
                .get("inviteId")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
            {
                v["secret"] = json!(derived_ticket("invitation", id, user)?);
            }
            Some(v)
        }
        None => None,
    };
    Ok(response.map(|v| (status as u16, v)))
}
pub async fn finish_idem(
    tx: &mut Transaction<'_, Postgres>,
    user: &str,
    scope: &str,
    h: &HeaderMap,
    status: u16,
    v: &Value,
) -> Result<()> {
    let key = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or_else(|| bad("Missing idempotency key."))?;
    let sid = scope
        .rsplit('/')
        .next()
        .and_then(|v| v.parse::<Uuid>().ok())
        .or_else(|| {
            v.get("sessionId")
                .or_else(|| v.get("id"))
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<Uuid>().ok())
        });
    if let Some(sid) = sid {
        sqlx::query("UPDATE interpret_idempotency SET session_id=COALESCE((SELECT id FROM interpret_sessions WHERE id=$4),(SELECT session_id FROM interpret_turns WHERE id=$4)) WHERE owner_user_id=$1 AND scope=$2 AND idem_key=$3").bind(user).bind(scope).bind(key).bind(sid).execute(&mut **tx).await?;
    }
    let mut saved = v.clone();
    if let Some(o) = saved.as_object_mut() {
        o.remove("ticket");
        o.remove("secret");
    }
    sqlx::query("UPDATE interpret_idempotency SET status=$4,response=$5 WHERE owner_user_id=$1 AND scope=$2 AND idem_key=$3").bind(user).bind(scope).bind(key).bind(status as i32).bind(&saved).execute(&mut **tx).await?;
    Ok(())
}
pub async fn event(
    tx: &mut Transaction<'_, Postgres>,
    sid: Uuid,
    track: Option<&str>,
    epoch: Option<i64>,
    body: Value,
) -> Result<Value> {
    let seq: i64 = sqlx::query_scalar(
        "UPDATE interpret_sessions SET seq=seq+1 WHERE id=$1 AND deleted_at IS NULL RETURNING seq",
    )
    .bind(sid)
    .fetch_one(&mut **tx)
    .await?;
    let v = super::routes::wire(
        json!({"version":1,"sessionId":sid,"seq":seq,"at":now(),"track":track,"epoch":epoch,"durable":!matches!(body["type"].as_str(),Some("transcript.partial"|"speech.chunk"|"audio.ack"|"pong")),"body":body}),
    );
    sqlx::query("INSERT INTO interpret_events(session_id,seq,data) VALUES($1,$2,$3)")
        .bind(sid)
        .bind(seq)
        .bind(&v)
        .execute(&mut **tx)
        .await?;
    Ok(v)
}
pub async fn emit(
    db: &PgPool,
    sid: Uuid,
    track: Option<&str>,
    epoch: Option<i64>,
    body: Value,
) -> Result<()> {
    let mut tx = db.begin().await?;
    event(&mut tx, sid, track, epoch, body).await?;
    tx.commit().await?;
    Ok(())
}
pub fn period() -> String {
    format!("{:04}-{:02}", Utc::now().year(), Utc::now().month())
}
pub async fn usage(db: &PgPool, user: &str, p: Option<&Policy>) -> Result<Value> {
    let grant = match p {
        Some(p) => match p.grant(db, user).await {
            Ok(g) => Some(g),
            Err(e) if e.code == "usage-cap-reached" => None,
            Err(e) => return Err(e),
        },
        None => None,
    };
    let g = grant.clone().unwrap_or(Grant {
        label: None,
        input_ms: 0,
        output_ms: 0,
        turns: 0,
        spend_microusd: 0,
    });
    let used:Option<(i64,i64,i64,i64)>=sqlx::query_as("SELECT input_ms,output_ms,turns,spend_micro FROM interpret_usage WHERE owner_user_id=$1 AND period=$2").bind(user).bind(period()).fetch_optional(db).await?;
    let held:(i64,i64,i64,i64)=sqlx::query_as("SELECT COALESCE(SUM(input_ms),0)::bigint,COALESCE(SUM(output_ms),0)::bigint,COALESCE(SUM(turns),0)::bigint,COALESCE(SUM(spend_micro),0)::bigint FROM interpret_reservations WHERE owner_user_id=$1 AND period=$2 AND state='reserved'").bind(user).bind(period()).fetch_one(db).await?;
    let u = used.unwrap_or((0, 0, 0, 0));
    let balance = crate::services::inference_settlement::credit_balance_row(db, user)
        .await
        .map_err(|_| Error::new(503, "storage-unavailable", "Wallet unavailable."))?;
    let reason = if p.is_none() {
        Some("policy-unconfigured")
    } else if grant.is_none() {
        Some("usage-cap-reached")
    } else if balance.is_none() {
        Some("credits_required")
    } else if balance.unwrap_or(0.0) <= 0.0 {
        Some("credits_exhausted")
    } else if u.3 + held.3 >= g.spend_microusd || u.2 + held.2 >= g.turns {
        Some("usage-cap-reached")
    } else {
        None
    };
    let end = if Utc::now().month() == 12 {
        format!("{}-01-01T00:00:00Z", Utc::now().year() + 1)
    } else {
        format!(
            "{}-{:02}-01T00:00:00Z",
            Utc::now().year(),
            Utc::now().month() + 1
        )
    };
    Ok(super::routes::wire(
        json!({"grantLabel":g.label,"allowed":reason.is_none(),"reason":reason,"policyVersion":p.map(|p|p.version.as_str()).unwrap_or("unconfigured"),"periodEndsAt":end,"remainingInputMs":(g.input_ms-u.0-held.0).max(0),"remainingOutputMs":(g.output_ms-u.1-held.1).max(0),"remainingTurns":(g.turns-u.2-held.2).max(0),"remainingSpendMicrousd":(g.spend_microusd-u.3-held.3).max(0)}),
    ))
}
/// Admission and strict settlement share the owner lock. Other wallet users cannot
/// spend our reserved funds: we debit the ceiling up front and refund the unused
/// part through the existing finance ledger in the same finalization transaction.
pub async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    owner: &str,
    sid: Uuid,
    g: &Grant,
    input: i64,
    output: i64,
    turns: i64,
    money: i64,
) -> Result<Uuid> {
    lock_owner(tx, owner).await?;
    super::agency::budget(tx, sid, money).await?;
    sqlx::query(
        "INSERT INTO interpret_usage(owner_user_id,period) VALUES($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(owner)
    .bind(period())
    .execute(&mut **tx)
    .await?;
    let u:(i64,i64,i64,i64)=sqlx::query_as("SELECT input_ms,output_ms,turns,spend_micro FROM interpret_usage WHERE owner_user_id=$1 AND period=$2 FOR UPDATE").bind(owner).bind(period()).fetch_one(&mut **tx).await?;
    let r:(i64,i64,i64,i64)=sqlx::query_as("SELECT COALESCE(SUM(input_ms),0)::bigint,COALESCE(SUM(output_ms),0)::bigint,COALESCE(SUM(turns),0)::bigint,COALESCE(SUM(spend_micro),0)::bigint FROM interpret_reservations WHERE owner_user_id=$1 AND period=$2 AND state='reserved'").bind(owner).bind(period()).fetch_one(&mut **tx).await?;
    if !fits(
        [u.0, u.1, u.2, u.3],
        [r.0, r.1, r.2, r.3],
        [input, output, turns, money],
        [g.input_ms, g.output_ms, g.turns, g.spend_microusd],
    ) {
        return Err(Error::new(
            402,
            "usage-cap-reached",
            "Interpret usage limit reached.",
        ));
    }
    let balance: Option<f64> =
        sqlx::query_scalar("SELECT balance_usd::float8 FROM user_credits WHERE user_id=$1")
            .bind(owner)
            .fetch_optional(&mut **tx)
            .await?;
    if balance.is_none() {
        return Err(Error::new(
            402,
            "credits_required",
            "Allternit credits are required.",
        ));
    }
    let rid = Uuid::new_v4();
    crate::services::cost_service::debit_wallet_strict(
        &mut **tx,
        owner,
        &format!("interpret-reserve-{rid}"),
        money as f64 / 1_000_000.0,
        "interpret_reservation",
    )
    .await
    .map_err(|e| match e {
        crate::services::cost_service::StrictDebitError::Database(_) => {
            Error::new(503, "storage-unavailable", "Wallet storage unavailable.")
        }
        _ => Error::new(
            402,
            "credits_exhausted",
            "Available credits cannot cover this operation.",
        ),
    })?;
    sqlx::query("INSERT INTO interpret_reservations(id,owner_user_id,session_id,period,input_ms,output_ms,turns,spend_micro) VALUES($1,$2,$3,$4,$5,$6,$7,$8)").bind(rid).bind(owner).bind(sid).bind(period()).bind(input).bind(output).bind(turns).bind(money).execute(&mut **tx).await?;
    Ok(rid)
}
pub fn fits(used: [i64; 4], held: [i64; 4], next: [i64; 4], cap: [i64; 4]) -> bool {
    (0..4).all(|i| {
        next[i] >= 0
            && used[i]
                .checked_add(held[i])
                .and_then(|n| n.checked_add(next[i]))
                .map(|n| n <= cap[i])
                .unwrap_or(false)
    })
}
pub async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    rid: Uuid,
    actual: i64,
    input: i64,
    output: i64,
) -> Result<()> {
    let owner: String =
        sqlx::query_scalar("SELECT owner_user_id FROM interpret_reservations WHERE id=$1")
            .bind(rid)
            .fetch_one(&mut **tx)
            .await?;
    lock_owner(tx, &owner).await?;
    let (state,cap,period,input_cap,output_cap,turns):(String,i64,String,i64,i64,i64)=sqlx::query_as("SELECT state,spend_micro,period,input_ms,output_ms,turns FROM interpret_reservations WHERE id=$1 FOR UPDATE").bind(rid).fetch_one(&mut **tx).await?;
    if state != "reserved" {
        return Ok(());
    }
    if actual < 0 || actual > cap || input > input_cap || output > output_cap {
        return Err(Error::new(
            503,
            "policy-unconfigured",
            "Provider exceeded its reserved bound; reconciliation required.",
        ));
    }
    let refund = cap - actual;
    if refund > 0 {
        sqlx::query(super::guest::GUEST_REFUND_SQL)
            .bind(rid)
            .bind(refund)
            .execute(&mut **tx)
            .await?;
        let inserted=sqlx::query("INSERT INTO credit_transactions(id,user_id,amount_usd,transaction_id,source,created_at) VALUES($1,$2,$3,$4,'interpret_refund',now()) ON CONFLICT(transaction_id) DO NOTHING").bind(Uuid::new_v4().to_string()).bind(&owner).bind(refund as f64/1_000_000.0).bind(format!("interpret-refund-{rid}")).execute(&mut **tx).await?.rows_affected();
        if inserted == 1 {
            sqlx::query("UPDATE user_credits SET balance_usd=balance_usd+$2 WHERE user_id=$1")
                .bind(&owner)
                .bind(refund as f64 / 1_000_000.0)
                .execute(&mut **tx)
                .await?;
        }
    }
    sqlx::query("UPDATE interpret_usage SET input_ms=input_ms+$3,output_ms=output_ms+$4,turns=turns+$5,spend_micro=spend_micro+$6 WHERE owner_user_id=$1 AND period=$2").bind(&owner).bind(period).bind(input).bind(output).bind(if actual==0&&input==0&&output==0{0}else{turns}).bind(actual).execute(&mut **tx).await?;
    sqlx::query("UPDATE interpret_reservations SET state=$2,actual_micro=$3 WHERE id=$1")
        .bind(rid)
        .bind(if actual == 0 { "released" } else { "settled" })
        .bind(actual)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn snapshot_tx(tx: &mut Transaction<'_, Postgres>, sid: Uuid) -> Result<Value> {
    let (mut data, revision, seq): (Value, i64, i64) =
        sqlx::query_as("SELECT data,revision,seq FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(&mut **tx)
            .await?;
    let tracks: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT id,track,epoch FROM interpret_participants WHERE session_id=$1 AND active",
    )
    .bind(sid)
    .fetch_all(&mut **tx)
    .await?;
    data["revision"] = json!(revision);
    data["lastSeq"] = json!(seq);
    if let Some(a) = data["tracks"].as_array_mut() {
        for t in a {
            let p = tracks
                .iter()
                .find(|p| t["track"].as_str() == Some(p.1.as_str()));
            t["participantId"] = p.map(|p| json!(p.0)).unwrap_or(Value::Null);
            t["epoch"] = json!(p.map(|p| p.2).unwrap_or(0));
        }
    }
    let contexts: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM interpret_contexts WHERE session_id=$1 ORDER BY created_at,id",
    )
    .bind(sid)
    .fetch_all(&mut **tx)
    .await?;
    data["contextIds"] = json!(contexts);
    let state: String =
        sqlx::query_scalar("SELECT assistance_state FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_one(&mut **tx)
            .await?;
    let job:Option<Uuid>=sqlx::query_scalar("SELECT id FROM interpret_reviews WHERE session_id=$1 AND (state IN ('queued','assigned','human') OR room_cleanup_pending) ORDER BY created_at DESC LIMIT 1").bind(sid).fetch_optional(&mut **tx).await?;
    data["assistance"] = json!({"state":state,"requestId":job});
    Ok(data)
}

/// Every mutator uses owner -> session -> turn/context/job ordering. Deleted
/// sessions can be locked for settlement, but never admitted for new work.
pub async fn lock_session(
    tx: &mut Transaction<'_, Postgres>,
    sid: Uuid,
    require_live: bool,
) -> Result<String> {
    let owner: Option<String> =
        sqlx::query_scalar("SELECT owner_user_id FROM interpret_sessions WHERE id=$1")
            .bind(sid)
            .fetch_optional(&mut **tx)
            .await?;
    let owner = owner.ok_or_else(missing)?;
    lock_owner(tx, &owner).await?;
    let live:bool=sqlx::query_scalar("SELECT deleted_at IS NULL AND expires_at>now() FROM interpret_sessions WHERE id=$1 FOR UPDATE").bind(sid).fetch_one(&mut **tx).await?;
    if require_live && !live {
        return Err(missing());
    }
    Ok(owner)
}
/// A committed idempotent reply may outlive a short admission ticket/invite.
/// This read acquires no locks before the owner's serialization boundary.
pub async fn replay(
    db: &PgPool,
    user: &str,
    scope: &str,
    h: &HeaderMap,
    request: &Value,
) -> Result<Option<(u16, Value)>> {
    let key = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or_else(|| bad("Idempotency-Key must be a UUID."))?;
    let row:Option<(String,i32,Option<Value>)>=sqlx::query_as("SELECT request_hash,status,response FROM interpret_idempotency WHERE owner_user_id=$1 AND scope=$2 AND idem_key=$3").bind(user).bind(scope).bind(key).fetch_optional(db).await?;
    if let Some((digest, status, response)) = row {
        if digest != hash(&serde_json::to_vec(request)?) {
            return Err(Error::new(
                409,
                "idempotency-conflict",
                "This key identifies different input.",
            ));
        }
        if status == 410 {
            return Err(Error::new(
                410,
                "context-expired",
                "This operation's content was erased.",
            ));
        }
        return Ok(response.map(|v| (status as u16, v)));
    }
    Ok(None)
}
