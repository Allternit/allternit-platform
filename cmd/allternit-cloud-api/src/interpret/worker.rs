use super::{
    media,
    policy::{speech_route, Grant, Policy, SpeechOp, SpeechProvider},
    providers, store,
    types::*,
};
use crate::ApiState;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

/// Prepare a durable provider step and fund its worst-case bound before dispatch.
/// Re-entry reads the prior job; only never-dispatched prepared work can run.
pub async fn prepare(
    db: &PgPool,
    p: &Policy,
    owner: &str,
    sid: Uuid,
    turn: Option<Uuid>,
    track: &str,
    epoch: i64,
    kind: &str,
    language: &str,
    step: &str,
    input: Value,
) -> Result<Uuid> {
    let grant = p.grant(db, owner).await?;
    let mut tx = db.begin().await?;
    store::lock_owner(&mut tx, owner).await?;
    store::lock_session(&mut tx, sid, true).await?;
    let current:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_sessions s JOIN interpret_participants m ON m.session_id=s.id WHERE s.id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND s.assistance_state NOT IN ('human','ending') AND m.track=$2 AND m.epoch=$3 AND m.active AND NOT EXISTS(SELECT 1 FROM users u WHERE u.id=s.owner_user_id AND u.status='inactive'))").bind(sid).bind(track).bind(epoch).fetch_one(&mut *tx).await?;
    if !current {
        return Err(Error::new(
            409,
            "track-in-use",
            "This track connection was replaced or removed.",
        ));
    }
    if let Some(tid) = turn {
        let interrupted: bool =
            sqlx::query_scalar("SELECT interrupted FROM interpret_turns WHERE id=$1")
                .bind(tid)
                .fetch_one(&mut *tx)
                .await?;
        if interrupted {
            return Err(Error::new(
                409,
                "track-in-use",
                "This turn was interrupted.",
            ));
        }
        let existing:Option<Uuid>=sqlx::query_scalar("SELECT id FROM interpret_provider_jobs WHERE turn_id=$1 AND kind=$2 AND request->>'step'=$3").bind(tid).bind(kind).bind(step).fetch_optional(&mut *tx).await?;
        if let Some(id) = existing {
            tx.commit().await?;
            return Ok(id);
        }
    }
    if turn.is_none() {
        let existing:Option<Uuid>=sqlx::query_scalar("SELECT id FROM interpret_provider_jobs WHERE session_id=$1 AND turn_id IS NULL AND kind=$2 AND request->>'step'=$3").bind(sid).bind(kind).bind(step).fetch_optional(&mut *tx).await?;
        if let Some(id) = existing {
            if kind == "stt" && input.get("utteranceId").is_some() {
                return Err(Error::new(
                    409,
                    "idempotency-conflict",
                    "This utterance has already started.",
                ));
            }
            tx.commit().await?;
            return Ok(id);
        }
    }
    let id = Uuid::new_v4();
    let provider = if kind == "text" {
        None
    } else {
        Some(
            speech_route(
                language,
                SpeechOp::parse(kind).ok_or_else(|| {
                    Error::new(
                        422,
                        "language-unsupported",
                        "Unsupported provider operation.",
                    )
                })?,
            )
            .ok_or_else(|| {
                Error::new(
                    422,
                    "language-unsupported",
                    "No speech route for the selected language.",
                )
            })?
            .provider,
        )
    };
    let provider_name = provider.map(SpeechProvider::as_str).unwrap_or("openrouter");
    let cap = p.ceiling(kind, language)?;
    let output = if kind == "tts" {
        if provider == Some(SpeechProvider::Addis) {
            60000
        } else {
            240000
        }
    } else {
        0
    };
    // A guest on this track pays its own ceiling first (refused past the
    // invite's maxSpendMicrousd); the reservation below then holds the same
    // money against the agency cap and the sponsor's wallet.
    let guest = super::guest::charge(&mut tx, sid, track, cap).await?;
    // Count live capture only after validation and deduplication. A failed
    // reservation rolls back both guest counters with the job.
    let live = turn.is_none() && kind == "stt" && input.get("utteranceId").is_some();
    if live {
        if let Some(gid) = guest {
            super::guest::admit_turn(&mut tx, sid, &format!("guest:{gid}")).await?;
        }
    }
    let rid = store::reserve(
        &mut tx,
        owner,
        sid,
        &grant,
        if kind == "stt" { 30000 } else { 0 },
        output,
        if kind == "text" { 1 } else { 0 },
        cap,
    )
    .await?;
    let mut request = json!({"step":step,"language":language,"input":input,"policy":p});
    if live {
        request["utteranceId"] = request["input"]["utteranceId"].clone();
    }
    if let Some(g) = guest {
        request["guestId"] = json!(g);
    }
    sqlx::query("INSERT INTO interpret_provider_jobs(id,session_id,turn_id,owner_user_id,track,epoch,kind,provider,request,reservation_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)").bind(id).bind(sid).bind(turn).bind(owner).bind(track).bind(epoch).bind(kind).bind(provider_name).bind(request).bind(rid).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(id)
}
pub async fn dispatch(db: &PgPool, job: Uuid) -> Result<Option<Value>> {
    let mut tx = db.begin().await?;
    let (sid, owner): (Uuid, String) =
        sqlx::query_as("SELECT session_id,owner_user_id FROM interpret_provider_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
    store::lock_owner(&mut tx, &owner).await?;
    let _ = store::lock_session(&mut tx, sid, false).await?;
    let (state, result, rid): (String, Option<Value>, Uuid) = sqlx::query_as(
        "SELECT state,result,reservation_id FROM interpret_provider_jobs WHERE id=$1 FOR UPDATE",
    )
    .bind(job)
    .fetch_one(&mut *tx)
    .await?;
    if state == "completed" {
        return Ok(result);
    }
    if state != "prepared" {
        return Err(Error::new(
            409,
            "outcome-unknown",
            "Recover this provider operation; it cannot be dispatched again.",
        ));
    }
    let eligible:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_provider_jobs j JOIN interpret_sessions s ON s.id=j.session_id JOIN interpret_participants p ON p.session_id=s.id AND p.track=j.track WHERE j.id=$1 AND s.deleted_at IS NULL AND s.expires_at>now() AND s.assistance_state NOT IN ('human','ending') AND p.active AND p.epoch=j.epoch AND (p.user_id NOT LIKE 'guest:%' OR EXISTS(SELECT 1 FROM interpret_guests g WHERE g.id::text=j.request->>'guestId' AND g.session_id=s.id AND g.participant_id=p.id AND g.principal_id=p.user_id AND g.revoked_at IS NULL AND g.expires_at>clock_timestamp())) AND NOT EXISTS(SELECT 1 FROM users u WHERE u.id=s.owner_user_id AND u.status='inactive') AND (j.turn_id IS NULL OR EXISTS(SELECT 1 FROM interpret_turns t WHERE t.id=j.turn_id AND NOT t.interrupted)))").bind(job).fetch_one(&mut *tx).await?;
    if !eligible {
        store::settle(&mut tx, rid, 0, 0, 0).await?;
        sqlx::query(
            "UPDATE interpret_provider_jobs SET state='released',updated_at=now() WHERE id=$1",
        )
        .bind(job)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(Error::new(
            409,
            "track-in-use",
            "This work was cancelled before dispatch.",
        ));
    }
    sqlx::query("UPDATE interpret_provider_jobs SET state='dispatched',dispatched_at=now(),updated_at=now() WHERE id=$1").bind(job).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(None)
}
/// A selected cancellation candidate is only a hint. The locked state is the
/// proof: a racing dispatcher that already won must never be refunded here.
pub async fn cancel_prepared(db: &PgPool, job: Uuid) -> Result<()> {
    let mut tx = db.begin().await?;
    let (sid, owner): (Uuid, String) =
        sqlx::query_as("SELECT session_id,owner_user_id FROM interpret_provider_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
    store::lock_owner(&mut tx, &owner).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_sessions WHERE id=$1)")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    if exists {
        store::lock_session(&mut tx, sid, false).await?;
    }
    let (state, rid): (String, Uuid) = sqlx::query_as(
        "SELECT state,reservation_id FROM interpret_provider_jobs WHERE id=$1 FOR UPDATE",
    )
    .bind(job)
    .fetch_one(&mut *tx)
    .await?;
    if state == "prepared" {
        store::settle(&mut tx, rid, 0, 0, 0).await?;
        sqlx::query(
            "UPDATE interpret_provider_jobs SET state='released',updated_at=now() WHERE id=$1",
        )
        .bind(job)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn complete(db: &PgPool, job: Uuid, b: providers::Billed) -> Result<Value> {
    let mut tx = db.begin().await?;
    let (sid, owner): (Uuid, String) =
        sqlx::query_as("SELECT session_id,owner_user_id FROM interpret_provider_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
    store::lock_owner(&mut tx, &owner).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_sessions WHERE id=$1)")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    if exists {
        store::lock_session(&mut tx, sid, false).await?;
    }

    let (rid, state): (Uuid, String) = sqlx::query_as(
        "SELECT reservation_id,state FROM interpret_provider_jobs WHERE id=$1 FOR UPDATE",
    )
    .bind(job)
    .fetch_one(&mut *tx)
    .await?;
    if state == "completed" {
        return sqlx::query_scalar("SELECT result FROM interpret_provider_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await
            .map_err(Into::into);
    }
    if state == "released" {
        return Err(Error::new(
            409,
            "outcome-unknown",
            "A released dispatch cannot silently accept a paid settlement.",
        ));
    }
    store::settle(&mut tx, rid, b.cost, b.input_ms, b.output_ms).await?;
    let erased:bool=sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM interpret_provider_jobs j JOIN interpret_sessions s ON s.id=j.session_id WHERE j.id=$1 AND s.deleted_at IS NULL AND s.expires_at>now())").bind(job).fetch_one(&mut *tx).await?;
    let saved = if erased {
        receipt(&b.result)
    } else {
        b.result.clone()
    };

    sqlx::query("UPDATE interpret_provider_jobs SET state='completed',result=$2,receipt=$3,request=request-'input',updated_at=now() WHERE id=$1").bind(job).bind(&saved).bind(json!({"costMicrousd":b.cost,"inputMs":b.input_ms,"outputMs":b.output_ms,"providerUsage":b.result["providerUsage"],"settledAt":now()})).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(b.result)
}
pub async fn uncertain(db: &PgPool, job: Uuid, e: &Error) -> Result<()> {
    let mut tx = db.begin().await?;
    let (sid, owner): (Uuid, String) =
        sqlx::query_as("SELECT session_id,owner_user_id FROM interpret_provider_jobs WHERE id=$1")
            .bind(job)
            .fetch_one(&mut *tx)
            .await?;
    store::lock_owner(&mut tx, &owner).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_sessions WHERE id=$1)")
            .bind(sid)
            .fetch_one(&mut *tx)
            .await?;
    if exists {
        store::lock_session(&mut tx, sid, false).await?;
    }

    let (rid, state): (Uuid, String) = sqlx::query_as(
        "SELECT reservation_id,state FROM interpret_provider_jobs WHERE id=$1 FOR UPDATE",
    )
    .bind(job)
    .fetch_one(&mut *tx)
    .await?;
    if state == "completed" || state == "released" {
        return Ok(());
    }
    if state == "prepared" || e.known_rejected {
        store::settle(&mut tx, rid, 0, 0, 0).await?;
        sqlx::query("UPDATE interpret_provider_jobs SET state='released',result=$2,updated_at=now() WHERE id=$1").bind(job).bind(json!({"error":e.value()})).execute(&mut *tx).await?;
    } else {
        sqlx::query("UPDATE interpret_provider_jobs SET state='outcome_unknown',result=$2,updated_at=now() WHERE id=$1").bind(job).bind(json!({"error":e.value()})).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}
pub async fn run_stt(
    db: &PgPool,
    p: &Policy,
    owner: &str,
    sid: Uuid,
    tid: Option<Uuid>,
    track: &str,
    epoch: i64,
    step: &str,
    language: &str,
    wav: &[u8],
) -> Result<Value> {
    p.require(language, "stt")?;
    let (_, ms) = media::wav(wav, 30000)?;
    let job = prepare(
        db,
        p,
        owner,
        sid,
        tid,
        track,
        epoch,
        "stt",
        language,
        step,
        json!({"wav":media::base64_encode(wav),"durationMs":ms}),
    )
    .await?;
    if let Some(v) = dispatch(db, job).await? {
        return Ok(v);
    }
    match providers::stt(p, job, language, wav).await {
        Ok(b) => match complete(db, job, b).await {
            Ok(v) => Ok(v),
            Err(e) => {
                uncertain(db, job, &e).await?;
                Err(e)
            }
        },
        Err(e) => {
            uncertain(db, job, &e).await?;
            Err(e)
        }
    }
}
async fn run_text(
    db: &PgPool,
    p: &Policy,
    owner: &str,
    sid: Uuid,
    tid: Uuid,
    track: &str,
    epoch: i64,
    request: Value,
    history: Vec<Value>,
    contexts: Vec<Value>,
) -> Result<Value> {
    let language = strv(&request, "targetLanguage")?;
    p.require(language, "text")?;
    providers::preflight_text(&request, history.clone(), &contexts)?;
    let job = prepare(
        db,
        p,
        owner,
        sid,
        Some(tid),
        track,
        epoch,
        "text",
        language,
        "answer",
        json!({"request":request,"history":history,"contexts":contexts}),
    )
    .await?;
    if let Some(v) = dispatch(db, job).await? {
        return Ok(v);
    }
    match providers::text(p, &request, history, contexts).await {
        Ok(b) => match complete(db, job, b).await {
            Ok(v) => Ok(v),
            Err(e) => {
                uncertain(db, job, &e).await?;
                Err(e)
            }
        },
        Err(e) => {
            uncertain(db, job, &e).await?;
            Err(e)
        }
    }
}
fn phrases(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut count = 0;
    for c in text.chars() {
        current.push(c);
        count += 1;
        if count >= max || ((c == '.' || c == '?' || c == '!' || c == '።') && count >= 100) {
            out.push(std::mem::take(&mut current));
            count = 0;
        }
    }
    if !current.trim().is_empty() {
        out.push(current)
    }
    out
}
async fn speech(
    db: &PgPool,
    p: &Policy,
    owner: &str,
    sid: Uuid,
    tid: Uuid,
    track: &str,
    epoch: i64,
    language: &str,
    text: &str,
) -> Result<Value> {
    p.require(language, "tts")?;
    let pieces = if language == "om" {
        phrases(text, 1000)
    } else {
        vec![text.to_string()]
    };
    let delivery = providers::Delivery {
        db,
        sid,
        tid,
        track,
        epoch,
    };
    let mut audio = Vec::new();
    let mut duration = 0u64;
    let mut mime = "audio/wav".to_string();
    for (i, piece) in pieces.iter().enumerate() {
        let job = prepare(
            db,
            p,
            owner,
            sid,
            Some(tid),
            track,
            epoch,
            "tts",
            language,
            &format!("speech-{i}"),
            json!({"text":piece}),
        )
        .await?;
        let v = if let Some(v) = dispatch(db, job).await? {
            v
        } else {
            match providers::tts(p, job, language, piece, Some(&delivery)).await {
                Ok(mut b) => {
                    let bytes = media::base64_decode(strv(&b.result, "audio")?, 8 * 1024 * 1024)?;
                    let clip = b.result["clipId"].as_str().map(str::to_string);
                    let file = media::save_object(
                        db,
                        sid,
                        owner,
                        bytes,
                        strv(&b.result, "mime")?,
                        clip.as_deref(),
                    )
                    .await?;
                    b.result
                        .as_object_mut()
                        .ok_or_else(providers::protocol)?
                        .remove("audio");
                    b.result["fileId"] = json!(file);
                    complete(db, job, b).await?
                }
                Err(e) => {
                    uncertain(db, job, &e).await?;
                    return Err(e);
                }
            }
        };
        duration += v["durationMs"].as_u64().ok_or_else(providers::protocol)?;
        mime = strv(&v, "mime")?.to_string();
        let (bytes, _) = media::object(db, sid, id(&v, "fileId")?).await?;
        if audio.len() + bytes.len() > 16 * 1024 * 1024 {
            return Err(providers::protocol());
        }
        audio.extend(bytes);
    }
    let file = media::save_object(db, sid, owner, audio, &mime, None).await?;
    Ok(json!({"state":"ready","fileId":file,"mime":mime,"durationMs":duration}))
}
async fn work_turn(db: &PgPool, tid: Uuid) -> Result<()> {
    let (sid,owner,track,epoch,request):(Uuid,String,String,i64,Value)=sqlx::query_as("SELECT t.session_id,s.owner_user_id,t.track,t.epoch,t.request FROM interpret_turns t JOIN interpret_sessions s ON s.id=t.session_id WHERE t.id=$1").bind(tid).fetch_one(db).await?;
    let p: Policy = serde_json::from_value(request["_policy"].clone())?;
    let mut clean = request.clone();
    if let Some(o) = clean.as_object_mut() {
        o.remove("_policy");
        o.remove("_contexts");
        o.remove("_history");
        o.remove("_inputOwner");
        o.remove("_terminology");
    }
    clean["terminology"] = request["_terminology"].clone();
    let mut contexts = Vec::new();
    if let Some(ids) = request["contextIds"].as_array() {
        for cid in ids {
            let cid: Uuid = cid
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| bad("Invalid source ID."))?;
            let mut v:Value=sqlx::query_scalar("SELECT extracted FROM interpret_contexts WHERE id=$1 AND session_id=$2 AND data->>'state'='ready' AND (data->>'expiresAt')::timestamptz>now()").bind(cid).bind(sid).fetch_optional(db).await?.ok_or_else(||Error::new(410,"context-expired","This source is no longer retained."))?;
            v["id"] = json!(cid);
            contexts.push(v);
        }
    }
    // Context transcripts are immutable cached context results, never a new ASR
    // operation on each follow-up. Snapshots contain no raw WAV copies.
    if let Some("audio") = clean["input"]["kind"].as_str() {
        let file_id = id(&clean["input"], "fileId")?;
        let language = strv(&clean["input"], "language")?.to_string();
        let wav = media::file(
            db,
            request["_inputOwner"].as_str().unwrap_or(&owner),
            file_id,
            4 * 1024 * 1024,
        )
        .await?;
        let transcript = run_stt(
            db,
            &p,
            &owner,
            sid,
            Some(tid),
            &track,
            epoch,
            "input",
            &language,
            &wav,
        )
        .await?;
        clean["input"] = json!({"kind":"text","text":transcript["text"]});
    }
    if clean["input"]["kind"] == "live" {
        let uid = id(&clean["input"], "utteranceId")?;
        let result:Option<Value>=sqlx::query_scalar("SELECT result FROM interpret_provider_jobs WHERE session_id=$1 AND request->>'utteranceId'=$2 AND track=$3 AND epoch=$4 AND state='completed'").bind(sid).bind(uid.to_string()).bind(&track).bind(epoch).fetch_optional(db).await?;
        let v =
            result.ok_or_else(|| Error::new(409, "media-not-ready", "Speech is not finalized."))?;
        clean["input"] = json!({"kind":"text","text":v["text"]});
    }
    let history = request["_history"].as_array().cloned().unwrap_or_default();
    let mut result = run_text(
        db,
        &p,
        &owner,
        sid,
        tid,
        &track,
        epoch,
        clean.clone(),
        history,
        contexts,
    )
    .await?;
    // Preserve a completed answer before any speech provider work can fail.
    set_turn(db, tid, "running", Some(result.clone()), None).await?;
    if clean["speech"] == "off" {
        result["speech"] = json!({"state":"unavailable","reason":"language-unsupported"});
    } else {
        match speech(
            db,
            &p,
            &owner,
            sid,
            tid,
            &track,
            epoch,
            strv(&clean, "targetLanguage")?,
            strv(&result, "text")?,
        )
        .await
        {
            Ok(v) => result["speech"] = v,
            Err(e) => {
                result["speech"] = json!({"state":"unavailable","reason":e.code});
                if clean["speech"] == "required" {
                    set_turn(db, tid, "failed", Some(result), Some(e.value())).await?;
                    return Ok(());
                }
            }
        }
    }
    set_turn(db, tid, "completed", Some(result), None).await
}
pub async fn set_turn(
    db: &PgPool,
    tid: Uuid,
    status: &str,
    result: Option<Value>,
    error: Option<Value>,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let sid: Option<Uuid> =
        sqlx::query_scalar("SELECT session_id FROM interpret_turns WHERE id=$1")
            .bind(tid)
            .fetch_optional(&mut *tx)
            .await?;
    let sid = match sid {
        Some(sid) => sid,
        None => return Ok(()),
    };
    if let Err(e) = store::lock_session(&mut tx, sid, true).await {
        if e.status == 404 {
            return Ok(());
        }
        return Err(e);
    }
    let active:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_turns t JOIN interpret_sessions s ON s.id=t.session_id WHERE t.id=$1 AND s.deleted_at IS NULL AND s.expires_at>now())").bind(tid).fetch_one(&mut *tx).await?;
    if !active {
        return Ok(());
    }

    let (sid,track,epoch,mut v,interrupted):(Uuid,String,i64,Value,bool)=sqlx::query_as("SELECT session_id,track,epoch,data,interrupted FROM interpret_turns WHERE id=$1 FOR UPDATE").bind(tid).fetch_one(&mut *tx).await?;
    v["status"] = json!(if interrupted { "interrupted" } else { status });
    if let Some(mut r) = result {
        if interrupted {
            r["speech"] = json!({"state":"interrupted"})
        }
        v["result"] = r;
    }
    if error.is_none() && status == "completed" {
        if let Some(o) = v.as_object_mut() {
            o.remove("error");
        }
    }
    if let Some(e) = error {
        v["error"] = e;
    }
    let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_provider_jobs WHERE turn_id=$1 AND state NOT IN ('completed','released'))").bind(tid).fetch_one(&mut *tx).await?;
    v["settlement"] = json!(if pending { "pending" } else { "settled" });
    sqlx::query("UPDATE interpret_turns SET data=$2,lease_until=CASE WHEN $3 THEN lease_until ELSE NULL END WHERE id=$1")
        .bind(tid)
        .bind(&v).bind(status=="running")
        .execute(&mut *tx)
        .await?;
    store::event(
        &mut tx,
        sid,
        Some(&track),
        Some(epoch),
        json!({"type":"turn.updated","turn":v}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
pub fn start(state: Arc<ApiState>) {
    tokio::spawn(async move {
        let semaphore = Arc::new(tokio::sync::Semaphore::new(4));
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        let mut tick = 0u32;
        loop {
            interval.tick().await;
            tick = tick.wrapping_add(1);
            if tick % 30 == 0 {
                if let Err(e) = privacy_sweep(&state.db).await {
                    tracing::warn!(code = e.code, "Interpret privacy sweep pending");
                }

                let db = state.db.clone();
                tokio::spawn(async move {
                    static MAINTENANCE: std::sync::OnceLock<tokio::sync::Semaphore> =
                        std::sync::OnceLock::new();
                    if let Ok(_permit) = MAINTENANCE
                        .get_or_init(|| tokio::sync::Semaphore::new(1))
                        .try_acquire()
                    {
                        if let Err(e) = maintenance(&db).await {
                            tracing::warn!(code = e.code, "Interpret maintenance pending");
                        }
                    }
                });
            }
            let permit = match semaphore.clone().try_acquire_owned() {
                Ok(p) => p,
                Err(_) => continue,
            };
            if tick % 2 == 0 {
                match claim_context(&state.db).await {
                    Ok(Some(cid)) => {
                        let db = state.db.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let outcome = tokio::time::timeout(
                                Duration::from_secs(180),
                                work_context(&db, cid),
                            )
                            .await;
                            let error = match outcome {
                                Ok(Ok(())) => None,
                                Ok(Err(e)) => Some(e),
                                Err(_) => Some(providers::network()),
                            };
                            if let Some(e) = error {
                                if e.code != "outcome-unknown" {
                                    let _ = context_failure(&db, cid, &e).await;
                                }
                            }
                        });
                        continue;
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!(code = e.code, "Interpret context queue unavailable"),
                }
            }
            match claim(&state.db).await {
                Ok(Some(tid)) => {
                    let db = state.db.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let outcome =
                            tokio::time::timeout(Duration::from_secs(180), work_turn(&db, tid))
                                .await;
                        let error = match outcome {
                            Ok(Ok(())) => None,
                            Ok(Err(e)) => Some(e),
                            Err(_) => Some(providers::network()),
                        };
                        if let Some(e) = error {
                            let status = if e.code == "outcome-unknown" {
                                "outcome_unknown"
                            } else {
                                "failed"
                            };
                            if let Err(save) =
                                set_turn(&db, tid, status, None, Some(e.value())).await
                            {
                                tracing::warn!(
                                    code = save.code,
                                    "Interpret turn finalization pending"
                                );
                            }
                        }
                    });
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(code = e.code, "Interpret work queue unavailable"),
            }
        }
    });
}
async fn claim(db: &PgPool) -> Result<Option<Uuid>> {
    let mut tx = db.begin().await?;
    let id:Option<Uuid>=sqlx::query_scalar("SELECT t.id FROM interpret_turns t JOIN interpret_sessions s ON s.id=t.session_id WHERE t.data->>'status'='queued' AND NOT t.interrupted AND s.deleted_at IS NULL AND s.expires_at>now() ORDER BY t.created_at FOR UPDATE OF t SKIP LOCKED LIMIT 1").fetch_optional(&mut *tx).await?;
    if let Some(id) = id {
        sqlx::query("UPDATE interpret_turns SET data=jsonb_set(data,'{status}','\"running\"'),lease_until=now()+interval '4 minutes' WHERE id=$1").bind(id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(id)
}
pub async fn maintenance(db: &PgPool) -> Result<()> {
    privacy_sweep(db).await?;
    super::agency::privacy(db).await?;
    if let Err(e) = super::agency::cleanup_rooms(db).await {
        tracing::warn!(code = e.code, "Interpret room cleanup pending");
    }
    release_cancelled_prepared(db).await?;
    // Expired leases are unknown, never queued again. Addis can recover by its ID.
    sqlx::query("UPDATE interpret_provider_jobs SET state='outcome_unknown' WHERE state='dispatched' AND updated_at<now()-interval '4 minutes'").execute(db).await?;
    let jobs:Vec<(Uuid,String,Value,Uuid,Option<Uuid>,String,String,i64)>=sqlx::query_as("SELECT j.id,j.kind,j.request,j.session_id,j.turn_id,j.owner_user_id,j.track,j.epoch FROM interpret_provider_jobs j JOIN interpret_sessions s ON s.id=j.session_id WHERE j.state='outcome_unknown' AND j.provider='addis' AND s.deleted_at IS NULL AND j.content_expires_at>now() ORDER BY j.updated_at LIMIT 4").fetch_all(db).await?;
    for (job, kind, r, sid, tid, owner, track, epoch) in jobs {
        let p: Policy = match serde_json::from_value(r["policy"].clone()) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let recovered = if kind == "stt" {
            providers::recover_asr(&p, job, r["input"]["durationMs"].as_u64().unwrap_or(30000))
                .await
        } else if kind == "tts" {
            match r["input"]["text"].as_str() {
                Some(text) => providers::addis_tts(&p, job, text, None).await,
                None => continue,
            }
        } else {
            continue;
        };
        if let Ok(mut b) = recovered {
            if kind == "tts" {
                let bytes = media::base64_decode(strv(&b.result, "audio")?, 8 * 1024 * 1024)?;
                let clip = b.result["clipId"].as_str().map(str::to_string);
                let file = media::save_object(
                    db,
                    sid,
                    &owner,
                    bytes,
                    strv(&b.result, "mime")?,
                    clip.as_deref(),
                )
                .await?;
                b.result
                    .as_object_mut()
                    .ok_or_else(providers::protocol)?
                    .remove("audio");
                b.result["fileId"] = json!(file);
            }
            let v = complete(db, job, b).await?;
            if let Some(tid) = tid {
                sqlx::query("UPDATE interpret_turns SET data=jsonb_set(data,'{status}','\"queued\"'),lease_until=NULL WHERE id=$1 AND NOT interrupted AND (data->>'status' IN ('failed','outcome_unknown') OR (data->>'status'='completed' AND data->'result'->'speech'->>'state'='unavailable')) AND NOT EXISTS(SELECT 1 FROM interpret_provider_jobs WHERE turn_id=$1 AND state IN ('dispatched','outcome_unknown'))").bind(tid).execute(db).await?;
            } else if let Some(uid) = r["utteranceId"].as_str() {
                store::emit(db,sid,Some(&track),Some(epoch),json!({"type":"transcript.final","utteranceId":uid,"text":v["text"],"language":r["language"],"timing":"segment","startMs":0,"endMs":v["durationMs"]})).await?;
            }
        }
    }
    sqlx::query("UPDATE interpret_turns SET data=jsonb_set(data,'{status}','\"outcome_unknown\"'),lease_until=NULL WHERE lease_until<now() AND data->>'status'='running'").execute(db).await?;
    sqlx::query("UPDATE interpret_sessions SET deleted_at=now() WHERE expires_at<=now() AND deleted_at IS NULL").execute(db).await?;
    purge_uploads(db).await?;
    sweep_upload_tombstones(db).await?;
    sqlx::query("DELETE FROM interpret_upload_tombstones WHERE expires_at<now() AND object_key=''")
        .execute(db)
        .await?;
    let objects:Vec<(Uuid,String,Option<String>)>=sqlx::query_as("SELECT o.id,o.key,o.provider_clip_id FROM interpret_objects o JOIN interpret_sessions s ON s.id=o.session_id WHERE o.expires_at<=now() OR s.deleted_at IS NOT NULL LIMIT 50").fetch_all(db).await?;
    if !objects.is_empty() {
        use crate::services::r2::ObjectStore;
        let storage = media::storage()?;
        for (id, key, clip) in objects {
            if let Some(c) = clip {
                providers::delete_clip(&c).await?;
            }
            storage
                .delete(crate::services::user_files::BUCKET, &key)
                .await
                .map_err(|_| Error::new(503, "storage-unavailable", "Media purge is pending."))?;
            sqlx::query("DELETE FROM interpret_objects WHERE id=$1")
                .bind(id)
                .execute(db)
                .await?;
        }
    }
    sqlx::query("UPDATE interpret_participants SET active=false,epoch=epoch+1 WHERE active AND session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("DELETE FROM interpret_invites WHERE session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_connections SET active_until=now(),consumed=true WHERE session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    // Remove content even from unknown jobs. Their stable dispatch IDs, states,
    // reservations and rate profiles remain; they cannot trigger another bill.
    sqlx::query("UPDATE interpret_provider_jobs j SET request=jsonb_build_object('language',request->'language','policy',request->'policy','step',request->'step','utteranceId',request->'utteranceId','input',jsonb_build_object('durationMs',request->'input'->'durationMs')),result=jsonb_build_object('erased',true,'clipId',result->'clipId','durationMs',result->'durationMs') WHERE content_expires_at<=now() OR EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=j.session_id AND s.deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_idempotency i SET response=jsonb_build_object('code','context-expired','message','Content was deleted; this request key remains consumed.','requestId',gen_random_uuid(),'retryable',false),status=410 WHERE EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=i.session_id AND s.deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("DELETE FROM interpret_events WHERE (data->>'durable'='false' AND created_at<now()-interval '60 seconds') OR session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("DELETE FROM interpret_contexts WHERE (data->>'expiresAt')::timestamptz<=now()")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM interpret_contexts WHERE session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_turns SET request='{}',data='{}',interrupted=true WHERE session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_sessions SET data='{}' WHERE deleted_at IS NOT NULL")
        .execute(db)
        .await?;
    Ok(())
}
pub async fn erase_user(db: &PgPool, user: &str) -> Result<()> {
    let mut tx = db.begin().await?;
    let related:Vec<(Uuid,String)>=sqlx::query_as("SELECT s.id,s.owner_user_id FROM interpret_sessions s WHERE s.owner_user_id=$1 OR EXISTS(SELECT 1 FROM interpret_turns t WHERE t.session_id=s.id AND t.actor_id=$1) OR EXISTS(SELECT 1 FROM interpret_participants p WHERE p.session_id=s.id AND p.user_id=$1) OR EXISTS(SELECT 1 FROM interpret_contexts c WHERE c.session_id=s.id AND c.source_owner_id=$1) ORDER BY s.owner_user_id,s.id").bind(user).fetch_all(&mut *tx).await?;
    let mut owners = std::collections::BTreeSet::new();
    owners.insert(user.to_string());
    for (_, owner) in &related {
        owners.insert(owner.clone());
    }
    for owner in owners {
        store::lock_owner(&mut tx, &owner).await?;
    }
    for (sid, _) in &related {
        sqlx::query("SELECT id FROM interpret_sessions WHERE id=$1 FOR UPDATE")
            .bind(sid)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE interpret_sessions SET deleted_at=now() WHERE owner_user_id=$1 OR id IN(SELECT session_id FROM interpret_turns WHERE actor_id=$1) OR id IN(SELECT session_id FROM interpret_contexts WHERE source_owner_id=$1)").bind(user).execute(&mut *tx).await?;
    sqlx::query("UPDATE interpret_participants SET active=false,epoch=epoch+1 WHERE user_id=$1 OR session_id IN(SELECT id FROM interpret_sessions WHERE owner_user_id=$1 OR id IN(SELECT session_id FROM interpret_turns WHERE actor_id=$1) OR id IN(SELECT session_id FROM interpret_contexts WHERE source_owner_id=$1))").bind(user).execute(&mut *tx).await?;
    sqlx::query("UPDATE interpret_idempotency SET response=NULL,status=410 WHERE owner_user_id=$1")
        .bind(user)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    maintenance(db).await?;
    let remaining: i64 =
        sqlx::query_scalar("SELECT (SELECT count(*) FROM interpret_objects WHERE owner_user_id=$1)+(SELECT count(*) FROM interpret_uploads WHERE owner_user_id=$1 AND object_key!='')")
            .bind(user)
            .fetch_one(db)
            .await?;
    let rooms:i64=sqlx::query_scalar("SELECT count(*) FROM interpret_reviews r WHERE r.room_cleanup_pending AND (r.requester_id=$1 OR r.assigned_user_id=$1 OR r.session_id=ANY($2))").bind(user).bind(related.iter().map(|(sid,_)|*sid).collect::<Vec<Uuid>>()).fetch_one(db).await?;
    if remaining != 0 || rooms != 0 {
        return Err(Error::new(
            503,
            "storage-unavailable",
            "Interpret media erasure is still pending; retry account erasure.",
        ));
    }
    Ok(())
}

fn receipt(v: &Value) -> Value {
    json!({"erased":true,"clipId":v["clipId"],"durationMs":v["durationMs"]})
}

async fn claim_context(db: &PgPool) -> Result<Option<Uuid>> {
    let mut tx = db.begin().await?;
    let cid:Option<Uuid>=sqlx::query_scalar("SELECT c.id FROM interpret_contexts c JOIN interpret_sessions s ON s.id=c.session_id WHERE c.data->>'state'='processing' AND (c.lease_until IS NULL OR c.lease_until<now()) AND s.deleted_at IS NULL AND s.expires_at>now() ORDER BY c.created_at FOR UPDATE OF c SKIP LOCKED LIMIT 1").fetch_optional(&mut *tx).await?;
    if let Some(cid) = cid {
        sqlx::query(
            "UPDATE interpret_contexts SET lease_until=now()+interval '4 minutes' WHERE id=$1",
        )
        .bind(cid)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(cid)
}
async fn work_context(db: &PgPool, cid: Uuid) -> Result<()> {
    let(sid,owner,mut source,mut data):(Uuid,String,Value,Value)=sqlx::query_as("SELECT c.session_id,s.owner_user_id,c.extracted,c.data FROM interpret_contexts c JOIN interpret_sessions s ON s.id=c.session_id WHERE c.id=$1 AND s.deleted_at IS NULL").bind(cid).fetch_one(db).await?;
    let p = Policy::load()?.scoped(&owner);
    let (_, epoch) = store::participant(db, sid, &owner, "a").await?;
    let raw = media::object(db, sid, id(&source["audio"], "fileId")?)
        .await?
        .0;
    let (pcm, _) = media::wav(&raw, 120000)?;
    let language = strv(&source["audio"], "language")?.to_string();
    let offset = source["audio"]["startMs"].as_u64().unwrap_or(0);
    let mut transcript = Vec::new();
    for (i, chunk) in pcm.chunks(960000).enumerate() {
        let v = run_stt(
            db,
            &p,
            &owner,
            sid,
            None,
            "a",
            epoch,
            &format!("context-{cid}-{i}"),
            &language,
            &media::make_wav(chunk),
        )
        .await?;
        transcript.push(json!({"text":v["text"],"startMs":offset+i as u64*30000,"endMs":offset+i as u64*30000+v["durationMs"].as_u64().unwrap_or(0)}));
    }
    source
        .as_object_mut()
        .ok_or_else(providers::protocol)?
        .remove("audio");
    source["transcript"] = json!(transcript);
    data["state"] = json!("ready");
    let mut tx = db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let changed=sqlx::query("UPDATE interpret_contexts SET extracted=$2,data=$3,lease_until=NULL WHERE id=$1 AND data->>'state'='processing' AND EXISTS(SELECT 1 FROM interpret_sessions WHERE id=$4 AND deleted_at IS NULL)").bind(cid).bind(source).bind(&data).bind(sid).execute(&mut *tx).await?.rows_affected();
    if changed == 1 {
        store::event(
            &mut tx,
            sid,
            None,
            None,
            json!({"type":"context.updated","context":data}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn context_failure(db: &PgPool, cid: Uuid, e: &Error) -> Result<()> {
    let mut tx = db.begin().await?;
    let sid: Option<Uuid> =
        sqlx::query_scalar("SELECT session_id FROM interpret_contexts WHERE id=$1")
            .bind(cid)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(sid) = sid {
        store::lock_session(&mut tx, sid, true).await?;
    } else {
        return Ok(());
    }
    let row: Option<(Uuid, Value)> =
        sqlx::query_as("SELECT session_id,data FROM interpret_contexts WHERE id=$1 FOR UPDATE")
            .bind(cid)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some((sid, mut data)) = row {
        data["state"] = json!("failed");
        data["error"] = e.value();
        sqlx::query("UPDATE interpret_contexts SET data=$2,lease_until=NULL WHERE id=$1")
            .bind(cid)
            .bind(&data)
            .execute(&mut *tx)
            .await?;
        store::event(
            &mut tx,
            sid,
            None,
            None,
            json!({"type":"context.updated","context":data}),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn purge_uploads(db: &PgPool) -> Result<()> {
    let uploads:Vec<(Uuid,String,String)>=sqlx::query_as("SELECT u.file_id,u.owner_user_id,u.object_key FROM interpret_uploads u LEFT JOIN interpret_sessions s ON s.id=u.session_id WHERE u.object_key!='' AND (u.expires_at<=now() OR s.deleted_at IS NOT NULL OR s.id IS NULL) LIMIT 100").fetch_all(db).await?;
    if uploads.is_empty() {
        return Ok(());
    }
    use crate::services::r2::ObjectStore;
    let store = media::storage()?;
    for (file, user, key) in uploads {
        store
            .delete(crate::services::user_files::BUCKET, &key)
            .await
            .map_err(|_| {
                Error::new(
                    503,
                    "storage-unavailable",
                    "Captured upload erasure is pending.",
                )
            })?;
        let mut tx = db.begin().await?;
        sqlx::query("UPDATE user_files SET deleted_at=COALESCE(deleted_at,now()) WHERE id=$1 AND user_id=$2").bind(file).bind(&user).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO interpret_upload_tombstones(file_id,object_key) VALUES($1,$2) ON CONFLICT(file_id) DO UPDATE SET object_key=EXCLUDED.object_key,redelete_until=GREATEST(interpret_upload_tombstones.redelete_until,now()+interval '1 hour')",
        )
        .bind(file)
        .bind(&key)
        .execute(&mut *tx)
        .await?;
        // A marker remains as a tombstone so a late /complete cannot revive it.
        sqlx::query("UPDATE interpret_uploads SET expires_at=LEAST(expires_at,now()),object_key='' WHERE file_id=$1").bind(file).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Privacy deadlines are independent of upstream recovery/storage availability.
/// Private bytes disappear from DB before any potentially slow network cleanup;
/// exact object keys and finance receipts remain for retriable physical erasure.
async fn privacy_sweep(db: &PgPool) -> Result<()> {
    sqlx::query("UPDATE interpret_sessions SET deleted_at=now() WHERE expires_at<=now() AND deleted_at IS NULL").execute(db).await?;
    sqlx::query("UPDATE user_files f SET deleted_at=COALESCE(f.deleted_at,now()) FROM interpret_uploads u LEFT JOIN interpret_sessions s ON s.id=u.session_id WHERE f.id=u.file_id AND f.user_id=u.owner_user_id AND (u.expires_at<=now() OR s.deleted_at IS NOT NULL OR s.id IS NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_provider_jobs j SET request=jsonb_build_object('language',request->'language','policy',request->'policy','step',request->'step','utteranceId',request->'utteranceId','input',jsonb_build_object('durationMs',request->'input'->'durationMs')),result=jsonb_build_object('erased',true,'clipId',result->'clipId','durationMs',result->'durationMs') WHERE content_expires_at<=now() OR EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=j.session_id AND s.deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_idempotency i SET response=jsonb_build_object('code','context-expired','message','Content was erased; this request key remains consumed.','requestId',gen_random_uuid(),'retryable',false),status=410 WHERE EXISTS(SELECT 1 FROM interpret_sessions s WHERE s.id=i.session_id AND s.deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("DELETE FROM interpret_contexts WHERE (data->>'expiresAt')::timestamptz<=now() OR session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("DELETE FROM interpret_events WHERE (data->>'durable'='false' AND created_at<now()-interval '60 seconds') OR session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_turns SET request='{}',data='{}',interrupted=true WHERE session_id IN(SELECT id FROM interpret_sessions WHERE deleted_at IS NOT NULL)").execute(db).await?;
    sqlx::query("UPDATE interpret_sessions SET data='{}' WHERE deleted_at IS NOT NULL")
        .execute(db)
        .await?;
    Ok(())
}

async fn release_cancelled_prepared(db: &PgPool) -> Result<()> {
    // Release only work that provably never reached an upstream.
    let prepared:Vec<Uuid>=sqlx::query_scalar("SELECT j.id FROM interpret_provider_jobs j LEFT JOIN interpret_sessions s ON s.id=j.session_id LEFT JOIN interpret_turns t ON t.id=j.turn_id WHERE j.state='prepared' AND (s.id IS NULL OR s.deleted_at IS NOT NULL OR s.expires_at<=now() OR t.interrupted OR j.created_at<now()-interval '5 minutes') LIMIT 100").fetch_all(db).await?;
    for id in prepared {
        cancel_prepared(db, id).await?;
    }
    Ok(())
}
/// Signed PUTs cannot be revoked at deletion. Keep their exact cleanup keys
/// independent of the account/session and re-delete through a one-hour window
/// (15-minute PUT validity plus at least 45 minutes of upload completion grace).
/// Never forget a key until a successful delete AFTER that window.
async fn sweep_upload_tombstones(db: &PgPool) -> Result<()> {
    let rows:Vec<(Uuid,String,bool)>=sqlx::query_as("SELECT file_id,object_key,now()>=redelete_until FROM interpret_upload_tombstones WHERE object_key!='' AND next_delete_at<=now() ORDER BY next_delete_at LIMIT 100").fetch_all(db).await?;
    if rows.is_empty() {
        return Ok(());
    }
    use crate::services::r2::ObjectStore;
    let store = media::storage()?;
    for (id, key, final_delete) in rows {
        store
            .delete(crate::services::user_files::BUCKET, &key)
            .await
            .map_err(|_| {
                Error::new(
                    503,
                    "storage-unavailable",
                    "Late-upload cleanup remains queued.",
                )
            })?;
        sqlx::query("UPDATE interpret_upload_tombstones SET object_key=CASE WHEN $2 THEN '' ELSE object_key END,next_delete_at=now()+interval '1 minute' WHERE file_id=$1").bind(id).bind(final_delete).execute(db).await?;
    }
    Ok(())
}
