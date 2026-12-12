use super::{
    policy::Policy,
    providers,
    routes::{wire, Body},
    store,
    types::*,
    worker,
};
use crate::ApiState;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, State,
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use uuid::Uuid;

pub async fn connection(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    Body(b): Body<ConnectionRequest>,
) -> Result<Response> {
    let user = store::caller_in(&s.db, &h, sid).await?;
    let (owner, _) = store::access(&s.db, sid, &user).await?;
    let (_pid, _) = store::participant(&s.db, sid, &user, &b.track).await?;
    if b.after_seq < 0 {
        return Err(bad("Invalid replay cursor."));
    }
    let mut tx = s.db.begin().await?;
    store::lock_owner(&mut tx, &owner).await?;
    store::lock_session(&mut tx, sid, true).await?;
    let(pid,_current):(Uuid,i64)=sqlx::query_as("SELECT id,epoch FROM interpret_participants WHERE session_id=$1 AND user_id=$2 AND track=$3 AND active FOR UPDATE").bind(sid).bind(&user).bind(&b.track).fetch_optional(&mut *tx).await?.ok_or_else(||Error::new(403,"forbidden","This track was removed or replaced."))?;

    let scope = format!("connections/{sid}");
    let request = json!({"track":b.track,"afterSeq":b.after_seq,"takeOver":b.take_over});
    if let Some((status, v)) = store::idem(&mut tx, &user, &scope, &h, &request).await? {
        return Ok((
            axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::OK),
            Json(wire(v)),
        )
            .into_response());
    }
    let occupied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_connections WHERE participant_id=$1 AND active_until>now())").bind(pid).fetch_one(&mut *tx).await?;
    if occupied && !b.take_over {
        return Err(Error::new(
            409,
            "track-in-use",
            "This track is connected on another device.",
        ));
    }
    let epoch: i64 = sqlx::query_scalar(
        "UPDATE interpret_participants SET epoch=epoch+1 WHERE id=$1 AND active RETURNING epoch",
    )
    .bind(pid)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE interpret_connections SET active_until=now() WHERE participant_id=$1")
        .bind(pid)
        .execute(&mut *tx)
        .await?;
    let cid = Uuid::new_v4();
    let ticket = derived_ticket("connection", cid, &user)?;
    let expiry = chrono::Utc::now() + chrono::Duration::seconds(60);
    sqlx::query("INSERT INTO interpret_connections(id,session_id,participant_id,user_id,track,epoch,ticket_hash,after_seq,expires_at,active_until) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$9)").bind(cid).bind(sid).bind(pid).bind(&user).bind(&b.track).bind(epoch).bind(hash(ticket.as_bytes())).bind(b.after_seq).bind(expiry).execute(&mut *tx).await?;
    let v = json!({"connectionId":cid,"wsUrl":format!("wss://api.allternit.com/api/v1/interpret/sessions/{sid}/stream"),"ticket":ticket,"expiresAt":expiry.to_rfc3339(),"epoch":epoch});
    store::finish_idem(&mut tx, &user, &scope, &h, 201, &v).await?;
    tx.commit().await?;
    Ok((axum::http::StatusCode::CREATED, Json(wire(v))).into_response())
}
pub async fn upgrade(
    State(s): State<Arc<ApiState>>,
    Path(sid): Path<Uuid>,
    h: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    if let Some(origin) = h.get("origin") {
        let origin = origin.to_str().map_err(|_| bad("Invalid Origin."))?;
        let allowed = Policy::load()
            .ok()
            .map(|p| p.browser_origins.iter().any(|o| o == origin))
            .unwrap_or(false);
        if !allowed {
            return Err(Error::new(
                403,
                "forbidden",
                "This browser origin is not allowed.",
            ));
        }
    }
    Ok(ws
        .max_message_size(16384)
        .max_frame_size(16384)
        .on_upgrade(move |socket| serve(socket, s, sid))
        .into_response())
}
#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum ClientEvent {
    #[serde(rename = "authenticate")]
    Authenticate { ticket: String },
    #[serde(rename = "audio.start")]
    Start {
        #[serde(rename = "utteranceId")]
        utterance: Uuid,
        epoch: i64,
    },
    #[serde(rename = "audio.append")]
    Append {
        #[serde(rename = "utteranceId")]
        utterance: Uuid,
        epoch: i64,
        #[serde(rename = "chunkSeq")]
        seq: u64,
        #[serde(rename = "captureAtMs")]
        at: u64,
        pcm16: String,
    },
    #[serde(rename = "audio.finish")]
    Finish {
        #[serde(rename = "utteranceId")]
        utterance: Uuid,
        epoch: i64,
        #[serde(rename = "lastChunkSeq")]
        last: u64,
    },
    #[serde(rename = "interrupt")]
    Interrupt {
        #[serde(rename = "turnId")]
        turn: Uuid,
        epoch: i64,
    },
    #[serde(rename = "ping")]
    Ping,
}
struct Capture {
    utterance: Uuid,
    job: Uuid,
    tx: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    hashes: Vec<String>,
    bytes: usize,
    last_at: Option<u64>,
    started: tokio::time::Instant,
}
async fn send(ws: &mut WebSocket, v: Value) -> Result<()> {
    ws.send(Message::Text(wire(v).to_string()))
        .await
        .map_err(|_| Error::new(409, "outcome-unknown", "Track disconnected."))
}
async fn ephemeral(db: &PgPool, sid: Uuid, track: &str, epoch: i64, body: Value) -> Result<Value> {
    let seq: i64 =
        sqlx::query_scalar("UPDATE interpret_sessions SET seq=seq+1 WHERE id=$1 RETURNING seq")
            .bind(sid)
            .fetch_one(db)
            .await?;
    Ok(
        json!({"version":1,"sessionId":sid,"seq":seq,"at":now(),"track":track,"epoch":epoch,"durable":false,"body":body}),
    )
}
async fn authenticated(
    ws: &mut WebSocket,
    db: &PgPool,
    sid: Uuid,
) -> Result<(Uuid, String, String, i64, i64)> {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.recv())
        .await
        .map_err(|_| Error::new(401, "unauthorized", "Authenticate this connection first."))?
        .ok_or_else(missing)?
        .map_err(|_| bad("Invalid WebSocket message."))?;
    let event: ClientEvent = serde_json::from_str(
        msg.to_text()
            .map_err(|_| bad("Expected authentication JSON."))?,
    )?;
    let ticket = match event {
        ClientEvent::Authenticate { ticket } if ticket.len() == 64 => ticket,
        _ => {
            return Err(Error::new(
                401,
                "unauthorized",
                "Authenticate this connection first.",
            ))
        }
    };
    let mut tx = db.begin().await?;
    let row:Option<(Uuid,String,String,i64,i64,bool,bool)>=sqlx::query_as("SELECT c.id,c.user_id,c.track,c.epoch,c.after_seq,c.consumed,c.expires_at>now() FROM interpret_connections c JOIN interpret_participants p ON p.id=c.participant_id JOIN interpret_sessions s ON s.id=c.session_id WHERE c.ticket_hash=$1 AND c.session_id=$2 AND p.active AND p.epoch=c.epoch AND s.deleted_at IS NULL AND s.expires_at>now() AND s.assistance_state NOT IN ('human','ending') AND (c.user_id NOT LIKE 'guest:%' OR EXISTS(SELECT 1 FROM interpret_guests g WHERE g.principal_id=c.user_id AND g.session_id=c.session_id AND g.participant_id=c.participant_id AND g.revoked_at IS NULL AND g.expires_at>clock_timestamp())) FOR UPDATE OF c").bind(hash(ticket.as_bytes())).bind(sid).fetch_optional(&mut *tx).await?;
    let (cid, user, track, epoch, after, used, fresh) =
        row.ok_or_else(|| Error::new(401, "unauthorized", "Invalid track ticket."))?;
    if used {
        return Err(Error::new(
            401,
            "ticket-used",
            "This ticket was already used.",
        ));
    }
    if !fresh {
        return Err(Error::new(
            401,
            "ticket-expired",
            "Request a new connection ticket.",
        ));
    }
    sqlx::query("UPDATE interpret_connections SET consumed=true,active_until=now()+interval '10 minutes' WHERE id=$1").bind(cid).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok((cid, user, track, epoch, after))
}
async fn serve(mut ws: WebSocket, state: Arc<ApiState>, sid: Uuid) {
    let auth = authenticated(&mut ws, &state.db, sid).await;
    let (cid, user, track, epoch, mut after) = match auth {
        Ok(v) => v,
        Err(e) => {
            let _ = send(&mut ws, json!({"type":"error","error":e.value()})).await;
            let _ = ws
                .send(Message::Close(Some(axum::extract::ws::CloseFrame {
                    code: 1008,
                    reason: "Track authentication failed".into(),
                })))
                .await;
            return;
        }
    };
    let outcome = run(
        &mut ws, &state.db, sid, cid, &user, &track, epoch, &mut after,
    )
    .await;
    let close_code = outcome
        .as_ref()
        .err()
        .map(|e| match e.status {
            401 | 403 => 1008,
            409 => 1000,
            429 => 1013,
            _ => 1002,
        })
        .unwrap_or(1000);
    if let Err(e) = outcome {
        let v = ephemeral(
            &state.db,
            sid,
            &track,
            epoch,
            json!({"type":"error","error":e.value()}),
        )
        .await;
        if let Ok(v) = v {
            let _ = send(&mut ws, v).await;
        }
    }
    let _ = sqlx::query("UPDATE interpret_connections SET active_until=now() WHERE id=$1")
        .bind(cid)
        .execute(&state.db)
        .await;
    let _ = ws
        .send(Message::Close(Some(axum::extract::ws::CloseFrame {
            code: close_code,
            reason: "Interpret track ended".into(),
        })))
        .await;
}
async fn run(
    ws: &mut WebSocket,
    db: &PgPool,
    sid: Uuid,
    cid: Uuid,
    user: &str,
    track: &str,
    epoch: i64,
    after: &mut i64,
) -> Result<()> {
    let session = store::session(db, sid, user).await?;
    // An invited guest joins live. Prior participants' captions must not
    // be replayed even when a new client asks for history from sequence 0.
    if user.starts_with(super::guest::GUEST_PRINCIPAL_PREFIX) {
        *after = session["lastSeq"].as_i64().ok_or_else(missing)?;
    }
    send(ws, confirmation(sid, track, epoch, *after, session.clone())).await?;
    // Initial replay is durable only. Ephemeral chunks before this connection
    // are recovered through cached audio, never replayed as fresh speech.
    let snapshot = session["lastSeq"].as_i64().unwrap_or(0);
    loop {
        let rows = catchup_rows(db, sid, *after, snapshot).await?;
        let more = rows.len() > 200;
        let page = json!({"items":rows.into_iter().take(200).collect::<Vec<_>>(),"nextCursor":if more{Some("more")}else{None}});
        let items = page["items"]
            .as_array()
            .ok_or_else(|| bad("Invalid replay page."))?;
        if items.is_empty() {
            break;
        }
        for event in items {
            *after = event["seq"].as_i64().unwrap_or(*after);
            send(ws, event.clone()).await?;
        }
        if page["nextCursor"].is_null() {
            break;
        }
    }
    *after = (*after).max(snapshot);
    let mut capture: Option<Capture> = None;
    let mut interval = tokio::time::interval(Duration::from_millis(200));
    let started = tokio::time::Instant::now();
    let mut window = tokio::time::Instant::now();
    let mut messages = 0u32;
    loop {
        tokio::select! {
         _=interval.tick()=>{
          if started.elapsed()>Duration::from_secs(600){return Ok(())}
          poll_events(ws,db,sid,cid,epoch,after,&mut capture).await?;
         }
         msg=ws.recv()=>{
          let msg=match msg{Some(Ok(m))=>m,Some(Err(_))|None=>return Ok(())};
          if matches!(msg,Message::Close(_)){return Ok(())}if matches!(msg,Message::Ping(_)|Message::Pong(_)){continue}
          if window.elapsed()>Duration::from_secs(1){window=tokio::time::Instant::now();messages=0;}messages+=1;if messages>20{return Err(Error::new(429,"provider-rate-limited","Track message rate exceeded."))}
             let event:ClientEvent=serde_json::from_str(msg.to_text().map_err(|_|bad("Track audio must use JSON frames."))?)?;
          handle_event(ws,db,sid,cid,user,track,epoch,&mut capture,event).await?;
         }
        }
    }
}
async fn process_capture(
    db: PgPool,
    p: Policy,
    sid: Uuid,
    _owner: String,
    track: String,
    epoch: i64,
    utterance: Uuid,
    job: Uuid,
    language: String,
    mut rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
) {
    static LIVE: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    let permit = LIVE
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
        .clone()
        .try_acquire_owned();
    let result = async {
        let _permit = permit.map_err(|_| {
            Error::new(
                429,
                "provider-rate-limited",
                "Too many live speech sessions.",
            )
        })?;
        worker::dispatch(&db, job).await?;
        let b = if language == "om" {
            providers::live_asr(&p, job, rx, &db, sid, &track, epoch, utterance).await?
        } else {
            let mut pcm = Vec::new();
            while let Some(chunk) = rx.recv().await {
                if pcm.len() + chunk.len() > 960000 {
                    return Err(bad("Audio is too long."));
                }
                pcm.extend(chunk);
            }
            providers::stt(&p, job, &language, &super::media::make_wav(&pcm)).await?
        };
        worker::complete(&db, job, b).await
    };
    match tokio::time::timeout(Duration::from_secs(90), result).await {
        Ok(Ok(v)) => {
            let _=store::emit(&db,sid,Some(&track),Some(epoch),json!({"type":"transcript.final","utteranceId":utterance,"text":v["text"],"language":language,"timing":"segment","startMs":0,"endMs":v["durationMs"]})).await;
        }
        failure => {
            let e = match failure {
                Ok(Err(e)) => e,
                _ => providers::network(),
            };
            let _ = worker::uncertain(&db, job, &e).await;
            let _ = store::emit(
                &db,
                sid,
                Some(&track),
                Some(epoch),
                json!({"type":"error","error":e.value()}),
            )
            .await;
        }
    }
}

async fn handle_event(
    ws: &mut WebSocket,
    db: &PgPool,
    sid: Uuid,
    cid: Uuid,
    user: &str,
    track: &str,
    epoch: i64,
    capture: &mut Option<Capture>,
    event: ClientEvent,
) -> Result<()> {
    match event {
        ClientEvent::Ping => {
            send(
                ws,
                ephemeral(db, sid, track, epoch, json!({"type":"pong"})).await?,
            )
            .await?
        }
        ClientEvent::Authenticate { .. } => return Err(bad("Track is already authenticated.")),
        ClientEvent::Start {
            utterance,
            epoch: incoming,
        } => {
            if incoming != epoch || capture.is_some() {
                return Err(Error::new(
                    409,
                    "track-in-use",
                    "Finish the current utterance first.",
                ));
            }
            let (owner, session) = store::access(db, sid, user).await?;
            let p = Policy::load()?.scoped(&owner);
            let pending:i64=sqlx::query_scalar("SELECT count(*) FROM interpret_provider_jobs WHERE session_id=$1 AND track=$2 AND kind='stt' AND state IN ('prepared','dispatched','outcome_unknown')").bind(sid).bind(track).fetch_one(db).await?;
            if pending >= 2 {
                return Err(Error::new(
                    409,
                    "operation-in-progress",
                    "Wait for this track's pending speech.",
                ));
            }

            let language = session["tracks"]
                .as_array()
                .and_then(|a| a.iter().find(|t| t["track"] == track))
                .and_then(|t| t["sourceLanguage"].as_str())
                .ok_or_else(|| bad("Missing track language."))?
                .to_string();
            p.require(&language, "stt")?;
            let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM interpret_provider_jobs WHERE session_id=$1 AND request->>'utteranceId'=$2)").bind(sid).bind(utterance.to_string()).fetch_one(db).await?;
            if duplicate {
                return Err(Error::new(
                    409,
                    "idempotency-conflict",
                    "Recover the original utterance instead of resending it.",
                ));
            }
            let job = worker::prepare(
                db,
                &p,
                &owner,
                sid,
                None,
                track,
                epoch,
                "stt",
                &language,
                &format!("live-{utterance}"),
                json!({"durationMs":30000,"utteranceId":utterance}),
            )
            .await?;
            let (tx, rx) = tokio::sync::mpsc::channel(10);
            let db = db.clone();
            let track = track.to_string();
            tokio::spawn(async move {
                process_capture(
                    db, p, sid, owner, track, epoch, utterance, job, language, rx,
                )
                .await;
            });
            *capture = Some(Capture {
                utterance,
                job,
                tx: Some(tx),
                hashes: Vec::new(),
                bytes: 0,
                last_at: None,
                started: tokio::time::Instant::now(),
            });
        }
        ClientEvent::Append {
            utterance,
            epoch: incoming,
            seq,
            at,
            pcm16,
        } => {
            let c = capture
                .as_mut()
                .filter(|c| c.utterance == utterance && incoming == epoch)
                .ok_or_else(|| bad("Start this utterance before sending audio."))?;
            let b = super::media::base64_decode(&pcm16, 6400)?;
            if b.is_empty() || b.len() % 2 != 0 {
                return Err(bad("Invalid PCM16 frame."));
            }
            let digest = hash(&b);
            if let Some(old) = c.hashes.get(seq as usize) {
                if old != &digest {
                    return Err(Error::new(
                        409,
                        "idempotency-conflict",
                        "Audio sequence changed bytes.",
                    ));
                }
            } else {
                if seq != c.hashes.len() as u64 || c.last_at.map(|t| at < t).unwrap_or(false) {
                    return Err(Error::new(
                        409,
                        "audio-sequence-gap",
                        "Audio frames arrived out of order.",
                    ));
                }
                if c.bytes + b.len() > 960000 {
                    return Err(bad("Utterance exceeds 30 seconds."));
                }
                c.tx.as_ref()
                    .ok_or_else(|| bad("Utterance already finished."))?
                    .try_send(b.clone())
                    .map_err(|_| {
                        Error::new(
                            429,
                            "provider-rate-limited",
                            "Audio backpressure: stop capture and recover this utterance.",
                        )
                    })?;
                c.hashes.push(digest);
                c.bytes += b.len();
                c.last_at = Some(at);
            }
            send(
                ws,
                ephemeral(
                    db,
                    sid,
                    track,
                    epoch,
                    json!({"type":"audio.ack","utteranceId":utterance,"chunkSeq":seq}),
                )
                .await?,
            )
            .await?;
        }
        ClientEvent::Finish {
            utterance,
            epoch: incoming,
            last,
        } => {
            let c = capture
                .as_ref()
                .filter(|c| c.utterance == utterance && incoming == epoch)
                .ok_or_else(|| bad("No matching utterance."))?;
            if c.hashes.is_empty() || last + 1 != c.hashes.len() as u64 {
                return Err(Error::new(
                    409,
                    "audio-sequence-gap",
                    "Finish must identify the last accepted audio frame.",
                ));
            }
            capture.take();
        }
        ClientEvent::Interrupt {
            turn,
            epoch: incoming,
        } => {
            if incoming != epoch {
                return Err(bad("Invalid track epoch."));
            }
            interrupt_frame(db, sid, cid, user, track, epoch, turn).await?;
        }
    }
    Ok(())
}

async fn poll_events(
    ws: &mut WebSocket,
    db: &PgPool,
    sid: Uuid,
    cid: Uuid,
    epoch: i64,
    after: &mut i64,
    capture: &mut Option<Capture>,
) -> Result<()> {
    // Two separate answers: is this caller still allowed to read the session at
    // all (`valid`), and may AI audio keep flowing (`ai`)? A human handoff
    // invalidates the connection's lease in the same transaction that writes the
    // session.updated event, so without this split the client would only ever see
    // "revoked" and never learn that an interpreter joined. An authorized caller
    // first receives the pending events (including that update), then the stream
    // closes; a caller who lost access receives nothing more.
    let (valid, ai):(bool,bool)=sqlx::query_as("SELECT EXISTS(SELECT 1 FROM interpret_connections c JOIN interpret_participants p ON p.id=c.participant_id JOIN interpret_sessions s ON s.id=c.session_id WHERE c.id=$1 AND p.active AND s.deleted_at IS NULL AND s.expires_at>now() AND NOT EXISTS(SELECT 1 FROM users u WHERE u.id=c.user_id AND u.status='inactive') AND NOT EXISTS(SELECT 1 FROM interpret_agency_sessions a WHERE a.session_id=s.id AND (a.controller_user_id=c.user_id OR a.sponsor_user_id=c.user_id) AND NOT EXISTS(SELECT 1 FROM interpret_agency_staff f WHERE f.org_id=a.org_id AND f.user_id=c.user_id AND f.active)) AND (c.user_id NOT LIKE 'guest:%' OR EXISTS(SELECT 1 FROM interpret_guests g WHERE g.principal_id=c.user_id AND g.session_id=c.session_id AND g.participant_id=c.participant_id AND g.revoked_at IS NULL AND g.expires_at>clock_timestamp()))), EXISTS(SELECT 1 FROM interpret_connections c JOIN interpret_participants p ON p.id=c.participant_id JOIN interpret_sessions s ON s.id=c.session_id WHERE c.id=$1 AND c.active_until>now() AND p.epoch=$2 AND s.assistance_state NOT IN ('human','ending'))").bind(cid).bind(epoch).fetch_one(db).await?;
    if !valid {
        return Err(Error::new(
            403,
            "forbidden",
            "This track has been revoked or replaced.",
        ));
    }
    let items: Vec<Value> = sqlx::query_scalar(
        "SELECT data FROM interpret_events WHERE session_id=$1 AND seq>$2 ORDER BY seq LIMIT 200",
    )
    .bind(sid)
    .bind(*after)
    .fetch_all(db)
    .await?;
    for event in items {
        *after = event["seq"].as_i64().unwrap_or(*after);
        send(ws, event).await?;
    }
    if !ai {
        // Stop any capture in progress; the client already has the update that
        // says why (human handoff) or a newer connection replaced this one.
        capture.take();
        return Err(Error::new(
            409,
            "operation-in-progress",
            "AI interpretation is paused for this track.",
        ));
    }
    if capture
        .as_ref()
        .map(|c| c.started.elapsed() > Duration::from_secs(30))
        .unwrap_or(false)
    {
        capture.take();
    }
    Ok(())
}

/// Connection confirmation is not an acknowledgement of unseen history. The
/// envelope repeats the requested cursor; only subsequent replay advances it.
pub(super) fn confirmation(
    sid: Uuid,
    track: &str,
    epoch: i64,
    after: i64,
    session: Value,
) -> Value {
    json!({"version":1,"sessionId":sid,"seq":after,"at":now(),"track":track,"epoch":epoch,"durable":false,"body":{"type":"session.updated","session":session}})
}

pub(super) async fn interrupt_frame(
    db: &PgPool,
    sid: Uuid,
    cid: Uuid,
    user: &str,
    track: &str,
    epoch: i64,
    turn: Uuid,
) -> Result<()> {
    let mut tx = db.begin().await?;
    store::lock_session(&mut tx, sid, true).await?;
    let changed=sqlx::query("UPDATE interpret_turns t SET interrupted=true WHERE t.id=$1 AND t.session_id=$2 AND t.track=$3 AND t.epoch=$4 AND EXISTS(SELECT 1 FROM interpret_connections c JOIN interpret_participants p ON p.id=c.participant_id WHERE c.id=$5 AND c.session_id=$2 AND c.user_id=$6 AND c.track=$3 AND c.epoch=$4 AND c.active_until>now() AND p.active AND p.user_id=$6 AND p.epoch=$4)").bind(turn).bind(sid).bind(track).bind(epoch).bind(cid).bind(user).execute(&mut *tx).await?.rows_affected();
    if changed == 0 {
        return Err(Error::new(
            403,
            "forbidden",
            "This connection cannot interrupt that turn.",
        ));
    }
    let mut data: Value = sqlx::query_scalar("SELECT data FROM interpret_turns WHERE id=$1")
        .bind(turn)
        .fetch_one(&mut *tx)
        .await?;
    data["status"] = json!("interrupted");
    if data.get("result").is_some() {
        data["result"]["speech"] = json!({"state":"interrupted"})
    }
    sqlx::query("UPDATE interpret_turns SET data=$2 WHERE id=$1")
        .bind(turn)
        .bind(&data)
        .execute(&mut *tx)
        .await?;
    store::event(
        &mut tx,
        sid,
        Some(track),
        Some(epoch),
        json!({"type":"turn.updated","turn":data}),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// One immutable high-water mark separates durable catch-up from live events;
/// post-boundary audio and durable updates are both left for the live phase.
pub(super) async fn catchup_rows(
    db: &PgPool,
    sid: Uuid,
    after: i64,
    through: i64,
) -> Result<Vec<Value>> {
    sqlx::query_scalar("SELECT data FROM interpret_events WHERE session_id=$1 AND seq>$2 AND seq<=$3 AND data->>'durable'='true' ORDER BY seq LIMIT 201").bind(sid).bind(after).bind(through).fetch_all(db).await.map_err(Into::into)
}
