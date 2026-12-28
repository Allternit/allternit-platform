//! Contract v2 (`allternit.computer.v2`): the ten structured members every
//! model family gets as function tools — `read_ui`, `act`, `run_batch`,
//! `verify` through the Allternit Driver sidecar, `run_subtask` (the bounded
//! decision loop, `computer_subtask`, with its replay cache), `run_parallel`
//! + Best-of-N (`computer_parallel`), the saved skills a subtask teaches
//! (`run_skill`, `skills`), `request_human` (lease
//! pause/resume around a human window) and `use_credential` (vault-backed
//! typing where the value never enters the model context or the logs).
//!
//! The 17 pixel members stay in `computer_toolset::dispatch`; this module is
//! the v2 path out of `execute`. Approvals and the audit row for these
//! members are the existing lease → policy → approval → audit pipeline in
//! `computer_toolset::execute` (act's text-entering ops upgrade to a human
//! approval on non-sandbox targets, the same rule as `type`/`key`;
//! use_credential asks the person on every target, cloud guests included,
//! unless they chose "Allow for this run" for the same credential + domain).
//! A `read_ui` that lands on a login, 2FA, captcha, bot-block or rate-limit
//! page holds the run for the person (`computer_block`). The two access members (`resolve_access`,
//! `request_access`) also run through here, into `computer_access`.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use once_cell::sync::Lazy;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::{oneshot, Notify};

use crate::auth::AuthUser;
use crate::computer_control_lease as lease;
use crate::computer_routes::ComputerResponse;
use crate::computer_toolset::{
    agent_holder, guest_exec, screen_info, text, windows_exec, CoordinateSpace, Fail, Frame, Mapping, ScreenInfo,
    Target, Toolset, ToolsetResult,
};
use crate::enterprise_auth::CredentialContext;
use crate::subscription_routes::PersonProof;
use crate::this_device_input as td;
use crate::AppState;

/// The driver-backed structured members of allternit.computer.v2.
pub const V2_MEMBERS: [&str; 10] =
    ["read_ui", "act", "run_batch", "verify", "request_human", "use_credential", "run_subtask", "run_parallel", "run_skill", "skills"];

/// Is `member` one of the v2 structured members?
pub fn is_v2_member(member: &str) -> bool {
    V2_MEMBERS.contains(&member)
}

/// act / run_batch ops that enter text. On non-sandbox targets they need the
/// person's approval, the same rule as the `type`/`key` members (contract
/// `confirm: non_sandbox`). Clicks, focus and menus stay approval-free, like
/// the pixel click members.
const TEXT_ENTRY_OPS: [&str; 3] = ["set_value", "select", "press"];

/// Whether a v2 call needs a human approval grant on top of the member's own
/// contract rule. `sandboxed` mirrors `Target::sandboxed` (cloud/bot guests
/// and gateway browsers run without per-action approval).
pub fn v2_member_needs_approval(member: &str, input: &Value, sandboxed: bool) -> bool {
    if sandboxed {
        return false;
    }
    let text_op = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|o| TEXT_ENTRY_OPS.contains(&o));
    match member {
        "act" => text_op(input.get("op")),
        "run_batch" => input
            .get("steps")
            .and_then(Value::as_array)
            .is_some_and(|steps| steps.iter().any(|s| text_op(s.get("act").and_then(|a| a.get("op"))))),
        _ => false,
    }
}

/// How long one driver call may take (reads are tens of ms; a batch with
/// wait_for/expect conditions can wait seconds per step).
pub(crate) fn driver_timeout(member: &str, input: &Value) -> Duration {
    match member {
        "run_batch" => {
            let steps = input.get("steps").and_then(Value::as_array);
            let count = steps.map_or(0, |s| s.len() as u64);
            let waits = steps.map_or(0, |s| {
                s.iter().filter_map(|st| st.get("timeout_ms").and_then(Value::as_u64)).sum::<u64>()
            });
            Duration::from_secs((30 + waits / 1000 + count * 2).clamp(60, 300))
        }
        // The vision fallback: a first vision read may wait for the worker,
        // and grounding a `target` runs the local model (with a zoom pass).
        "read_ui" if input.get("target").and_then(Value::as_str).is_some_and(|t| !t.is_empty()) => Duration::from_secs(300),
        "read_ui" | "act" => Duration::from_secs(90),
        // A person's window: typing into Safari can take 30 s; a lookup must not hold the card back.
        "human_window" => Duration::from_secs(match input.get("op").and_then(Value::as_str) {
            Some("input") => 40,
            Some("probe") => 10,
            _ => 30,
        }),
        _ => Duration::from_secs(30),
    }
}

/// The screen size reported by the driver, without a screenshot.
async fn driver_screen_size() -> Option<Frame> {
    let endpoint = td::DriverEndpoint::resolve()?;
    let reply = td::driver_rpc(&endpoint, "pixel_get_screen_size", json!({}), Duration::from_secs(5)).await.ok()?;
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64);
    let (w, h) = match (num(&reply, "width"), num(&reply, "height")) {
        (Some(w), Some(h)) => (w, h),
        _ => {
            let s = reply.get("text").and_then(Value::as_str)?;
            let (w, h) = s.split_once(['x', ','])?;
            (w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?)
        }
    };
    (w > 0.0 && h > 0.0).then_some(Frame { width: w.round() as u32, height: h.round() as u32 })
}

/// The result's screen block for structured members on this device: the real
/// screen size from the driver (no capture) and the frame a screenshot would
/// use.
async fn screen_block() -> ScreenInfo {
    match driver_screen_size().await {
        Some(f) => screen_info(Some(&Mapping::new(
            f,
            None,
            CoordinateSpace::Pixels,
            &crate::computer_toolset::contract(Toolset::Computer).model_frame,
        ))),
        None => screen_info(None),
    }
}

/// The guest variant of `screen_block`: the screen size comes from the
/// guest's own driver, over the exec channel.
async fn guest_screen_block(target: &Target) -> ScreenInfo {
    match crate::guest_driver::guest_screen_size(target).await {
        Some(f) => screen_info(Some(&Mapping::new(
            f,
            None,
            CoordinateSpace::Pixels,
            &crate::computer_toolset::contract(Toolset::Computer).model_frame,
        ))),
        None => screen_info(None),
    }
}

/// One sidecar op for a structured member. The params pass nearly verbatim;
/// the driver answers JSON (element trees, batch results, verify rows).
pub(crate) async fn driver_op(member: &str, params: &Value) -> Result<Value, Fail> {
    let endpoint = td::DriverEndpoint::resolve().ok_or(
        "The Allternit Driver sidecar isn't running on this computer. Open Allternit Desktop (or update it) and try again.",
    )?;
    td::driver_rpc(&endpoint, member, params.clone(), driver_timeout(member, params))
        .await
        .map_err(|e| Fail::from(String::from(e)))
}

/// One driver call for read_ui / act / run_batch / verify: the local sidecar
/// on this device, the in-guest driver on a guest.
async fn structured_call(target: &Target, member: &str, input: &Value) -> Result<(Value, ScreenInfo), Fail> {
    match target {
        Target::Guest { .. } => {
            let reply = crate::guest_driver::guest_driver_op(target, member, input, driver_timeout(member, input)).await?;
            Ok((reply, guest_screen_block(target).await))
        }
        _ => Ok((driver_op(member, input).await?, screen_block().await)),
    }
}

/// Input key for an authority kernel approval token on a v2 member (not part of the hashed action).
pub const KERNEL_TOKEN_KEY: &str = "kernel_approval_token";

fn decision_needs_token(refusal: &Value) -> bool {
    refusal.get("code").and_then(Value::as_str) == Some(crate::authority::check::APPROVAL_REQUIRED)
}

/// Run one v2 member. Called from `computer_toolset::execute` after the
/// lease, policy, approval and audit steps, so every member keeps the same
/// gate. Returns the toolset result (text content; no screenshots).
/// `only_on` is set when a Vault rule, not a person, allowed a `use_credential`: the page's host.
#[allow(clippy::too_many_arguments)]
pub async fn execute_v2(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    member: &str,
    input: &Value,
    run_id: &str,
    only_on: Option<&str>,
) -> Result<ToolsetResult, Fail> {
    // Authority kernel check (plan step 9) before the member runs. The token rides in the input
    // as `kernel_approval_token` and is taken out before hashing and before the driver sees it.
    let mut stripped = input.clone();
    let token = stripped
        .as_object_mut()
        .and_then(|o| o.remove(KERNEL_TOKEN_KEY))
        .and_then(|v| v.as_str().map(str::to_string));
    let input = &stripped;
    {
        use crate::authority::check::{check, Action, CheckCtx, Source};
        let risk = crate::computer_toolset::contract(Toolset::Computer)
            .member(member)
            .or_else(|| crate::computer_toolset::contract(Toolset::Browser).member(member))
            .map(|m| m.risk.as_str());
        // Same chain scope as every kernel path (`authority::kernel_scope`).
        let ctx = CheckCtx::for_user(state.db.clone(), user)
            .with_run_id(Some(run_id.to_string()))
            .with_token(token);
        let mut args = input.clone();
        if let Some(o) = args.as_object_mut() {
            o.insert("computer_id".into(), json!(computer.id));
        }
        let decision = check(&ctx, &Action::new(Source::Computer, member, &args).with_risk(risk)).await;
        if let Some(refusal) = decision.refusal() {
            let code = if decision_needs_token(&refusal) { "approval_required" } else { "kernel_denied" };
            return Err(Fail { message: refusal.to_string(), browser_state: None, code: Some(code) });
        }
        // secret.use (plan step 10): record the (credential, target) pair once a person approved
        // its first use, receipt every later use.
        if member == "use_credential" {
            let receipt = match &decision { crate::authority::check::Decision::Allow { receipt_id, .. } => receipt_id.clone(), _ => None };
            if let Err(refusal) = crate::authority::secrets::bind_computer_credential(&ctx, &args, receipt).await {
                return Err(Fail { message: refusal, browser_state: None, code: Some("approval_required") });
            }
        }
    }
    match member {
        "read_ui" | "act" | "run_batch" | "verify" => {
            // D1b: this-device reaches the local sidecar; a guest reaches the
            // driver inside the guest image through the guest exec channel
            // (guest_driver). Same lease/policy/safety/audit gate either way —
            // `execute` ran it before dispatching here.
            // A browser run on this device reads its own Safari window when
            // read_ui names none (computer_safari_window).
            let scoped = match target {
                Target::ThisDevice => crate::computer_safari_window::scope_read_ui(member, input, crate::computer_safari_window::window_of(run_id).as_ref()),
                _ => None,
            };
            let input = scoped.as_ref().unwrap_or(input);
            let (mut reply, mut screen) = structured_call(target, member, input).await?;
            // A wall the agent can't pass (login, 2FA, captcha, bot block,
            // rate limit) holds the run until the person answers
            // (computer_block). "continue" re-reads the page they fixed.
            let mut note = None;
            if member == "read_ui" {
                if let Some(det) = crate::computer_block::detect(&reply).filter(|d| crate::computer_block::should_hold(run_id, d)) {
                    let outcome = crate::computer_block::hold(state, user, computer, target, run_id, &det).await?;
                    if let Some(ended) = crate::computer_block::ended_result(&outcome, &det) {
                        // Stopped or moved to the Mac: the run is over here.
                        crate::computer_agent_display::end_run(run_id);
                        return Ok(ended);
                    }
                    if outcome == crate::computer_block::HoldOutcome::Continue {
                        (reply, screen) = structured_call(target, member, input).await?;
                    }
                    note = crate::computer_block::continue_note(&outcome, &det);
                }
            }
            crate::computer_toolset::remember_run_display(run_id, &reply);
            let mut content = vec![text(serde_json::to_string(&reply).unwrap_or_else(|_| "{}".into()))];
            content.extend(note);
            Ok(ToolsetResult { is_error: false, content, browser_state: None, screen, error: None })
        }
        "request_human" if input.get("secret").is_some_and(Value::is_object) => {
            request_secret(user, computer, target, input, run_id).await
        }
        "request_human" => request_human(state, user, computer, target, input, run_id).await,
        "use_credential" => {
            let page = only_on.map(|host| (crate::computer_login_page::Fill { target, computer_id: &computer.id, run_id, input }, host));
            use_credential(user, target, input, page).await
        }
        "skills" => crate::computer_subtask::skills(state, user, input),
        // Access tiers: resolve_access looks apps up; request_access records
        // session grants after the person's approval (computer_access).
        "resolve_access" | "request_access" => crate::computer_access::execute(state, user, computer, target, member, input, run_id).await,
        other => Err(Fail::from(format!("{other} isn't a v2 member"))),
    }
}

// ---------------------------------------------------------------------------
// request_human: one queue of asks per computer, one app per ask.
//
// Only the oldest ask is on show. Its app is picked here, by the server
// ([`pick_app`], then the driver's `human_window probe`), never by a client.
// `HumanHold` closes the ask on every way out: answered, stopped, timed out,
// or the waiting call dropped. The std lock below is held for short sync
// blocks only, never across an await.
// ---------------------------------------------------------------------------

/// What a person is told to use, before the driver confirms it.
enum AppPick {
    /// A name or bundle id.
    Named(String),
    /// Exactly this window (the run's own Safari window).
    Window { pid: i64, window_id: i64 },
}

/// The ask's app on this device, as the driver found it.
struct AppTarget {
    pid: i64,
    window_id: Option<i64>,
    /// The ask is about this one window: the person's other windows of the
    /// same app stay as they are.
    only_window: bool,
}

impl AppTarget {
    /// `human_window` params for the window the person sees and types into.
    fn window_params(&self, op: &str) -> Value {
        json!({ "op": op, "pid": self.pid, "window_id": self.window_id })
    }

    /// `human_window` params for moving it: the whole app, or its one window.
    fn move_params(&self, op: &str) -> Value {
        json!({ "op": op, "pid": self.pid, "window_id": self.window_id.filter(|_| self.only_window) })
    }
}

struct AskApp {
    name: String,
    bundle_id: Option<String>,
    /// `None` = only its name is known (a cloud computer): nothing to bring.
    target: Option<AppTarget>,
}

impl AskApp {
    fn json(&self) -> Value {
        let mut app = json!({ "name": self.name });
        if let Some(b) = &self.bundle_id {
            app["bundle_id"] = json!(b);
        }
        app
    }
}

/// What the driver says about the ask's app.
struct FoundApp {
    app: Option<AskApp>,
    can_bring: bool,
    /// It lives on the agents' own screen.
    own: bool,
    picture: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AskPhase {
    /// Behind another ask, or its app is being looked up: not on show yet.
    Waiting,
    Asked,
    /// The app was brought to the person.
    Here,
    /// Answered or given up. Its app is going back; nothing works on it now.
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HumanAnswer {
    Done,
    Stop,
}

/// How an ask ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closed {
    Done,
    Stopped,
    TimedOut,
    /// The waiting call was dropped (the client went away).
    Cancelled,
}

struct HumanAsk {
    ask_id: String,
    owner: String,
    run_id: String,
    reason: String,
    /// Extra event fields (the Safari setup card's `kind` and `steps`).
    extra: Map<String, Value>,
    app: Option<AskApp>,
    can_bring: bool,
    own: bool,
    picture: bool,
    phase: AskPhase,
    since: std::time::Instant,
    timeout_at: String,
    /// The app in front before `bring`, as the driver recorded it.
    prev_front: Option<i64>,
    /// A `bring` is at the driver; resolves when its outcome is on record.
    bringing: Option<oneshot::Receiver<()>>,
    turn: Arc<Notify>,
    answer: Option<oneshot::Sender<HumanAnswer>>,
}

impl HumanAsk {
    fn is_open(&self) -> bool {
        matches!(self.phase, AskPhase::Asked | AskPhase::Here)
    }

    fn phase_name(&self) -> &'static str {
        if self.phase == AskPhase::Here { "here" } else { "asked" }
    }

    /// The ask's fields on `computer.human_requested` and the GET.
    fn fields(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("ask_id".into(), json!(self.ask_id));
        if let Some(app) = &self.app {
            m.insert("app".into(), app.json());
        }
        m.insert("can_bring".into(), json!(self.can_bring));
        m.insert("app_place".into(), json!(if self.own && self.phase != AskPhase::Here { "own" } else { "here" }));
        m.insert("picture".into(), json!(self.picture));
        m.insert("phase".into(), json!(self.phase_name()));
        m
    }

    /// The fields of `computer.human_window_changed`. `can_bring` goes false
    /// when the app turned out not to come forward ("Click when done").
    fn changed_fields(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("ask_id".into(), json!(self.ask_id));
        m.insert("phase".into(), json!(self.phase_name()));
        m.insert("can_bring".into(), json!(self.can_bring));
        if let Some(app) = &self.app {
            m.insert("app".into(), app.json());
        }
        m
    }
}

/// computer id → its asks, oldest first. Only the first is ever on show.
static HUMAN_ASKS: Lazy<Mutex<HashMap<String, VecDeque<HumanAsk>>>> = Lazy::new(|| Mutex::new(HashMap::new()));

fn human_asks() -> MutexGuard<'static, HashMap<String, VecDeque<HumanAsk>>> {
    HUMAN_ASKS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Why a person's request about an ask was refused (CONTRACT "Errors").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HumanError {
    PersonRequired,
    MachineCaller,
    NotThisMac,
    NoOpenAsk,
    AskChanged,
    CannotBring,
    AppNotRunning,
    NoPicture,
    BadInput,
}

impl HumanError {
    fn parts(self) -> (StatusCode, &'static str, &'static str) {
        match self {
            HumanError::PersonRequired => (StatusCode::FORBIDDEN, "person_required", "Only you can do this. Open it in Allternit and try again."),
            HumanError::MachineCaller => (StatusCode::FORBIDDEN, "machine_caller", "Agents and API keys can't answer for a person."),
            HumanError::NotThisMac => (StatusCode::FORBIDDEN, "not_this_mac", "Only Allternit on that Mac can bring the app to its screen."),
            HumanError::NoOpenAsk => (StatusCode::CONFLICT, "no_open_ask", "Nothing is waiting for you on this computer."),
            HumanError::AskChanged => (StatusCode::CONFLICT, "ask_changed", "The agent is waiting for something else now."),
            HumanError::CannotBring => (StatusCode::CONFLICT, "cannot_bring", "This app can't be brought here. Open it yourself, then click when done."),
            HumanError::AppNotRunning => (StatusCode::CONFLICT, "app_not_running", "That app isn't open any more."),
            HumanError::NoPicture => (StatusCode::CONFLICT, "no_picture", "There's no picture of this app right now."),
            HumanError::BadInput => (StatusCode::BAD_REQUEST, "bad_input", "That request isn't valid."),
        }
    }
}

impl IntoResponse for HumanError {
    fn into_response(self) -> Response {
        let (status, code, message) = self.parts();
        (status, Json(json!({ "error": code, "message": message }))).into_response()
    }
}

/// Run `f` on the ask on show, when it is this owner's and this `ask_id`
/// (`None` = whichever it is: the older `human-done` route).
fn with_open_ask<T>(computer_id: &str, owner: Option<&str>, ask_id: Option<&str>, f: impl FnOnce(&mut HumanAsk) -> T) -> Result<T, HumanError> {
    let mut asks = human_asks();
    let ask = asks
        .get_mut(computer_id)
        .and_then(|q| q.front_mut())
        .filter(|a| a.is_open() && owner.is_none_or(|o| a.owner == o))
        .ok_or(HumanError::NoOpenAsk)?;
    if ask_id.is_some_and(|id| id != ask.ask_id) {
        return Err(HumanError::AskChanged);
    }
    Ok(f(ask))
}

/// Run `f` on an ask in any phase, for the code that owns it.
fn with_ask<T>(computer_id: &str, ask_id: &str, f: impl FnOnce(&mut HumanAsk) -> T) -> Option<T> {
    human_asks().get_mut(computer_id)?.iter_mut().find(|a| a.ask_id == ask_id).map(f)
}

/// Take an ask off its queue; when it was first, the next one gets its turn.
fn leave_queue(computer_id: &str, ask_id: &str) {
    let mut asks = human_asks();
    let Some(queue) = asks.get_mut(computer_id) else { return };
    let Some(at) = queue.iter().position(|a| a.ask_id == ask_id) else { return };
    queue.remove(at);
    if at == 0 {
        if let Some(next) = queue.front() {
            next.turn.notify_one();
        }
    }
    if queue.is_empty() {
        asks.remove(computer_id);
    }
}

/// Answer the ask on show. The waiting call wakes, sends the app back and
/// tells every surface. Returns the ask's run.
pub(crate) fn human_answer(computer_id: &str, owner: Option<&str>, ask_id: Option<&str>, answer: HumanAnswer) -> Result<String, HumanError> {
    with_open_ask(computer_id, owner, ask_id, |ask| {
        // A refused send: the call just timed out or was dropped, and closes it itself.
        match ask.answer.take().map(|tx| tx.send(answer)) {
            Some(Ok(())) => {
                ask.phase = AskPhase::Closing;
                Ok(ask.run_id.clone())
            }
            _ => Err(HumanError::NoOpenAsk),
        }
    })?
}

/// The ask on show, for the schema endpoint: (reason, seconds waiting).
pub fn human_gate_pending(computer_id: &str) -> Option<(String, u64)> {
    with_open_ask(computer_id, None, None, |a| (a.reason.clone(), a.since.elapsed().as_secs())).ok()
}

/// Does this run have an ask waiting? A run held for a person isn't idle.
pub(crate) fn run_has_ask(run_id: &str) -> bool {
    human_asks().values().flatten().any(|a| a.run_id == run_id)
}

/// Is a person asked to use this app (name or bundle id) on this device, or
/// is it on its way back? Nothing else moves it meanwhile.
pub(crate) fn app_has_ask(app: &str) -> bool {
    human_asks()
        .values()
        .flatten()
        .filter_map(|a| a.app.as_ref().filter(|p| p.target.is_some()))
        .any(|p| p.name.eq_ignore_ascii_case(app) || p.bundle_id.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(app)))
}

/// The run ended (stopped from anywhere, or finished): close its asks,
/// queued ones included, so no app stays with the person.
pub(crate) fn end_run_asks(run_id: &str) {
    for ask in human_asks().values_mut().flatten().filter(|a| a.run_id == run_id) {
        if let Some(tx) = ask.answer.take() {
            let _ = tx.send(HumanAnswer::Stop);
            ask.phase = AskPhase::Closing;
        }
    }
}

/// One ask on show, for Allternit Live (`live_run`).
#[derive(Debug, Clone)]
pub(crate) struct OpenAsk {
    pub ask_id: String,
    pub computer_id: String,
    pub owner: String,
    pub run_id: String,
    pub reason: String,
    pub app: Option<(String, Option<String>)>,
    pub here: bool,
    pub can_bring: bool,
    pub picture: bool,
    pub timeout_at: String,
}

/// Every ask on show, one per computer at most.
pub(crate) fn open_asks() -> Vec<OpenAsk> {
    human_asks()
        .iter()
        .filter_map(|(computer_id, q)| q.front().filter(|a| a.is_open()).map(|a| (computer_id, a)))
        .map(|(computer_id, a)| OpenAsk {
            ask_id: a.ask_id.clone(),
            computer_id: computer_id.clone(),
            owner: a.owner.clone(),
            run_id: a.run_id.clone(),
            reason: a.reason.clone(),
            app: a.app.as_ref().map(|p| (p.name.clone(), p.bundle_id.clone())),
            here: a.phase == AskPhase::Here,
            can_bring: a.can_bring,
            picture: a.picture,
            timeout_at: a.timeout_at.clone(),
        })
        .collect()
}

/// One `human_window` answer. Never carries what a person typed.
enum HumanReply {
    Did(Value),
    /// The driver answered `ok: false`: its reason and the whole answer.
    Refused(String, Value),
    BadInput,
    /// No driver, no answer in time, or a broken connection.
    Missing,
}

#[cfg(not(test))]
async fn human_rpc(params: Value) -> Result<td::DriverReply, td::DriverFailure> {
    let endpoint = td::DriverEndpoint::resolve().ok_or_else(|| td::DriverFailure::Unavailable("no driver".into()))?;
    let timeout = driver_timeout("human_window", &params);
    td::driver_rpc_reply(&endpoint, "human_window", params, timeout).await
}

/// Tests never reach a real driver: `fake_driver` answers by app name or pid.
#[cfg(test)]
async fn human_rpc(params: Value) -> Result<td::DriverReply, td::DriverFailure> {
    fake_driver::rpc(params).await
}

/// One driver call for a person's window. Failures are told apart by code
/// only; the driver's text is not kept, so nothing typed can reach a log.
async fn human_call(params: Value) -> HumanReply {
    match human_rpc(params).await {
        Ok(td::DriverReply::Ok(v)) if v["ok"] == true => HumanReply::Did(v),
        Ok(td::DriverReply::Ok(v)) => HumanReply::Refused(v["reason"].as_str().unwrap_or("driver_error").to_string(), v),
        Ok(td::DriverReply::Refused { code, .. }) if code.as_deref() == Some("bad_input") => HumanReply::BadInput,
        Ok(td::DriverReply::Refused { .. }) => HumanReply::Refused("driver_error".into(), Value::Null),
        Err(_) => HumanReply::Missing,
    }
}

/// One clean line of at most `max` characters; `None` when nothing is left.
fn one_line(s: &str, max: usize) -> Option<String> {
    let line: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let line: String = line.trim().chars().take(max).collect();
    Some(line.trim_end().to_string()).filter(|l| !l.is_empty())
}

/// Which app the person must use: the one the agent named, else the run's own
/// Safari window, else the last app this actor worked in. Never the front
/// app: that is the person's, or Allternit itself.
fn pick_app(user: &AuthUser, target: &Target, run_id: &str, input: &Value) -> Option<AppPick> {
    let named = input.get("app").and_then(Value::as_str).and_then(|a| one_line(a, 200));
    if !matches!(target, Target::ThisDevice) {
        return named.map(AppPick::Named);
    }
    let window = crate::computer_safari_window::window_of(run_id).map(|w| AppPick::Window { pid: w.pid, window_id: w.window_id });
    match named {
        // "Safari" from a run with its own Safari window means that window.
        Some(app) if window.is_some() && matches!(app.to_ascii_lowercase().as_str(), "safari" | "com.apple.safari") => window,
        Some(app) => Some(AppPick::Named(app)),
        None => window.or_else(|| crate::live_run::actor_app(&user.user_id, run_id).map(AppPick::Named)),
    }
}

/// Ask the driver about the picked app. One it can't confirm (no driver, not
/// running) is unknown, and the person gets the plain card.
async fn find_app(target: &Target, pick: Option<AppPick>) -> FoundApp {
    let here = matches!(target, Target::ThisDevice);
    let unknown = FoundApp { app: None, can_bring: false, own: !here, picture: false };
    let (params, only_window) = match pick {
        None => return unknown,
        Some(AppPick::Named(name)) if !here => {
            let app = one_line(&name, 60).map(|name| AskApp { name, bundle_id: None, target: None });
            return FoundApp { app, ..unknown };
        }
        Some(AppPick::Named(name)) => (json!({ "op": "probe", "app": name }), false),
        Some(AppPick::Window { pid, window_id }) => (json!({ "op": "probe", "pid": pid, "window_id": window_id }), true),
    };
    let HumanReply::Did(v) = human_call(params).await else { return unknown };
    let app = &v["app"];
    let (Some(name), Some(pid)) = (app["name"].as_str().and_then(|n| one_line(n, 60)), app["pid"].as_i64()) else { return unknown };
    FoundApp {
        app: Some(AskApp {
            name,
            bundle_id: app["bundle_id"].as_str().and_then(|b| one_line(b, 200)),
            target: Some(AppTarget { pid, window_id: app["window_id"].as_i64(), only_window }),
        }),
        can_bring: v["can_bring"] == true,
        own: v["was_own"] == true,
        picture: v["picture"] == true,
    }
}

/// An open ask, from the moment it is queued. However the waiting call ends,
/// `close` (or `Drop`, when the call was dropped mid-wait) closes the ask
/// once: the app goes back, the person's front app returns, every surface is
/// told, and the next ask gets its turn.
struct HumanHold {
    state: Arc<AppState>,
    user: AuthUser,
    computer_id: String,
    ask_id: String,
    /// Guests: the agent's holder, whose lease the person has for now.
    guest: Option<lease::Holder>,
    turn: Arc<Notify>,
    open: bool,
}

/// What closing an ask left behind.
#[derive(Default)]
struct Settled {
    /// Guests: a person who is still driving kept control.
    held: bool,
    /// Guests: control couldn't be taken back.
    failed: Option<Fail>,
    app_quit: bool,
}

impl HumanHold {
    fn open(state: &Arc<AppState>, user: &AuthUser, computer_id: &str, run_id: &str, reason: &str, extra: Map<String, Value>, guest: Option<lease::Holder>) -> (Self, oneshot::Receiver<HumanAnswer>) {
        let (tx, rx) = oneshot::channel();
        let hold = HumanHold {
            state: state.clone(),
            user: user.clone(),
            computer_id: computer_id.to_string(),
            ask_id: format!("ask_{}", uuid::Uuid::new_v4().simple()),
            guest,
            turn: Arc::new(Notify::new()),
            open: true,
        };
        let mut asks = human_asks();
        let queue = asks.entry(computer_id.to_string()).or_default();
        if queue.is_empty() {
            hold.turn.notify_one();
        }
        queue.push_back(HumanAsk {
            ask_id: hold.ask_id.clone(),
            owner: user.user_id.clone(),
            run_id: run_id.to_string(),
            reason: reason.to_string(),
            extra,
            app: None,
            can_bring: false,
            own: false,
            picture: false,
            phase: AskPhase::Waiting,
            since: std::time::Instant::now(),
            timeout_at: String::new(),
            prev_front: None,
            bringing: None,
            turn: hold.turn.clone(),
            answer: Some(tx),
        });
        drop(asks);
        (hold, rx)
    }

    /// Show the ask: the event, the push. `false` when its run ended first.
    fn announce(&self, found: FoundApp, timeout_ms: u64) -> bool {
        let shown = with_ask(&self.computer_id, &self.ask_id, |ask| {
            if ask.phase != AskPhase::Waiting {
                return None;
            }
            ask.phase = AskPhase::Asked;
            ask.app = found.app;
            ask.can_bring = found.can_bring;
            ask.own = found.own;
            ask.picture = found.picture;
            ask.since = std::time::Instant::now();
            ask.timeout_at = (chrono::Utc::now() + chrono::Duration::milliseconds(timeout_ms as i64)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let mut data = ask.extra.clone();
            data.insert("timeout_ms".into(), json!(timeout_ms));
            data.extend(ask.fields());
            Some((ask.run_id.clone(), ask.reason.clone(), ask.app.as_ref().map(|a| a.name.clone()), data))
        })
        .flatten();
        let Some((run_id, reason, app_name, data)) = shown else { return false };
        emit_human_event(&self.computer_id, "human_requested", &reason, &run_id, data);
        let mut push = json!({ "kind": "aci_human", "run_id": run_id, "computer_id": self.computer_id, "reason": reason, "secret": false, "ask_id": self.ask_id });
        if let Some(name) = app_name {
            push["app_name"] = json!(name);
        }
        crate::computer_block::push_to_owner(&self.user.user_id, push);
        true
    }

    /// Close the ask and wait until its app is back.
    async fn close(mut self, how: Closed) -> Settled {
        match self.settle(how) {
            Some(task) => task.await.unwrap_or_default(),
            None => Settled::default(),
        }
    }

    /// Start closing, once. It runs as its own task, so a call dropped while
    /// the app is on its way back can't leave it halfway.
    fn settle(&mut self, how: Closed) -> Option<tokio::task::JoinHandle<Settled>> {
        if !std::mem::take(&mut self.open) {
            return None;
        }
        let shown = with_ask(&self.computer_id, &self.ask_id, |ask| {
            ask.phase = AskPhase::Closing;
            ask.answer = None;
            // Set by `announce`, so an ask nobody ever saw closes silently.
            !ask.timeout_at.is_empty()
        });
        match (shown, tokio::runtime::Handle::try_current()) {
            (Some(true), Ok(rt)) => Some(rt.spawn(settle_ask(
                self.state.clone(),
                self.user.clone(),
                self.computer_id.clone(),
                self.ask_id.clone(),
                self.guest.clone(),
                how,
            ))),
            _ => {
                leave_queue(&self.computer_id, &self.ask_id);
                None
            }
        }
    }
}

impl Drop for HumanHold {
    fn drop(&mut self) {
        drop(self.settle(Closed::Cancelled));
    }
}

/// Frees the ask's place in the queue, also if closing it panics.
struct QueuePlace {
    computer_id: String,
    ask_id: String,
}

impl Drop for QueuePlace {
    fn drop(&mut self) {
        leave_queue(&self.computer_id, &self.ask_id);
    }
}

async fn settle_ask(state: Arc<AppState>, user: AuthUser, computer_id: String, ask_id: String, guest: Option<lease::Holder>, how: Closed) -> Settled {
    let _place = QueuePlace { computer_id: computer_id.clone(), ask_id: ask_id.clone() };
    // A bring still at the driver lands first, or the app would stay out.
    if let Some(landed) = with_ask(&computer_id, &ask_id, |a| a.bringing.take()).flatten() {
        let _ = landed.await;
    }
    let Some((run_id, reason, back)) = with_ask(&computer_id, &ask_id, |a| {
        let back = a.app.as_ref().and_then(|p| p.target.as_ref()).map(|t| {
            let mut p = t.move_params("return");
            p["was_own"] = json!(a.own);
            p["prev_front_pid"] = json!(a.prev_front);
            p
        });
        (a.run_id.clone(), a.reason.clone(), back)
    }) else {
        return Settled::default();
    };

    // Sent for every known app, brought or not: until then the app's new
    // windows stay on the person's screen.
    let (mut app_returned, mut front_restored, mut note) = (false, false, None);
    if let Some(params) = back {
        match human_call(params).await {
            HumanReply::Did(v) => {
                app_returned = v["app_returned"] == true;
                front_restored = v["front_restored"] == true;
                note = v["return_note"].as_str().and_then(|n| one_line(n, 40));
            }
            HumanReply::Refused(_, v) => {
                front_restored = v["front_restored"] == true;
                note = Some("driver_unavailable".to_string());
            }
            HumanReply::BadInput | HumanReply::Missing => note = Some("driver_unavailable".to_string()),
        }
    }
    let mut settled = Settled { app_quit: note.as_deref() == Some("app_quit"), ..Settled::default() };

    // Guests: take the lease back. A person who is still driving keeps
    // control (agents never preempt a person); the next action then answers
    // 423 and the model can request_human again. A run that is over, or a
    // call nobody waits for, doesn't take it.
    let goes_on = matches!(how, Closed::Done | Closed::TimedOut);
    let mut held_by = None;
    if let (Some(caller), true) = (&guest, goes_on) {
        match take_back_after_person(&state, &computer_id, caller).await {
            Ok(None) => {}
            Ok(Some(label)) => {
                settled.held = true;
                held_by = label;
            }
            Err(fail) => settled.failed = Some(fail),
        }
    }

    let mut data = Map::new();
    data.insert("ask_id".into(), json!(ask_id));
    data.insert("resumed".into(), json!(goes_on && !settled.held && settled.failed.is_none()));
    data.insert("timed_out".into(), json!(how == Closed::TimedOut));
    data.insert("stopped".into(), json!(how == Closed::Stopped));
    data.insert("app_returned".into(), json!(app_returned));
    data.insert("front_restored".into(), json!(front_restored));
    if let Some(note) = note {
        data.insert("return_note".into(), json!(note));
    }
    if settled.held {
        data.insert("held_by".into(), json!(held_by));
    }
    // Before the next ask is shown, so an older client never clears the wrong card.
    emit_human_event(&computer_id, "human_resumed", &reason, &run_id, data);
    if how != Closed::Stopped {
        crate::computer_agents::on_person_done(&state, &user, &run_id).await;
    }
    settled
}

/// request_human: hand control to the person, wait for their done signal
/// (or the timeout), then take the lease back. On this-device the person
/// already is the controller, so the wait is purely the ask; on guests the
/// agent's lease is released for the window, so the UI shows the computer
/// free and the person can take over without a fight.
async fn request_human(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    input: &Value,
    run_id: &str,
) -> Result<ToolsetResult, Fail> {
    let reason = input
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or("The agent needs a person to step in.")
        .to_string();
    let timeout_ms = input
        .get("timeout_ms")
        .and_then(Value::as_f64)
        .unwrap_or(300_000.0)
        .clamp(1_000.0, 1_800_000.0) as u64;
    let pick = pick_app(user, target, run_id, input);
    ask_person(state, user, computer, target, run_id, &reason, Map::new(), timeout_ms, pick).await
}

/// A hold that is about a setup step, not an app: the Safari agent-window
/// setup card (computer_safari_window), whose `steps` are in `extra`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn hold_for_person(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    run_id: &str,
    reason: &str,
    extra: Map<String, Value>,
    timeout_ms: u64,
) -> Result<ToolsetResult, Fail> {
    ask_person(state, user, computer, target, run_id, reason, extra, timeout_ms, None).await
}

/// One ask, start to end: wait for its turn on this computer,
/// `computer.human_requested` (with `extra` merged into its data) and the
/// `aci_human` push, the person's answer or the timeout (which starts when
/// the ask is shown), then `computer.human_resumed`. Guests give the lease to
/// the person for the window. Stopped: `run_stopped`.
#[allow(clippy::too_many_arguments)]
async fn ask_person(
    state: &Arc<AppState>,
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    run_id: &str,
    reason: &str,
    extra: Map<String, Value>,
    timeout_ms: u64,
    pick: Option<AppPick>,
) -> Result<ToolsetResult, Fail> {
    let guest = (!matches!(target, Target::ThisDevice)).then(|| agent_holder(user, Some(run_id)));
    if let Some(caller) = &guest {
        release_for_person(state, &computer.id, caller).await?;
    }
    let (hold, mut answer) = HumanHold::open(state, user, &computer.id, run_id, reason, extra, guest);
    // Before anyone can press Stop: the stop is stored on the run's row.
    let live = crate::computer_agents::on_ask(state, user, computer, target, run_id).await;

    // Behind another ask on this computer. A run stopped meanwhile leaves.
    let my_turn = live
        && tokio::select! {
            biased;
            _ = &mut answer => false,
            _ = hold.turn.notified() => true,
        };
    let how = if my_turn && hold.announce(find_app(target, pick).await, timeout_ms) {
        // The run's row says so too.
        crate::computer_agents::on_needs_you(state, user, Some(run_id)).await;
        let said = match tokio::time::timeout(Duration::from_millis(timeout_ms), &mut answer).await {
            Ok(said) => said.ok(),
            // Refuse later answers, but keep one that raced the timeout.
            Err(_) => {
                answer.close();
                answer.try_recv().ok()
            }
        };
        match said {
            Some(HumanAnswer::Done) => Closed::Done,
            Some(HumanAnswer::Stop) => Closed::Stopped,
            None => Closed::TimedOut,
        }
    } else {
        Closed::Stopped
    };
    let settled = hold.close(how).await;
    if how == Closed::Stopped {
        return Err(Fail::coded(crate::computer_breaker::RUN_STOPPED, "The person stopped this run. Stop now and tell them where you got to; don't retry."));
    }
    match settled.failed {
        Some(fail) => Err(fail),
        None => Ok(human_result(reason, how == Closed::TimedOut, !settled.held, settled.app_quit)),
    }
}

// ---- the person's side: bring, done, stop, picture, input -------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HumanAction {
    Bring,
    Done,
    Stop,
}

/// Only a person passes: machine credentials are refused first, so one can't
/// borrow a person's proof header.
async fn person_only(state: &AppState, user: &AuthUser, api_credential: bool, headers: &HeaderMap) -> Result<PersonProof, HumanError> {
    if crate::authority::routes::machine_marker(headers, api_credential, &user.user_id).is_some() {
        return Err(HumanError::MachineCaller);
    }
    crate::subscription_routes::person_proof(state, headers, &user.user_id).await.map_err(|why| {
        tracing::debug!(why, "human window: no person proof");
        HumanError::PersonRequired
    })
}

/// Did Allternit Desktop on this very computer send this? Its window proof is
/// known only to the Desktop that launched this process; the local-dev bypass
/// counts only for a request nobody forwarded.
fn from_this_mac(proof: PersonProof, computer: &ComputerResponse, headers: &HeaderMap) -> bool {
    crate::computer_routes::is_this_device(computer)
        && match proof {
            PersonProof::Desktop => true,
            PersonProof::DevBypass => !crate::auth::has_forwarding_headers(headers),
            PersonProof::Session => false,
        }
}

/// A person's answer to an ask, from the route below or a Live run command
/// (`live_run`): the same checks for both. `Ok` = the ask's phase now.
pub(crate) async fn person_answers(
    state: &Arc<AppState>,
    user: &AuthUser,
    api_credential: bool,
    headers: &HeaderMap,
    computer: &ComputerResponse,
    ask_id: &str,
    action: HumanAction,
) -> Result<&'static str, HumanError> {
    let proof = person_only(state, user, api_credential, headers).await?;
    match action {
        HumanAction::Bring => {
            if !from_this_mac(proof, computer, headers) {
                return Err(HumanError::NotThisMac);
            }
            bring_app(&computer.id, &user.user_id, ask_id).await?;
            Ok("here")
        }
        HumanAction::Done => {
            human_answer(&computer.id, Some(&user.user_id), Some(ask_id), HumanAnswer::Done)?;
            Ok("closed")
        }
        HumanAction::Stop => {
            let run_id = human_answer(&computer.id, Some(&user.user_id), Some(ask_id), HumanAnswer::Stop)?;
            let by = crate::computer_breaker::actor_for(headers, api_credential, user);
            if let Err(e) = crate::computer_agents::stop_run(state, &user.user_id, &run_id, Some("human_stop"), &by).await {
                // A call without a run id has no row; the call itself still answers `run_stopped`.
                tracing::warn!(run_id = %run_id, ?e, "human window stop: the run itself was not stopped");
            }
            Ok("closed")
        }
    }
}

/// Bring the ask's app to the person. A second click while it is coming, or
/// once it is here, changes nothing.
async fn bring_app(computer_id: &str, owner: &str, ask_id: &str) -> Result<(), HumanError> {
    let (landed, bringing) = oneshot::channel::<()>();
    let params = with_open_ask(computer_id, Some(owner), Some(ask_id), |ask| {
        if ask.phase == AskPhase::Here || ask.bringing.is_some() {
            return Ok(None);
        }
        let params = match ask.app.as_ref().and_then(|a| a.target.as_ref()) {
            Some(t) if ask.can_bring => t.move_params("bring"),
            _ => return Err(HumanError::CannotBring),
        };
        ask.bringing = Some(bringing);
        Ok(Some(params))
    })??;
    let Some(params) = params else { return Ok(()) };
    let (cid, id) = (computer_id.to_string(), ask_id.to_string());
    // Its own task: when the click's connection drops, where the app went is
    // still recorded, and closing the ask waits for it.
    let task = tokio::spawn(async move {
        let out = record_bring(&cid, &id, human_call(params).await);
        drop(landed);
        out
    });
    task.await.unwrap_or(Err(HumanError::CannotBring))
}

fn record_bring(computer_id: &str, ask_id: &str, reply: HumanReply) -> Result<(), HumanError> {
    let recorded = with_ask(computer_id, ask_id, |ask| {
        if let HumanReply::Did(v) | HumanReply::Refused(_, v) = &reply {
            ask.own = v["was_own"].as_bool().unwrap_or(false) || ask.own;
            ask.prev_front = v["prev_front_pid"].as_i64();
        }
        if !ask.is_open() {
            // Answered meanwhile: closing it sends the app back.
            return Err(HumanError::NoOpenAsk);
        }
        ask.bringing = None;
        let out = match &reply {
            HumanReply::Did(_) => {
                ask.phase = AskPhase::Here;
                Ok(())
            }
            HumanReply::Refused(why, _) if why == "app_not_running" => Err(HumanError::AppNotRunning),
            _ => Err(HumanError::CannotBring),
        };
        if out.is_err() {
            ask.can_bring = false;
        }
        Ok((out, ask.run_id.clone(), ask.reason.clone(), ask.changed_fields()))
    });
    let (out, run_id, reason, fields) = recorded.unwrap_or(Err(HumanError::NoOpenAsk))?;
    emit_human_event(computer_id, "human_window_changed", &reason, &run_id, fields);
    out
}

/// A picture of the ask's window only. `after`: the hash the client shows.
async fn window_picture(computer_id: &str, owner: &str, ask_id: &str, after: Option<&str>) -> Result<Value, HumanError> {
    let (app, params) = with_open_ask(computer_id, Some(owner), Some(ask_id), |ask| {
        let app = ask.app.as_ref().filter(|_| ask.picture)?;
        Some((app.json(), app.target.as_ref()?.window_params("picture")))
    })?
    .ok_or(HumanError::NoPicture)?;
    let reply = human_call(params).await;
    // Closed while the driver worked: nobody gets this picture.
    with_open_ask(computer_id, Some(owner), Some(ask_id), |_| ())?;
    match reply {
        HumanReply::Did(v) if v["png_base64"].is_string() => {
            if after.is_some() && v["hash"].as_str() == after {
                return Ok(json!({ "unchanged": true, "hash": v["hash"] }));
            }
            Ok(json!({ "ask_id": ask_id, "app": app, "png_base64": v["png_base64"], "width": v["width"], "height": v["height"], "hash": v["hash"] }))
        }
        HumanReply::Refused(why, _) if why == "app_not_running" => Err(HumanError::AppNotRunning),
        _ => Err(HumanError::NoPicture),
    }
}

/// `POST /computers/:id/human-window/input`. Not `Debug`: `text` may be a password.
#[derive(Deserialize)]
struct WindowInput {
    ask_id: String,
    kind: String,
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    dy: Option<f64>,
}

const INPUT_KEYS: [&str; 10] = ["ENTER", "TAB", "BACKSPACE", "DELETE", "ESCAPE", "SPACE", "UP", "DOWN", "LEFT", "RIGHT"];

impl WindowInput {
    /// The driver's fields for this input, or `None` when it isn't valid.
    fn fields(&self) -> Option<Map<String, Value>> {
        let mut m = Map::new();
        m.insert("kind".into(), json!(self.kind));
        let point = match (self.x, self.y) {
            (Some(x), Some(y)) if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) => Some((x, y)),
            (None, None) => None,
            _ => return None,
        };
        match self.kind.as_str() {
            "tap" => {
                point?;
            }
            "scroll" => {
                // A fraction of the picture's height; positive scrolls down.
                let dy = self.dy.filter(|d| d.is_finite())?;
                m.insert("dy".into(), json!(dy.clamp(-5.0, 5.0)));
            }
            "type" => {
                let text = self.text.as_deref().filter(|t| !t.is_empty() && t.len() <= 4096)?;
                m.insert("text".into(), json!(text));
                return Some(m);
            }
            "key" => {
                let key = self.key.as_deref()?.trim().to_ascii_uppercase();
                let key = if key == "RETURN" { "ENTER" } else { key.as_str() };
                m.insert("key".into(), json!(INPUT_KEYS.iter().find(|k| **k == key)?));
                return Some(m);
            }
            _ => return None,
        }
        if let Some((x, y)) = point {
            m.insert("x".into(), json!(x));
            m.insert("y".into(), json!(y));
        }
        Some(m)
    }
}

/// One input from the person into the ask's window, in the background.
async fn window_input(computer_id: &str, owner: &str, input: &WindowInput) -> Result<(), HumanError> {
    let fields = input.fields().ok_or(HumanError::BadInput)?;
    let mut params = with_open_ask(computer_id, Some(owner), Some(&input.ask_id), |ask| {
        let app = ask.app.as_ref().filter(|_| ask.picture)?;
        Some(app.target.as_ref()?.window_params("input"))
    })?
    .ok_or(HumanError::NoPicture)?;
    if let Some(p) = params.as_object_mut() {
        p.extend(fields);
    }
    match human_call(params).await {
        HumanReply::Did(_) => Ok(()),
        HumanReply::BadInput => Err(HumanError::BadInput),
        HumanReply::Refused(why, _) if why == "app_not_running" => Err(HumanError::AppNotRunning),
        _ => Err(HumanError::NoPicture),
    }
}

/// The computer of a human-window route, or the refusal to send.
async fn ask_computer(state: &Arc<AppState>, user: &AuthUser, id: &str, headers: &HeaderMap) -> Result<ComputerResponse, Response> {
    crate::computer_toolset::resolve_computer(state, user, id, headers)
        .await
        .map_err(|(status, message)| (status, Json(json!({ "error": "computer_unavailable", "message": message }))).into_response())
}

/// `POST /computers/:id/human-window` `{ask_id, action}`.
pub(crate) async fn post_human_window(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let action = match body["action"].as_str() {
        Some("bring") => HumanAction::Bring,
        Some("done") => HumanAction::Done,
        Some("stop") => HumanAction::Stop,
        _ => return HumanError::BadInput.into_response(),
    };
    let Some(ask_id) = body["ask_id"].as_str().filter(|a| !a.is_empty()) else { return HumanError::BadInput.into_response() };
    let computer = match ask_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match person_answers(&state, &user, credential.is_some(), &headers, &computer, ask_id, action).await {
        Ok(phase) => Json(json!({ "ok": true, "ask_id": ask_id, "phase": phase })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `GET /computers/:id/human-window`: the caller's ask on show, for a screen
/// opened after the event went out. It changes nothing, so no person proof.
/// A masked-box ask (`request_secret`) is never in this queue.
pub(crate) async fn get_human_window(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let computer = match ask_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let ask = with_open_ask(&computer.id, Some(&user.user_id), None, |a| {
        let mut m = a.fields();
        m.insert("run_id".into(), json!(a.run_id));
        m.insert("reason".into(), json!(a.reason));
        m.insert("timeout_at".into(), json!(a.timeout_at));
        for k in ["steps", "kind"] {
            if let Some(v) = a.extra.get(k) {
                m.insert(k.into(), v.clone());
            }
        }
        Value::Object(m)
    });
    Json(json!({ "ask": ask.ok() })).into_response()
}

#[derive(Deserialize)]
pub(crate) struct PictureQuery {
    #[serde(default)]
    ask_id: Option<String>,
    #[serde(default)]
    after: Option<String>,
}

/// `GET /computers/:id/human-window/picture?ask_id=&after=`.
pub(crate) async fn get_human_picture(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    Query(q): Query<PictureQuery>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = person_only(&state, &user, credential.is_some(), &headers).await {
        return e.into_response();
    }
    let Some(ask_id) = q.ask_id.filter(|a| !a.is_empty()) else { return HumanError::BadInput.into_response() };
    let computer = match ask_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match window_picture(&computer.id, &user.user_id, &ask_id, q.after.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /computers/:id/human-window/input`. The body is parsed here, so a
/// malformed one is refused without quoting what was typed.
pub(crate) async fn post_human_input(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(e) = person_only(&state, &user, credential.is_some(), &headers).await {
        return e.into_response();
    }
    let Ok(input) = serde_json::from_slice::<WindowInput>(&body) else { return HumanError::BadInput.into_response() };
    let computer = match ask_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    // Someone else the owner let in is driving this Mac: the same rule as its mouse and keyboard.
    if let Some(held) = crate::computer_routes::held_by_another_person(&state, &user, &computer.id).await {
        return held;
    }
    match window_input(&computer.id, &user.user_id, &input).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /computers/:id/human-done`: the older "Continue" (Gizzi, older
/// apps). No person proof: Gizzi answers with its own token. With an
/// `ask_id` in the body only that ask completes; without one, the ask on show.
pub(crate) async fn post_human_done(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if crate::authority::routes::machine_marker(&headers, credential.is_some(), &user.user_id).is_some() {
        return HumanError::MachineCaller.into_response();
    }
    // Older clients send nothing, `{}` or a body nobody read.
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let ask_id = match &body["ask_id"] {
        Value::Null => None,
        Value::String(s) if !s.is_empty() => Some(s.as_str()),
        _ => return HumanError::BadInput.into_response(),
    };
    let computer = match ask_computer(&state, &user, &id, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match human_answer(&computer.id, None, ask_id, HumanAnswer::Done) {
        Err(e) if ask_id.is_some() => e.into_response(),
        done => Json(json!({ "ok": true, "window_open": done.is_ok() })).into_response(),
    }
}

fn emit_human_event(computer_id: &str, kind: &str, reason: &str, run_id: &str, extra: Map<String, Value>) {
    let mut data = Map::new();
    data.insert("computer_id".into(), json!(computer_id));
    data.insert("reason".into(), json!(reason));
    data.insert("run_id".into(), json!(run_id));
    data.insert("live_view".into(), json!(true));
    data.insert("input_enabled".into(), json!(true));
    for (k, v) in extra {
        data.insert(k, v);
    }
    let event = json!({
        "type": format!("computer.{kind}"),
        "ts": chrono::Utc::now().to_rfc3339(),
        "data": data,
    });
    let _ = crate::computer_toolset::ACTION_EVENTS.send((computer_id.to_string(), event));
}

/// Guests: release the agent's lease so the person can drive during a
/// window (request_human, a block-page hold).
pub(crate) async fn release_for_person(state: &Arc<AppState>, computer_id: &str, caller: &lease::Holder) -> Result<(), Fail> {
    let (db, cid, caller) = (state.db.clone(), computer_id.to_string(), caller.clone());
    let released = tokio::task::spawn_blocking(move || {
        let conn = db.connect()?;
        lease::release(&conn, &cid, &caller, chrono::Utc::now().timestamp())
    })
    .await;
    match released {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(Fail::from(format!("couldn't release control for the human window: {e}"))),
        Err(_) => Err(Fail::from("internal error releasing control")),
    }
}

/// Guests: take the lease back after a person's window. A person who is
/// still driving keeps control (agents never preempt a person): after 15 s
/// this answers `Ok(Some(holder label))` and the agent stays off the input.
/// While the breaker holds this computer or run (`computer_breaker`), the
/// agent does not take control back: `breaker_paused` until a person resumes.
pub(crate) async fn take_back_after_person(state: &Arc<AppState>, computer_id: &str, caller: &lease::Holder) -> Result<Option<Option<String>>, Fail> {
    let (db, cid, run) = (state.db.clone(), computer_id.to_string(), caller.id.clone());
    if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || crate::computer_breaker::holds_computer(&db.connect()?, &cid, &run)).await {
        return Err(Fail::coded(
            crate::computer_breaker::BREAKER_PAUSED,
            crate::computer_breaker::Block::Paused { scope: String::new(), state: "paused".into(), reason: None }.message(),
        ));
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (db, cid, caller) = (state.db.clone(), computer_id.to_string(), caller.clone());
        let took = tokio::task::spawn_blocking(move || {
            let conn = db.connect().map_err(|e| lease::TakeError::Db(e.to_string()))?;
            lease::take(&conn, &cid, &caller, chrono::Utc::now().timestamp())
        })
        .await;
        match took {
            Ok(Ok(_)) => return Ok(None),
            Ok(Err(lease::TakeError::Held(held))) => {
                if std::time::Instant::now() >= deadline {
                    return Ok(Some(held.holder.label));
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Ok(Err(lease::TakeError::Db(e))) => return Err(Fail::from(format!("couldn't take control back after the human window: {e}"))),
            Err(_) => return Err(Fail::from("internal error taking control back")),
        }
    }
}

// ---------------------------------------------------------------------------
// request_human { secret }: a masked box for a one-off value.
// ---------------------------------------------------------------------------

/// How long the masked box waits for the person.
const SECRET_TTL: Duration = Duration::from_secs(600);

/// What the person sent through `POST /computers/:id/secret`. Not `Debug`:
/// the value must never reach a log line.
pub struct SecretReply {
    /// `None` = the person cancelled.
    pub text: Option<String>,
    pub save_as: Option<String>,
    /// The typing outcome goes back to the route so the box can show an error.
    pub ack: tokio::sync::oneshot::Sender<Result<(), String>>,
}

struct SecretGate {
    tx: tokio::sync::oneshot::Sender<SecretReply>,
    label: String,
    since: std::time::Instant,
}

/// At most one pending secret request per computer.
static SECRET_GATES: Lazy<Mutex<HashMap<String, SecretGate>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// Why a secret could not be delivered.
pub enum SecretError {
    /// No request is pending (never asked, answered, cancelled or expired): 409.
    NoPending,
    /// Typing it into the computer failed.
    Failed(String),
}

/// Is a secret request pending on this computer? (label, seconds waiting)
pub fn secret_pending(computer_id: &str) -> Option<(String, u64)> {
    SECRET_GATES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(computer_id)
        .map(|g| (g.label.clone(), g.since.elapsed().as_secs()))
}

/// Hand the person's value (or their cancel) to the waiting `request_human`
/// call, which types it and answers. The value moves through a channel; it is
/// never stored, logged or put in an event.
pub async fn secret_supply(
    computer_id: &str,
    text: Option<String>,
    save_as: Option<String>,
) -> Result<(), SecretError> {
    let gate = SECRET_GATES.lock().unwrap_or_else(|p| p.into_inner()).remove(computer_id);
    let Some(gate) = gate else { return Err(SecretError::NoPending) };
    let (ack, ack_rx) = tokio::sync::oneshot::channel();
    if gate.tx.send(SecretReply { text, save_as, ack }).is_err() {
        return Err(SecretError::NoPending);
    }
    match tokio::time::timeout(Duration::from_secs(45), ack_rx).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(e))) => Err(SecretError::Failed(e)),
        _ => Err(SecretError::Failed("the computer didn't confirm the field was filled".into())),
    }
}

fn secret_result(message: String, is_error: bool) -> ToolsetResult {
    ToolsetResult {
        is_error,
        content: vec![text(message)],
        browser_state: None,
        screen: screen_info(None),
        error: None,
    }
}

/// request_human with `secret`: show the person a masked box, wait for the
/// value, type it into the focused field through the same path as
/// `use_credential`, and answer with only that the field was filled. The agent
/// keeps control of the computer the whole time; the value never enters the
/// model context, the event stream, the audit row or the transcript.
async fn request_secret(
    user: &AuthUser,
    computer: &ComputerResponse,
    target: &Target,
    input: &Value,
    run_id: &str,
) -> Result<ToolsetResult, Fail> {
    let spec = input.get("secret").cloned().unwrap_or(Value::Null);
    let label = spec
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .ok_or_else(|| Fail::from("secret needs a label that says what to ask the person for"))?
        .chars()
        .take(120)
        .collect::<String>();
    let field = spec.get("field").and_then(Value::as_str).map(str::trim).filter(|f| !f.is_empty()).map(|f| f.chars().take(80).collect::<String>());
    let domain = spec.get("domain").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty()).map(str::to_string);
    let element_id = spec.get("element_id").and_then(Value::as_str).map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);
    // Refuse before asking the person: on this device the value goes into
    // one element only, never into whatever window is in front.
    if matches!(target, Target::ThisDevice) && element_id.is_none() {
        return Err(Fail::from(
            "On this device the masked box writes the value straight into one field. Call read_ui, then request_human again with secret.element_id set to the field's id; if the field has no element id, call plain request_human so the person fills it themselves.",
        ));
    }
    secret_route(target, element_id.as_deref())?;

    let (tx, rx) = tokio::sync::oneshot::channel::<SecretReply>();
    {
        let mut gates = SECRET_GATES.lock().unwrap_or_else(|p| p.into_inner());
        if gates.contains_key(&computer.id) {
            return Err(Fail::from("a secret request is already waiting on this computer"));
        }
        gates.insert(computer.id.clone(), SecretGate { tx, label: label.clone(), since: std::time::Instant::now() });
    }
    // The label and field are what the model asked for; the value is not known yet.
    emit_human_event(&computer.id, "secret_requested", &label, run_id, {
        let mut m = Map::new();
        m.insert("label".into(), json!(label));
        m.insert("field".into(), json!(field));
        m.insert("domain".into(), json!(domain));
        m.insert("ttl_ms".into(), json!(SECRET_TTL.as_millis() as u64));
        m.insert("can_save".into(), json!(true));
        m.insert("input_enabled".into(), json!(false));
        m
    });
    crate::computer_block::push_to_owner(
        &user.user_id,
        json!({ "kind": "aci_human", "run_id": run_id, "computer_id": computer.id, "reason": label, "secret": true }),
    );

    let waited = tokio::time::timeout(SECRET_TTL, rx).await;
    SECRET_GATES.lock().unwrap_or_else(|p| p.into_inner()).remove(&computer.id);

    let reply = match waited {
        Ok(Ok(reply)) => reply,
        Ok(Err(_)) => return Ok(secret_result(format!("The request for '{label}' was withdrawn."), true)),
        Err(_) => {
            emit_human_event(&computer.id, "secret_cancelled", &label, run_id, {
                let mut m = Map::new();
                m.insert("expired".into(), json!(true));
                m
            });
            return Ok(secret_result(
                format!("The person didn't provide '{label}' within 10 minutes. The field is still empty."),
                true,
            ));
        }
    };

    let Some(value) = reply.text else {
        emit_human_event(&computer.id, "secret_cancelled", &label, run_id, {
            let mut m = Map::new();
            m.insert("expired".into(), json!(false));
            m
        });
        let _ = reply.ack.send(Ok(()));
        return Ok(secret_result(format!("The person declined to provide '{label}'. The field is still empty."), true));
    };

    // Screen later screenshots and observations for this value.
    crate::aci_credentials::remember_ephemeral_secret(&user.user_id, &value);

    let typed = type_secret(target, &value, element_id.as_deref()).await;
    let mut saved = false;
    let mut save_note: Option<String> = None;
    if typed.is_ok() {
        if let Some(name) = reply.save_as.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            let created = crate::aci_credentials::CREDENTIALS.create(
                &user.user_id,
                name,
                crate::aci_credentials::CredentialType::Env,
                &value,
                domain.as_deref(),
            );
            saved = created.is_ok();
            if !saved {
                save_note = Some(format!("It was typed, but couldn't be saved as '{name}' (name taken, invalid, or no vault key)."));
            }
        }
    }
    drop(value);

    match typed {
        Ok(()) => {
            emit_human_event(&computer.id, "secret_supplied", &label, run_id, {
                let mut m = Map::new();
                m.insert("saved".into(), json!(saved));
                m
            });
            let _ = reply.ack.send(match save_note {
                Some(note) => Err(note),
                None => Ok(()),
            });
            let into = element_id.as_deref().map_or_else(|| "the focused field".to_string(), |e| format!("element {e}"));
            Ok(secret_result(format!("The person provided '{label}' and it was written into {into}."), false))
        }
        Err(fail) => {
            let _ = reply.ack.send(Err("couldn't fill the field".to_string()));
            Err(fail)
        }
    }
}

fn human_result(reason: &str, timed_out: bool, resumed: bool, app_quit: bool) -> ToolsetResult {
    ToolsetResult {
        is_error: false,
        content: vec![text(format!(
            "Human window closed ({reason}). {}.{}{}",
            if timed_out { "Timed out" } else { "The person signaled done" },
            if resumed {
                " The session has control again."
            } else {
                " A person still holds control; your next action will ask them to hand it back."
            },
            if app_quit { " The app they were using is closed now." } else { "" },
        ))],
        browser_state: None,
        screen: screen_info(None),
        error: None,
    }
}

// ---------------------------------------------------------------------------
// use_credential: resolve from a backend, write into the element the model picked (this device) or the run's field (guests).
// The value never enters the model context, the logs, or the audit row;
// verification is by outcome (field filled, redacted audit row).
// ---------------------------------------------------------------------------

/// Resolve a credential for computer use: the plaintext plus the record's
/// type and its app/domain binding (when the record carries one).
struct ResolvedForUse {
    credential_type: crate::aci_credentials::CredentialType,
    value: String,
    bind: Option<String>,
}

/// Which credential backends answer on this machine (the credentials guide
/// and the schema endpoint report this). `bw`/`op` are team-vault CLIs.
pub fn credential_backends() -> Vec<(&'static str, bool)> {
    vec![
        ("vault", true),
        ("keychain", OS_KEYCHAIN_SUPPORTED),
        ("bitwarden", which_like("bw")),
        ("onepassword", which_like("op")),
    ]
}

/// The OS credential store backs source "keychain": the macOS Keychain or
/// the Windows Credential Manager. Elsewhere there is none.
const OS_KEYCHAIN_SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// What source "keychain" is called on this OS, for messages.
const OS_KEYCHAIN_NAME: &str = if cfg!(target_os = "windows") {
    "this computer's Windows Credential Manager"
} else {
    "this Mac's Keychain"
};

fn which_like(name: &str) -> bool {
    find_on_path(name).is_some()
}

/// Find a CLI on PATH. PATH is split with the OS's list separator (`:` on
/// Unix, `;` on Windows), not the directory separator; on Windows the
/// executable extensions are tried too (`bw` from npm is `bw.cmd`).
fn find_on_path(name: &str) -> Option<std::path::PathBuf> {
    find_in_path_list(&std::env::var_os("PATH")?, name, cfg!(windows))
}

fn find_in_path_list(paths: &std::ffi::OsStr, name: &str, windows: bool) -> Option<std::path::PathBuf> {
    let names: Vec<String> = if windows {
        vec![format!("{name}.exe"), format!("{name}.cmd"), format!("{name}.bat"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(paths)
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
}

/// macOS Keychain backend: generic passwords under the `allternit.computer`
/// service, looked up by account name (`security find-generic-password`).
#[cfg(target_os = "macos")]
async fn keychain_secret(name: &str) -> Result<Option<String>, Fail> {
    let out = tokio::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "allternit.computer", "-a", name, "-w"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Fail::from(format!("couldn't reach the Keychain: {e}")))?;
    if !out.status.success() {
        return Ok(None); // No such item (or access denied): fall through.
    }
    Ok(Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string()))
}

/// Windows Credential Manager backend: generic credentials whose target is
/// `allternit.computer/<name>` (add one with
/// `cmdkey /generic:allternit.computer/<name> /user:<name> /pass:<value>`).
/// Only "not found" falls through; any other failure is an error.
#[cfg(target_os = "windows")]
async fn keychain_secret(name: &str) -> Result<Option<String>, Fail> {
    let target = format!("allternit.computer/{name}");
    tokio::task::spawn_blocking(move || wincred_read(&target))
        .await
        .map_err(|e| Fail::from(format!("couldn't reach the Windows Credential Manager: {e}")))?
}

#[cfg(target_os = "windows")]
fn wincred_read(target: &str) -> Result<Option<String>, Fail> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
    use windows_sys::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};

    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `wide` is NUL-terminated and outlives the call; `cred` is an out-pointer.
    let ok = unsafe { CredReadW(wide.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) };
    if ok == 0 {
        // SAFETY: reads this thread's last-error value.
        let err = unsafe { GetLastError() };
        if err == ERROR_NOT_FOUND {
            return Ok(None);
        }
        return Err(Fail::from(format!("couldn't read the Windows Credential Manager (error {err})")));
    }
    // SAFETY: CredReadW succeeded, so `cred` points at a valid CREDENTIALW whose
    // blob is CredentialBlobSize bytes; it is freed exactly once below.
    let bytes = unsafe {
        let c = &*cred;
        if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
        }
    };
    unsafe { CredFree(cred as *const std::ffi::c_void) };
    Ok(Some(decode_credential_blob(&bytes)))
}

/// Credential Manager blobs written by cmdkey and the Control Panel are
/// UTF-16LE; other tools store UTF-8. A NUL byte means UTF-16 (UTF-8 text
/// never has one); otherwise valid UTF-8 wins, then UTF-16.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn decode_credential_blob(bytes: &[u8]) -> String {
    let utf16 = || {
        if bytes.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16(&units).ok()
    };
    if bytes.contains(&0) {
        if let Some(s) = utf16() {
            return s.trim_end_matches('\0').to_string();
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => utf16().unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned()),
    }
}

/// No OS credential store here: an explicit `source: "keychain"` is an
/// error, never a silent "not found".
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn keychain_secret(_name: &str) -> Result<Option<String>, Fail> {
    Err(Fail::from(
        "source \"keychain\" isn't available on this OS (it uses the macOS Keychain or the Windows Credential Manager); use source \"vault\", \"bitwarden\" or \"onepassword\"",
    ))
}

/// Bitwarden CLI adapter (team vaults). Needs `bw` on PATH and an unlocked
/// session (`BW_SESSION`); the item is looked up by name.
async fn bitwarden_secret(name: &str) -> Result<Option<String>, Fail> {
    let Some(bw) = find_on_path("bw") else {
        return Err(Fail::from(
            "the Bitwarden CLI (bw) isn't installed on this computer; install it or use source \"vault\" or \"keychain\"",
        ));
    };
    let out = tokio::process::Command::new(bw)
        .args(["get", "password", name])
        .env("BW_SESSION", std::env::var("BW_SESSION").unwrap_or_default())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Fail::from(format!("couldn't run the Bitwarden CLI: {e}")))?;
    if !out.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string()))
}

/// 1Password CLI adapter (team vaults). Needs `op` on PATH and a signed-in
/// account; reads the item's password field.
async fn onepassword_secret(name: &str) -> Result<Option<String>, Fail> {
    let Some(op) = find_on_path("op") else {
        return Err(Fail::from(
            "the 1Password CLI (op) isn't installed on this computer; install it or use source \"vault\" or \"keychain\"",
        ));
    };
    let out = tokio::process::Command::new(op)
        .args(["item", "get", name, "--fields", "label=password", "--reveal"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Fail::from(format!("couldn't run the 1Password CLI: {e}")))?;
    if !out.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&out.stdout).trim_end().to_string()))
}

/// Resolve the credential from the requested source (the sealed vault, then
/// the OS credential store — macOS Keychain / Windows Credential Manager — by default). Never logs the value.
async fn resolve_credential(user: &AuthUser, input: &Value) -> Result<ResolvedForUse, Fail> {
    let name = input.get("name").and_then(Value::as_str).unwrap_or_default();
    if name.is_empty() {
        return Err(Fail::from("use_credential needs the credential's name"));
    }
    let source = input.get("source").and_then(Value::as_str);

    if source.is_none() || source == Some("vault") {
        if let Some((credential_type, value, bind)) =
            crate::aci_credentials::CREDENTIALS.open_for_computer_use(&user.user_id, name)
        {
            return Ok(ResolvedForUse { credential_type, value, bind });
        }
    }
    if (source.is_none() && OS_KEYCHAIN_SUPPORTED) || source == Some("keychain") {
        if let Some(value) = keychain_secret(name).await? {
            return Ok(ResolvedForUse { credential_type: crate::aci_credentials::CredentialType::Env, value, bind: None });
        }
    }
    if source == Some("bitwarden") {
        if let Some(value) = bitwarden_secret(name).await? {
            return Ok(ResolvedForUse { credential_type: crate::aci_credentials::CredentialType::Env, value, bind: None });
        }
    }
    if source == Some("onepassword") {
        if let Some(value) = onepassword_secret(name).await? {
            return Ok(ResolvedForUse { credential_type: crate::aci_credentials::CredentialType::Env, value, bind: None });
        }
    }
    let where_ = match source {
        Some(s) => format!("source '{s}'"),
        None if OS_KEYCHAIN_SUPPORTED => format!("the vault or {OS_KEYCHAIN_NAME}"),
        None => "the vault".to_string(),
    };
    let os_hint = if cfg!(target_os = "windows") {
        " or `cmdkey /generic:allternit.computer/<name> /user:<name> /pass:<value>`"
    } else if cfg!(target_os = "macos") {
        " or `security add-generic-password -s allternit.computer -a <name> -w`"
    } else {
        ""
    };
    Err(Fail::from(format!(
        "no credential named '{name}' in {where_}. Add one with POST /api/aci/credentials{os_hint}."
    )))
}

/// The refusal on this device when no element id was given. The model gets
/// the way forward in the same message.
pub(crate) const SECRET_NEEDS_ELEMENT: &str = "On this device a secret is written straight into one field, never typed into whatever window is in front. Call read_ui, find the password or text field, and call again with element_id set to that field's id. If the field has no element id, call request_human with secret { label, element_id } so the person types it into the masked box, or plain request_human so they fill the field themselves.";

/// How a secret reaches the computer. Never "type into the front window" on
/// this device: the Safari spike (2026-11-26) put a dummy secret into a
/// window that wasn't the target through exactly that route.
#[derive(Debug, PartialEq)]
pub(crate) enum SecretRoute {
    /// This device: an accessibility value write on that element, with no
    /// focus step (focusing steals the key window) and no key fallback
    /// (driver `act` `{op: "set_value", focus: false}`).
    ElementValue { element_id: String },
    /// A guest: the element write when an id is given, else typed on the
    /// run's own display (or the guest's one desktop).
    Guest { element_id: Option<String> },
}

/// Pick the route, or refuse. Pure, so the "never desktop typing on this
/// device" rule is tested without a driver.
pub(crate) fn secret_route(target: &Target, element_id: Option<&str>) -> Result<SecretRoute, Fail> {
    let id = element_id.map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);
    match target {
        Target::ThisDevice => match id {
            // A vision element is a screen position: writing to it means
            // clicking and typing at the screen.
            Some(e) if e.starts_with('v') => Err(Fail::from(
                "element_id must be an accessibility element from read_ui (not a vision element 'v…'); a secret is never typed at a screen position on this device",
            )),
            Some(e) => Ok(SecretRoute::ElementValue { element_id: e }),
            None => Err(Fail::from(SECRET_NEEDS_ELEMENT)),
        },
        Target::Guest { .. } => Ok(SecretRoute::Guest { element_id: id }),
        Target::Browser { .. } => Err(Fail::from("use_credential doesn't run on the browser toolset")),
    }
}

/// The driver call for a value-only element write. The value travels only in
/// this request (local driver socket or the base64 guest RPC line).
pub(crate) fn element_value_params(element_id: &str, value: &str) -> Value {
    json!({ "id": element_id, "op": "set_value", "value": value, "focus": false })
}

/// Write the resolved value into a field, per target. On this device it is
/// an element value write through the local driver sidecar only (no CLI
/// fallback, whose argv would carry the value). On a guest it is the element
/// write when an id is given, then typing scoped to the run's own display
/// (`computer_agent_display`; the guest driver adds `display`, the xdotool
/// path exports it), as before. The value is never written to logs, the
/// audit row, or the model result; the driver's reply is dropped unread.
async fn type_secret(target: &Target, value: &str, element_id: Option<&str>) -> Result<(), Fail> {
    match secret_route(target, element_id)? {
        SecretRoute::ElementValue { element_id } => {
            driver_op("act", &element_value_params(&element_id, value)).await.map(|_| ()).map_err(|f| {
                Fail::from(format!(
                    "couldn't write the secret into element {element_id}: {}. Nothing was typed. Call read_ui for a fresh id, or call request_human so the person fills it.",
                    f.message
                ))
            })
        }
        SecretRoute::Guest { element_id } => type_secret_guest(target, value, element_id.as_deref()).await,
    }
}

async fn type_secret_guest(target: &Target, value: &str, element_id: Option<&str>) -> Result<(), Fail> {
    let driver_up = crate::guest_driver::guest_driver_available(target).await;
    if driver_up {
        if let Some(id) = element_id {
            match crate::guest_driver::guest_driver_raw(target, "act", element_value_params(id, value), Duration::from_secs(30)).await {
                Ok(_) => return Ok(()),
                // Guests keep their typing path: one agent per display, so
                // the focused field is the run's own.
                Err(e) => tracing::debug!(error = %e.message, "guest element write refused; typing on the run's display"),
            }
        }
        return crate::guest_driver::guest_driver_raw(
            target,
            "pixel_type_text",
            json!({ "scope": "desktop", "text": value }),
            Duration::from_secs(30),
        )
        .await
        .map(|_| ());
    }
    match target {
        Target::Guest { os, .. } if os == "windows" => {
            let script = format!(
                "$t = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))\n$t = [regex]::Replace($t, '[+^%~(){{}}\\[\\]]', '{{$0}}')\nAdd-Type -AssemblyName System.Windows.Forms\n[System.Windows.Forms.SendKeys]::SendWait($t)",
                B64.encode(value.as_bytes())
            );
            windows_exec(target, &script).await.map(|_| ()).map_err(Fail::from)
        }
        _ => {
            let b64 = B64.encode(value.as_bytes());
            guest_exec(
                target,
                &format!("printf %s '{b64}' | base64 -d > /tmp/.allternit-cred && xdotool type --delay 12 -- \"$(cat /tmp/.allternit-cred)\"; rc=$?; rm -f /tmp/.allternit-cred; exit $rc"),
            )
            .await
            .map(|_| ())
            .map_err(Fail::from)
        }
    }
}

/// `page`: write only into this page (a fill a Vault rule allowed). `None`: a person approved it.
async fn use_credential(
    user: &AuthUser,
    target: &Target,
    input: &Value,
    page: Option<(crate::computer_login_page::Fill<'_>, &str)>,
) -> Result<ToolsetResult, Fail> {
    let name = input.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let kind = input.get("kind").and_then(Value::as_str).unwrap_or("secret");
    let element_id = input.get("element_id").and_then(Value::as_str).map(str::trim).filter(|e| !e.is_empty()).map(str::to_string);
    // Where it goes is settled before the secret is opened: on this device
    // only an element value write, never typing into the front window.
    secret_route(target, element_id.as_deref())?;
    let resolved = resolve_credential(user, input).await?;
    // Every tool result is screened for this value from now on (keychain / Bitwarden / 1Password
    // values are not in the vault's screening set).
    crate::authority::secrets::attach_for_user(&user.user_id, &resolved.value);

    // The binding check: a bound credential only types into its app/domain.
    if let Some(bind) = &resolved.bind {
        let declared = input.get("domain").and_then(Value::as_str).map(str::trim).filter(|d| !d.is_empty());
        match declared {
            Some(d) if d.eq_ignore_ascii_case(bind) => {}
            Some(d) => return Err(Fail::from(format!("credential '{name}' is bound to '{bind}', not '{d}'"))),
            None => return Err(Fail::from(format!("credential '{name}' is bound to '{bind}'; pass domain '{bind}' to confirm where it types"))),
        }
    }

    use crate::aci_credentials::CredentialType;
    let value = match (kind, resolved.credential_type) {
        ("totp", _) => crate::aci_credentials::totp_code(&resolved.value, chrono::Utc::now().timestamp() as u64, 6)
            .ok_or_else(|| Fail::from(format!("couldn't generate a TOTP code from credential '{name}' (is it a base32 seed?)")))?,
        ("secret", CredentialType::TotpSecret) => {
            return Err(Fail::from(format!("credential '{name}' is a TOTP seed; use kind \"totp\" (the seed itself is never typed)")))
        }
        ("secret", _) => resolved.value,
        (other, _) => return Err(Fail::from(format!("unknown use_credential kind '{other}' (secret or totp)"))),
    };

    if let Some((fill, host)) = page {
        // Never typed some other way: the rule covers this page and no other place.
        if !crate::computer_login_page::fill(fill, host, &value).await {
            return Err(Fail::from(format!(
                "Credential '{name}' was not written: the page in front is no longer the login field on {host}. Look at the page and call use_credential again."
            )));
        }
    } else {
        type_secret(target, &value, element_id.as_deref()).await?;
    }
    // The result names the credential, never the value.
    let into = element_id.as_deref().map_or_else(|| "the focused field".to_string(), |e| format!("element {e}"));
    Ok(ToolsetResult {
        is_error: false,
        content: vec![text(format!("Credential '{name}' written into {into}."))],
        browser_state: None,
        screen: screen_info(None),
        error: None,
    })
}

/// Tests: the driver's `human_window`, by app name or pid. An app nobody
/// added has no driver behind it.
#[cfg(test)]
mod fake_driver {
    use super::*;

    struct App {
        name: String,
        pid: i64,
        bring: Value,
        calls: Vec<Value>,
    }

    static APPS: Lazy<Mutex<Vec<App>>> = Lazy::new(|| Mutex::new(Vec::new()));

    /// Add an app on the agents' screen; `bring` is the driver's answer to that op.
    pub fn add(name: &str, pid: i64, bring: Value) {
        APPS.lock().unwrap().push(App { name: name.into(), pid, bring, calls: Vec::new() });
    }

    /// Every call this app got, as sent.
    pub fn calls(pid: i64) -> Vec<Value> {
        APPS.lock().unwrap().iter().find(|a| a.pid == pid).map(|a| a.calls.clone()).unwrap_or_default()
    }

    pub async fn rpc(p: Value) -> Result<td::DriverReply, td::DriverFailure> {
        let mut apps = APPS.lock().unwrap();
        let app = apps
            .iter_mut()
            .find(|a| p["app"] == a.name.as_str() || p["pid"] == a.pid)
            .ok_or_else(|| td::DriverFailure::Unavailable("no driver".into()))?;
        app.calls.push(p.clone());
        Ok(td::DriverReply::Ok(match p["op"].as_str().unwrap_or_default() {
            "probe" => json!({ "ok": true, "app": { "name": app.name, "pid": app.pid, "window_id": 7 }, "can_bring": true, "was_own": true, "picture": true }),
            "bring" => app.bring.clone(),
            "return" => json!({ "ok": true, "app_returned": true, "front_restored": true }),
            "picture" => json!({ "ok": true, "png_base64": "cG5n", "width": 2, "height": 1, "hash": "h1" }),
            _ => json!({ "ok": true }),
        }))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_lookup_splits_on_the_list_separator_not_the_dir_separator() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(b.path().join("bw"), b"").unwrap();
        let list = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(super::find_in_path_list(&list, "bw", false), Some(b.path().join("bw")));
        assert_eq!(super::find_in_path_list(&list, "op", false), None);
        // A directory named like the tool is not the tool.
        std::fs::create_dir(a.path().join("op")).unwrap();
        assert_eq!(super::find_in_path_list(&list, "op", false), None);
    }

    #[test]
    fn path_lookup_tries_windows_executable_extensions() {
        let a = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("bw.cmd"), b"").unwrap();
        std::fs::write(a.path().join("op.exe"), b"").unwrap();
        let list = std::env::join_paths([a.path()]).unwrap();
        assert_eq!(super::find_in_path_list(&list, "bw", true), Some(a.path().join("bw.cmd")));
        assert_eq!(super::find_in_path_list(&list, "op", true), Some(a.path().join("op.exe")));
        assert_eq!(super::find_in_path_list(&list, "bw", false), None);
    }

    #[test]
    fn credential_blobs_decode_utf16_from_cmdkey_and_utf8_from_others() {
        let utf16: Vec<u8> = "hunter2".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(super::decode_credential_blob(&utf16), "hunter2");
        assert_eq!(super::decode_credential_blob(b"abcd"), "abcd");
        assert_eq!(super::decode_credential_blob("pässwörd".as_bytes()), "pässwörd");
        assert_eq!(super::decode_credential_blob(b""), "");
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn v2_member_list_is_the_spec_set() {
        assert_eq!(V2_MEMBERS, ["read_ui", "act", "run_batch", "verify", "request_human", "use_credential", "run_subtask", "run_parallel", "run_skill", "skills"]);
        assert!(is_v2_member("read_ui"));
        assert!(!is_v2_member("left_click"));
        assert!(!is_v2_member("screenshot"));
    }

    #[test]
    fn text_entry_ops_need_approval_only_off_sandbox() {
        // act: set_value/select/press type text; click/focus/menu don't.
        assert!(v2_member_needs_approval("act", &json!({ "op": "set_value" }), false));
        assert!(v2_member_needs_approval("act", &json!({ "op": "press" }), false));
        assert!(!v2_member_needs_approval("act", &json!({ "op": "click" }), false));
        assert!(!v2_member_needs_approval("act", &json!({ "op": "menu" }), false));
        // Sandboxed targets run without per-action approval.
        assert!(!v2_member_needs_approval("act", &json!({ "op": "set_value" }), true));
        // run_batch: approval when any act step enters text.
        let batch = json!({ "steps": [
            { "act": { "id": "e1", "op": "click" } },
            { "act": { "id": "e2", "op": "set_value", "value": "hi" }, "expect": { "id": "e2", "value": "hi" } },
        ] });
        assert!(v2_member_needs_approval("run_batch", &batch, false));
        let clicks_only = json!({ "steps": [{ "act": { "id": "e1", "op": "click" } }] });
        assert!(!v2_member_needs_approval("run_batch", &clicks_only, false));
        // verify / read_ui / request_human never upgrade.
        for m in ["verify", "read_ui", "request_human", "use_credential"] {
            assert!(!v2_member_needs_approval(m, &json!({}), false), "{m}");
        }
    }

    // ---- needs you, one app: real queue, routes and database; only the driver is faked ----

    fn owner(id: &str) -> AuthUser {
        AuthUser { user_id: id.into(), email: None, name: None, avatar_url: None, tenant_id: None, organization_id: None, organization_role: None, organization_slug: None }
    }

    /// A state with this device registered to `user`, under an id of its own
    /// (the ask queues are shared by the process).
    async fn this_mac(user: &str) -> (Arc<AppState>, ComputerResponse) {
        let dir = std::env::temp_dir().join(format!("allternit-ask-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_helpers::app_state(&dir).await;
        let id = format!("mac-{}", uuid::Uuid::new_v4().simple());
        st.db
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO computers (id, kind, provider, status, owner_type, owner_id, name, os, native_id, billing_source)
                 VALUES (?1, 'local', ?2, 'running', 'user', ?3, 'My Mac', 'macos', ?1, 'free')",
                rusqlite::params![id, crate::computer_routes::THIS_DEVICE_PROVIDER, user],
            )
            .unwrap();
        let computer = crate::computer_routes::fetch_computer(&st, &owner(user), &id).await.unwrap().unwrap();
        (st, computer)
    }

    /// The agent's `request_human` call, running.
    fn ask(st: &Arc<AppState>, user: &str, computer: &ComputerResponse, run: &str, input: Value) -> tokio::task::JoinHandle<Result<ToolsetResult, Fail>> {
        let (st, user, computer, run) = (st.clone(), owner(user), computer.clone(), run.to_string());
        tokio::spawn(async move { request_human(&st, &user, &computer, &Target::ThisDevice, &input, &run).await })
    }

    type Events = tokio::sync::broadcast::Receiver<(String, Value)>;

    /// The next `computer.<kind>` event of this computer.
    async fn next_event(rx: &mut Events, computer_id: &str, kind: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match rx.recv().await {
                    Ok((cid, ev)) if cid == computer_id && ev["type"] == format!("computer.{kind}") => return ev["data"].clone(),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("event stream closed: {e}"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no computer.{kind}"))
    }

    fn person() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-allternit-human-proof", crate::subscription_routes::test_desktop_proof().parse().unwrap());
        h
    }

    async fn read(res: Response) -> (StatusCode, Value) {
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn act(st: &Arc<AppState>, user: &str, computer: &ComputerResponse, headers: HeaderMap, ask_id: &Value, action: &str) -> (StatusCode, Value) {
        let body = Bytes::from(json!({ "ask_id": ask_id, "action": action }).to_string());
        read(post_human_window(State(st.clone()), Extension(owner(user)), None, Path(computer.id.clone()), headers, body).await).await
    }

    async fn human_done(st: &Arc<AppState>, user: &str, computer: &ComputerResponse, headers: HeaderMap, body: &str) -> (StatusCode, Value) {
        read(post_human_done(State(st.clone()), Extension(owner(user)), None, Path(computer.id.clone()), headers, Bytes::from(body.to_string())).await).await
    }

    async fn on_show(st: &Arc<AppState>, user: &str, computer: &ComputerResponse) -> Value {
        read(get_human_window(State(st.clone()), Extension(owner(user)), Path(computer.id.clone()), HeaderMap::new()).await).await.1["ask"].clone()
    }

    fn bring_ok() -> Value {
        json!({ "ok": true, "was_own": true, "prev_front_pid": 42 })
    }

    fn returns(pid: i64) -> Vec<Value> {
        fake_driver::calls(pid).into_iter().filter(|c| c["op"] == "return").collect()
    }

    #[tokio::test]
    async fn only_the_owner_in_person_brings_the_app_and_done_sends_it_back() {
        let (st, mac) = this_mac("ask-u1").await;
        fake_driver::add("AskAppOne", 9101, bring_ok());
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        let call = ask(&st, "ask-u1", &mac, "ask-run-1", json!({ "reason": "Sign in", "app": "AskAppOne" }));
        let asked = next_event(&mut rx, &mac.id, "human_requested").await;
        assert_eq!((&asked["app"]["name"], &asked["app_place"], &asked["can_bring"], &asked["phase"]), (&json!("AskAppOne"), &json!("own"), &json!(true), &json!("asked")));
        let id = &asked["ask_id"];

        let (status, body) = act(&st, "ask-u1", &mac, HeaderMap::new(), id, "bring").await;
        assert_eq!((status, &body["error"]), (StatusCode::FORBIDDEN, &json!("person_required")));
        // An agent can't borrow the person's proof, on the new route or the older one.
        let mut agent = person();
        agent.insert("x-allternit-agent-id", "bot_7".parse().unwrap());
        for (status, body) in [act(&st, "ask-u1", &mac, agent.clone(), id, "bring").await, human_done(&st, "ask-u1", &mac, agent, "").await] {
            assert_eq!((status, &body["error"]), (StatusCode::FORBIDDEN, &json!("machine_caller")));
        }
        assert!(fake_driver::calls(9101).iter().all(|c| c["op"] == "probe"), "nothing moved");

        let (status, body) = act(&st, "ask-u1", &mac, person(), id, "bring").await;
        assert_eq!((status, &body["phase"]), (StatusCode::OK, &json!("here")));
        assert_eq!(next_event(&mut rx, &mac.id, "human_window_changed").await["phase"], "here");
        assert_eq!(on_show(&st, "ask-u1", &mac).await["app_place"], "here");

        assert_eq!(act(&st, "ask-u1", &mac, person(), id, "done").await.1["phase"], "closed");
        assert!(!call.await.unwrap().unwrap().is_error);
        let resumed = next_event(&mut rx, &mac.id, "human_resumed").await;
        assert_eq!((&resumed["ask_id"], &resumed["app_returned"], &resumed["front_restored"], &resumed["resumed"]), (id, &json!(true), &json!(true), &json!(true)));
        let back = returns(9101);
        assert_eq!((back.len(), &back[0]["prev_front_pid"]), (1, &json!(42)));
        assert_eq!(act(&st, "ask-u1", &mac, person(), id, "bring").await.1["error"], "no_open_ask");
    }

    #[tokio::test]
    async fn a_timeout_and_a_dropped_call_both_send_the_app_back() {
        let (st, mac) = this_mac("ask-u2").await;
        fake_driver::add("AskAppTwo", 9102, bring_ok());
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();

        let call = ask(&st, "ask-u2", &mac, "ask-run-2", json!({ "app": "AskAppTwo", "timeout_ms": 1000 }));
        next_event(&mut rx, &mac.id, "human_requested").await;
        assert!(!call.await.unwrap().unwrap().is_error);
        let resumed = next_event(&mut rx, &mac.id, "human_resumed").await;
        assert_eq!((&resumed["timed_out"], &resumed["app_returned"]), (&json!(true), &json!(true)));
        assert_eq!(returns(9102).len(), 1, "sent though nothing was brought");

        let call = ask(&st, "ask-u2", &mac, "ask-run-2", json!({ "app": "AskAppTwo" }));
        let asked = next_event(&mut rx, &mac.id, "human_requested").await;
        assert_eq!(act(&st, "ask-u2", &mac, person(), &asked["ask_id"], "bring").await.0, StatusCode::OK);
        call.abort();
        let resumed = next_event(&mut rx, &mac.id, "human_resumed").await;
        assert_eq!((&resumed["ask_id"], &resumed["app_returned"], &resumed["resumed"]), (&asked["ask_id"], &json!(true), &json!(false)));
        assert_eq!(returns(9102).len(), 2);
        assert_eq!(on_show(&st, "ask-u2", &mac).await, Value::Null);
    }

    /// The bug: one gate per computer, so one "done" released both agents.
    #[tokio::test]
    async fn two_asks_take_turns_and_each_done_closes_one() {
        let (st, mac) = this_mac("ask-u3").await;
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        let first = ask(&st, "ask-u3", &mac, "ask-run-3a", json!({ "reason": "first" }));
        let one = next_event(&mut rx, &mac.id, "human_requested").await;
        let second = ask(&st, "ask-u3", &mac, "ask-run-3b", json!({ "reason": "second" }));
        while !run_has_ask("ask-run-3b") {
            tokio::task::yield_now().await;
        }
        assert_eq!(on_show(&st, "ask-u3", &mac).await["reason"], "first", "the second waits its turn");

        // The older route, with no body: the oldest ask only.
        let (status, body) = human_done(&st, "ask-u3", &mac, HeaderMap::new(), "").await;
        assert_eq!((status, body), (StatusCode::OK, json!({ "ok": true, "window_open": true })));
        first.await.unwrap().unwrap();
        let two = next_event(&mut rx, &mac.id, "human_requested").await;
        assert_eq!(two["reason"], "second");
        assert!(!second.is_finished(), "the first done did not release the second agent");

        // A late click on the first card names its ask: it can't close the second.
        let named = |id: &Value| json!({ "ask_id": id }).to_string();
        let (status, body) = human_done(&st, "ask-u3", &mac, HeaderMap::new(), &named(&one["ask_id"])).await;
        assert_eq!((status, &body["error"]), (StatusCode::CONFLICT, &json!("ask_changed")));
        assert_eq!(human_done(&st, "ask-u3", &mac, HeaderMap::new(), &named(&two["ask_id"])).await.0, StatusCode::OK);
        second.await.unwrap().unwrap();
        assert_eq!(human_done(&st, "ask-u3", &mac, HeaderMap::new(), &named(&two["ask_id"])).await.1["error"], "no_open_ask");
        assert_eq!(human_done(&st, "ask-u3", &mac, HeaderMap::new(), "{}").await.1, json!({ "ok": true, "window_open": false }));
    }

    #[tokio::test]
    async fn an_app_that_is_unknown_or_wont_come_forward_leaves_click_when_done() {
        let (st, mac) = this_mac("ask-u4").await;
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        // No driver behind this name: today's card.
        let call = ask(&st, "ask-u4", &mac, "ask-run-4", json!({ "app": "AskAppNobodyHas" }));
        let asked = next_event(&mut rx, &mac.id, "human_requested").await;
        assert!(asked.get("app").is_none() && asked["can_bring"] == false && asked["picture"] == false);
        assert_eq!(act(&st, "ask-u4", &mac, person(), &asked["ask_id"], "bring").await.1["error"], "cannot_bring");
        human_done(&st, "ask-u4", &mac, HeaderMap::new(), "").await;
        call.await.unwrap().unwrap();

        // Probed as movable, then refused.
        fake_driver::add("AskAppStuck", 9104, json!({ "ok": false, "was_own": false, "prev_front_pid": null, "reason": "cannot_raise" }));
        let call = ask(&st, "ask-u4", &mac, "ask-run-4", json!({ "app": "AskAppStuck" }));
        let asked = next_event(&mut rx, &mac.id, "human_requested").await;
        let (status, body) = act(&st, "ask-u4", &mac, person(), &asked["ask_id"], "bring").await;
        assert_eq!((status, &body["error"]), (StatusCode::CONFLICT, &json!("cannot_bring")));
        let now = on_show(&st, "ask-u4", &mac).await;
        assert_eq!((&now["phase"], &now["can_bring"]), (&json!("asked"), &json!(false)));
        // Stop ends the agent's call as stopped, not as done.
        assert_eq!(act(&st, "ask-u4", &mac, person(), &asked["ask_id"], "stop").await.0, StatusCode::OK);
        assert_eq!(call.await.unwrap().unwrap_err().code, Some("run_stopped"));
    }

    /// The bug: a run whose first call was the ask had no row (and a chat's
    /// next turn an ended one), so Stop was stored nowhere and the agent's
    /// next call with that run id went through.
    #[tokio::test]
    async fn stop_on_a_first_call_ask_blocks_the_runs_next_call() {
        use crate::computer_agents as agents;
        use crate::computer_breaker::{check, Block};
        let (st, mac) = this_mac("ask-u7").await;
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        let conn = st.db.connect().unwrap();
        let row = |id: &str| agents::get_run(&conn, "ask-u7", id).unwrap();

        // Turn one: the first call is an ask, answered. The row then ends like any other.
        let call = ask(&st, "ask-u7", &mac, "ask-run-7", json!({ "reason": "Sign in" }));
        next_event(&mut rx, &mac.id, "human_requested").await;
        let waiting = row("ask-run-7").expect("a row before the person can answer");
        assert_eq!((waiting.step_count, waiting.computer_id.as_deref()), (0, Some(mac.id.as_str())));
        conn.execute("UPDATE computer_agent_runs SET updated_at = '2020-01-01T00:00:00.000Z' WHERE run_id = 'ask-run-7'", []).unwrap();
        assert!(agents::sweep_idle(&conn).unwrap().is_empty(), "a run that waits isn't idle");
        human_done(&st, "ask-u7", &mac, HeaderMap::new(), "").await;
        call.await.unwrap().unwrap();
        assert_eq!(row("ask-run-7").unwrap().status, "working");
        conn.execute("UPDATE computer_agent_runs SET updated_at = '2020-01-01T00:00:00.000Z' WHERE run_id = 'ask-run-7'", []).unwrap();
        assert_eq!(agents::sweep_idle(&conn).unwrap().len(), 1, "idle again once answered");

        // Stopped: a run never seen before, and one its client had ended.
        agents::on_ask(&st, &owner("ask-u7"), &mac, &Target::ThisDevice, "ask-run-7b").await;
        agents::end_run(&conn, "ask-u7", "ask-run-7b", "done", None).unwrap().unwrap();
        for run in ["ask-run-7a", "ask-run-7b"] {
            let call = ask(&st, "ask-u7", &mac, run, json!({ "reason": "Sign in" }));
            let asked = next_event(&mut rx, &mac.id, "human_requested").await;
            assert_eq!(check(&conn, "ask-u7", Some(run), Some(&mac.id)).unwrap(), None);
            assert_eq!(act(&st, "ask-u7", &mac, person(), &asked["ask_id"], "stop").await.0, StatusCode::OK);
            assert_eq!(call.await.unwrap().unwrap_err().code, Some("run_stopped"));
            assert_eq!(check(&conn, "ask-u7", Some(run), Some(&mac.id)).unwrap(), Some(Block::RunStopped { run_id: run.into() }));
        }
    }

    #[tokio::test]
    async fn input_and_picture_work_only_while_their_ask_is_open() {
        let (st, mac) = this_mac("ask-u5").await;
        fake_driver::add("AskAppFive", 9105, bring_ok());
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        let call = ask(&st, "ask-u5", &mac, "ask-run-5", json!({ "app": "AskAppFive" }));
        let id = next_event(&mut rx, &mac.id, "human_requested").await["ask_id"].as_str().unwrap().to_string();
        let send = |body: Value| {
            let (st, mac) = (st.clone(), mac.id.clone());
            async move { read(post_human_input(State(st), Extension(owner("ask-u5")), None, Path(mac), person(), Bytes::from(body.to_string())).await).await }
        };

        assert_eq!(send(json!({ "ask_id": id, "kind": "key", "key": "return" })).await.0, StatusCode::OK);
        assert_eq!(send(json!({ "ask_id": id, "kind": "scroll", "dy": 90 })).await.0, StatusCode::OK);
        let sent: Vec<Value> = fake_driver::calls(9105).into_iter().filter(|c| c["op"] == "input").collect();
        assert_eq!((&sent[0]["key"], &sent[0]["pid"], &sent[0]["window_id"], &sent[1]["dy"]), (&json!("ENTER"), &json!(9105), &json!(7), &json!(5.0)));
        for bad in [json!({ "key": "cmd+q", "kind": "key" }), json!({ "kind": "tap", "x": 1.2, "y": 0.5 }), json!({ "kind": "tap" }), json!({ "kind": "scroll" }), json!({ "kind": "type", "text": 5 })] {
            let mut bad = bad;
            bad["ask_id"] = json!(id);
            let (status, body) = send(bad).await;
            assert_eq!((status, &body["error"]), (StatusCode::BAD_REQUEST, &json!("bad_input")));
        }
        assert_eq!(send(json!({ "ask_id": "ask_other", "kind": "key", "key": "TAB" })).await.1["error"], "ask_changed");
        assert_eq!(window_picture(&mac.id, "ask-u5", &id, None).await.unwrap()["png_base64"], "cG5n");
        assert_eq!(window_picture(&mac.id, "ask-u5", &id, Some("h1")).await.unwrap(), json!({ "unchanged": true, "hash": "h1" }));

        human_done(&st, "ask-u5", &mac, HeaderMap::new(), "").await;
        call.await.unwrap().unwrap();
        let before = fake_driver::calls(9105).len();
        assert_eq!(send(json!({ "ask_id": id, "kind": "type", "text": "hunter2" })).await.1["error"], "no_open_ask");
        assert_eq!(window_picture(&mac.id, "ask-u5", &id, None).await.unwrap_err(), HumanError::NoOpenAsk);
        assert_eq!(fake_driver::calls(9105).len(), before, "nothing reached the app");
    }

    #[tokio::test]
    async fn a_late_screen_reads_the_owners_ask_and_never_a_secret_one() {
        let (st, mac) = this_mac("ask-u6").await;
        let (user, target) = (owner("ask-u6"), Target::ThisDevice);
        let mut rx = crate::computer_toolset::ACTION_EVENTS.subscribe();
        // A masked-box ask is waiting: the lookup says nothing about it.
        let secret = {
            let (user, mac) = (user.clone(), mac.clone());
            tokio::spawn(async move { request_secret(&user, &mac, &target, &json!({ "secret": { "label": "Bank code", "element_id": "e7" } }), "ask-run-6").await })
        };
        let asked = next_event(&mut rx, &mac.id, "secret_requested").await;
        assert!(asked.get("ask_id").is_none());
        assert_eq!(on_show(&st, "ask-u6", &mac).await, Value::Null);

        let call = ask(&st, "ask-u6", &mac, "ask-run-6", json!({ "reason": "Solve the puzzle" }));
        let asked = next_event(&mut rx, &mac.id, "human_requested").await;
        let shown = on_show(&st, "ask-u6", &mac).await;
        assert_eq!((&shown["ask_id"], &shown["reason"], &shown["run_id"]), (&asked["ask_id"], &json!("Solve the puzzle"), &json!("ask-run-6")));
        assert!(chrono::DateTime::parse_from_rfc3339(shown["timeout_at"].as_str().unwrap()).is_ok());
        // Someone else on the same computer has no ask here.
        assert!(with_open_ask(&mac.id, Some("ask-stranger"), None, |_| ()).is_err());
        call.abort();
        secret.abort();
    }

    /// Security regression (Safari spike, 2026-11-26): use_credential on
    /// this device sent the secret through desktop-scope typing, which types
    /// into whatever window is in front; a dummy secret landed in a window
    /// that wasn't the target. On this device every input must either be
    /// refused or become a value-only write on one element.
    #[test]
    fn a_secret_never_goes_through_desktop_typing_on_this_device() {
        use crate::computer_toolset::Target;
        for element_id in [None, Some(""), Some("   "), Some("v3"), Some("e12"), Some(" e7 ")] {
            match super::secret_route(&Target::ThisDevice, element_id) {
                Ok(super::SecretRoute::ElementValue { element_id: id }) => {
                    assert!(!id.is_empty() && !id.starts_with('v'), "{element_id:?} -> {id}");
                    let params = super::element_value_params(&id, "S3cret-test-123");
                    assert_eq!(params["op"], "set_value");
                    assert_eq!(params["focus"], false, "no focus step: focusing steals the key window");
                    assert_eq!(params["id"], id.as_str());
                    assert!(params.get("scope").is_none() && params.get("text").is_none(), "never a typing call: {params}");
                }
                Ok(other) => panic!("{element_id:?} took {other:?} on this device"),
                Err(fail) => assert!(element_id.map(str::trim).filter(|e| !e.is_empty() && !e.starts_with('v')).is_none(), "{element_id:?} refused: {}", fail.message),
            }
        }
        let refused = super::secret_route(&Target::ThisDevice, None).unwrap_err().message;
        assert!(refused.contains("element_id") && refused.contains("request_human"), "the refusal says what to do: {refused}");
        assert_eq!(
            super::secret_route(&Target::ThisDevice, Some(" e7 ")).unwrap(),
            super::SecretRoute::ElementValue { element_id: "e7".into() }
        );
    }

    #[test]
    fn guests_run_structured_members_through_the_guest_driver() {
        // D1b: the guest image ships the driver, so guests no longer refuse
        // structured members statically; whether the driver answers is
        // probed at runtime (guest_structured_down / guest_driver).
        assert!(crate::computer_toolset::unsupported_reason("guest_linux", crate::computer_toolset::Toolset::Computer, "read_ui").is_none());
        assert!(crate::computer_toolset::unsupported_reason("guest_windows", crate::computer_toolset::Toolset::Computer, "use_credential").is_none());
        assert!(crate::computer_toolset::unsupported_reason("guest_linux", crate::computer_toolset::Toolset::Computer, "left_click").is_none());
        assert!(crate::computer_toolset::unsupported_reason("this_device", crate::computer_toolset::Toolset::Computer, "read_ui").is_none());
        assert!(crate::computer_toolset::unsupported_reason("browser_gateway", crate::computer_toolset::Toolset::Computer, "read_ui").is_some());
    }

    #[test]
    fn run_batch_timeout_scales_with_waits() {
        let small = json!({ "steps": [{ "act": { "id": "e", "op": "click" } }] });
        let big = json!({ "steps": [{ "wait_for": { "name": "Go" }, "timeout_ms": 60_000 }] });
        assert!(driver_timeout("run_batch", &small) >= Duration::from_secs(60));
        assert!(driver_timeout("run_batch", &big) > driver_timeout("run_batch", &small));
        assert!(driver_timeout("read_ui", &json!({ "target": "the Export button" })) >= Duration::from_secs(240));
        assert!(driver_timeout("read_ui", &json!({})) >= Duration::from_secs(60));
        assert!(driver_timeout("verify", &json!({})) < driver_timeout("run_batch", &small));
    }
}
