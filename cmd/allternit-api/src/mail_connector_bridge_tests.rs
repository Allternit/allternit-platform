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
        self.gate_draft(actor, account, action, args, None, approvals)
    }

    fn gate_draft(&self, actor: &Actor, account: &str, action: &str, args: &Value, draft: Option<&Value>, approvals: &[String]) -> Verdict {
        let account = self.account(account);
        let class = classify("gmail", action, args, None);
        gate_mail_call(&self.conn(), &MailCall { actor, account: &account, action, class, args, draft, approval_ids: approvals }).unwrap()
    }

    /// `POST /cowork/approvals`, the one place an ask is decided.
    async fn decide(&self, user: &str, header: Option<(&str, String)>, id: &str, decision: &str) -> StatusCode {
        let app = crate::cowork_routes::cowork_router().layer(Extension(auth(user))).with_state(self.state.clone());
        let mut req = Request::post("/cowork/approvals").header("content-type", "application/json").header("x-allternit-user-id", user);
        if let Some((name, value)) = header {
            req = req.header(name, value);
        }
        let body = json!({ "actionId": id, "decision": decision }).to_string();
        app.oneshot(req.body(Body::from(body)).unwrap()).await.unwrap().status()
    }

    async fn proof(&self, user: &str) -> String {
        crate::auth::test_clerk_token(&self.state.jwks, &self.state.auth_config.clerk_issuer, user, 60).await
    }

    async fn approve(&self, id: &str) {
        let proof = self.proof(USER).await;
        assert_eq!(self.decide(USER, Some((crate::subscription_routes::HUMAN_PROOF_HEADER, proof)), id, "approved").await, StatusCode::OK);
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
    assert_ne!(asked(w.gate(&agent(), "c-work", "send_email", &mail("Hi"), &[])), id);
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
