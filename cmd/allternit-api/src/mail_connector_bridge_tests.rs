//! Synthetic data only: no test here reaches a mail provider or the sidecar.

use super::*;
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;

const USER: &str = "ann";

struct World {
    state: Arc<AppState>,
    _temp: tempfile::TempDir,
}

impl World {
    /// Ann has two Gmail accounts (work is the default); Bob has one.
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = crate::test_helpers::app_state(temp.path()).await;
        let conn = state.db.connect().unwrap();
        for (id, user, key, default) in [
            ("c-work", USER, "work@example.invalid", 1),
            ("c-home", USER, "home@example.invalid", 0),
            ("c-bob", "bob", "bob@example.invalid", 1),
        ] {
            conn.execute(
                "INSERT INTO connector_connections (id, connector_id, user_id, auth_type, status, account, account_key, is_default, backend, metadata)
                 VALUES (?1, 'gmail', ?2, 'oauth2', 'connected', ?3, ?3, ?4, 'open_connector', json_object('connection_name', ?2 || ':' || ?1))",
                params![id, user, key, default],
            )
            .unwrap();
        }
        World { state, _temp: temp }
    }

    fn conn(&self) -> Connection {
        self.state.db.connect().unwrap()
    }

    fn account(&self, id: &str) -> Account {
        let pick = Pick { connection_id: Some(id.into()), ..Pick::default() };
        resolve_account(&self.conn(), USER, "gmail", &pick).unwrap().unwrap()
    }

    fn gate(&self, actor: &Actor, account: &str, action: &str, args: &Value, approvals: &[String]) -> Verdict {
        self.gate_with(actor, account, action, args, None, approvals)
    }

    fn gate_draft(&self, actor: &Actor, account: &str, action: &str, args: &Value, draft: Option<&Value>, approvals: &[String]) -> Verdict {
        self.gate_with(actor, account, action, args, draft.cloned().map(Resolved::Draft), approvals)
    }

    /// A reply to m1 that the provider resolved to `to`.
    fn gate_reply(&self, actor: &Actor, to: &Value, approvals: &[String]) -> Verdict {
        let args = json!({ "threadId": "t1", "body": "Yes" });
        self.gate_with(actor, "c-work", "reply_to_thread", &args, Some(Resolved::Reply(to.clone())), approvals)
    }

    fn gate_with(&self, actor: &Actor, account: &str, action: &str, args: &Value, resolved: Option<Resolved>, approvals: &[String]) -> Verdict {
        let account = self.account(account);
        let class = classify("gmail", action, args, None);
        let shown = shown_args("gmail", args).unwrap();
        gate_mail_call(&self.conn(), &MailCall { actor, account: &account, action, class, args, shown: &shown, resolved: resolved.as_ref(), approval_ids: approvals }).unwrap()
    }

    /// `POST /cowork/approvals`, the one place an ask is decided.
    async fn decide(&self, user: &str, header: Option<(&str, String)>, id: &str, decision: &str) -> StatusCode {
        self.decide_body(user, header, id, decision).await.0
    }

    async fn decide_body(&self, user: &str, header: Option<(&str, String)>, id: &str, decision: &str) -> (StatusCode, Value) {
        let app = crate::cowork_routes::cowork_router().layer(Extension(auth(user))).with_state(self.state.clone());
        let mut req = Request::post("/cowork/approvals").header("content-type", "application/json").header("x-allternit-user-id", user);
        if let Some((name, value)) = header {
            req = req.header(name, value);
        }
        let body = json!({ "actionId": id, "decision": decision }).to_string();
        let res = app.oneshot(req.body(Body::from(body)).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn proof(&self, user: &str) -> String {
        crate::auth::test_clerk_token(&self.state.jwks, &self.state.auth_config.clerk_issuer, user, 60).await
    }

    async fn approve(&self, id: &str) {
        let proof = self.proof(USER).await;
        assert_eq!(self.decide(USER, Some((crate::subscription_routes::HUMAN_PROOF_HEADER, proof)), id, "approved").await, StatusCode::OK);
    }

    async fn asks_route(&self, method: &str, path: &str, user: &str, person: bool, body: Value) -> (StatusCode, Value) {
        let app = crate::connector_routes::connector_router().with_state(self.state.clone());
        let mut req = Request::builder().method(method).uri(path).header("content-type", "application/json").header("x-allternit-user-id", user);
        if person {
            req = req.header(crate::subscription_routes::HUMAN_PROOF_HEADER, self.proof(user).await);
        }
        let res = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn close(&self, user: &str, person: bool, id: &str) -> (StatusCode, Value) {
        self.asks_route("POST", &format!("/connectors/mail-asks/{id}/close"), user, person, json!({ "as": "sent_by_person" })).await
    }

    fn content(&self, id: &str) -> Value {
        let text: String = self.conn().query_row("SELECT content FROM cowork_approvals WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    async fn set_level(&self, conn_id: &str, level: &str, person: bool) -> (StatusCode, Value) {
        let app = crate::connector_routes::connector_router().with_state(self.state.clone());
        let mut req = Request::put(format!("/connectors/gmail/accounts/{conn_id}/access"))
            .header("content-type", "application/json")
            .header("x-allternit-user-id", USER);
        if person {
            req = req.header(crate::subscription_routes::HUMAN_PROOF_HEADER, self.proof(USER).await);
        }
        let res = app.oneshot(req.body(Body::from(json!({ "level": level }).to_string())).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }
}

fn auth(user: &str) -> crate::auth::AuthUser {
    crate::auth::AuthUser {
        user_id: user.into(),
        email: None,
        name: None,
        avatar_url: None,
        tenant_id: None,
        organization_id: None,
        organization_role: None,
        organization_slug: None,
    }
}

fn app(person: bool) -> Actor {
    Actor { user_id: USER.into(), surface: Surface::App, person, bot_id: None }
}

fn agent() -> Actor {
    Actor { user_id: USER.into(), surface: Surface::Agent, person: false, bot_id: None }
}

fn mail(body: &str) -> Value {
    json!({ "to": "cleo@example.invalid", "subject": "Lunch", "body": body })
}

fn asked(verdict: Verdict) -> String {
    match verdict {
        Verdict::Refuse(r) if r.code == "approval_required" => r.asks[0].id.clone(),
        other => panic!("expected an ask, got {other:?}"),
    }
}

fn refused(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Refuse(r) => r.code,
        Verdict::Allow(_) => panic!("expected a refusal"),
    }
}

fn allowed(verdict: Verdict) -> bool {
    matches!(verdict, Verdict::Allow(_))
}

#[test]
fn an_action_the_server_does_not_know_is_a_send() {
    let none = Value::Null;
    assert_eq!(classify("gmail", "fetch_emails", &none, None), Class::Read);
    assert_eq!(classify("gmail", "batch_modify_messages", &none, None), Class::Reversible);
    for action in ["send_email", "send_draft", "delete_draft", "create_filter", "update_vacation_settings", "added_next_year"] {
        assert_eq!(classify("gmail", action, &none, None), Class::Send, "{action}");
    }
    // Known for one service says nothing about another.
    assert_eq!(classify("generic_email", "fetch_emails", &none, None), Class::Send);
}

#[test]
fn an_event_with_guests_is_a_send() {
    let alone = json!({ "calendarId": "primary", "event": { "summary": "Focus", "attendees": [] } });
    let guests = json!({ "calendarId": "primary", "event": { "attendees": [{ "email": "cleo@example.invalid" }] } });
    assert_eq!(classify("googlecalendar", "create_event", &alone, None), Class::Reversible);
    assert_eq!(classify("googlecalendar", "create_event", &guests, None), Class::Send);
    // The change names nobody, but the stored event has guests.
    assert_eq!(classify("googlecalendar", "patch_event", &alone, Some(true)), Class::Send);
}

#[tokio::test]
async fn each_level_limits_agents() {
    let w = World::new().await;
    let expect = [
        ("off", ["mail_access_off", "mail_access_off", "mail_access_off"]),
        ("read", ["", "mail_access_read_only", "mail_access_read_only"]),
        ("draft", ["", "", "mail_access_no_send"]),
        ("ask", ["", "", "approval_required"]),
    ];
    for (level, codes) in expect {
        assert_eq!(w.set_level("c-work", level, true).await.0, StatusCode::OK);
        for (action, code) in ["fetch_emails", "create_draft", "send_email"].iter().zip(codes) {
            let verdict = w.gate(&agent(), "c-work", action, &mail("Hi"), &[]);
            if code.is_empty() {
                assert!(allowed(verdict), "{level} {action}");
            } else {
                assert_eq!(refused(verdict), code, "{level} {action}");
            }
        }
    }
    // The other account keeps its own level, and no row means ask.
    assert_eq!(w.set_level("c-work", "off", true).await.0, StatusCode::OK);
    assert!(allowed(w.gate(&agent(), "c-home", "fetch_emails", &json!({}), &[])));
    // Levels are for agents: Ann still reads her own mail in the app.
    assert!(allowed(w.gate(&app(true), "c-work", "fetch_emails", &json!({}), &[])));
}

#[tokio::test]
async fn an_agent_cannot_raise_its_own_level() {
    let w = World::new().await;
    assert_eq!(w.set_level("c-work", "read", false).await.0, StatusCode::OK, "lowering is always allowed");
    let (status, body) = w.set_level("c-work", "ask", false).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::FORBIDDEN, Some("person_required")));
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), "mail_access_read_only");
    assert_eq!(w.set_level("c-work", "ask", true).await.0, StatusCode::OK);
}

#[tokio::test]
async fn another_users_account_is_never_used() {
    let w = World::new().await;
    for pick in [
        Pick { connection_id: Some("c-bob".into()), ..Pick::default() },
        Pick { account: Some("bob@example.invalid".into()), ..Pick::default() },
    ] {
        let refusal = resolve_account(&w.conn(), USER, "gmail", &pick).unwrap().unwrap_err();
        assert_eq!(refusal.code, "account_not_found");
        assert!(!refusal.message.contains("bob"), "{}", refusal.message);
    }
    assert_eq!(w.set_level("c-bob", "off", true).await.0, StatusCode::NOT_FOUND);
    // A bot bound to some other connection falls back to the default account.
    let bound = Pick { bound: Some("c-bob".into()), ..Pick::default() };
    assert_eq!(resolve_account(&w.conn(), USER, "gmail", &bound).unwrap().unwrap().connection_id, "c-work");
}

#[tokio::test]
async fn a_send_runs_once_on_the_persons_approval() {
    let w = World::new().await;
    let id = asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &[]));
    let ids = [id.clone()];
    assert_eq!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &ids)), id, "not approved yet: the same ask, not a new one");
    w.approve(&id).await;

    // Not for other contents, another account, or a request that does not name it.
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Changed"), &ids)), id);
    assert_ne!(asked(w.gate(&app(true), "c-home", "send_email", &mail("Hi"), &ids)), id);
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &[])), id);
    // Nor for an agent, during the app's Undo window.
    assert_ne!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &ids)), id);
    assert_eq!(refused(w.gate(&app(false), "c-work", "send_email", &mail("Hi"), &ids)), "person_required");

    assert!(allowed(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &ids)));
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &ids)), id, "used once");
    let content: String = w.conn().query_row("SELECT content FROM cowork_approvals WHERE id = ?1", [&id], |r| r.get(0)).unwrap();
    assert!(!content.contains("cleo@example.invalid"), "the message is not kept after it is sent: {content}");
}

#[tokio::test]
async fn an_approval_expires_and_undo_takes_it_back() {
    let w = World::new().await;
    let id = asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &[]));
    w.approve(&id).await;
    w.conn()
        .execute("UPDATE cowork_approvals SET decided_at = datetime('now', '-6 minutes') WHERE id = ?1", [&id])
        .unwrap();
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Hi"), &[id.clone()])), id);

    let id = asked(w.gate(&app(true), "c-work", "send_email", &mail("Bye"), &[]));
    w.approve(&id).await;
    assert_eq!(w.decide(USER, None, &id, "rejected").await, StatusCode::OK);
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("Bye"), &[id.clone()])), id);
}

#[tokio::test]
async fn an_agent_cannot_approve_its_own_send() {
    let w = World::new().await;
    let id = asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]));
    let bob = w.proof("bob").await;
    for header in [
        None,
        Some(("authorization", "Bearer allternit_runtime_abc".to_string())),
        Some(("x-allternit-agent-id", "bot-1".to_string())),
        Some((crate::subscription_routes::HUMAN_PROOF_HEADER, "desktop:guess".to_string())),
        Some((crate::subscription_routes::HUMAN_PROOF_HEADER, bob)),
    ] {
        assert_eq!(w.decide(USER, header.clone(), &id, "approved").await, StatusCode::FORBIDDEN, "{header:?}");
    }
    assert_eq!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), id, "still waiting");

    // Ann approves: the agent makes the same call again, and it runs once.
    w.approve(&id).await;
    assert!(allowed(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])));
    // Nobody recorded how it ended, so a repeat could be a second copy.
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), "send_unconfirmed");
}

fn permit(verdict: Verdict) -> Permit {
    match verdict {
        Verdict::Allow(spent) => Permit { alias: String::new(), timeout: FILE_CALL_TIMEOUT, send: true, spent, reply: None },
        other => panic!("expected a permit, got {other:?}"),
    }
}

#[tokio::test]
async fn a_yes_can_be_taken_back_until_it_is_used() {
    let w = World::new().await;
    let send = || w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]);
    let proof = Some((crate::subscription_routes::HUMAN_PROOF_HEADER, w.proof(USER).await));
    let id = asked(send());
    let (status, body) = w.decide_body(USER, None, &id, "approved").await;
    assert_eq!((status, &body["code"]), (StatusCode::FORBIDDEN, &json!("person_required")), "{body}");

    // Unused: a second yes changes nothing, a no takes it back without the proof, and that is final.
    w.approve(&id).await;
    w.approve(&id).await;
    assert_eq!(w.decide(USER, None, &id, "rejected").await, StatusCode::OK);
    assert_eq!(w.decide(USER, None, &id, "rejected").await, StatusCode::OK);
    assert_eq!(refused(send()), "approval_denied");
    let before = w.content(&id);
    let (status, body) = w.decide_body(USER, proof.clone(), &id, "approved").await;
    assert_eq!((status, &body["code"]), (StatusCode::CONFLICT, &json!("ask_closed")), "{body}");
    assert_eq!((&body["decision"], &body["used"]), (&json!("rejected"), &json!(false)));
    assert_eq!(w.content(&id), before);
}

#[tokio::test]
async fn a_no_after_the_send_started_is_told_it_was_used() {
    let w = World::new().await;
    let send = || w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]);
    let id = asked(send());
    w.approve(&id).await;
    // The provider clearly refused: the approval is given back.
    assert!(!permit(send()).settle(&w.state.db, Ended::Refused).await);
    let running = permit(send());
    let (status, body) = w.decide_body(USER, None, &id, "rejected").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!((&body["code"], &body["decision"], &body["used"]), (&json!("ask_closed"), &json!("approved"), &json!(true)));
    let (_, body) = w.close(USER, true, &id).await;
    assert_eq!((&body["code"], &body["used"]), (&json!("ask_closed"), &json!(true)));
    // Refused again, but the person has said no meanwhile.
    assert!(!running.settle(&w.state.db, Ended::Refused).await);
    assert_eq!(refused(send()), "approval_denied");
}

#[tokio::test]
async fn a_send_that_ran_is_not_repeated() {
    let w = World::new().await;
    for (text, ended, unclear, code) in [("Hi", Ended::Done, false, "already_sent"), ("Bye", Ended::Unclear, true, "send_unconfirmed")] {
        let send = || w.gate(&agent(), "c-work", "send_email", &mail(text), &[]);
        w.approve(&asked(send())).await;
        assert_eq!(permit(send()).settle(&w.state.db, ended).await, unclear);
        assert_eq!(refused(send()), code);
    }
}

#[test]
fn only_a_clear_refusal_means_a_send_did_not_go_out() {
    let failed = |status: u16, body: Value, unreachable: bool| {
        Ended::of::<Value>(&Err(sidecar::ProxyError { status, message: format!("open-connector sidecar returned {status}: {body}"), unreachable }))
    };
    assert_eq!(failed(502, Value::Null, true), Ended::Unclear, "timeout or lost connection");
    assert_eq!(failed(500, json!({ "errorCode": "provider_error" }), false), Ended::Unclear);
    assert_eq!(failed(408, Value::Null, false), Ended::Unclear);
    assert_eq!(failed(400, json!({ "errorCode": "invalid_input", "data": { "status": 408 } }), false), Ended::Unclear);
    assert_eq!(failed(400, json!({ "errorCode": "invalid_input", "data": null }), false), Ended::Unclear, "an answer that can't be read");
    assert_eq!(failed(400, json!({ "errorCode": "invalid_input", "data": { "status": 422 } }), false), Ended::Refused);
    assert_eq!(failed(429, json!({ "errorCode": "rate_limited", "data": { "status": 429 } }), false), Ended::Refused);

    let mcp = |answer: Value| Ended::of_mcp(&Ok(answer));
    let tool = |error: Value| json!({ "result": { "isError": true, "structuredContent": { "ok": false, "error": error } } });
    assert_eq!(mcp(json!({ "result": { "structuredContent": { "ok": true } } })), Ended::Done);
    assert_eq!(mcp(tool(json!({ "code": "provider_error" }))), Ended::Unclear);
    assert_eq!(mcp(tool(json!({ "code": "authorization_failed", "details": { "status": 401 } }))), Ended::Refused);
    assert_eq!(mcp(json!({ "error": { "code": -32602 } })), Ended::Refused);
    assert_eq!(mcp(json!({ "error": { "code": -32603 } })), Ended::Unclear);
}

/// Needs you lists the ask without the mail, and can stop it but not approve it.
#[tokio::test]
async fn needs_you_lists_an_agents_mail_for_review_only() {
    let w = World::new().await;
    let id = asked(w.gate(&agent(), "c-work", "send_email", &mail("Private"), &[]));
    asked(w.gate(&app(true), "c-work", "send_email", &mail("Mine"), &[]));
    let items = crate::inbox_needs::collect(&w.conn(), USER, 60).unwrap();
    let mails: Vec<&Value> = items.iter().filter(|i| i["subkind"] == "mail_send").collect();
    assert_eq!(mails.len(), 1, "{items:?}");
    let item = mails[0];
    assert_eq!((&item["id"], &item["kind"], &item["approveInline"]), (&json!(format!("mail:{id}")), &json!("approval"), &json!(false)));
    assert!(!item.to_string().contains("Private") && !item.to_string().contains("cleo@"), "{item}");

    // The team feed has no contents either, and says so.
    let viewer = crate::team_routes::resolve_viewer(&w.conn(), &auth(USER)).unwrap();
    let feed = crate::team_routes::approvals_json(&w.conn(), &viewer, "approver", &Ok(vec![])).unwrap();
    let asks = feed["asks"].as_array().unwrap();
    assert!(asks.len() == 2 && asks.iter().all(|a| a["contentsHidden"] == true), "{feed}");

    let answer = |decision: &'static str, proof: String| {
        let router = crate::inbox_needs::needs_router().layer(Extension(auth(USER))).with_state(w.state.clone());
        let req = Request::post(format!("/inbox/mail:{id}/approve"))
            .header("content-type", "application/json")
            .header(crate::subscription_routes::HUMAN_PROOF_HEADER, proof)
            .body(Body::from(json!({ "decision": decision }).to_string()))
            .unwrap();
        async move { router.oneshot(req).await.unwrap().status() }
    };
    assert_eq!(answer("approve", w.proof(USER).await).await, StatusCode::CONFLICT);
    assert_eq!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Private"), &[])), id, "still waiting");
    assert_eq!(answer("deny", String::new()).await, StatusCode::OK);
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Private"), &[])), "approval_denied");
}

#[tokio::test]
async fn a_declined_send_does_not_ask_again() {
    let w = World::new().await;
    let id = asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]));
    let proof = w.proof(USER).await;
    assert_eq!(w.decide(USER, Some((crate::subscription_routes::HUMAN_PROOF_HEADER, proof)), &id, "rejected").await, StatusCode::OK);
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), "approval_denied");
}

#[tokio::test]
async fn a_draft_changed_after_approval_is_asked_again() {
    let w = World::new().await;
    let args = json!({ "draftId": "d1" });
    let (before, after) = (json!({ "id": "d1", "message": "Hi" }), json!({ "id": "d1", "message": "Wire the money" }));
    let id = asked(w.gate_draft(&agent(), "c-work", "send_draft", &args, Some(&before), &[]));
    w.approve(&id).await;
    assert_ne!(asked(w.gate_draft(&agent(), "c-work", "send_draft", &args, Some(&after), &[])), id);
    assert!(allowed(w.gate_draft(&agent(), "c-work", "send_draft", &args, Some(&before), &[])));
}

#[tokio::test]
async fn a_team_rule_adds_its_approver_and_keeps_the_persons_own() {
    let w = World::new().await;
    team_store::create_rule(
        &w.conn(),
        &team_store::RuleInput {
            org_id: None,
            owner_user_id: USER.into(),
            scope_kind: team_store::ScopeKind::Person,
            scope_ref: Some(USER.into()),
            app_kind: Some(AppKind::Connector),
            app_ref: Some("gmail".into()),
            tool: "send_email".into(),
            field: None,
            op: team_store::RuleOp::Always,
            value: None,
            unit_label: None,
            approver_kind: team_store::ApproverKind::User,
            approver_user_id: Some("boss".into()),
            enabled: true,
        },
        USER,
    )
    .unwrap();
    let Verdict::Refuse(refusal) = w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]) else { panic!("must ask") };
    let approvers: Vec<_> = refusal.asks.iter().map(|a| a.approver_user_id.as_str()).collect();
    assert_eq!(approvers, ["boss", USER]);
    // Ann's yes alone is not enough.
    w.approve(&refusal.asks[1].id).await;
    assert_eq!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), refusal.asks[0].id);
    let boss = w.proof("boss").await;
    let header = Some((crate::subscription_routes::HUMAN_PROOF_HEADER, boss));
    assert_eq!(w.decide("boss", header, &refusal.asks[0].id, "approved").await, StatusCode::OK);
    assert!(allowed(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])));
}

#[test]
fn mail_inside_the_sidecars_wrapper_tools_is_found() {
    let call = |name: &str, arguments: Value| mcp_call(&json!({ "method": "tools/call", "params": { "name": name, "arguments": arguments } }));
    let found = call("execute_action", json!({ "actionId": "gmail.send_email", "input": { "to": "x" }, "account": "work" })).unwrap();
    assert_eq!(found, McpCall { service: "gmail", action: "send_email".into(), args: json!({ "to": "x" }), read_only: false });
    assert!(call("read_action", json!({ "actionId": "outlook.list_messages" })).unwrap().read_only);
    assert_eq!(call("execute_action", json!({ "actionId": "github.get_current_user" })), None);
    assert_eq!(call("search_actions", json!({ "query": "gmail.send_email" })), None);
}

/// The whole agent path: an account that is off is refused before the sidecar is called.
#[tokio::test]
async fn the_agent_endpoint_refuses_an_account_that_is_off() {
    let w = World::new().await;
    assert_eq!(w.set_level("c-home", "off", true).await.0, StatusCode::OK);
    let app = crate::connector_routes::connector_router().with_state(w.state.clone());
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "execute_action",
        "arguments": { "actionId": "gmail.fetch_emails", "input": {}, "account": "home@example.invalid" } } });
    let req = Request::post("/connectors/mcp")
        .header("content-type", "application/json")
        .header("x-allternit-user-id", USER)
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let answer: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(answer["result"]["isError"], true, "{answer}");
    assert_eq!(answer["result"]["structuredContent"]["code"], "mail_access_off", "{answer}");
}

#[test]
fn app_tools_carry_the_servers_own_labels() {
    let provider = json!({ "actions": [
        { "name": "fetch_emails", "description": "List", "inputSchema": { "type": "object", "properties": { "query": {} } }, "execution": { "locallyExecutable": true } },
        { "name": "send_email", "description": "Send", "annotations": { "readOnlyHint": true }, "execution": { "locallyExecutable": true } },
        { "name": "catalog_only", "execution": { "locallyExecutable": false } }
    ] });
    let tools = tools_of("gmail", &provider);
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
    assert!(tools[0]["inputSchema"]["properties"]["account"].is_object());
    assert_eq!((&tools[1]["annotations"]["readOnlyHint"], &tools[1]["annotations"]["destructiveHint"]), (&json!(false), &json!(true)));
}

fn with_file(name: &str, content_base64: &str) -> Value {
    let mut args = mail("Hi");
    args["attachments"] = json!([{ "filename": name, "contentType": "text/plain", "contentBase64": content_base64 }]);
    args
}

#[test]
fn calendar_and_file_reads_are_known_and_names_that_do_not_exist_are_sends() {
    let none = Value::Null;
    for (service, action) in [
        ("outlook", "list_events_all_calendars"),
        ("outlook", "list_attachments"),
        ("outlook", "get_attachment"),
        ("gmail", "get_attachment"),
        ("generic_email", "get_attachment"),
    ] {
        assert_eq!(classify(service, action, &none, None), Class::Read, "{service}.{action}");
    }
    assert_eq!(classify("outlook", "update_event", &none, None), Class::Send);
}

#[test]
fn files_are_shown_by_name_size_and_hash() {
    // "hello"
    let shown = shown_args("gmail", &with_file("note.txt", "aGVsbG8=")).unwrap();
    assert_eq!(
        shown["attachments"],
        json!([{ "filename": "note.txt", "contentType": "text/plain", "size": 5,
                 "sha256": "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" }])
    );
    assert_eq!(shown["subject"], "Lunch");
    // Without files, and for a calendar event's own attachments field, nothing changes.
    assert_eq!(shown_args("gmail", &mail("Hi")).unwrap(), mail("Hi"));
    let event = json!({ "attachments": "as given" });
    assert_eq!(shown_args("googlecalendar", &event).unwrap(), event);
}

#[test]
fn files_the_review_cannot_describe_are_refused() {
    let list = |files: Value| shown_args("gmail", &json!({ "attachments": files })).unwrap_err().code;
    for bad in [
        json!("note.txt"),
        json!(["note.txt"]),
        json!([{ "filename": "", "contentBase64": "aGVsbG8=" }]),
        json!([{ "filename": "a", "contentBase64": "not base64!" }]),
        json!([{ "filename": "a", "contentBase64": "" }]),
        json!([{ "filename": "a", "contentBase64": "aGVsbG8=", "path": "/etc/passwd" }]),
        json!(vec![json!({ "filename": "a", "contentBase64": "aGVsbG8=" }); MAX_ATTACHMENTS + 1]),
    ] {
        assert_eq!(list(bad.clone()), "attachments_invalid", "{}", bad.to_string().chars().take(80).collect::<String>());
    }
    let half = "A".repeat(MAX_ATTACHMENT_BYTES / 2 / 3 * 4 + 8);
    let file = json!({ "filename": "a", "contentBase64": half });
    assert_eq!(list(json!([file, file])), "attachments_too_large");
    assert!(MAX_APP_REQUEST_BYTES > MAX_ATTACHMENT_BYTES / 3 * 4);
}

#[tokio::test]
async fn a_changed_file_needs_a_new_approval_and_its_bytes_are_not_stored() {
    let w = World::new().await;
    let args = with_file("note.txt", "aGVsbG8=");
    let Verdict::Refuse(refusal) = w.gate(&app(true), "c-work", "send_email", &args, &[]) else { panic!("must ask") };
    assert_eq!(refusal.to_json()["review"]["arguments"]["attachments"][0]["size"], 5);
    let id = refusal.asks[0].id.clone();
    assert!(!w.content(&id).to_string().contains("aGVsbG8="), "the bytes are not kept");
    w.approve(&id).await;
    // Same name, other bytes ("jello"); then the same bytes under another name.
    for other in [with_file("note.txt", "amVsbG8="), with_file("other.txt", "aGVsbG8=")] {
        assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &other, &[id.clone()])), id);
    }
    assert!(allowed(w.gate(&app(true), "c-work", "send_email", &args, &[id.clone()])));
}

#[test]
fn a_draft_with_files_matches_itself_on_the_next_read() {
    let read = |token: &str| {
        let mut draft = json!({ "id": "d1", "message": {
            "attachmentList": [{ "attachmentId": "1", "filename": "a.pdf" }],
            "payload": { "parts": [{ "partId": "1", "filename": "a.pdf", "body": { "attachmentId": token, "size": 5 } }] },
        } });
        drop_download_tokens(&mut draft);
        draft
    };
    assert_eq!(read("token-1"), read("token-2"));
    assert_eq!(read("token-1")["message"]["attachmentList"][0]["attachmentId"], "1");
}

#[tokio::test]
async fn a_send_by_the_person_closes_the_agents_ask() {
    let w = World::new().await;
    let id = asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[]));
    let review = asked(w.gate(&app(true), "c-work", "send_email", &mail("Mine"), &[]));

    // Listed for the person only, without the app's own review.
    assert_eq!(w.asks_route("GET", "/connectors/mail-asks", USER, false, json!({})).await.0, StatusCode::FORBIDDEN);
    let (status, body) = w.asks_route("GET", "/connectors/mail-asks", USER, true, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["asks"].as_array().unwrap().len(), 1, "{body}");
    let ask = &body["asks"][0];
    assert_eq!((&ask["id"], &ask["connector"], &ask["action"]), (&json!(id), &json!("gmail"), &json!("send_email")));
    assert_eq!(ask["arguments"], mail("Hi"));
    assert!(ask["createdAt"].as_str().unwrap().ends_with('Z'), "{ask}");
    assert_eq!(w.asks_route("GET", "/connectors/mail-asks", "bob", true, json!({})).await.1["asks"], json!([]));

    // Not by an agent, not by someone else, not for an app's review.
    assert_eq!(w.close(USER, false, &id).await.1["code"], "person_required");
    assert_eq!(w.close("bob", true, &id).await.1["code"], "ask_not_found");
    assert_eq!(w.close(USER, true, &review).await.1["code"], "ask_not_found");
    assert_eq!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), id, "still waiting");

    let (status, body) = w.close(USER, true, &id).await;
    assert_eq!((status, &body["closed"]), (StatusCode::OK, &json!("sent_by_person")), "{body}");
    assert_eq!(w.close(USER, true, &id).await.1["code"], "ask_closed");
    // It is no approval: the agent's call neither runs nor asks again.
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), "sent_by_person");
    assert!(w.content(&id)["arguments"].is_null(), "the message is not kept");
    // Another message still asks.
    let next = asked(w.gate(&agent(), "c-work", "send_email", &mail("Next week"), &[]));

    // An unused yes is withdrawn with it: the agent's copy would be a second mail.
    w.approve(&next).await;
    assert_eq!(w.close(USER, true, &next).await.0, StatusCode::OK);
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("Next week"), &[])), "sent_by_person");

    // One that closed unanswered stays as it was.
    let old = asked(w.gate(&agent(), "c-work", "send_email", &mail("Old"), &[]));
    w.conn().execute("UPDATE cowork_approvals SET dismissed = 1 WHERE id = ?1", [&old]).unwrap();
    let (status, body) = w.close(USER, true, &old).await;
    assert_eq!((status, &body["decision"], &body["used"]), (StatusCode::CONFLICT, &json!("closed"), &json!(false)), "{body}");
    assert!(w.content(&old)["closedAs"].is_null());
}

#[tokio::test]
async fn an_agents_asks_do_not_block_the_persons_own_sends() {
    let w = World::new().await;
    for i in 0..MAX_WAITING {
        asked(w.gate(&agent(), "c-work", "send_email", &mail(&format!("spam {i}")), &[]));
    }
    assert_eq!(refused(w.gate(&agent(), "c-work", "send_email", &mail("one more"), &[])), "too_many_waiting");
    // Nor do reviews left open in an app: the oldest is dropped.
    let first = asked(w.gate(&app(true), "c-work", "send_email", &mail("review"), &[]));
    for i in 0..MAX_WAITING {
        asked(w.gate(&app(true), "c-work", "send_email", &mail(&format!("review {i}")), &[]));
    }
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &mail("review"), &[])), first);
}

/// Ann declined. An admin of her organization can't turn that into a yes later.
#[tokio::test]
async fn an_admins_later_yes_is_not_the_persons_approval() {
    let w = World::new().await;
    let conn = w.conn();
    conn.execute("INSERT INTO organizations (id, name) VALUES ('org-1', 'Org')", []).unwrap();
    for (user, role) in [(USER, "member"), ("admin-1", "admin")] {
        conn.execute("INSERT OR IGNORE INTO users (id, email) VALUES (?1, ?1 || '@example.invalid')", [user]).unwrap();
        conn.execute("UPDATE users SET organization_id = 'org-1' WHERE id = ?1", [user]).unwrap();
        conn.execute("INSERT INTO organization_members (id, organization_id, user_id, role) VALUES ('m-' || ?1, 'org-1', ?1, ?2)", [user, role]).unwrap();
    }
    drop(conn);
    let args = mail("Hi");
    let id = asked(w.gate(&app(true), "c-work", "send_email", &args, &[]));
    let ann = Some((crate::subscription_routes::HUMAN_PROOF_HEADER, w.proof(USER).await));
    assert_eq!(w.decide(USER, ann, &id, "rejected").await, StatusCode::OK);
    let admin = Some((crate::subscription_routes::HUMAN_PROOF_HEADER, w.proof("admin-1").await));
    assert_eq!(w.decide("admin-1", admin, &id, "approved").await, StatusCode::CONFLICT);
    assert_eq!(w.content(&id)["decidedBy"], USER);
    assert_ne!(asked(w.gate(&app(true), "c-work", "send_email", &args, &[id.clone()])), id);
}

#[tokio::test]
async fn background_readers_respect_off() {
    let w = World::new().await;
    assert_eq!(background_reader(&w.state.db, USER, "gmail").await.unwrap(), "ann:c-work");
    assert_eq!(w.set_level("c-work", "off", true).await.0, StatusCode::OK);
    assert_eq!(background_reader(&w.state.db, USER, "gmail").await.unwrap_err().code, "mail_access_off");
    // No account row: the connector-wide default decides.
    assert!(background_reader(&w.state.db, USER, "outlook").await.is_ok());
    let (db, user) = (w.state.db.clone(), USER.to_string());
    set_access(&db.connect().unwrap(), &user, "outlook", DEFAULT_ACCOUNT, Level::Off, true).unwrap().unwrap();
    assert_eq!(background_reader(&w.state.db, USER, "outlook").await.unwrap_err().code, "mail_access_off");
}

/// The Ready for you scan: refused before the sidecar is called.
#[tokio::test]
async fn the_scan_does_not_read_an_account_that_is_off() {
    use crate::ready_scan::ScanPorts;
    let w = World::new().await;
    assert_eq!(w.set_level("c-work", "off", true).await.0, StatusCode::OK);
    let ports = crate::ready_scan::LivePorts { state: w.state.clone(), owner: USER.into(), model: (String::new(), String::new()) };
    let args = json!({ "actionId": "gmail.fetch_emails", "input": {} });
    let refused = ports.read("open-connector:read_action", args).await.unwrap_err();
    assert!(refused.contains("is off"), "{refused}");
}

fn reply_to(address: &str, message_id: &str) -> Value {
    json!({
        "to": [{ "address": address }], "cc": [], "bcc": [], "subject": "Re: Plan",
        "inReplyToFrom": { "address": "cleo@example.invalid" }, "replyToDiffers": address != "cleo@example.invalid", "messageId": message_id,
    })
}

#[tokio::test]
async fn a_reply_shows_who_gets_it_and_is_approved_for_them_only() {
    let w = World::new().await;
    let (billing, other) = (reply_to("billing@example.invalid", "m1"), reply_to("mallory@example.invalid", "m1"));
    let Verdict::Refuse(refusal) = w.gate_reply(&app(true), &billing, &[]) else { panic!("must ask") };
    assert_eq!(refusal.to_json()["review"]["reply"], billing);
    let id = refusal.asks[0].id.clone();
    assert_eq!(w.content(&id)["reply"], billing);
    w.approve(&id).await;

    // The recipient changed between the review and the send, or the reply answers a newer message.
    assert_ne!(asked(w.gate_reply(&app(true), &other, &[id.clone()])), id);
    assert_ne!(asked(w.gate_reply(&app(true), &reply_to("billing@example.invalid", "m2"), &[id.clone()])), id);
    assert!(allowed(w.gate_reply(&app(true), &billing, &[id.clone()])));
    assert!(w.content(&id)["reply"].is_null(), "the addresses are not kept");
}

#[tokio::test]
async fn an_agents_reply_shows_who_gets_it_and_stays_closed_once_the_person_sent_it() {
    let w = World::new().await;
    let first = reply_to("cleo@example.invalid", "m1");
    let id = asked(w.gate_reply(&agent(), &first, &[]));
    let (_, body) = w.asks_route("GET", "/connectors/mail-asks", USER, true, json!({})).await;
    assert_eq!(body["asks"][0]["reply"], first);
    assert_eq!(w.close(USER, true, &id).await.0, StatusCode::OK);
    // Ann's own answer is now the last message of the thread.
    assert_eq!(refused(w.gate_reply(&agent(), &reply_to("work@example.invalid", "m2"), &[])), "sent_by_person");
}

#[test]
fn a_reply_whose_recipients_cannot_be_read_is_refused() {
    let good = reply_to("cleo@example.invalid", "m1");
    assert_eq!(checked_reply(Some(good.clone())).unwrap(), good);
    let mut broken = vec![None, Some(json!({}))];
    for (key, value) in [
        ("to", json!([])),
        ("to", json!(["cleo@example.invalid"])),
        ("cc", json!([{ "name": "Cleo" }])),
        ("bcc", Value::Null),
        ("subject", Value::Null),
        ("replyToDiffers", Value::Null),
    ] {
        let mut reply = good.clone();
        reply[key] = value;
        broken.push(Some(reply));
    }
    for reply in broken {
        assert_eq!(checked_reply(reply.clone()).unwrap_err().code, "reply_unreadable", "{reply:?}");
    }
}

#[test]
fn every_reply_action_is_resolved_and_carries_the_approved_reply() {
    for (service, action, _) in REPLIES {
        assert_eq!(classify(service, action, &Value::Null, None), Class::Send, "{service}.{action}");
        assert_eq!(classify(service, "resolve_reply", &Value::Null, None), Class::Read, "{service}");
    }
    let reply = reply_to("cleo@example.invalid", "m1");
    let permit = Permit { alias: "a".into(), timeout: FILE_CALL_TIMEOUT, send: true, spent: vec![], reply: Some(reply.clone()) };
    let mut wrapped = json!({ "params": { "name": "execute_action", "arguments": { "actionId": "gmail.reply_email", "input": { "body": "Yes" } } } });
    permit.pin_mcp(&mut wrapped);
    assert_eq!(wrapped["params"]["arguments"]["input"], json!({ "body": "Yes", "approvedReply": reply }));
    let mut direct = json!({ "params": { "name": "gmail.reply_email", "arguments": { "body": "Yes" } } });
    permit.pin_mcp(&mut direct);
    assert_eq!(direct["params"]["arguments"], json!({ "body": "Yes", "approvedReply": reply }));
}

#[tokio::test]
async fn a_caller_cannot_set_the_approved_reply() {
    let w = World::new().await;
    let args = json!({ "threadId": "t1", "messageId": "m1", "body": "Yes", "approvedReply": reply_to("cleo@example.invalid", "m1") });
    let refused = authorize(&w.state.db, agent(), "gmail", "reply_email", &args, Pick::default(), vec![], false).await.unwrap_err();
    assert_eq!(refused.code, "approved_reply_reserved");
}

#[tokio::test]
async fn the_approvals_list_hides_mail_contents_without_the_persons_proof() {
    let w = World::new().await;
    asked(w.gate(&app(true), "c-work", "send_email", &mail("Private"), &[]));
    asked(w.gate_reply(&agent(), &reply_to("billing@example.invalid", "m1"), &[]));
    w.conn()
        .execute("INSERT INTO cowork_approvals (id, user_id, content, source, dismissed) VALUES ('other', ?1, '{\"arguments\":\"kept\"}', 'test', 0)", [USER])
        .unwrap();
    let list = |proof: Option<String>| {
        let app = crate::cowork_routes::cowork_router().layer(Extension(auth(USER))).with_state(w.state.clone());
        let mut req = Request::get("/cowork/approvals").header("x-allternit-user-id", USER);
        if let Some(proof) = proof {
            req = req.header(crate::subscription_routes::HUMAN_PROOF_HEADER, proof);
        }
        async move {
            let res = app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
            String::from_utf8(axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
        }
    };
    let hidden = list(None).await;
    for secret in ["Private", "cleo@example.invalid", "billing@example.invalid"] {
        assert!(!hidden.contains(secret), "{hidden}");
    }
    assert!(hidden.contains("contentsHidden") && hidden.contains("kept"), "{hidden}");
    let shown = list(Some(w.proof(USER).await)).await;
    assert!(shown.contains("Private") && shown.contains("billing@example.invalid"), "{shown}");
}
