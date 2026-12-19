//! `live_run.v1`: the one envelope every Allternit Live surface reads (Desktop
//! Island and cursors, web and phone layout, PWA, iOS, Android, Gizzi).
//!
//! Types only. The schema is `spec/Contracts/live/v1/LiveRun.schema.json` and
//! the human contract is `handoffs/allternit-live-2026-12-19/CONTRACT.md`. The
//! aggregator that builds a [`LiveRun`] from `computer.action`,
//! `bar_job.changed`, the approval stores and the voice session, and the
//! routes that take a [`LiveRunCommand`], come in step 2.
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
    /// first needs-you title. No transcript, task text, screen or results.
    pub fn relay(&self) -> LiveRunRelay {
        LiveRunRelay {
            v: LIVE_RUN_V,
            run_id: self.run_id.clone(),
            state: self.state,
            actor_count: self.actors.len().min(u8::MAX as usize) as u8,
            needs_you_count: self.needs_you.len() as u32,
            needs_you_title: self.needs_you.first().map(|n| n.title.clone()),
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

// ── commands (routes in step 2) ──────────────────────────────────────────────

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
        ] {
            round_trip::<LiveRunCommand>(raw);
        }
    }

    #[test]
    fn live_run_rejects_unknown_enum_values() {
        assert!(serde_json::from_str::<LiveRun>(example!("invalid-actor-unknown-display.json")).is_err());
        assert!(serde_json::from_str::<LiveRunCommand>(example!("invalid-command-answer-unknown-action.json")).is_err());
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

    #[test]
    fn live_run_default_display_follows_actor_count() {
        assert_eq!(DisplayPlace::default_for(0), DisplayPlace::Here);
        assert_eq!(DisplayPlace::default_for(1), DisplayPlace::Here);
        assert_eq!(DisplayPlace::default_for(2), DisplayPlace::Own);
    }
}
