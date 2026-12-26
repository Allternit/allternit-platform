//! `live_run.v1`: the one envelope every Allternit Live surface reads (Desktop
//! Island and cursors, web and phone layout, PWA, iOS, Android, Gizzi).
//!
//! The schema is `spec/Contracts/live/v1/LiveRun.schema.json` and the human
//! contract is `handoffs/allternit-live-2026-12-19/CONTRACT.md`.
//!
//! ## Aggregator (step 2)
//!
//! A view over streams that already exist, kept in memory per owner. No new
//! transport, no new approval system:
//! * Agents-wall events (`computer_agents::AGENT_EVENTS`: `agent.upserted`,
//!   `agent.step`, `agent.ended`), the owner-scoped mirror of every
//!   `computer.action`, give the actors. One actor per bot (else per ACI run);
//!   a subtask's run counts as its parent's actor. A live agent run joins the
//!   owner's Live run that started it, or shares its thread or bot, or the
//!   owner's only open run; with none open, a new Live run is minted.
//! * `computer.confirmation_required` (`computer_toolset::ACTION_EVENTS`) and
//!   `bar_job` waiting_approval (`bar_routes::subscribe_jobs`) give `needsYou`.
//!   Answers resolve through the owning store: `aci_routes::aci_handoff_*`
//!   (which also runs the kernel decision) or `cowork_routes::decide_from_inbox`.
//! * Kernel approvals (`authority::approvals::pending_requests`, read each
//!   tick; money = the locked "Payments always need approval" rule, a `pay`
//!   ask) join the run whose actor lane or thread is their `runId`, and are
//!   answered through `authority::routes::resolve`. MCP elicitations (the
//!   engine's `/v1/event` stream) join the run whose thread is their chat
//!   session and are answered through `engine_reply_elicitation`. An ask that
//!   matches no run stays off every run (its own card answers it); one
//!   approval mirrored in two stores is listed once, from the specific store.
//! * Finished bar jobs and finished agent runs give `results`.
//!
//! Every change sends `live.run.changed` ([`subscribe`], read by
//! `events_feed`). A change of the phone-relevant part ([`LiveRun::relay`])
//! also writes one `runtime_user_events` row whose payload is
//! `{run: for_ledger(), relay}`; the cloud forwarder copies only `relay`.
//!
//! Display (Eoj's pick 2) is applied here: one active actor works `here`, two
//! or more go `own`, unless the person chose (`start.display`,
//! `set_display`). A cloud computer is always `own`; off macOS a local actor
//! is always `here` (background input is Mac-only).
//!
//! `voice.phase` is client-local: the voice session (`services/voice`) runs in
//! the client, so this process leaves it `idle` and clients overlay their own
//! voice state; `voice.lastLine` comes from `start` / `steer` text.
//!
//! Wire is camelCase; enum values are snake_case. Optional fields are left out
//! when empty, so a value survives a JSON round trip unchanged.
//!
//! Privacy (CONTRACT.md 5): `voice.partial` only rides the local live stream.
//! Anything written to the `bot_events` ledger or forwarded to cloud goes
//! through [`LiveRun::for_ledger`]; a phone gets only [`LiveRun::relay`].

use serde::{Deserialize, Serialize};

/// The contract version carried in `v`.
pub const LIVE_RUN_V: u8 = 1;
/// Event type on the events feed.
pub const LIVE_RUN_CHANGED: &str = "live.run.changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Listening,
    Working,
    /// Working, and nothing happens on the person's screen: every active
    /// actor is on its own screen.
    Away,
    NeedsYou,
    Done,
    Stopped,
    Error,
}

impl RunState {
    /// The run is over: no actor will act again.
    pub fn is_terminal(self) -> bool {
        matches!(self, RunState::Done | RunState::Stopped | RunState::Error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    Idle,
    Listening,
    Thinking,
    Speaking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker {
    You,
    Agent,
}

/// Where one actor works: `here` on the person's screen, `own` on its own
/// hidden screen (Mac parking display or a cloud computer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayPlace {
    Here,
    Own,
}

impl DisplayPlace {
    /// Eoj's pick (PLAN.md 7, decision 2): one actor works here, two or more
    /// go to their own screen.
    pub fn default_for(actor_count: usize) -> Self {
        if actor_count >= 2 {
            DisplayPlace::Own
        } else {
            DisplayPlace::Here
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    Here,
    Own,
    Mixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorStatus {
    Working,
    Waiting,
    Idle,
    Done,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedsYouKind {
    Send,
    Delete,
    Pay,
    Question,
    Credential,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedsYouAction {
    Approve,
    Edit,
    NotYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultStatus {
    Held,
    Done,
    Waiting,
    Sent,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultAction {
    Send,
    Edit,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionSpeed {
    Deliberate,
    Balanced,
    Fast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSpeed {
    Default,
    Fastest,
}

/// Which store owns an approval. Answering a needs-you item resolves it there;
/// the Live run never approves anything itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// ACI `approval_store` (`computer.confirmation_required`).
    Computer,
    /// Authority `approval.request` (`kernel_receipts`).
    Kernel,
    /// `bar_jobs.approval_id` (`cowork_approvals`).
    BarJob,
    /// An MCP task's open elicitation (`requestId`).
    McpElicitation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRef {
    pub kind: ApprovalKind,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceLine {
    pub who: Speaker,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Voice {
    pub phase: VoicePhase,
    /// Who is talking now; null when nobody is.
    pub speaker: Option<Speaker>,
    /// Ephemeral live transcript. Local stream only (see the module doc).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_line: Option<VoiceLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Actor {
    pub actor_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    pub computer_id: String,
    pub display: DisplayPlace,
    /// The task chip, masked like `computer.action` `step`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub status: ActorStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnTargetKind {
    ParkingDisplay,
    CloudComputer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnTarget {
    pub kind: OwnTargetKind,
    pub computer_id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    pub mode: DisplayMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_target: Option<OwnTarget>,
    /// This device can show "Their screen, live".
    pub preview_available: bool,
    /// Why agents can't work on their own screen here (the driver's
    /// `own_screen` refused). Actors then stay `here`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_unavailable: Option<RunError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeedsYou {
    pub id: String,
    pub actor_id: String,
    pub kind: NeedsYouKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppRef>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub actions: Vec<NeedsYouAction>,
    pub approval_ref: ApprovalRef,
    /// RFC 3339. Countdown after an approve on a send or delete; `not_yet`
    /// before it cancels. Never approves by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultRow {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveResult {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
    pub app: AppRef,
    pub status: ResultStatus,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<ResultRow>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ResultAction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_ref: Option<ApprovalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub action_speed: ActionSpeed,
    pub model_speed: ModelSpeed,
}

impl Default for Settings {
    fn default() -> Self {
        Self { action_speed: ActionSpeed::Balanced, model_speed: ModelSpeed::Default }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brain {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// 0..=100, from the brain's own subscription limits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pct_used: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanAskApp {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanAskPhase {
    Asked,
    /// The app was brought to the person's screen.
    Here,
}

/// An agent waits for the person to do a step in one app (`request_human`,
/// `computer_v2`). Not an approval: it is answered with the `human` command
/// and leaves `state` and `needsYou` alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanAsk {
    pub id: String,
    pub actor_id: String,
    pub computer_id: String,
    /// None = the app isn't known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<HumanAskApp>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub phase: HumanAskPhase,
    pub can_bring: bool,
    pub picture: bool,
    pub timeout_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunError {
    /// snake_case code.
    pub code: String,
    pub message: String,
}

/// One Live run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRun {
    /// Always [`LIVE_RUN_V`].
    pub v: u8,
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// The computer whose allternit-api builds this envelope.
    pub computer_id: String,
    pub started_at: String,
    pub updated_at: String,
    pub state: RunState,
    pub voice: Voice,
    pub actors: Vec<Actor>,
    pub display: Display,
    pub needs_you: Vec<NeedsYou>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub human_asks: Vec<HumanAsk>,
    pub results: Vec<LiveResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub settings: Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<Brain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RunError>,
}

impl LiveRun {
    /// The copy that may be written to the `bot_events` ledger and forwarded
    /// to cloud: the live transcript is dropped.
    pub fn for_ledger(&self) -> LiveRun {
        let mut run = self.clone();
        run.voice.partial = None;
        run
    }

    /// What cloud-api relays to a phone Live Activity: counts, state and the
    /// first needs-you title (human asks included). No transcript, task text,
    /// screen or results.
    pub fn relay(&self) -> LiveRunRelay {
        LiveRunRelay {
            v: LIVE_RUN_V,
            run_id: self.run_id.clone(),
            state: self.state,
            actor_count: self.actors.len().min(u8::MAX as usize) as u8,
            needs_you_count: (self.needs_you.len() + self.human_asks.len()) as u32,
            needs_you_title: self.needs_you.first().map(|n| &n.title).or(self.human_asks.first().map(|a| &a.title)).cloned(),
            updated_at: self.updated_at.clone(),
        }
    }
}

/// The events-feed event. Its `run` is always [`LiveRun::for_ledger`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum LiveRunEvent {
    #[serde(rename = "live.run.changed")]
    RunChanged { run: Box<LiveRun> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRunRelay {
    pub v: u8,
    pub run_id: String,
    pub state: RunState,
    pub actor_count: u8,
    pub needs_you_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_you_title: Option<String>,
    pub updated_at: String,
}

// ── commands ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCommand {
    pub computer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_ids: Option<Vec<String>>,
    /// None = [`DisplayPlace::default_for`] the actor count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayPlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteerCommand {
    pub run_id: String,
    /// None = the whole run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopCommand {
    pub run_id: String,
    /// None = every actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDisplayCommand {
    pub run_id: String,
    /// `here` = "Bring it here".
    pub mode: DisplayPlace,
    /// None = every actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerCommand {
    pub run_id: String,
    pub needs_you_id: String,
    pub action: NeedsYouAction,
    /// `edit`: the edited text, or the answer to a question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultActionCommand {
    pub run_id: String,
    pub result_id: String,
    pub action: ResultAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanAskAction {
    BringHere,
    Done,
    Stop,
}

/// Answer a [`HumanAsk`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanCommand {
    pub run_id: String,
    pub ask_id: String,
    pub action: HumanAskAction,
}

/// One command body, tagged by `command`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum LiveRunCommand {
    Start(StartCommand),
    Steer(SteerCommand),
    Stop(StopCommand),
    SetDisplay(SetDisplayCommand),
    Answer(AnswerCommand),
    ResultAction(ResultActionCommand),
    Human(HumanCommand),
}

// ── aggregator (step 2) ──────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::{
    body::Bytes,
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use once_cell::sync::Lazy;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::enterprise_auth::CredentialContext;
use crate::AppState;

/// Actor colours when the bot has none, in arrival order.
const PALETTE: [&str; 8] = ["#3b82f6", "#f97316", "#10b981", "#a855f7", "#eab308", "#06b6d4", "#ec4899", "#64748b"];
const MAX_ACTORS: usize = 8;
const MAX_RESULTS: usize = 20;
/// A working actor with no step for this long shows as `idle`.
const IDLE_AFTER: Duration = Duration::from_secs(30);
/// The countdown after an approve on a send, delete or pay (Eoj's safety
/// pick). `not_yet` before it ends cancels; nothing is approved until then.
pub const PAUSE_SECS: i64 = 5;
/// An ended run stays readable this long.
const KEEP_ENDED: Duration = Duration::from_secs(10 * 60);
/// A run no agent ever joined ends as `stopped` after this long.
const EMPTY_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const TICK: Duration = Duration::from_secs(2);
const TEXT_MAX: usize = 600;
const TITLE_MAX: usize = 120;
const STEER_MAX: usize = 4000;
const ID_MAX: usize = 128;
/// Background input and the parking display are Mac-only.
const ON_MAC: bool = cfg!(target_os = "macos");

/// One actor inside a run, with the ACI runs (Agents-wall rows) it drives.
#[derive(Debug, Clone)]
struct Slot {
    actor: Actor,
    /// On a cloud computer: always its own screen.
    cloud: bool,
    computer_name: Option<String>,
    app: Option<String>,
    /// ACI run id → Agents-wall status (working | needs_you | paused | stopped | done | failed).
    lanes: HashMap<String, String>,
    last_step: Instant,
    /// `set_display` for this actor.
    place: Option<DisplayPlace>,
}

struct Entry {
    owner: String,
    run: LiveRun,
    bot_ids: Vec<String>,
    slots: Vec<Slot>,
    /// `start.display` or `set_display` for every actor; None = Eoj's default.
    choice: Option<DisplayPlace>,
    /// ACI runs this Live run started whose rows have not appeared yet.
    expects: HashSet<String>,
    had_text: bool,
    /// The driver refused `own_screen` on this computer: local actors stay here.
    own_blocked: Option<RunError>,
    /// Apps to move to the agents' screen once no ask needs them (see [`own_due`]).
    own_later: Vec<String>,
    /// `launch` calls in flight: an agent row that appears meanwhile joins here.
    launching: usize,
    /// needs-you id → countdown token (see [`PAUSE_SECS`]).
    pauses: HashMap<String, u64>,
    /// MCP elicitation parts by needs-you id (the form the answer fills).
    forms: HashMap<String, Value>,
    /// The envelope last sent, to send only on change.
    sent: Option<LiveRun>,
    /// The relay last written to the ledger (`updatedAt` blanked).
    ledgered: Option<LiveRunRelay>,
    ended: Option<Instant>,
    born: Instant,
}

static RUNS: Lazy<Mutex<HashMap<String, Entry>>> = Lazy::new(|| Mutex::new(HashMap::new()));
/// `(owner, run)`, the run already [`LiveRun::for_ledger`].
static CHANGES: Lazy<tokio::sync::broadcast::Sender<(String, LiveRun)>> = Lazy::new(|| tokio::sync::broadcast::channel(256).0);
static PAUSE_SEQ: AtomicU64 = AtomicU64::new(0);

fn runs() -> MutexGuard<'static, HashMap<String, Entry>> {
    RUNS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Every `live.run.changed`, as `(owner, run)`. The events feed sends each to
/// its owner's connections only.
pub fn subscribe() -> tokio::sync::broadcast::Receiver<(String, LiveRun)> {
    CHANGES.subscribe()
}

fn now_rfc() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect::<String>().trim_end().to_string()
}

fn clip_opt(s: Option<&str>, max: usize) -> Option<String> {
    s.map(|s| clip(s, max)).filter(|s| !s.is_empty())
}

fn is_live_lane(status: &str) -> bool {
    matches!(status, "working" | "needs_you" | "paused")
}

fn is_active(s: ActorStatus) -> bool {
    matches!(s, ActorStatus::Working | ActorStatus::Waiting | ActorStatus::Idle)
}

/// An actor's status from its lanes: any working wins, then waiting, then
/// stopped, then done.
fn lanes_status(lanes: &HashMap<String, String>) -> ActorStatus {
    let rank = |s: &str| match s {
        "working" => 0,
        "needs_you" | "paused" => 1,
        "stopped" => 2,
        _ => 3,
    };
    match lanes.values().map(|s| rank(s.as_str())).min() {
        None | Some(0) => ActorStatus::Working,
        Some(1) => ActorStatus::Waiting,
        Some(2) => ActorStatus::Stopped,
        _ => ActorStatus::Done,
    }
}

/// Where one actor works. A cloud computer is always its own screen; off
/// macOS a local actor always works here; else the person's choice, else
/// Eoj's default for the number of active actors.
pub fn place_for(cloud: bool, chosen: Option<DisplayPlace>, active: usize, on_mac: bool) -> DisplayPlace {
    if cloud {
        DisplayPlace::Own
    } else if !on_mac {
        DisplayPlace::Here
    } else {
        chosen.unwrap_or_else(|| DisplayPlace::default_for(active))
    }
}

/// The kind of ask, from the approval's `kind` and the server's action class
/// (or a tool name). Credentials first; then delete, pay, send by keyword.
pub fn needs_kind(kind: &str, class: Option<&str>) -> NeedsYouKind {
    if kind == "credential" {
        return NeedsYouKind::Credential;
    }
    let c = class.unwrap_or_default().to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| c.contains(w));
    if has(&["delete", "remove", "trash", "erase"]) {
        NeedsYouKind::Delete
    } else if has(&["pay", "purchase", "checkout", "charge", "refund", "transfer"]) {
        NeedsYouKind::Pay
    } else if has(&["send", "submit", "post", "email", "message", "reply", "publish", "invite"]) {
        NeedsYouKind::Send
    } else {
        NeedsYouKind::Other
    }
}

/// Asks whose approve waits out the [`PAUSE_SECS`] countdown.
fn paused_kind(k: NeedsYouKind) -> bool {
    matches!(k, NeedsYouKind::Send | NeedsYouKind::Delete | NeedsYouKind::Pay)
}

/// What one change sends.
struct Emit {
    owner: String,
    run: LiveRun,
    /// The ledger payload, when the phone-relevant part changed.
    ledger: Option<Value>,
}

impl Entry {
    fn new(owner: &str, computer_id: &str, thread_id: Option<String>, bot_ids: Vec<String>, choice: Option<DisplayPlace>, settings: Option<Settings>, had_text: bool) -> Self {
        let now = now_rfc();
        Entry {
            owner: owner.to_string(),
            run: LiveRun {
                v: LIVE_RUN_V,
                run_id: format!("lrun_{}", uuid::Uuid::new_v4().simple()),
                thread_id,
                computer_id: clip(computer_id, ID_MAX),
                started_at: now.clone(),
                updated_at: now,
                state: if had_text { RunState::Working } else { RunState::Listening },
                voice: Voice { phase: VoicePhase::Idle, speaker: None, partial: None, last_line: None },
                actors: Vec::new(),
                display: Display { mode: DisplayMode::Here, own_target: None, preview_available: false, own_unavailable: None },
                needs_you: Vec::new(),
                human_asks: Vec::new(),
                results: Vec::new(),
                summary: None,
                settings: settings.unwrap_or_default(),
                brain: None,
                usage: None,
                error: None,
            },
            bot_ids,
            slots: Vec::new(),
            choice,
            expects: HashSet::new(),
            had_text,
            own_blocked: None,
            own_later: Vec::new(),
            launching: 0,
            pauses: HashMap::new(),
            forms: HashMap::new(),
            sent: None,
            ledgered: None,
            ended: None,
            born: Instant::now(),
        }
    }

    /// Recompute actor status and display, the run's display and state.
    fn rebuild(&mut self, on_mac: bool) {
        let terminal = self.run.state.is_terminal();
        let waiting: HashSet<String> = self.run.needs_you.iter().map(|n| n.actor_id.clone()).chain(self.run.human_asks.iter().map(|a| a.actor_id.clone())).collect();
        for s in self.slots.iter_mut() {
            let mut st = lanes_status(&s.lanes);
            if st == ActorStatus::Working && waiting.contains(&s.actor.actor_id) {
                st = ActorStatus::Waiting;
            }
            if st == ActorStatus::Working && s.last_step.elapsed() >= IDLE_AFTER {
                st = ActorStatus::Idle;
            }
            if terminal && is_active(st) {
                st = if self.run.state == RunState::Done { ActorStatus::Done } else { ActorStatus::Stopped };
            }
            s.actor.status = st;
        }
        let active = self.slots.iter().filter(|s| is_active(s.actor.status)).count();
        for s in self.slots.iter_mut() {
            s.actor.display = place_for(s.cloud, s.place.or(self.choice), active, on_mac && self.own_blocked.is_none());
        }
        let considered: Vec<&Slot> = if active > 0 { self.slots.iter().filter(|s| is_active(s.actor.status)).collect() } else { self.slots.iter().collect() };
        let here = considered.iter().any(|s| s.actor.display == DisplayPlace::Here);
        let own = considered.iter().find(|s| s.actor.display == DisplayPlace::Own);
        let mode = match (here, own.is_some()) {
            (_, false) => DisplayMode::Here,
            (false, true) => DisplayMode::Own,
            (true, true) => DisplayMode::Mixed,
        };
        let own_target = own.map(|s| {
            if s.cloud {
                OwnTarget { kind: OwnTargetKind::CloudComputer, computer_id: s.actor.computer_id.clone(), label: s.computer_name.clone().unwrap_or_else(|| "Cloud computer".into()) }
            } else {
                OwnTarget { kind: OwnTargetKind::ParkingDisplay, computer_id: s.actor.computer_id.clone(), label: "Their own screen".into() }
            }
        });
        let all_own = active > 0 && considered.iter().all(|s| s.actor.display == DisplayPlace::Own);
        self.run.display = Display { mode, preview_available: own_target.is_some(), own_target, own_unavailable: self.own_blocked.clone() };
        self.run.actors = self.slots.iter().map(|s| s.actor.clone()).collect();
        if !terminal {
            self.run.state = if !self.run.needs_you.is_empty() {
                RunState::NeedsYou
            } else if self.slots.is_empty() {
                if self.had_text { RunState::Working } else { RunState::Listening }
            } else if active == 0 && self.slots.iter().all(|s| s.actor.status == ActorStatus::Stopped) {
                RunState::Stopped
            } else if active == 0 {
                RunState::Done
            } else if all_own {
                RunState::Away
            } else {
                RunState::Working
            };
        }
        if self.run.state.is_terminal() {
            self.run.needs_you.clear();
            self.run.human_asks.clear();
            self.pauses.clear();
            self.ended.get_or_insert_with(Instant::now);
        }
    }

    /// Rebuild; when the envelope changed, stamp it and say what to send.
    fn commit(&mut self) -> Option<Emit> {
        self.rebuild(ON_MAC);
        if let Some(prev) = &self.sent {
            let mut probe = self.run.clone();
            probe.updated_at = prev.updated_at.clone();
            if *prev == probe {
                return None;
            }
        }
        self.run.updated_at = now_rfc();
        self.sent = Some(self.run.clone());
        let relay = self.run.relay();
        let key = LiveRunRelay { updated_at: String::new(), ..relay.clone() };
        let mut ledger = None;
        if self.ledgered.as_ref() != Some(&key) {
            self.ledgered = Some(key);
            ledger = Some(json!({ "run": self.run.for_ledger(), "relay": relay }));
        }
        Some(Emit { owner: self.owner.clone(), run: self.run.clone(), ledger })
    }

    /// Put one Agents-wall row (`a`, an `AgentRun` as JSON) on its actor.
    fn attach(&mut self, rid: &str, parent: Option<&str>, a: &Value, status: &str) {
        let bot = clip_opt(a["bot_id"].as_str(), ID_MAX);
        let actor_id = bot.clone().unwrap_or_else(|| clip(rid, ID_MAX));
        let idx = self
            .slots
            .iter()
            .position(|s| s.lanes.contains_key(rid) || parent.is_some_and(|p| s.lanes.contains_key(p)))
            .or_else(|| self.slots.iter().position(|s| s.actor.actor_id == actor_id));
        let idx = match idx {
            Some(i) => i,
            None => {
                if self.slots.len() >= MAX_ACTORS {
                    return;
                }
                let n = self.slots.len();
                self.slots.push(Slot {
                    actor: Actor {
                        actor_id,
                        bot_id: bot,
                        name: "Agent".into(),
                        color: PALETTE[n % PALETTE.len()].into(),
                        avatar_url: None,
                        computer_id: clip(a["computer_id"].as_str().unwrap_or(&self.run.computer_id), ID_MAX),
                        display: DisplayPlace::Here,
                        task: None,
                        status: ActorStatus::Working,
                    },
                    cloud: matches!(a["target"].as_str(), Some("cloud" | "sandbox")),
                    computer_name: clip_opt(a["computer_name"].as_str(), 80),
                    app: None,
                    lanes: HashMap::new(),
                    last_step: Instant::now(),
                    place: None,
                });
                n
            }
        };
        let s = &mut self.slots[idx];
        if let Some(name) = clip_opt(a["agent_name"].as_str(), 60) {
            s.actor.name = name;
        }
        if let Some(app) = clip_opt(a["app"].as_str(), 80) {
            s.app = Some(app);
        }
        // `step` is already masked (`mask_step`) and capped by the wall.
        if let Some(step) = clip_opt(a["step"].as_str(), TITLE_MAX) {
            s.actor.task = Some(step);
        }
        let was_live = s.lanes.get(rid).is_none_or(|l| is_live_lane(l));
        s.lanes.insert(rid.to_string(), status.to_string());
        if is_live_lane(status) {
            s.last_step = Instant::now();
        }
        // A finished top-level run is a result card (a stopped one is not).
        if was_live && parent.is_none() && matches!(status, "done" | "failed") {
            let ok = status == "done";
            let name = s.actor.name.clone();
            let result = LiveResult {
                id: format!("res_{}", clip(rid, ID_MAX - 4)),
                actor_id: Some(s.actor.actor_id.clone()),
                app: AppRef { name: s.app.clone().or_else(|| s.computer_name.clone()).unwrap_or_else(|| "Computer".into()), icon: None },
                status: if ok { ResultStatus::Done } else { ResultStatus::Failed },
                title: clip(&if ok { format!("{name} finished") } else { format!("{name} couldn't finish") }, TITLE_MAX),
                value: None,
                detail: s.actor.task.clone(),
                rows: None,
                actions: None,
                receipt_id: None,
                approval_ref: None,
            };
            if !self.run.results.iter().any(|r| r.id == result.id) && self.run.results.len() < MAX_RESULTS {
                self.run.results.push(result);
            }
        }
    }
}

/// The owner's open run this event belongs to: the one holding the ACI run,
/// else the one that shares the bot, else the owner's only open run.
fn pick_run(map: &HashMap<String, Entry>, owner: &str, aci: Option<&str>, bot: Option<&str>) -> Option<String> {
    let open: Vec<(&String, &Entry)> = map.iter().filter(|(_, e)| e.owner == owner && !e.run.state.is_terminal()).collect();
    if let Some(rid) = aci {
        if let Some((k, _)) = open.iter().find(|(_, e)| e.expects.contains(rid) || e.slots.iter().any(|s| s.lanes.contains_key(rid))) {
            return Some((*k).clone());
        }
    }
    if let Some(b) = bot {
        if let Some((k, _)) = open.iter().find(|(_, e)| e.bot_ids.iter().any(|x| x == b) || e.slots.iter().any(|s| s.actor.bot_id.as_deref() == Some(b))) {
            return Some((*k).clone());
        }
    }
    (open.len() == 1).then(|| open[0].0.clone())
}

/// The open run a new agent run joins, in order: the run whose `start`
/// launched it (or that is launching right now), the run on the same thread
/// and computer, and, for a run with no thread, the run sharing its bot or the
/// owner's only open run with no thread of its own. `None`: start a new run.
fn open_runs<'a>(map: &'a HashMap<String, Entry>, owner: &'a str) -> impl Iterator<Item = (&'a String, &'a Entry)> + 'a {
    map.iter().filter(move |(_, e)| e.owner == owner && !e.run.state.is_terminal())
}

fn join_target(map: &HashMap<String, Entry>, owner: &str, rid: &str, thread: Option<&str>, computer: Option<&str>, bot: Option<&str>) -> Option<String> {
    if let Some((k, _)) = open_runs(map, owner).find(|(_, e)| e.expects.contains(rid)) {
        return Some(k.clone());
    }
    if let Some((k, _)) = open_runs(map, owner).find(|(_, e)| e.launching > 0 && bot.is_none_or(|b| e.bot_ids.is_empty() || e.bot_ids.iter().any(|x| x == b))) {
        return Some(k.clone());
    }
    match thread {
        Some(t) => open_runs(map, owner)
            .find(|(_, e)| {
                e.run.thread_id.as_deref() == Some(t)
                    && computer.is_none_or(|c| e.run.computer_id == c || e.slots.is_empty() || e.slots.iter().any(|s| s.actor.computer_id == c))
            })
            .map(|(k, _)| k.clone()),
        None => {
            let unthreaded: Vec<&String> = open_runs(map, owner).filter(|(_, e)| e.run.thread_id.is_none()).map(|(k, _)| k).collect();
            if let Some(b) = bot {
                if let Some((k, _)) = open_runs(map, owner).find(|(_, e)| e.bot_ids.iter().any(|x| x == b) || e.slots.iter().any(|s| s.actor.bot_id.as_deref() == Some(b))) {
                    return Some(k.clone());
                }
            }
            (unthreaded.len() == 1).then(|| unthreaded[0].clone())
        }
    }
}

/// One Agents-wall row (`agent.upserted` / `agent.ended`) of `owner`.
fn on_agent_row(owner: &str, a: &Value) -> Vec<Emit> {
    let Some(rid) = a["run_id"].as_str().filter(|r| !r.is_empty()) else { return Vec::new() };
    let status = a["status"].as_str().unwrap_or("working");
    let parent = a["parent_run_id"].as_str().filter(|p| !p.is_empty());
    let thread = a["thread_id"].as_str().filter(|t| !t.is_empty());
    let mut map = runs();
    let held = map
        .iter()
        .find(|(_, e)| e.owner == owner && !e.run.state.is_terminal() && e.slots.iter().any(|s| s.lanes.contains_key(rid) || parent.is_some_and(|p| s.lanes.contains_key(p))))
        .map(|(k, _)| k.clone());
    let key = match held {
        Some(k) => k,
        None if !is_live_lane(status) => return Vec::new(),
        None => match join_target(&map, owner, rid, thread, a["computer_id"].as_str(), a["bot_id"].as_str()) {
            Some(k) => k,
            // Started on its own (a chat where the agent chose to use the
            // computer): a new run on that session's thread.
            None => {
                let e = Entry::new(owner, a["computer_id"].as_str().unwrap_or(crate::computer_toolset::THIS_DEVICE_ID), thread.map(|t| clip(t, ID_MAX)), Vec::new(), None, None, true);
                let k = e.run.run_id.clone();
                map.insert(k.clone(), e);
                k
            }
        },
    };
    let Some(e) = map.get_mut(&key) else { return Vec::new() };
    e.expects.remove(rid);
    e.attach(rid, parent, a, status);
    e.commit().into_iter().collect()
}

/// One Agents-wall event of `owner` (the owner-scoped mirror of every
/// `computer.action`).
fn on_agent_event(owner: &str, ev: &Value) -> Vec<Emit> {
    let data = &ev["data"];
    match ev["type"].as_str() {
        Some("agent.upserted" | "agent.ended") if data["agent"].is_object() => on_agent_row(owner, &data["agent"]),
        Some("agent.step") => {
            let Some(rid) = data["run_id"].as_str() else { return Vec::new() };
            let mut map = runs();
            let Some(e) = map.values_mut().find(|e| e.owner == owner && !e.run.state.is_terminal() && e.slots.iter().any(|s| s.lanes.contains_key(rid))) else {
                return Vec::new();
            };
            if let Some(s) = e.slots.iter_mut().find(|s| s.lanes.contains_key(rid)) {
                s.last_step = Instant::now();
                if let Some(step) = clip_opt(data["step"].as_str(), TITLE_MAX) {
                    s.actor.task = Some(step);
                }
            }
            e.commit().into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// A `computer.confirmation_required` (`computer_toolset::send_confirmation`)
/// of `owner`: one needs-you item whose approval lives in the ACI store.
fn on_confirmation(owner: &str, d: &Value) -> Vec<Emit> {
    let Some(approval) = d["approval_id"].as_str().filter(|a| !a.is_empty()) else { return Vec::new() };
    let rid = d["run_id"].as_str();
    let mut map = runs();
    let Some(e) = pick_run(&map, owner, rid, None).and_then(|k| map.get_mut(&k)) else { return Vec::new() };
    let id = format!("ny_{}", clip(approval, ID_MAX - 3));
    if e.run.needs_you.iter().any(|n| n.id == id) {
        return Vec::new();
    }
    let slot = rid.and_then(|r| e.slots.iter().find(|s| s.lanes.contains_key(r))).or(e.slots.first());
    let actor_id = slot.map(|s| s.actor.actor_id.clone()).unwrap_or_else(|| "agent".into());
    let app = slot.and_then(|s| s.app.clone()).map(|name| AppRef { name, icon: None });
    let class = d["action_class"].as_str().or(d["confirmation_class"].as_str()).or(d["member"].as_str());
    let item = NeedsYou {
        id,
        actor_id,
        kind: needs_kind(d["kind"].as_str().unwrap_or("action"), class),
        app,
        title: clip(d["message"].as_str().unwrap_or("An agent needs your approval."), TITLE_MAX),
        detail: None,
        actions: vec![NeedsYouAction::Approve, NeedsYouAction::NotYet],
        approval_ref: ApprovalRef { kind: ApprovalKind::Computer, id: approval.to_string() },
        pause_until: None,
    };
    if !add_ask(e, item) {
        return Vec::new();
    }
    e.commit().into_iter().collect()
}

/// One bar job change (`{type: bar_job, job}`, `bar_routes::job_json`).
fn on_bar_job(job: &Value) -> Vec<Emit> {
    let (Some(owner), Some(jid), Some(state)) = (job["user_id"].as_str(), job["id"].as_str(), job["state"].as_str()) else { return Vec::new() };
    let bot = job["bot_id"].as_str();
    let mut map = runs();
    let Some(e) = pick_run(&map, owner, None, bot).and_then(|k| map.get_mut(&k)) else { return Vec::new() };
    let ny = format!("ny_bar_{}", clip(jid, ID_MAX - 7));
    let label = clip(job["title"].as_str().unwrap_or("Action"), TITLE_MAX);
    let app = AppRef { name: clip(job["app"]["name"].as_str().or(job["app"]["ref"].as_str()).unwrap_or("App"), 60), icon: None };
    let actor_id = bot
        .and_then(|b| e.slots.iter().find(|s| s.actor.bot_id.as_deref() == Some(b)))
        .or(e.slots.first())
        .map(|s| s.actor.actor_id.clone())
        .or_else(|| bot.map(|b| clip(b, ID_MAX)))
        .unwrap_or_else(|| "agent".into());
    let had = e.run.needs_you.iter().any(|n| n.id == ny);
    let kind = needs_kind("action", job["tool"].as_str());
    match state {
        "waiting_approval" => {
            let Some(approval) = job["approval_id"].as_str().filter(|a| !a.is_empty()) else { return Vec::new() };
            if had {
                return Vec::new();
            }
            let item = NeedsYou {
                id: ny,
                actor_id,
                kind,
                app: Some(app),
                title: clip(&format!("{label}?"), TITLE_MAX),
                detail: None,
                actions: vec![NeedsYouAction::Approve, NeedsYouAction::NotYet],
                approval_ref: ApprovalRef { kind: ApprovalKind::BarJob, id: approval.to_string() },
                pause_until: None,
            };
            if !add_ask(e, item) {
                return Vec::new();
            }
        }
        "completed" | "failed" => {
            e.run.needs_you.retain(|n| n.id != ny);
            e.pauses.remove(&ny);
            let id = format!("res_bar_{}", clip(jid, ID_MAX - 8));
            if !e.run.results.iter().any(|r| r.id == id) && e.run.results.len() < MAX_RESULTS {
                let ok = state == "completed";
                let amount = crate::bar_routes::short_amount(&job["args"]);
                e.run.results.push(LiveResult {
                    id,
                    actor_id: Some(actor_id),
                    app,
                    status: match (ok, kind) {
                        (false, _) => ResultStatus::Failed,
                        (true, NeedsYouKind::Send) => ResultStatus::Sent,
                        _ => ResultStatus::Done,
                    },
                    title: clip(&if ok { crate::bar_routes::past_tense_receipt(&label, amount.as_deref()) } else { format!("{label} failed") }, TITLE_MAX),
                    value: if ok { amount.map(|a| clip(&a, 60)) } else { None },
                    detail: if ok { None } else { clip_opt(job["error"].as_str(), TEXT_MAX) },
                    rows: None,
                    actions: None,
                    receipt_id: Some(clip(jid, ID_MAX)),
                    approval_ref: None,
                });
            }
        }
        _ => {
            if !had {
                return Vec::new();
            }
            e.run.needs_you.retain(|n| n.id != ny);
            e.pauses.remove(&ny);
        }
    }
    e.commit().into_iter().collect()
}

/// Every [`TICK`]: drop asks answered elsewhere (another card, expiry), let
/// working actors go idle, end runs nobody joined, forget old ended runs.
/// Add `item` unless the run already lists that approval. The same approval
/// can surface in two stores (a computer or bar ask is mirrored into the
/// kernel under the same id): the specific store wins, the kernel copy goes.
fn add_ask(e: &mut Entry, item: NeedsYou) -> bool {
    if let Some(i) = e.run.needs_you.iter().position(|n| n.approval_ref.id == item.approval_ref.id) {
        if item.approval_ref.kind == ApprovalKind::Kernel || e.run.needs_you[i].approval_ref.kind != ApprovalKind::Kernel {
            return false;
        }
        let old = e.run.needs_you.remove(i);
        e.pauses.remove(&old.id);
    }
    e.run.needs_you.push(item);
    true
}

/// The ask kind for a kernel action class (`allternit_authority::ActionClass`).
/// `money` is the locked "Payments always need approval" rule: a `pay` ask,
/// approved only by the person and after the 5 s pause.
pub fn kernel_kind(class: &str) -> NeedsYouKind {
    match class {
        "money" => NeedsYouKind::Pay,
        "client_message" => NeedsYouKind::Send,
        "irreversible" => NeedsYouKind::Delete,
        "secret_new_host" => NeedsYouKind::Credential,
        other => needs_kind("action", Some(other)),
    }
}

/// The actor that raised an ask from `rid` (an ACI lane), else the run's first.
fn ask_actor(e: &Entry, rid: Option<&str>) -> String {
    rid.and_then(|r| e.slots.iter().find(|s| s.lanes.contains_key(r)))
        .or(e.slots.first())
        .map(|s| s.actor.actor_id.clone())
        .unwrap_or_else(|| "agent".into())
}

/// Every `request_human` ask on show (`computer_v2::open_asks`), put on the
/// run its agent belongs to. The whole list replaces what the runs carried,
/// so an answered, stopped or timed-out ask leaves on its own.
fn on_human_asks(mut asks: Vec<crate::computer_v2::OpenAsk>) -> Vec<Emit> {
    asks.sort_by(|a, b| (&a.timeout_at, &a.ask_id).cmp(&(&b.timeout_at, &b.ask_id)));
    let mut map = runs();
    let mut by_run: HashMap<String, Vec<HumanAsk>> = HashMap::new();
    for a in asks {
        let Some(k) = pick_run(&map, &a.owner, Some(&a.run_id), None) else { continue };
        let Some(e) = map.get(&k) else { continue };
        let actor_id = ask_actor(e, Some(&a.run_id));
        let who = match &a.app {
            Some((name, _)) => clip(name, 60),
            None => e.slots.iter().find(|s| s.actor.actor_id == actor_id).map(|s| s.actor.name.clone()).unwrap_or_else(|| "Your agent".into()),
        };
        by_run.entry(k).or_default().push(HumanAsk {
            id: a.ask_id,
            actor_id,
            computer_id: clip(&a.computer_id, ID_MAX),
            app: a.app.map(|(name, bundle_id)| HumanAskApp { name: clip(&name, 60), bundle_id }),
            title: clip(&format!("{who} needs you"), TITLE_MAX),
            detail: clip_opt(Some(&a.reason), TEXT_MAX),
            phase: if a.here { HumanAskPhase::Here } else { HumanAskPhase::Asked },
            can_bring: a.can_bring,
            picture: a.picture,
            timeout_at: a.timeout_at,
        });
    }
    let mut out = Vec::new();
    for (k, e) in map.iter_mut().filter(|(_, e)| !e.run.state.is_terminal()) {
        let now = by_run.remove(k).unwrap_or_default();
        if e.run.human_asks != now {
            e.run.human_asks = now;
            out.extend(e.commit());
        }
    }
    out
}

/// The app the local actor driving `aci_run_id` last worked in: which app an
/// ask with no app of its own is about (`computer_v2::pick_app`).
pub(crate) fn actor_app(owner: &str, aci_run_id: &str) -> Option<String> {
    runs()
        .values()
        .filter(|e| e.owner == owner && !e.run.state.is_terminal())
        .flat_map(|e| e.slots.iter())
        .find(|s| !s.cloud && s.lanes.contains_key(aci_run_id))
        .and_then(|s| s.app.clone())
}

/// Apps `set_display` left with the person because an ask was about them, now
/// that it is closed.
fn own_due() -> Vec<String> {
    let mut due = Vec::new();
    for e in runs().values_mut().filter(|e| !e.own_later.is_empty()) {
        let later = std::mem::take(&mut e.own_later);
        if e.run.state.is_terminal() {
            continue;
        }
        let (asked, free): (Vec<String>, Vec<String>) = later.into_iter().partition(|a| crate::computer_v2::app_has_ask(a));
        e.own_later = asked;
        due.extend(free);
    }
    due
}

/// The owner's open kernel approvals (`authority::approvals::pending_requests`
/// rows). Each joins the run whose actor lane or thread raised it (`runId`);
/// one that matches no run stays off every run. A kernel ask that left the
/// pending list (answered, withdrawn, expired) leaves its run.
fn on_kernel_pending(owner: &str, rows: &[Value]) -> Vec<Emit> {
    let open: HashSet<&str> = rows.iter().filter_map(|r| r["requestId"].as_str()).collect();
    let mut map = runs();
    let mut touched: HashSet<String> = HashSet::new();
    for (k, e) in map.iter_mut().filter(|(_, e)| e.owner == owner && !e.run.state.is_terminal()) {
        let before = e.run.needs_you.len();
        e.run.needs_you.retain(|n| n.approval_ref.kind != ApprovalKind::Kernel || n.pause_until.is_some() || open.contains(n.approval_ref.id.as_str()));
        if e.run.needs_you.len() != before {
            touched.insert(k.clone());
        }
    }
    for r in rows {
        let (Some(id), Some(rid)) = (r["requestId"].as_str().filter(|i| !i.is_empty()), r["runId"].as_str().filter(|i| !i.is_empty())) else { continue };
        let target = map
            .iter()
            .filter(|(_, e)| e.owner == owner && !e.run.state.is_terminal())
            .find(|(_, e)| e.slots.iter().any(|s| s.lanes.contains_key(rid)))
            .or_else(|| map.iter().filter(|(_, e)| e.owner == owner && !e.run.state.is_terminal()).find(|(_, e)| e.run.thread_id.as_deref() == Some(rid)))
            .map(|(k, _)| k.clone());
        let Some(k) = target else { continue };
        let Some(e) = map.get_mut(&k) else { continue };
        let human_only = r["humanOnly"].as_bool().unwrap_or(true);
        let kind = kernel_kind(r["actionClass"].as_str().unwrap_or_default());
        let item = NeedsYou {
            id: format!("ny_k_{}", clip(id, ID_MAX - 5)),
            actor_id: ask_actor(e, Some(rid)),
            kind,
            app: None,
            title: clip(r["actionSummary"].as_str().filter(|t| !t.trim().is_empty()).unwrap_or("Approve this action?"), TITLE_MAX),
            detail: (kind == NeedsYouKind::Pay).then(|| "Payments always need your approval.".to_string()).or_else(|| human_only.then(|| "Only you can approve this.".to_string())),
            actions: vec![NeedsYouAction::Approve, NeedsYouAction::NotYet],
            approval_ref: ApprovalRef { kind: ApprovalKind::Kernel, id: id.to_string() },
            pause_until: None,
        };
        if add_ask(e, item) {
            touched.insert(k);
        }
    }
    touched.into_iter().filter_map(|k| map.get_mut(&k).and_then(Entry::commit)).collect()
}

/// The text field an MCP form answer fills: its only string property, else
/// its only required string property.
fn form_text_field(part: &Value) -> Option<String> {
    let props = part["requestedSchema"]["properties"].as_object()?;
    let strings: Vec<&String> = props.iter().filter(|(_, v)| v["type"] == "string").map(|(k, _)| k).collect();
    if strings.len() == 1 {
        return Some(strings[0].clone());
    }
    let required: Vec<&str> = part["requestedSchema"]["required"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let req_strings: Vec<&&String> = strings.iter().filter(|k| required.contains(&k.as_str())).collect();
    (req_strings.len() == 1).then(|| (*req_strings[0]).clone())
}

/// The `content` an accept sends for an MCP elicitation `part`: none for a
/// URL ask; for a form, `text` goes into its text field. `Err((code, why))`:
/// `text_required` when the form's text field is empty, `answer_elsewhere`
/// when it needs more than one answer (it is answered on its own card).
pub fn elicitation_content(part: &Value, text: Option<&str>) -> Result<Option<Value>, (&'static str, &'static str)> {
    if part["mode"] == "url" {
        return Ok(None);
    }
    let field = form_text_field(part);
    let required: Vec<&str> = part["requestedSchema"]["required"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let text = text.map(str::trim).filter(|t| !t.is_empty());
    match (field, text) {
        (Some(f), Some(t)) if required.iter().all(|r| *r == f) => Ok(Some(json!({ f: t }))),
        (_, None) if required.is_empty() => Ok(Some(json!({}))),
        (Some(f), None) if required.iter().all(|r| *r == f) => Err(("text_required", "This ask needs a typed answer. Send it with text.")),
        _ => Err(("answer_elsewhere", "This form needs more than one answer. Answer it on its own card.")),
    }
}

/// One engine MCP event (`agent_session_routes::mcp_bus_event` shape). An
/// elicitation joins the open run whose thread is its chat session (bar jobs'
/// `bar:` sessions answer on the bar card); a resolved one leaves every run.
fn on_mcp_event(ev: &Value) -> Vec<Emit> {
    let mut map = runs();
    match ev["type"].as_str() {
        Some("mcp_elicitation") => {
            let part = &ev["part"];
            let (Some(session), Some(id)) = (ev["session_id"].as_str().filter(|s| !s.is_empty() && !s.starts_with("bar:")), part["id"].as_str().filter(|i| !i.is_empty())) else {
                return Vec::new();
            };
            let hits: Vec<String> = map.iter().filter(|(_, e)| !e.run.state.is_terminal() && e.run.thread_id.as_deref() == Some(session)).map(|(k, _)| k.clone()).collect();
            let [k] = hits.as_slice() else { return Vec::new() };
            let k = k.clone();
            let Some(e) = map.get_mut(&k) else { return Vec::new() };
            let ny = format!("ny_m_{}", clip(id, ID_MAX - 5));
            let mut actions = vec![NeedsYouAction::Approve, NeedsYouAction::NotYet];
            if part["mode"] != "url" && form_text_field(part).is_some() {
                actions.insert(1, NeedsYouAction::Edit);
            }
            let source = part["source"].as_str().filter(|s| !s.is_empty());
            let item = NeedsYou {
                id: ny.clone(),
                actor_id: ask_actor(e, None),
                kind: NeedsYouKind::Question,
                app: source.map(|s| AppRef { name: clip(s, 60), icon: None }),
                title: clip(part["message"].as_str().filter(|m| !m.trim().is_empty()).unwrap_or("A connected app has a question"), TITLE_MAX),
                detail: None,
                actions,
                approval_ref: ApprovalRef { kind: ApprovalKind::McpElicitation, id: id.to_string() },
                pause_until: None,
            };
            if !add_ask(e, item) {
                return Vec::new();
            }
            e.forms.insert(ny, part.clone());
            e.commit().into_iter().collect()
        }
        Some("mcp_elicitation_resolved") => {
            let Some(id) = ev["request_id"].as_str() else { return Vec::new() };
            let mut out = Vec::new();
            for e in map.values_mut() {
                let gone: Vec<String> = e.run.needs_you.iter().filter(|n| n.approval_ref.kind == ApprovalKind::McpElicitation && n.approval_ref.id == id).map(|n| n.id.clone()).collect();
                if gone.is_empty() {
                    continue;
                }
                e.run.needs_you.retain(|n| !gone.contains(&n.id));
                gone.iter().for_each(|g| {
                    e.forms.remove(g);
                });
                out.extend(e.commit());
            }
            out
        }
        _ => Vec::new(),
    }
}

/// Owners with an open run, for the kernel poll.
fn open_owners() -> Vec<String> {
    let set: HashSet<String> = runs().values().filter(|e| !e.run.state.is_terminal()).map(|e| e.owner.clone()).collect();
    set.into_iter().collect()
}

/// Read each owner's pending kernel approvals (the kernel store, read-only).
async fn kernel_poll(state: &AppState) -> Vec<Emit> {
    let owners = open_owners();
    if owners.is_empty() {
        return Vec::new();
    }
    let db = state.db.clone();
    let rows = tokio::task::spawn_blocking(move || {
        let Ok(conn) = db.connect() else { return Vec::new() };
        let now = chrono::Utc::now();
        owners
            .into_iter()
            .filter_map(|o| crate::authority::approvals::pending_requests(&conn, &o, now).ok().map(|r| (o, r)))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    rows.iter().flat_map(|(o, r)| on_kernel_pending(o, r)).collect()
}

fn sweep(state: &AppState) -> Vec<Emit> {
    let asks: Vec<(String, String, String)> = runs()
        .iter()
        .flat_map(|(k, e)| {
            e.run
                .needs_you
                .iter()
                .filter(|n| n.approval_ref.kind == ApprovalKind::Computer && n.pause_until.is_none())
                .map(move |n| (k.clone(), n.id.clone(), n.approval_ref.id.clone()))
        })
        .collect();
    let gone: HashSet<(String, String)> = asks
        .into_iter()
        .filter(|(_, _, a)| state.approval_store.get(a).is_none_or(|r| r.status != crate::permission_policy::ApprovalStatus::Pending))
        .map(|(k, n, _)| (k, n))
        .collect();
    let mut map = runs();
    map.retain(|_, e| e.ended.is_none_or(|t| t.elapsed() < KEEP_ENDED));
    let mut out = Vec::new();
    for (k, e) in map.iter_mut() {
        if !gone.is_empty() {
            e.run.needs_you.retain(|n| !gone.contains(&(k.clone(), n.id.clone())));
        }
        if !e.run.state.is_terminal() && e.slots.is_empty() && e.expects.is_empty() && e.launching == 0 && e.born.elapsed() >= EMPTY_TIMEOUT {
            e.run.state = RunState::Stopped;
        }
        out.extend(e.commit());
    }
    out
}

/// Send each change: `live.run.changed` to the owner's feed, and a ledger row
/// (`{run: for_ledger, relay}`) when the relay changed.
fn send(state: &AppState, emits: Vec<Emit>) {
    for e in emits {
        let _ = CHANGES.send((e.owner.clone(), e.run.for_ledger()));
        let Some(payload) = e.ledger else { continue };
        let (db, owner, thread) = (state.db.clone(), e.owner, e.run.thread_id.clone());
        let key = format!("live:{}:{}", e.run.run_id, e.run.updated_at);
        tokio::task::spawn_blocking(move || {
            if let Err(err) = db.connect().and_then(|c| crate::runtime_events::record_user_event(&c, &owner, LIVE_RUN_CHANGED, thread.as_deref(), &payload, Some(&key))) {
                tracing::warn!(error = %err, "live run ledger row not written");
            }
        });
    }
}

/// Run the aggregator for the life of the server.
pub fn spawn(state: Arc<AppState>, mut shutdown: tokio::sync::broadcast::Receiver<()>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut agents = crate::computer_agents::AGENT_EVENTS.subscribe();
    let mut actions = crate::computer_toolset::ACTION_EVENTS.subscribe();
    let mut jobs = crate::bar_routes::subscribe_jobs();
    spawn_mcp(state.clone(), shutdown.resubscribe());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let emits = tokio::select! {
                _ = shutdown.recv() => return,
                ev = agents.recv() => match ev {
                    Ok((owner, ev)) => on_agent_event(&owner, &ev),
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                ev = actions.recv() => match ev {
                    Ok((_, ev)) if ev["type"] == "computer.confirmation_required" => {
                        let owner = ev["data"]["approval_id"].as_str().and_then(|a| state.approval_store.get(a)).map(|r| r.user_id);
                        match owner {
                            Some(o) if !o.is_empty() => on_confirmation(&o, &ev["data"]),
                            _ => continue,
                        }
                    }
                    Ok((_, ev)) if ev["type"].as_str().is_some_and(|t| t.starts_with("computer.human_")) => on_human_asks(crate::computer_v2::open_asks()),
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                ev = jobs.recv() => match ev {
                    Ok(ev) => on_bar_job(&ev["job"]),
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                _ = tick.tick() => {
                    let mut out = sweep(&state);
                    out.extend(kernel_poll(&state).await);
                    out.extend(on_human_asks(crate::computer_v2::open_asks()));
                    let due = own_due();
                    if !due.is_empty() {
                        tokio::spawn(async move {
                            if let Err(e) = crate::computer_v2::driver_op("own_screen", &json!({ "mode": "own", "apps": due })).await {
                                tracing::warn!(error = %e.message, "live run: an app stayed on the person's screen after an ask");
                            }
                        });
                    }
                    out
                }
            };
            send(&state, emits);
        }
    });
}

/// Follow the engine's MCP events (the stream `/agent-sessions/sync` reads)
/// for elicitations asked in a Live run's chat. Reconnects with backoff while
/// the engine is down.
fn spawn_mcp(state: Arc<AppState>, mut shutdown: tokio::sync::broadcast::Receiver<()>) {
    tokio::spawn(async move {
        let mut wait = Duration::from_secs(5);
        loop {
            let client = crate::agent_session_routes::gizzi_client(&HeaderMap::new());
            if let Ok(mut events) = crate::agent_session_routes::engine_mcp_events(&client).await {
                wait = Duration::from_secs(5);
                loop {
                    tokio::select! {
                        _ = shutdown.recv() => return,
                        ev = futures::StreamExt::next(&mut events) => match ev {
                            Some(ev) => send(&state, on_mcp_event(&ev)),
                            None => break,
                        },
                    }
                }
            }
            tokio::select! {
                _ = shutdown.recv() => return,
                _ = tokio::time::sleep(wait) => {}
            }
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    });
}

/// The display a `computer.action` actor works on, so cursors can draw the
/// chip without reading the envelope. A run not in a Live run yet is placed
/// as it would be if it joined the owner's only open run; `None` when the
/// owner has no single open run.
pub(crate) fn actor_place(owner: &str, aci_run_id: Option<&str>, cloud: bool) -> Option<DisplayPlace> {
    let map = runs();
    if let Some(rid) = aci_run_id {
        let held = map.values().filter(|e| e.owner == owner).flat_map(|e| e.slots.iter()).find(|s| s.lanes.contains_key(rid));
        if let Some(s) = held {
            return Some(s.actor.display);
        }
    }
    let mut open = map.values().filter(|e| e.owner == owner && !e.run.state.is_terminal());
    let e = open.next()?;
    if open.next().is_some() {
        return None;
    }
    let active = e.slots.iter().filter(|s| is_active(s.actor.status)).count();
    Some(place_for(cloud, e.choice, active + 1, ON_MAC && e.own_blocked.is_none()))
}

/// Whether `aci_run_id` is a lane of a known local actor working on the
/// agents' own (hidden) screen. A person's mouse takeover holds the control
/// lease; such an actor keeps going (`computer_toolset::actor_lease_gate`).
/// Only a lane already in a run counts, never a predicted place.
pub(crate) fn lane_is_own(owner: &str, aci_run_id: &str) -> bool {
    runs()
        .values()
        .filter(|e| e.owner == owner && !e.run.state.is_terminal())
        .flat_map(|e| e.slots.iter())
        .any(|s| !s.cloud && s.lanes.contains_key(aci_run_id) && s.actor.display == DisplayPlace::Own)
}

// ── routes (CONTRACT.md 3) ───────────────────────────────────────────────────

/// Nested under `/api/v1`: `GET|POST /live/runs`, `GET /live/runs/:run_id`,
/// `POST /live/runs/:run_id/commands`.
pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/live/runs", get(list_h).post(start_h))
        .route("/live/runs/:run_id", get(get_h))
        .route("/live/runs/:run_id/commands", post(command_h))
}

fn fail(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn reply(e: &Entry) -> Response {
    Json(e.run.for_ledger()).into_response()
}

/// The run as it is now (call with no lock held).
fn current(run_id: &str) -> Response {
    match runs().get(run_id) {
        Some(e) => reply(e),
        None => fail(StatusCode::NOT_FOUND, "run_not_found", "No Live run with that id."),
    }
}

fn owned<'a>(map: &'a mut HashMap<String, Entry>, user: &AuthUser, run_id: &str) -> Result<&'a mut Entry, Response> {
    match map.get_mut(run_id) {
        None => Err(fail(StatusCode::NOT_FOUND, "run_not_found", "No Live run with that id.")),
        Some(e) if e.owner != user.user_id => Err(fail(StatusCode::FORBIDDEN, "not_run_owner", "This Live run belongs to someone else.")),
        Some(e) => Ok(e),
    }
}

fn open_run<'a>(map: &'a mut HashMap<String, Entry>, user: &AuthUser, run_id: &str) -> Result<&'a mut Entry, Response> {
    let e = owned(map, user, run_id)?;
    if e.run.state.is_terminal() {
        return Err(fail(StatusCode::CONFLICT, "run_ended", "This Live run has ended."));
    }
    Ok(e)
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    #[serde(default)]
    active: Option<String>,
}

/// `GET /live/runs[?active=1]` → `{runs}`, oldest first.
async fn list_h(Extension(user): Extension<AuthUser>, Query(q): Query<ListQuery>) -> Response {
    let only_active = matches!(q.active.as_deref(), Some("1" | "true"));
    let mut list: Vec<LiveRun> = runs().values().filter(|e| e.owner == user.user_id && (!only_active || !e.run.state.is_terminal())).map(|e| e.run.for_ledger()).collect();
    list.sort_by(|a, b| a.started_at.cmp(&b.started_at));
    Json(json!({ "runs": list })).into_response()
}

async fn get_h(Extension(user): Extension<AuthUser>, Path(run_id): Path<String>) -> Response {
    let mut map = runs();
    match owned(&mut map, &user, &run_id) {
        Ok(e) => reply(e),
        Err(r) => r,
    }
}

/// `POST /live/runs` with a `start` command (the `command` tag is optional).
async fn start_h(State(state): State<Arc<AppState>>, Extension(user): Extension<AuthUser>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let cmd: StartCommand = match serde_json::from_value(body) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::BAD_REQUEST, "invalid_command", &format!("The start command doesn't fit live_run.v1: {e}")),
    };
    let computer = cmd.computer_id.trim().to_string();
    if computer.is_empty() || computer.chars().count() > ID_MAX {
        return fail(StatusCode::BAD_REQUEST, "invalid_computer", "computerId must be a computer id.");
    }
    let mut bots: Vec<String> = Vec::new();
    for b in cmd.bot_ids.unwrap_or_default() {
        let b = b.trim().to_string();
        if !b.is_empty() && b.chars().count() <= ID_MAX && !bots.contains(&b) {
            bots.push(b);
        }
    }
    bots.truncate(MAX_ACTORS);
    let text = clip_opt(cmd.text.as_deref(), STEER_MAX);
    let mut e = Entry::new(&user.user_id, &computer, clip_opt(cmd.thread_id.as_deref(), ID_MAX), bots.clone(), cmd.display, cmd.settings, text.is_some());
    if let Some(t) = &text {
        e.run.voice.last_line = Some(VoiceLine { who: Speaker::You, actor_id: None, text: clip(t, TEXT_MAX) });
    }
    let run_id = e.run.run_id.clone();
    let emit = e.commit();
    runs().insert(run_id.clone(), e);
    send(&state, emit.into_iter().collect());
    if let Some(t) = text {
        launch(&state, &user, &headers, &run_id, &computer, &t, &bots).await;
    }
    current(&run_id)
}

/// Marks a run as launching; ends on drop (also when the request is dropped
/// mid-launch). Never dropped while the run lock is held.
struct Launching(String);

impl Launching {
    fn begin(run_id: &str) -> Self {
        if let Some(e) = runs().get_mut(run_id) {
            e.launching += 1;
        }
        Launching(run_id.to_string())
    }
}

impl Drop for Launching {
    fn drop(&mut self) {
        if let Some(e) = runs().get_mut(&self.0) {
            e.launching = e.launching.saturating_sub(1);
        }
    }
}

/// Start one ACI run per bot (one with no bot when none was named) through
/// the existing `POST /computers/:id/runs` path (safety gate, handoff, ACU
/// planning loop). Each joins this Live run when its Agents-wall row appears.
/// When none starts, the run ends as `error`.
async fn launch(state: &Arc<AppState>, user: &AuthUser, headers: &HeaderMap, run_id: &str, computer: &str, text: &str, bots: &[String]) {
    let guard = Launching::begin(run_id);
    let wanted: Vec<Option<String>> = if bots.is_empty() { vec![None] } else { bots.iter().cloned().map(Some).collect() };
    let calls = wanted.into_iter().map(|bot| {
        let body = serde_json::from_value::<crate::aci_routes::ComputerRunBody>(json!({ "task": text, "botId": bot }));
        let (state, user, headers, computer) = (state.clone(), user.clone(), headers.clone(), computer.to_string());
        async move {
            let Ok(body) = body else { return Err(("invalid_task".to_string(), "The task couldn't be read.".to_string())) };
            let resp = crate::aci_routes::start_computer_run(State(state), Extension(user), Path(computer), headers, Json(body)).await;
            let status = resp.status();
            let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap_or_default();
            let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            match v["run_id"].as_str() {
                Some(r) if status.is_success() && status != StatusCode::ACCEPTED => Ok(r.to_string()),
                _ => Err((
                    v["error"].as_str().unwrap_or(if status == StatusCode::ACCEPTED { "handoff_required" } else { "start_failed" }).to_string(),
                    v["message"].as_str().unwrap_or("The agent couldn't start.").to_string(),
                )),
            }
        }
    });
    let outcomes = futures::future::join_all(calls).await;
    drop(guard);
    let emit = {
        let mut map = runs();
        let Some(e) = map.get_mut(run_id) else { return };
        let mut first_err = None;
        let mut started = 0;
        for o in outcomes {
            match o {
                Ok(r) => {
                    started += 1;
                    if !e.slots.iter().any(|s| s.lanes.contains_key(&r)) {
                        e.expects.insert(r);
                    }
                }
                Err(err) => {
                    first_err.get_or_insert(err);
                }
            }
        }
        if started == 0 && !e.run.state.is_terminal() {
            let (code, message) = first_err.unwrap_or_else(|| ("start_failed".into(), "The agent couldn't start.".into()));
            let message = if code == "handoff_required" { "This task needs your approval before it starts. Start it from the chat to approve it.".to_string() } else { message };
            e.run.state = RunState::Error;
            e.run.error = Some(RunError { code: clip(&code, 64), message: clip(&message, TEXT_MAX) });
        }
        e.commit()
    };
    send(state, emit.into_iter().collect());
}

/// `POST /live/runs/:run_id/commands`: every command but `start`.
async fn command_h(
    State(state): State<Arc<AppState>>,
    Extension(user): Extension<AuthUser>,
    credential: Option<Extension<CredentialContext>>,
    headers: HeaderMap,
    Path(run_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let cmd: LiveRunCommand = match serde_json::from_value(body) {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::BAD_REQUEST, "invalid_command", &format!("The command doesn't fit live_run.v1: {e}")),
    };
    let named = match &cmd {
        LiveRunCommand::Start(_) => return fail(StatusCode::BAD_REQUEST, "use_start_route", "Start a run with POST /api/v1/live/runs."),
        LiveRunCommand::Steer(c) => c.run_id.clone(),
        LiveRunCommand::Stop(c) => c.run_id.clone(),
        LiveRunCommand::SetDisplay(c) => c.run_id.clone(),
        LiveRunCommand::Answer(c) => c.run_id.clone(),
        LiveRunCommand::ResultAction(c) => c.run_id.clone(),
        LiveRunCommand::Human(c) => c.run_id.clone(),
    };
    if named != run_id {
        return fail(StatusCode::BAD_REQUEST, "run_id_mismatch", "The command's runId doesn't match the path.");
    }
    match cmd {
        LiveRunCommand::Steer(c) => steer(&state, &user, &headers, c).await,
        LiveRunCommand::Stop(c) => stop(&state, &user, credential.is_some(), &headers, c).await,
        LiveRunCommand::SetDisplay(c) => set_display(&state, &user, c).await,
        LiveRunCommand::Answer(c) => answer(&state, &user, credential, &headers, c).await,
        LiveRunCommand::ResultAction(c) => result_action(&state, &user, credential, &headers, c).await,
        LiveRunCommand::Human(c) => human(&state, &user, credential.is_some(), &headers, c).await,
        LiveRunCommand::Start(_) => fail(StatusCode::BAD_REQUEST, "use_start_route", "Start a run with POST /api/v1/live/runs."),
    }
}

/// Answer a [`HumanAsk`]: the same checks and code as
/// `POST /computers/:id/human-window` (`computer_v2::person_answers`).
async fn human(state: &Arc<AppState>, user: &AuthUser, machine: bool, headers: &HeaderMap, c: HumanCommand) -> Response {
    use crate::computer_v2::{open_asks, person_answers, HumanAction, HumanError};
    let computer_id = {
        let mut map = runs();
        let e = match open_run(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        match e.run.human_asks.iter().find(|a| a.id == c.ask_id) {
            Some(a) => a.computer_id.clone(),
            None if e.run.human_asks.is_empty() => return HumanError::NoOpenAsk.into_response(),
            None => return HumanError::AskChanged.into_response(),
        }
    };
    let computer = match crate::computer_toolset::resolve_computer(state, user, &computer_id, headers).await {
        Ok(found) => found,
        Err((status, message)) => return fail(status, "computer_unavailable", &message),
    };
    let action = match c.action {
        HumanAskAction::BringHere => HumanAction::Bring,
        HumanAskAction::Done => HumanAction::Done,
        HumanAskAction::Stop => HumanAction::Stop,
    };
    let answered = person_answers(state, user, machine, headers, &computer, &c.ask_id, action).await;
    // Also after a refusal: a failed bring changes what the ask offers.
    send(state, on_human_asks(open_asks()));
    match answered {
        Ok(_) => current(&c.run_id),
        Err(e) => e.into_response(),
    }
}

/// Steer: the text goes to each working ACI run through the ACU engine's own
/// steer (`/v1/computer-use/runs/{id}/steer`, read before its next step). A
/// run no agent has joined yet takes it as the first instruction.
async fn steer(state: &Arc<AppState>, user: &AuthUser, headers: &HeaderMap, c: SteerCommand) -> Response {
    let text = clip(&c.text, STEER_MAX);
    if text.is_empty() {
        return fail(StatusCode::BAD_REQUEST, "empty_steer", "Say or type what to change.");
    }
    let (lanes, first, emit) = {
        let mut map = runs();
        let e = match open_run(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        let lanes: Vec<String> = match &c.actor_id {
            Some(a) => match e.slots.iter().find(|s| &s.actor.actor_id == a) {
                Some(s) => s.lanes.iter().filter(|(_, st)| is_live_lane(st)).map(|(k, _)| k.clone()).collect(),
                None => return fail(StatusCode::NOT_FOUND, "actor_not_found", "No actor with that id in this run."),
            },
            None => e.slots.iter().flat_map(|s| s.lanes.iter().filter(|(_, st)| is_live_lane(st)).map(|(k, _)| k.clone())).collect(),
        };
        e.run.voice.last_line = Some(VoiceLine { who: Speaker::You, actor_id: c.actor_id.clone(), text: clip(&text, TEXT_MAX) });
        let first = (e.slots.is_empty() && e.expects.is_empty() && e.launching == 0).then(|| (e.run.computer_id.clone(), e.bot_ids.clone()));
        if first.is_some() {
            e.had_text = true;
        }
        (lanes, first, e.commit())
    };
    send(state, emit.into_iter().collect());
    if let Some((computer, bots)) = first {
        launch(state, user, headers, &c.run_id, &computer, &text, &bots).await;
        return current(&c.run_id);
    }
    if lanes.is_empty() {
        return fail(StatusCode::CONFLICT, "steer_not_accepted", "No agent in this run is working right now.");
    }
    let base = state.config.acu_url().trim_end_matches('/').to_string();
    let posts = lanes.iter().map(|lane| {
        let url = format!("{base}/v1/computer-use/runs/{lane}/steer");
        let body = json!({ "text": text });
        async move {
            match crate::net_client::client().post(url).json(&body).timeout(Duration::from_secs(5)).send().await {
                Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().and_then(|v| v["accepted"].as_bool()).unwrap_or(true),
                _ => false,
            }
        }
    });
    let accepted = futures::future::join_all(posts).await.into_iter().filter(|a| *a).count();
    if accepted == 0 {
        return fail(StatusCode::CONFLICT, "steer_not_accepted", "None of the agents in this run can take new instructions right now.");
    }
    current(&c.run_id)
}

/// Stop: every working ACI run of the run (or of one actor) goes through the
/// one stop path, `computer_agents::stop_run`, all at once. A pending
/// countdown is cancelled first, so a stopped run never approves anything.
async fn stop(state: &Arc<AppState>, user: &AuthUser, machine: bool, headers: &HeaderMap, c: StopCommand) -> Response {
    let lanes: Vec<String> = {
        let mut map = runs();
        let e = match open_run(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        if let Some(a) = &c.actor_id {
            if !e.slots.iter().any(|s| &s.actor.actor_id == a) {
                return fail(StatusCode::NOT_FOUND, "actor_not_found", "No actor with that id in this run.");
            }
        }
        let ids: HashSet<String> = e.run.needs_you.iter().filter(|n| c.actor_id.as_ref().is_none_or(|a| &n.actor_id == a)).map(|n| n.id.clone()).collect();
        e.pauses.retain(|k, _| !ids.contains(k));
        e.slots
            .iter()
            .filter(|s| c.actor_id.as_ref().is_none_or(|a| &s.actor.actor_id == a))
            .flat_map(|s| s.lanes.iter().filter(|(_, st)| is_live_lane(st)).map(|(k, _)| k.clone()))
            .collect()
    };
    let by = crate::computer_breaker::actor_for(headers, machine, user);
    let stops = lanes.iter().map(|l| crate::computer_agents::stop_run(state, &user.user_id, l, Some("live_stop"), &by));
    for (lane, out) in lanes.iter().zip(futures::future::join_all(stops).await) {
        if let Err(err) = out {
            tracing::warn!(run_id = %lane, ?err, "live stop: run not stopped");
        }
    }
    let emit = {
        let mut map = runs();
        let Some(e) = map.get_mut(&c.run_id) else { return fail(StatusCode::NOT_FOUND, "run_not_found", "No Live run with that id.") };
        for s in e.slots.iter_mut().filter(|s| c.actor_id.as_ref().is_none_or(|a| &s.actor.actor_id == a)) {
            for st in s.lanes.values_mut().filter(|st| is_live_lane(st)) {
                *st = "stopped".into();
            }
        }
        match &c.actor_id {
            None if !e.run.state.is_terminal() => e.run.state = RunState::Stopped,
            None => {}
            Some(a) => e.run.needs_you.retain(|n| &n.actor_id != a),
        }
        e.commit()
    };
    send(state, emit.into_iter().collect());
    current(&c.run_id)
}

/// "Bring it here" (`mode: here`) or "own screen", for one actor or all.
/// On a Mac with local actors it also calls the driver's `own_screen` (safe to
/// repeat; the Desktop calls it too). The driver fails closed: when it answers
/// `mode: here` with a `reason` (or isn't running), the actors stay here and
/// the reason goes on `display.ownUnavailable`. An app the person is asked to
/// use never leaves them: it follows once that ask closes ([`own_due`]).
async fn set_display(state: &Arc<AppState>, user: &AuthUser, c: SetDisplayCommand) -> Response {
    let (emit, call) = {
        let mut map = runs();
        let e = match open_run(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        let touched: Vec<&Slot> = match &c.actor_id {
            Some(a) => match e.slots.iter().find(|s| &s.actor.actor_id == a) {
                Some(s) => vec![s],
                None => return fail(StatusCode::NOT_FOUND, "actor_not_found", "No actor with that id in this run."),
            },
            None => e.slots.iter().collect(),
        };
        let mut apps: Vec<String> = Vec::new();
        for s in touched.iter().filter(|s| !s.cloud) {
            if let Some(app) = s.app.clone().filter(|a| !apps.contains(a)) {
                apps.push(app);
            }
        }
        let local = touched.iter().any(|s| !s.cloud) || touched.is_empty();
        // This choice replaces what waited for the same apps.
        e.own_later.retain(|a| c.actor_id.is_some() && !apps.contains(a));
        if ON_MAC && c.mode == DisplayPlace::Own {
            let (asked, free): (Vec<String>, Vec<String>) = apps.into_iter().partition(|a| crate::computer_v2::app_has_ask(a));
            e.own_later.extend(asked);
            apps = free;
        }
        match &c.actor_id {
            Some(a) => {
                if let Some(s) = e.slots.iter_mut().find(|s| &s.actor.actor_id == a) {
                    s.place = Some(c.mode);
                }
            }
            None => {
                e.choice = Some(c.mode);
                e.slots.iter_mut().for_each(|s| s.place = None);
            }
        }
        // `here` with no app names brings every app back; `own` needs names.
        let call = (ON_MAC && local && (c.mode == DisplayPlace::Here || !apps.is_empty())).then_some(apps);
        (e.commit(), call)
    };
    send(state, emit.into_iter().collect());
    let Some(apps) = call else { return current(&c.run_id) };
    let mode = if c.mode == DisplayPlace::Own { "own" } else { "here" };
    let mut params = json!({ "mode": mode });
    if !apps.is_empty() {
        params["apps"] = json!(apps);
    }
    let answer = crate::computer_v2::driver_op("own_screen", &params).await;
    let refused = match (&answer, c.mode) {
        (_, DisplayPlace::Here) => None,
        (Ok(v), DisplayPlace::Own) if v["mode"] == "here" => Some(RunError {
            code: clip(v["reason"].as_str().unwrap_or("own_screen_unavailable"), 64),
            message: clip(v["message"].as_str().unwrap_or("Agents can't work on their own screen on this computer."), TEXT_MAX),
        }),
        (Ok(_), DisplayPlace::Own) => None,
        (Err(_), DisplayPlace::Own) => Some(RunError { code: "driver_unavailable".into(), message: "The Allternit Driver isn't running here, so agents stay on your screen.".into() }),
    };
    let emit = {
        let mut map = runs();
        map.get_mut(&c.run_id).and_then(|e| {
            match (&refused, c.mode) {
                (Some(why), _) => e.own_blocked = Some(why.clone()),
                (None, DisplayPlace::Own) => e.own_blocked = None,
                (None, DisplayPlace::Here) => {}
            }
            e.commit()
        })
    };
    send(state, emit.into_iter().collect());
    current(&c.run_id)
}

/// Resolve an ask in the store that owns it. Never approves anything itself:
/// the store's own checks (owner, person proof, kernel decision, single-use
/// hash-bound grants) all run.
/// `content`: an MCP accept's form answer ([`elicitation_content`]).
async fn resolve(state: &Arc<AppState>, user: &AuthUser, credential: Option<Extension<CredentialContext>>, headers: &HeaderMap, r: &ApprovalRef, approve: bool, content: Option<Value>) -> Result<(), Response> {
    match r.kind {
        ApprovalKind::Computer => {
            let resp = if approve {
                crate::aci_routes::aci_handoff_approve(State(state.clone()), Extension(user.clone()), credential, headers.clone(), Path(r.id.clone()), Bytes::new()).await
            } else {
                crate::aci_routes::aci_handoff_deny(State(state.clone()), Extension(user.clone()), credential, headers.clone(), Path(r.id.clone())).await
            };
            if resp.status().is_success() {
                Ok(())
            } else {
                Err(resp)
            }
        }
        ApprovalKind::BarJob => crate::cowork_routes::decide_from_inbox(state, user, credential, headers, &r.id, approve).await.map(|_| ()),
        ApprovalKind::Kernel => {
            let body = json!({ "request_id": r.id, "decision": if approve { "approve" } else { "deny" } });
            let resp = crate::authority::routes::resolve(State(state.clone()), Extension(user.clone()), credential, headers.clone(), Json(body)).await;
            if resp.status().is_success() {
                Ok(())
            } else {
                Err(resp)
            }
        }
        ApprovalKind::McpElicitation => {
            let mut body = json!({ "action": if approve { "accept" } else { "decline" } });
            if let (true, Some(c)) = (approve, content) {
                body["content"] = c;
            }
            let client = crate::agent_session_routes::gizzi_client(headers);
            crate::agent_session_routes::engine_reply_elicitation(&client, &r.id, &body).await.map(|_| ())
        }
    }
}

/// Resolve, then take the ask off the run (or, when the store refused, end
/// its countdown and leave it open).
#[allow(clippy::too_many_arguments)]
async fn finish(state: &Arc<AppState>, user: &AuthUser, credential: Option<Extension<CredentialContext>>, headers: &HeaderMap, run_id: &str, ny: &str, r: &ApprovalRef, approve: bool, content: Option<Value>) -> Result<(), Response> {
    let out = resolve(state, user, credential, headers, r, approve, content).await;
    let emit = {
        let mut map = runs();
        map.get_mut(run_id).and_then(|e| {
            match &out {
                Ok(()) => {
                    e.run.needs_you.retain(|n| n.id != ny);
                    e.forms.remove(ny);
                }
                Err(_) => {
                    if let Some(n) = e.run.needs_you.iter_mut().find(|n| n.id == ny) {
                        n.pause_until = None;
                    }
                }
            }
            e.commit()
        })
    };
    send(state, emit.into_iter().collect());
    out
}

enum Next {
    Nothing,
    Resolve(ApprovalRef, bool, Option<Value>),
    Pause(ApprovalRef, u64),
}

/// Answer a needs-you item. Approve on a send, delete or pay starts the
/// [`PAUSE_SECS`] countdown (`pauseUntil`); the approve reaches the store only
/// when it ends. `not_yet` during it cancels; otherwise it declines.
async fn answer(state: &Arc<AppState>, user: &AuthUser, credential: Option<Extension<CredentialContext>>, headers: &HeaderMap, c: AnswerCommand) -> Response {
    let (next, emit) = {
        let mut map = runs();
        let e = match open_run(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        let Some(item) = e.run.needs_you.iter_mut().find(|n| n.id == c.needs_you_id) else {
            return fail(StatusCode::NOT_FOUND, "needs_you_not_found", "That ask is already answered or gone.");
        };
        if !item.actions.contains(&c.action) {
            return fail(StatusCode::CONFLICT, "action_not_offered", "That answer isn't offered on this ask.");
        }
        let next = match c.action {
            NeedsYouAction::Approve if item.pause_until.is_some() => Next::Nothing,
            NeedsYouAction::Approve if paused_kind(item.kind) => {
                let token = PAUSE_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
                let until = chrono::Utc::now() + chrono::Duration::seconds(PAUSE_SECS);
                item.pause_until = Some(until.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                let r = item.approval_ref.clone();
                e.pauses.insert(c.needs_you_id.clone(), token);
                Next::Pause(r, token)
            }
            // An MCP question: `approve` / `edit` accept with the form filled from `text`.
            NeedsYouAction::Approve | NeedsYouAction::Edit if item.approval_ref.kind == ApprovalKind::McpElicitation => {
                let part = e.forms.get(&c.needs_you_id).cloned().unwrap_or(Value::Null);
                match elicitation_content(&part, c.text.as_deref()) {
                    Ok(content) => Next::Resolve(item.approval_ref.clone(), true, content),
                    Err((code, why)) => return fail(StatusCode::CONFLICT, code, why),
                }
            }
            NeedsYouAction::Approve => Next::Resolve(item.approval_ref.clone(), true, None),
            NeedsYouAction::NotYet if item.pause_until.is_some() => {
                item.pause_until = None;
                e.pauses.remove(&c.needs_you_id);
                Next::Nothing
            }
            NeedsYouAction::NotYet => Next::Resolve(item.approval_ref.clone(), false, None),
            NeedsYouAction::Edit => return fail(StatusCode::CONFLICT, "action_not_offered", "That answer isn't offered on this ask."),
        };
        (next, e.commit())
    };
    send(state, emit.into_iter().collect());
    match next {
        Next::Nothing => {}
        Next::Pause(r, token) => {
            let (state, user, headers, run_id, ny) = (state.clone(), user.clone(), headers.clone(), c.run_id.clone(), c.needs_you_id.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(PAUSE_SECS as u64)).await;
                let due = {
                    let mut map = runs();
                    match map.get_mut(&run_id) {
                        Some(e) if e.pauses.get(&ny) == Some(&token) => {
                            e.pauses.remove(&ny);
                            true
                        }
                        _ => false,
                    }
                };
                if due {
                    if let Err(resp) = finish(&state, &user, credential, &headers, &run_id, &ny, &r, true, None).await {
                        tracing::warn!(run_id = %run_id, status = %resp.status(), "live answer: the store refused the approve after the countdown");
                    }
                }
            });
        }
        Next::Resolve(r, approve, content) => {
            if let Err(resp) = finish(state, user, credential, headers, &c.run_id, &c.needs_you_id, &r, approve, content).await {
                return resp;
            }
        }
    }
    current(&c.run_id)
}

/// A result card button. `send` on a `waiting` card goes through its
/// approval; `edit` and `open` happen on the client.
async fn result_action(state: &Arc<AppState>, user: &AuthUser, credential: Option<Extension<CredentialContext>>, headers: &HeaderMap, c: ResultActionCommand) -> Response {
    let r = {
        let mut map = runs();
        let e = match owned(&mut map, user, &c.run_id) {
            Ok(e) => e,
            Err(r) => return r,
        };
        let Some(res) = e.run.results.iter().find(|r| r.id == c.result_id) else {
            return fail(StatusCode::NOT_FOUND, "result_not_found", "No result with that id in this run.");
        };
        match (c.action, res.status, &res.approval_ref) {
            (ResultAction::Send, ResultStatus::Waiting, Some(r)) => r.clone(),
            (ResultAction::Send, _, _) => return fail(StatusCode::CONFLICT, "not_waiting", "Only a card that is waiting can be sent."),
            (ResultAction::Edit | ResultAction::Open, _, _) => return reply(e),
        }
    };
    if let Err(resp) = resolve(state, user, credential, headers, &r, true, None).await {
        return resp;
    }
    let emit = {
        let mut map = runs();
        map.get_mut(&c.run_id).and_then(|e| {
            if let Some(res) = e.run.results.iter_mut().find(|x| x.id == c.result_id) {
                res.status = ResultStatus::Sent;
                res.approval_ref = None;
                res.actions = None;
            }
            e.commit()
        })
    };
    send(state, emit.into_iter().collect());
    current(&c.run_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::DeserializeOwned;
    use serde_json::Value;

    macro_rules! example {
        ($name:literal) => {
            include_str!(concat!("../../../spec/Contracts/live/v1/examples/", $name))
        };
    }

    /// Parse into `T` and back: the JSON must come out exactly as it went in.
    fn round_trip<T: Serialize + DeserializeOwned>(raw: &str) -> T {
        let original: Value = serde_json::from_str(raw).expect("example is JSON");
        let typed: T = serde_json::from_value(original.clone()).expect("example fits the type");
        assert_eq!(serde_json::to_value(&typed).expect("serializes"), original);
        typed
    }

    #[test]
    fn live_run_valid_examples_round_trip() {
        let here: LiveRun = round_trip(example!("valid-working-here-3-actors.json"));
        assert_eq!(here.actors.len(), 3);
        assert!(here.actors.iter().all(|a| a.display == DisplayPlace::Here));

        let own: LiveRun = round_trip(example!("valid-own-screen.json"));
        assert_eq!(own.state, RunState::Away);
        assert_eq!(own.display.own_target.as_ref().map(|t| t.kind), Some(OwnTargetKind::ParkingDisplay));

        let needs: LiveRun = round_trip(example!("valid-needs-you.json"));
        assert_eq!(needs.needs_you[0].approval_ref.kind, ApprovalKind::Computer);

        let human: LiveRun = round_trip(example!("valid-human-ask.json"));
        assert_eq!((human.human_asks[0].phase, human.human_asks[0].can_bring), (HumanAskPhase::Asked, true));
        assert_eq!(human.relay().needs_you_count, 1, "phones count it");
        assert_eq!(human.relay().needs_you_title.as_deref(), Some("Safari needs you"));

        let done: LiveRun = round_trip(example!("valid-done-3-results.json"));
        assert_eq!(done.results.len(), 3);
        assert!(done.state.is_terminal());
    }

    #[test]
    fn live_run_event_relay_and_commands_round_trip() {
        let LiveRunEvent::RunChanged { run } = round_trip::<LiveRunEvent>(example!("valid-event-changed.json"));
        assert_eq!(run.state, RunState::NeedsYou);
        round_trip::<LiveRunRelay>(example!("valid-relay.json"));
        for raw in [
            example!("valid-command-start.json"),
            example!("valid-command-steer.json"),
            example!("valid-command-stop-all.json"),
            example!("valid-command-bring-here.json"),
            example!("valid-command-answer.json"),
            example!("valid-command-result-action.json"),
            example!("valid-command-human.json"),
        ] {
            round_trip::<LiveRunCommand>(raw);
        }
    }

    #[test]
    fn live_run_rejects_unknown_enum_values() {
        assert!(serde_json::from_str::<LiveRun>(example!("invalid-actor-unknown-display.json")).is_err());
        assert!(serde_json::from_str::<LiveRunCommand>(example!("invalid-command-answer-unknown-action.json")).is_err());
        assert!(serde_json::from_str::<LiveRun>(example!("invalid-human-ask-unknown-phase.json")).is_err());
        assert!(serde_json::from_str::<LiveRunCommand>(example!("invalid-command-human-unknown-action.json")).is_err());
    }

    #[test]
    fn live_run_ledger_and_relay_drop_private_text() {
        let own: LiveRun = serde_json::from_str(example!("valid-own-screen.json")).unwrap();
        assert!(own.voice.partial.is_some());
        assert_eq!(own.for_ledger().voice.partial, None);

        let relay = serde_json::to_value(own.relay()).unwrap();
        let text = relay.to_string();
        assert!(!text.contains("keep it under fifteen"), "relay leaked the transcript: {text}");
        assert!(!text.contains("Checking the budget"), "relay leaked task text: {text}");
        assert_eq!(relay["actorCount"], 3);

        let needs: LiveRun = serde_json::from_str(example!("valid-needs-you.json")).unwrap();
        assert_eq!(serde_json::to_value(needs.relay()).unwrap(), serde_json::from_str::<Value>(example!("valid-relay.json")).unwrap());
    }

    // ── aggregator ──────────────────────────────────────────────────────────
    // Each test uses its own owner: the run registry is shared by the process.

    fn row(run: &str, bot: &str, thread: Option<&str>, target: &str, status: &str) -> Value {
        serde_json::json!({
            "run_id": run, "bot_id": bot, "agent_name": bot.to_uppercase(), "thread_id": thread,
            "computer_id": "this-device", "computer_name": "Builder Box", "target": target,
            "status": status, "step": "Opening Mail", "parent_run_id": null, "app": "Mail",
        })
    }

    fn runs_of(owner: &str) -> Vec<LiveRun> {
        runs().values().filter(|e| e.owner == owner).map(|e| e.run.clone()).collect()
    }

    #[test]
    fn live_run_starts_on_its_own_per_thread_and_applies_the_display_rule() {
        let owner = "u-live-auto";
        let first = on_agent_row(owner, &row("aci-1", "bot-a", Some("th-1"), "this_device", "working"));
        let run = &first[0].run;
        assert!(run.run_id.starts_with("lrun_"));
        assert_eq!(run.thread_id.as_deref(), Some("th-1"), "the session's thread becomes the run's thread");
        assert_eq!((run.actors.len(), run.actors[0].display, run.state), (1, DisplayPlace::Here, RunState::Working));
        assert_eq!(run.actors[0].task.as_deref(), Some("Opening Mail"));

        // A second agent on the same thread and computer joins the same run.
        let second = on_agent_row(owner, &row("aci-2", "bot-b", Some("th-1"), "this_device", "working"));
        let run = &second[0].run;
        assert_eq!(runs_of(owner).len(), 1);
        assert_eq!(run.thread_id.as_deref(), Some("th-1"));
        assert_eq!(run.actors.len(), 2);
        if ON_MAC {
            // Eoj's pick: 2+ actors go to their own screen; nothing moves here.
            assert!(run.actors.iter().all(|a| a.display == DisplayPlace::Own));
            assert_eq!((run.state, run.display.mode), (RunState::Away, DisplayMode::Own));
            assert_eq!(run.display.own_target.as_ref().map(|t| t.kind), Some(OwnTargetKind::ParkingDisplay));
        } else {
            assert!(run.actors.iter().all(|a| a.display == DisplayPlace::Here), "background input is Mac-only");
            assert_eq!(run.state, RunState::Working);
        }

        // Another thread is a run of its own.
        on_agent_row(owner, &row("aci-3", "bot-c", Some("th-2"), "this_device", "working"));
        assert_eq!(runs_of(owner).len(), 2);

        // Both agents of th-1 end: the run is done with one card each.
        on_agent_row(owner, &row("aci-1", "bot-a", Some("th-1"), "this_device", "done"));
        let last = on_agent_row(owner, &row("aci-2", "bot-b", Some("th-1"), "this_device", "failed"));
        let run = &last[0].run;
        assert_eq!(run.state, RunState::Done);
        let statuses: Vec<ResultStatus> = run.results.iter().map(|r| r.status).collect();
        assert_eq!(statuses, [ResultStatus::Done, ResultStatus::Failed]);
        assert_eq!(run.thread_id.as_deref(), Some("th-1"), "threadId rides every change");
    }

    #[test]
    fn live_run_cloud_actor_is_always_on_its_own_screen() {
        let out = on_agent_row("u-live-cloud", &row("aci-c", "bot-x", None, "cloud", "working"));
        let run = &out[0].run;
        assert_eq!((run.actors[0].display, run.state), (DisplayPlace::Own, RunState::Away));
        let target = run.display.own_target.as_ref().expect("own needs a target");
        assert_eq!((target.kind, target.label.as_str()), (OwnTargetKind::CloudComputer, "Builder Box"));
    }

    #[test]
    fn live_run_ask_waits_and_only_the_relay_reaches_the_ledger() {
        let owner = "u-live-ask";
        on_agent_row(owner, &row("aci-9", "bot-a", Some("th-9"), "this_device", "working"));
        let ask = serde_json::json!({ "approval_id": "ap-1", "run_id": "aci-9", "kind": "action", "action_class": "mail.send", "message": "Send the invite to the team (12 people)?" });
        let out = on_confirmation(owner, &ask);
        let emit = &out[0];
        assert_eq!(emit.run.state, RunState::NeedsYou);
        let item = &emit.run.needs_you[0];
        assert_eq!((item.kind, item.actor_id.as_str()), (NeedsYouKind::Send, "bot-a"));
        assert_eq!(item.approval_ref, ApprovalRef { kind: ApprovalKind::Computer, id: "ap-1".into() });
        assert_eq!(emit.run.actors[0].status, ActorStatus::Waiting);
        let ledger = emit.ledger.as_ref().expect("the relay changed, so a ledger row");
        assert_eq!(ledger["relay"]["needsYouCount"], 1);
        assert_eq!(ledger["relay"]["needsYouTitle"], "Send the invite to the team (12 people)?");
        assert!(ledger["run"]["voice"].get("partial").is_none());
        assert!(on_confirmation(owner, &ask).is_empty(), "the same ask is listed once");

        // A new step changes the envelope, not the relay: no second ledger row.
        let step = on_agent_event(owner, &serde_json::json!({ "type": "agent.step", "data": { "run_id": "aci-9", "step": "Typing the subject" } }));
        assert_eq!(step[0].run.actors[0].task.as_deref(), Some("Typing the subject"));
        assert!(step[0].ledger.is_none());
    }

    fn kernel_row(id: &str, run: &str, class: &str) -> Value {
        serde_json::json!({ "requestId": id, "runId": run, "actionClass": class, "actionSummary": "Pay $40 to Acme", "humanOnly": true })
    }

    /// Kernel asks join the run whose lane or thread raised them, never an
    /// unrelated run; the computer store's copy of the same approval wins.
    #[test]
    fn live_run_joins_kernel_asks_by_lane_or_thread_only() {
        let owner = "u-live-kernel";
        on_agent_row(owner, &row("aci-k1", "bot-a", Some("th-k"), "this_device", "working"));
        let run_id = runs_of(owner)[0].run_id.clone();

        // Unmatched (another run id, another thread): stays off the run.
        assert!(on_kernel_pending(owner, &[kernel_row("kr-x", "elsewhere", "money")]).is_empty());

        // By lane: a payment, under the locked "Payments always need approval" rule.
        let out = on_kernel_pending(owner, &[kernel_row("kr-1", "aci-k1", "money")]);
        let item = &out[0].run.needs_you[0];
        assert_eq!((item.kind, item.actor_id.as_str()), (NeedsYouKind::Pay, "bot-a"));
        assert_eq!(item.approval_ref, ApprovalRef { kind: ApprovalKind::Kernel, id: "kr-1".into() });
        assert_eq!(item.detail.as_deref(), Some("Payments always need your approval."));
        assert_eq!(out[0].run.state, RunState::NeedsYou);

        // By thread (a chat session's ask), next to the first.
        let out = on_kernel_pending(owner, &[kernel_row("kr-1", "aci-k1", "money"), kernel_row("kr-2", "th-k", "client_message")]);
        assert_eq!(out[0].run.needs_you.iter().map(|n| n.kind).collect::<Vec<_>>(), [NeedsYouKind::Pay, NeedsYouKind::Send]);

        // The computer store raises kr-2 too: its copy replaces the kernel one.
        let ask = serde_json::json!({ "approval_id": "kr-2", "run_id": "aci-k1", "kind": "action", "action_class": "mail.send", "message": "Send it?" });
        let out = on_confirmation(owner, &ask);
        let refs: Vec<ApprovalKind> = out[0].run.needs_you.iter().map(|n| n.approval_ref.kind).collect();
        assert_eq!(refs, [ApprovalKind::Kernel, ApprovalKind::Computer]);

        // kr-1 answered elsewhere: it leaves the run; the computer ask stays.
        let out = on_kernel_pending(owner, &[kernel_row("kr-2", "aci-k1", "client_message")]);
        assert_eq!(out[0].run.run_id, run_id);
        assert_eq!(out[0].run.needs_you.len(), 1);
        assert_eq!(out[0].run.needs_you[0].approval_ref.kind, ApprovalKind::Computer);
    }

    #[test]
    fn live_run_joins_an_mcp_question_by_thread_and_fills_its_form() {
        let owner = "u-live-mcp";
        on_agent_row(owner, &row("aci-m1", "bot-a", Some("th-mcp-1"), "this_device", "working"));
        let part = serde_json::json!({ "type": "mcp-elicitation", "mode": "form", "id": "task-1:k", "sessionID": "th-mcp-1", "source": "Linear",
            "message": "Which project?", "requestedSchema": { "type": "object", "properties": { "project": { "type": "string" } }, "required": ["project"] } });
        assert!(on_mcp_event(&serde_json::json!({ "type": "mcp_elicitation", "session_id": "bar:job-1", "part": part })).is_empty(), "bar asks stay on the bar card");
        assert!(on_mcp_event(&serde_json::json!({ "type": "mcp_elicitation", "session_id": "th-other", "part": part })).is_empty(), "no run for that chat");
        let out = on_mcp_event(&serde_json::json!({ "type": "mcp_elicitation", "session_id": "th-mcp-1", "part": part }));
        let item = &out[0].run.needs_you[0];
        assert_eq!((item.kind, item.title.as_str()), (NeedsYouKind::Question, "Which project?"));
        assert_eq!(item.approval_ref, ApprovalRef { kind: ApprovalKind::McpElicitation, id: "task-1:k".into() });
        assert_eq!(item.actions, [NeedsYouAction::Approve, NeedsYouAction::Edit, NeedsYouAction::NotYet]);

        assert_eq!(elicitation_content(&part, Some(" Website ")), Ok(Some(serde_json::json!({ "project": "Website" }))));
        assert_eq!(elicitation_content(&part, None).unwrap_err().0, "text_required");
        let two = serde_json::json!({ "mode": "form", "requestedSchema": { "properties": { "a": { "type": "string" }, "b": { "type": "number" } }, "required": ["a", "b"] } });
        assert_eq!(elicitation_content(&two, Some("x")).unwrap_err().0, "answer_elsewhere");
        assert_eq!(elicitation_content(&serde_json::json!({ "mode": "url" }), None), Ok(None));

        let out = on_mcp_event(&serde_json::json!({ "type": "mcp_elicitation_resolved", "session_id": "th-mcp-1", "request_id": "task-1:k", "action": "accept" }));
        assert!(out[0].run.needs_you.is_empty());
    }

    #[test]
    fn live_run_needs_kind_reads_the_action_class() {
        assert_eq!(needs_kind("credential", Some("mail.send")), NeedsYouKind::Credential);
        assert_eq!(needs_kind("action", Some("finder.delete_files")), NeedsYouKind::Delete);
        assert_eq!(needs_kind("action", Some("stripe.refund_payment")), NeedsYouKind::Pay);
        assert_eq!(needs_kind("action", Some("left_click")), NeedsYouKind::Other);
        assert!(paused_kind(NeedsYouKind::Send) && paused_kind(NeedsYouKind::Delete) && !paused_kind(NeedsYouKind::Question));
    }

    #[test]
    fn live_run_default_display_follows_actor_count() {
        assert_eq!(DisplayPlace::default_for(0), DisplayPlace::Here);
        assert_eq!(DisplayPlace::default_for(1), DisplayPlace::Here);
        assert_eq!(DisplayPlace::default_for(2), DisplayPlace::Own);
    }
}
