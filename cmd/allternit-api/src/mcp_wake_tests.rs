//! The C5 wake pipeline against a real (in-memory) runtime database, a fake
//! clock (explicit milliseconds) and a fake model edge for triage.

use super::*;

/// 2026-05-28 20:26:40 UTC: 21 windows later is still the same UTC day.
const T0: i64 = 1_780_000_000_000;

fn db() -> DbHandle {
    DbHandle::new_memory().unwrap()
}

fn offer_for(watch: &str, owner: &str, line: &str) -> Offer {
    Offer {
        watch_id: watch.into(),
        owner: owner.into(),
        session_id: "sess-watched".into(),
        bot_id: "bot-1".into(),
        event: "email.received".into(),
        server_name: "Mail".into(),
        instruction: None,
        when_json: None,
        digest_window_seconds: 0,
        line: line.into(),
        event_id: Some(format!("ev-{line}")),
        event_body: json!({ "eventId": format!("ev-{line}"), "data": { "message": line } }),
    }
}

fn turns(f: Vec<Flushed>) -> Vec<WakeTurn> {
    f.into_iter()
        .filter_map(|x| match x {
            Flushed::Turn(t) => Some(t),
            Flushed::Stopped { .. } => None,
        })
        .collect()
}

/// The model edge: returns a canned reply (or none, like a failed call).
struct FakeModel(Option<&'static str>);

#[async_trait]
impl TriageModel for FakeModel {
    async fn complete(&self, _prompt: &str, _system: &str, _schema: &Value) -> Option<String> {
        self.0.map(String::from)
    }
}

#[tokio::test]
async fn five_events_in_one_window_make_one_turn_with_five_lines() {
    let db = db();
    let c = db.connect().unwrap();
    // No small lane: every event batches (decision A).
    let t = triage(None, "u5", "email.received", "Mail", "x", None).await;
    assert_eq!(t, Triage::Batch);
    for (i, line) in ["one", "two", "three", "four", "five"].iter().enumerate() {
        offer(&c, &offer_for("w5", "u5", line), t, T0 + i as i64 * 1000).unwrap();
    }
    assert!(turns(flush(&c, T0 + BATCH_WINDOW_MS - 1).unwrap()).is_empty(), "nothing before the window ends");
    let woke = turns(flush(&c, T0 + BATCH_WINDOW_MS).unwrap());
    assert_eq!(woke.len(), 1, "one turn for the whole window");
    let text = &woke[0].text;
    assert!(text.starts_with("5 email.received events from Mail:"), "{text}");
    for line in ["one", "two", "three", "four", "five"] {
        assert!(text.contains(&format!("\n- {line}")), "{text}");
    }
    assert!(!text.contains("more"), "all five lines fit");
    assert!(text.contains(UNTRUSTED), "the untrusted-data sentence stays");
    assert!(turns(flush(&c, T0 + 10 * BATCH_WINDOW_MS).unwrap()).is_empty(), "the batch is gone once woken");
}

#[tokio::test]
async fn a_wake_carries_ten_lines_then_and_n_more() {
    let db = db();
    let c = db.connect().unwrap();
    for i in 0..13 {
        offer(&c, &offer_for("w13", "u13", &format!("l{i}")), Triage::Batch, T0 + i).unwrap();
    }
    let text = turns(flush(&c, T0 + BATCH_WINDOW_MS).unwrap()).remove(0).text;
    assert!(text.contains("\n- l9") && !text.contains("\n- l10"), "{text}");
    assert!(text.contains("\nand 3 more"), "{text}");
}

#[tokio::test]
async fn own_events_are_dropped() {
    let db = db();
    let c = db.connect().unwrap();
    // The marker, any automation's output, and an event about the watched chat.
    for data in [json!({ "own": true }), json!({ "automationRuleId": "r1" }), json!({ "sessionId": "sess-watched" })] {
        let mut o = offer_for("w-own", "u-own", "loop");
        o.event_body = json!({ "eventId": "e", "data": data });
        assert_eq!(intake(&db, o).await, None);
    }
    // An event about a chat a wake ran in during the last hour (P2: written as data.own at ingest).
    offer(&c, &offer_for("w-other", "u-own", "first"), Triage::Act, T0).unwrap();
    let woke = turns(flush(&c, T0).unwrap());
    assert_eq!(woke.len(), 1);
    let mut echoed = json!({ "eventId": "e2", "data": { "threadId": "sess-watched", "text": "bot replied" } });
    assert!(mark_own(&c, "u-own", &mut echoed, T0 + 5_000).unwrap());
    assert_eq!(echoed["data"]["own"], true);
    let mut by_id = json!({ "data": { "wakeId": woke[0].id } });
    assert!(mark_own(&c, "u-own", &mut by_id, T0 + 5_000).unwrap());
    // Someone else's event, and an old session, are not ours.
    let mut foreign = json!({ "data": { "sessionId": "sess-watched" } });
    assert!(!mark_own(&c, "u-stranger", &mut foreign, T0 + 5_000).unwrap());
    assert!(!mark_own(&c, "u-own", &mut json!({ "data": { "sessionId": "sess-watched" } }), T0 + 2 * 60 * 60 * 1000).unwrap());
    assert_eq!(next_due(&c).unwrap(), None, "nothing queued for the own events");
}

#[tokio::test]
async fn the_budget_stops_wake_21() {
    let db = db();
    let c = db.connect().unwrap();
    let mut woke = 0;
    let mut stopped = Vec::new();
    for i in 0..21 {
        let at = T0 + i * BATCH_WINDOW_MS;
        offer(&c, &offer_for("w21", "u21", &format!("e{i}")), Triage::Act, at).unwrap();
        for f in flush(&c, at).unwrap() {
            match f {
                Flushed::Turn(_) => woke += 1,
                Flushed::Stopped { reason, .. } => stopped.push((i, reason)),
            }
        }
    }
    assert_eq!(woke, 20);
    assert_eq!(stopped, vec![(20, "This watch reached its wakes for today")]);
    assert_eq!(budget_reached(&c, "u21", "w21", T0 + 21 * BATCH_WINDOW_MS).unwrap(), Some("This watch reached its wakes for today"));
    // The next UTC day starts fresh.
    assert_eq!(budget_reached(&c, "u21", "w21", T0 + 86_400_000).unwrap(), None);
    // The limit is editable.
    set_watch_limit(&c, "w21", 25).unwrap();
    assert_eq!(budget_reached(&c, "u21", "w21", T0 + 21 * BATCH_WINDOW_MS).unwrap(), None);
}

#[tokio::test]
async fn spending_stops_wakes_at_one_dollar() {
    let db = db();
    let c = db.connect().unwrap();
    offer(&c, &offer_for("w-spend", "u-spend", "a"), Triage::Act, T0).unwrap();
    let t = turns(flush(&c, T0).unwrap()).remove(0);
    c.execute(
        "INSERT INTO llm_usage_events(id, status, cost_microdollars, gizzi_session_id, created_at) VALUES('use-1', 'ok', 1000000, 'sess-watched', ?1)",
        params![t.started_at],
    )
    .unwrap();
    assert_eq!(finish(&c, &t, None, T0 + 30_000).unwrap(), 1_000_000);
    offer(&c, &offer_for("w-spend", "u-spend", "b"), Triage::Act, T0 + BATCH_WINDOW_MS).unwrap();
    match flush(&c, T0 + BATCH_WINDOW_MS).unwrap().remove(0) {
        Flushed::Stopped { reason, .. } => assert_eq!(reason, "Event wakes reached today's spending limit"),
        Flushed::Turn(_) => panic!("spend limit must stop the wake"),
    }
}

#[tokio::test]
async fn a_failed_triage_batches() {
    assert_eq!(triage(Some(&FakeModel(None)), "u", "e", "s", "l", None).await, Triage::Batch, "the call failed");
    assert_eq!(triage(Some(&FakeModel(Some("I think you should act"))), "u", "e", "s", "l", None).await, Triage::Batch, "unreadable reply");
    assert_eq!(triage(Some(&FakeModel(Some(r#"{"decision":"run tools"}"#))), "u", "e", "s", "l", None).await, Triage::Batch, "unknown decision");
    assert_eq!(triage(Some(&FakeModel(Some(r#"{"decision":"act"}"#))), "u", "e", "s", "l", None).await, Triage::Act);
    assert_eq!(triage(Some(&FakeModel(Some("```json\n{\"decision\": \"drop\"}\n```"))), "u", "e", "s", "l", None).await, Triage::Drop);
    // A batched event waits for the window; a dropped one queues nothing.
    let db = db();
    let c = db.connect().unwrap();
    assert_eq!(offer(&c, &offer_for("w-t", "u-t", "x"), Triage::Drop, T0).unwrap(), None);
    assert_eq!(offer(&c, &offer_for("w-t", "u-t", "y"), Triage::Batch, T0).unwrap(), Some(T0 + BATCH_WINDOW_MS));
}

#[tokio::test]
async fn act_wakes_now_but_never_twice_in_one_window() {
    let db = db();
    let c = db.connect().unwrap();
    assert_eq!(offer(&c, &offer_for("w-act", "u-act", "urgent"), Triage::Act, T0).unwrap(), Some(T0));
    assert_eq!(turns(flush(&c, T0).unwrap()).len(), 1);
    // Another urgent event 10 s later waits for the window to close.
    assert_eq!(offer(&c, &offer_for("w-act", "u-act", "again"), Triage::Act, T0 + 10_000).unwrap(), Some(T0 + BATCH_WINDOW_MS));
    assert!(turns(flush(&c, T0 + 30_000).unwrap()).is_empty());
    assert_eq!(turns(flush(&c, T0 + BATCH_WINDOW_MS).unwrap()).len(), 1);
}

#[tokio::test]
async fn a_woken_turn_runs_with_permissions_set_to_ask() {
    let db = db();
    let c = db.connect().unwrap();
    offer(&c, &offer_for("w-ask", "u-ask", "hi"), Triage::Act, T0).unwrap();
    let t = turns(flush(&c, T0).unwrap()).remove(0);
    let meta = turn_metadata(&t);
    // gizzi maps toolAccess "on_demand" to its asking mode for this turn only.
    assert_eq!(meta["tools"]["toolAccess"], "on_demand");
    assert!(meta.get("automation_run").is_none(), "not unattended: questions wait for the person");
    assert_eq!(meta["mcp_wake"]["id"], json!(t.id), "the wake origin rides on the turn");
}

#[tokio::test]
async fn an_event_failing_the_watch_when_is_dropped_before_any_wake() {
    let db = db();
    let when = json!([{ "path": "priority", "op": "eq", "value": "high" }]).to_string();
    let mut low = offer_for("w-when", "u-when", "low one");
    low.when_json = Some(when.clone());
    low.event_body = json!({ "eventId": "e-low", "data": { "priority": "low", "message": "low one" } });
    assert_eq!(intake(&db, low).await, None, "the filter stops it");
    {
        let c = db.connect().unwrap();
        assert_eq!(next_due(&c).unwrap(), None, "nothing was queued, so no wake");
    }
    let mut high = offer_for("w-when", "u-when", "high one");
    high.when_json = Some(when);
    high.event_body = json!({ "eventId": "e-high", "data": { "priority": "high", "message": "high one" } });
    assert!(intake(&db, high).await.is_some());
    let c = db.connect().unwrap();
    assert!(next_due(&c).unwrap().is_some(), "the passing event is queued");
}

#[tokio::test]
async fn a_digest_window_batches_a_watch_into_one_turn_per_window() {
    let db = db();
    let c = db.connect().unwrap();
    for (i, line) in ["a", "b", "c"].iter().enumerate() {
        let mut o = offer_for("w-digest", "u-digest", line);
        o.digest_window_seconds = 300;
        // Even an urgent event does not cut the digest short.
        offer(&c, &o, Triage::Act, T0 + i as i64 * 100_000).unwrap();
    }
    assert!(turns(flush(&c, T0 + BATCH_WINDOW_MS).unwrap()).is_empty(), "the 60 s batch does not apply");
    assert!(turns(flush(&c, T0 + 299_999).unwrap()).is_empty(), "nothing before the window ends");
    let woke = turns(flush(&c, T0 + 300_000).unwrap());
    assert_eq!(woke.len(), 1, "one turn for the window");
    assert!(woke[0].text.starts_with("3 email.received events from Mail:"), "{}", woke[0].text);
}
