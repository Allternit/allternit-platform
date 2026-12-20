//! `check`: one kernel decision before every tool execution (CONTRACT.md 2.1, 4, 5.1, 6.2; plan step 9).
//!
//! Called inside the functions that run tools, not in the HTTP layer, because some callers skip
//! HTTP (the routine scheduler, the MCP server):
//!
//! | Choke point | What it checks |
//! |---|---|
//! | `tool_routes::execute_tool_internal` | Native tools (HTTP `/tools/execute`, MCP `tools/call`, routine monitors) |
//! | `server_tool_routes::execute_server_tool` | Org server tools, which take precedence over native tools of the same name |
//! | `mcp_dispatcher::McpDispatcher::dispatch_call` | Tools on attached MCP servers (MCP `tools/call`, commerce fulfilment) |
//! | `computer_v2::execute_v2` | Structured computer members (`read_ui`, `act`, `run_batch`, `use_credential`, ...) |
//! | `mcp_agents::call_tool` | The read-only agents tools on the MCP server (`list_agents`, `get_run`, ...) |
//! | `mcp_server_routes::call_aai_tool` | The agent-interface MCP tools (`agent_send`, `thread_events`, ...) |
//! | `mcp_server_routes::handle_builtin_dotted_tool` | The `inference.*` built-ins (`time.now` goes on to the native check) |
//!
//! Each tool call gets exactly one `check`: a server tool is checked in its own path and the
//! native check runs only when no server tool matched; MCP `tools/call` sends a name down exactly
//! one of the paths above.
//!
//! **Scope.** The receipt chain is per principal and [`super::kernel_scope`] (organization, else
//! tenant, else `default`), the same value the kernel routes list.
//!
//! **Steps.** Classify the call into an action class (section 4.1) with the table below, apply the
//! autonomy level (`policy::class_rule_in`), and for an `ask` or human-only class require an
//! approval token bound to `sha256:<hex>` of the canonical action `{tool, args}`, redeemed through
//! [`SqlAuthority::redeem`]. The `check` receipt is written before the answer is returned (write
//! before act). A tool that is not in the table is `ask`, never allow.
//!
//! **Modes** (`ALLTERNIT_KERNEL_CHECK`):
//!
//! | Value | Receipt | Blocks |
//! |---|---|---|
//! | `off` | no | no (the old permission gate alone) |
//! | `shadow` (default) | yes, with what enforce would have done | no |
//! | `enforce` (the target) | yes | yes: ask and human-only calls without a redeemed token are refused and an approval request is created |
//!
//! In shadow mode a kernel failure (no signing key, store unreachable) is logged and the call
//! runs; in enforce mode it is a denial (`kernel_unavailable`, fail closed). Shadow mode logs a
//! warning once per process for each kind of failure (missing signing key, anything else) and
//! counts the later ones at debug level, so a Desktop that has not handed over the key does not
//! log on every tool call.
//!
//! **Autonomy.** The level is the account's stored one ([`super::autonomy::level_for`], set by a
//! person through `PUT /api/v1/kernel/autonomy` with a consent receipt, CONTRACT.md 4.4), read
//! per call; no row or a store error is `ask_first`. It only moves the `file_write` and `network`
//! rows (section 4.2): the five human-only classes are `HumanOnly` at every level and always need
//! a fresh token, and a standing grant never answers them.
//!
//! **Machine-control consent (PLAN-2026-12-19 D9, CONTRACT.md 4.4).** A lease that gives
//! AllternitOS control of a machine ([`super::leases`]: an agent, bot or session holder on
//! `computer:<id>`) needs a live `machine_control` consent receipt for that machine
//! ([`super::autonomy::machine_consent`]). [`machine_control_gate`] applies the mode: `enforce`
//! refuses, `shadow` lets the lease go on and logs what enforce would have done (a warning once
//! per account, tenant and machine, later ones at debug), `off` does nothing. The code default
//! stays `shadow`; D14 turns enforce on per host by env.
//!
//! **AllternitOS device-passcode tokens (D10, step 163).** In the image (`ALLTERNIT_OS_HOST=1`,
//! where the init table sets `ALLTERNIT_KERNEL_CHECK=enforce`) an `ask` refusal also carries
//! `os_approval` (what to mint), and a presented `ost1.` token is redeemed at os/authority
//! (`token.redeem` from uid 903) inside this check, before the allow receipt; see
//! [`super::os_tokens`]. A passcode token never answers a human-only class, and off the OS host
//! it is refused. The code default stays `shadow` everywhere (D14).
//!
//! The older `permission_policy` gate in `tool_routes::execute_tool` still runs first on the HTTP
//! route (its stores move onto the kernel in step 11). A call runs only when both allow it, so a
//! kernel denial always wins.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use allternit_authority::policy::{class_rule_in, Condition, Rule};
use allternit_authority::{
    ActionClass, ApprovalRedeemBody, ApprovalRequestV1, AuthorityError, AutonomyLevel, Caller, CallerKind, ErrorCode,
    ReceiptKind, SourceStore,
};
use allternit_factory_engine::receipts::sign::ReceiptSigner;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::{json, Map, Value};

use super::approvals::{SqlAuthority, REQUEST_SCHEMA_ID};
use super::audit::{append, ReceiptInput};
use super::tokens;
use crate::db::DbHandle;

/// Env switch: `off`, `shadow` (default) or `enforce`.
pub const MODE_ENV: &str = "ALLTERNIT_KERNEL_CHECK";
/// `schema_id` of a check receipt.
pub const CHECK_SCHEMA_ID: &str = "allternit.os.PolicyCheckV1";
/// `code` in the refusal a tool caller gets when an approval is needed.
pub const APPROVAL_REQUIRED: &str = "approval_required";
/// How long a person has to answer a request `check` creates.
const REQUEST_DEADLINE_MINS: i64 = 60;
/// The class recorded for a tool the table does not know. The enum is closed, so an unknown tool
/// is written down as `file_write` and its rule is forced to `ask` (never allow).
const DEFAULT_ASK_CLASS: ActionClass = ActionClass::FileWrite;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Shadow,
    Enforce,
}

impl Mode {
    pub fn from_env() -> Self {
        Self::parse(std::env::var(MODE_ENV).ok().as_deref())
    }

    /// `off` and `enforce` by name; anything else (unset, empty, a typo) is `shadow`.
    pub fn parse(v: Option<&str>) -> Self {
        match v.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("off") => Mode::Off,
            Some("enforce") => Mode::Enforce,
            _ => Mode::Shadow,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Shadow => "shadow",
            Mode::Enforce => "enforce",
        }
    }
}

/// Which execution path is asking. Picks the classification table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `execute_tool_internal`'s own tools.
    Native,
    /// An org server tool (admin-registered code in the platform sandbox).
    ServerTool,
    /// A tool on an attached MCP server, named `<server>.<tool>`.
    Mcp,
    /// A structured computer member (`computer_v2`).
    Computer,
    /// The agents and agent-interface MCP tools (`list_agents`, `agent_send`, ...).
    AgentInterface,
    /// The MCP server's `inference.*` built-ins.
    Builtin,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Source::Native => "tool",
            Source::ServerTool => "server_tool",
            Source::Mcp => "mcp",
            Source::Computer => "computer_v2",
            Source::AgentInterface => "agent_interface",
            Source::Builtin => "builtin",
        }
    }
}

/// Who is acting. Set by the code that received the call (the transport), never from tool
/// arguments, so a model cannot pick its own caller kind or class.
#[derive(Clone)]
pub struct CheckCtx {
    pub db: DbHandle,
    /// The authenticated account: owner of any approval request and of the receipt chain.
    pub user_id: String,
    /// Chain scope with `user_id`: always [`super::kernel_scope`]'s value.
    pub tenant: String,
    pub caller_kind: CallerKind,
    /// The run the call belongs to, when the caller knows it.
    pub run_id: Option<String>,
    /// An `ApprovalTokenV1.token` presented with the call (outside the hashed arguments).
    pub approval_token: Option<String>,
    /// Host code only, never from a request: a fixed class for a call whose human step happened
    /// elsewhere, with the reason written to the receipt.
    pub class_override: Option<(ActionClass, &'static str)>,
    pub scope: Option<super::scope::ScopeRoot>,
    mode: Option<Mode>,
}

impl CheckCtx {
    /// A run's tool call for `user_id`. `org_or_tenant` is the caller's organization-or-tenant id
    /// ([`super::org_or_tenant`]); the chain scope comes from [`super::scope_of`].
    pub fn new(db: DbHandle, user_id: &str, org_or_tenant: Option<&str>) -> Self {
        Self {
            db,
            user_id: user_id.to_string(),
            tenant: super::scope_of(org_or_tenant),
            caller_kind: CallerKind::Run,
            run_id: None,
            approval_token: None,
            class_override: None,
            scope: None,
            mode: None,
        }
    }

    /// A run's tool call for an authenticated user, scoped by [`super::kernel_scope`].
    pub fn for_user(db: DbHandle, user: &crate::auth::AuthUser) -> Self {
        Self::new(db, &user.user_id, super::org_or_tenant(user))
    }

    pub fn with_run_id(mut self, run_id: Option<String>) -> Self {
        self.run_id = run_id.filter(|r| !r.trim().is_empty());
        self
    }

    pub fn with_scope(mut self, scope: Option<super::scope::ScopeRoot>) -> Self {
        self.scope = scope;
        self
    }

    pub fn with_token(mut self, token: Option<String>) -> Self {
        self.approval_token = token.filter(|t| !t.trim().is_empty());
        self
    }

    /// Host code acting on its own (not a model's tool call), with a fixed class and its reason.
    pub fn service(mut self, class: ActionClass, reason: &'static str) -> Self {
        self.caller_kind = CallerKind::Service;
        self.class_override = Some((class, reason));
        self
    }

    /// Fix the mode instead of reading the env (tests; the env is process-wide).
    #[cfg(test)]
    pub fn with_mode(mut self, mode: Mode) -> Self {
        self.mode = Some(mode);
        self
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode.unwrap_or_else(Mode::from_env)
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.db.path().parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    }
}

/// One tool call to check.
#[derive(Clone, Debug)]
pub struct Action {
    pub source: Source,
    pub tool: String,
    /// The arguments the tool will run with (hashed; never written to a receipt).
    pub args: Value,
    /// Computer members: the contract's `risk` (`reversible`, `risky`, `irreversible`).
    pub risk: Option<String>,
}

impl Action {
    pub fn new(source: Source, tool: &str, args: &Value) -> Self {
        Self { source, tool: tool.to_string(), args: args.clone(), risk: None }
    }

    pub fn with_risk(mut self, risk: Option<&str>) -> Self {
        self.risk = risk.map(str::to_string);
        self
    }

    /// The canonical action the token is bound to: `{tool, args}`. The same call through another
    /// front door hashes the same.
    pub fn payload(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("tool".into(), json!(self.tool));
        m.insert("args".into(), self.args.clone());
        m
    }
}

/// The class and where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classified {
    pub class: ActionClass,
    pub cond: Condition,
    /// `native_table`, `computer_contract`, `mcp_table`, `host_override` or `default_ask`.
    pub by: &'static str,
    /// The tool is not in any table: `ask`, whatever the class row would say.
    pub forced_ask: bool,
}

impl Classified {
    fn known(class: ActionClass, cond: Condition, by: &'static str) -> Self {
        Self { class, cond, by, forced_ask: false }
    }
    fn unknown() -> Self {
        Self { class: DEFAULT_ASK_CLASS, cond: Condition::NONE, by: "default_ask", forced_ask: true }
    }
}

/// Native classification; only file.write and http.get/http.post can receive conditions.
fn native_class(tool: &str) -> Option<ActionClass> {
    use ActionClass::*;
    Some(match tool {
        "file.read" | "file.list" | "file.exists" | "system.info" | "system.env" | "time.now" | "echo"
        | "document_to_markdown" | "computer_screenshot" | "computer_file_read" | "computer_list" => Read,
        "api_capture_record" | "api_capture_stop" | "computer_start" | "computer_stop" => RunControl,
        // Shell and code can write anything the account can, so never "in profile scope".
        "file.write" | "computer_file_write" | "computer_mouse" | "computer_keyboard" | "shell.exec" | "shell.eval"
        | "bash" | "code_execution" | "computer_shell" => FileWrite,
        "http.get" | "http.post" | "url_to_markdown" | "api_capture_replay" => Network,
        "file.remove" => Irreversible,
        // Team board (`mcp_board_tools`, gap 30). Reads see only tasks released to bots or held.
        "list_tasks" | "read_file" => Read,
        // Board writes change the owner's own board and hand work between the owner's own
        // bots: `run_control`, as `agent_send` to one's own bot. Never `read`. The board's own
        // rules (proactive-only claim, holder-only change, injection screen, hop cap, never
        // Done) run after this check; the owner reviews in the app.
        "claim_task" | "move_task" | "comment" | "attach_file" | "tag_bot" | "report_result" => RunControl,
        // computer_create / clone / resize spend compute: ask until budgets land (step 12).
        _ => return None,
    })
}

/// Structured computer members, from the computer contract's `risk` field.
fn computer_class(member: &str, risk: Option<&str>) -> Classified {
    use ActionClass::*;
    let class = match member {
        "read_ui" | "verify" | "skills" | "resolve_access" => Read,
        "request_human" => RunControl,
        // Classified by `secrets::classify_credential_use` in `classify` (known pair: read, new: human-only).
        "use_credential" => SecretNewHost,
        _ => match risk {
            Some("irreversible") => Irreversible,
            Some(_) => FileWrite,
            None => return Classified::unknown(),
        },
    };
    Classified::known(class, Condition::NONE, "computer_contract")
}

/// The agents and agent-interface MCP tools. `agent_send` reaches one of the caller's own bots
/// (`run_control`); a send to a bot the caller does not own would leave the user's own agents, so
/// it is `client_message` (human-only). The facade refuses such a send anyway; this keeps the
/// class right if that ever changes.
fn agent_interface_class(ctx: &CheckCtx, action: &Action) -> Classified {
    use ActionClass::*;
    let class = match action.tool.as_str() {
        // Read-only agents tools (`mcp_agents`) and agent-interface reads. `approval_respond`
        // never resolves anything over MCP (always HUMAN_REQUIRED), so it only reads.
        "list_agents" | "get_agent" | "list_runs" | "get_run" | "get_run_result" | "render_run_status" | "agents_list"
        | "thread_events" | "approvals_list" | "approval_respond" => Read,
        "agent_send" => {
            if owns_bot(ctx, action.args.get("bot_id").and_then(Value::as_str)) {
                RunControl
            } else {
                ClientMessage
            }
        }
        _ => return Classified::unknown(),
    };
    Classified::known(class, Condition::NONE, "agent_interface_table")
}

/// The bot is one of `ctx.user_id`'s agents. A store error counts as not owned (stricter class).
fn owns_bot(ctx: &CheckCtx, bot_id: Option<&str>) -> bool {
    let Some(bot_id) = bot_id.filter(|b| !b.is_empty()) else { return false };
    ctx.db
        .connect()
        .ok()
        .and_then(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM agents WHERE id = ?1 AND user_id = ?2",
                rusqlite::params![bot_id, ctx.user_id],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .is_some_and(|n| n > 0)
}

pub fn classify(ctx: &CheckCtx, action: &Action) -> Classified {
    if let Some((class, _)) = ctx.class_override {
        return Classified::known(class, Condition::NONE, "host_override");
    }
    match action.source {
        // CONTRACT 4.2a: only native `file.write` (inside the server-resolved run scope, D1-D3) and
        // native `http.get` / `http.post` (to a host this owner and tenant trusted, D4-D5) can carry
        // a condition. Shell, code, computer writes, url_to_markdown and api_capture_replay keep
        // `NONE`. A missing scope, an untrustable URL or a store error is false (the call asks).
        Source::Native => native_class(&action.tool).map_or_else(Classified::unknown, |c| {
            let mut cond = Condition::NONE;
            if action.tool == "file.write" {
                cond.in_profile_scope = ctx.scope.as_ref().zip(action.args["path"].as_str()).is_some_and(|(s, p)| s.contains(p));
            } else if matches!(action.tool.as_str(), "http.get" | "http.post") {
                cond.trusted_host = action.args["url"].as_str()
                    .and_then(|u| super::trusted_hosts::normalize_trustable(u).ok())
                    .zip(ctx.db.connect().ok())
                    .is_some_and(|(host, conn)| super::trusted_hosts::contains(&conn, &ctx.user_id, &ctx.tenant, &host));
            }
            Classified::known(c, cond, "native_table")
        }),
        Source::Computer if action.tool == "use_credential" => super::secrets::classify_credential_use(ctx, &action.args),
        Source::Computer => computer_class(&action.tool, action.risk.as_deref()),
        Source::Mcp => match action.tool.split_once('.').map(|(_, t)| t) {
            // An app's checkout fulfilment moves an order to paid: money, human-only.
            Some("complete_checkout") => Classified::known(ActionClass::Money, Condition::NONE, "mcp_table"),
            _ => Classified::unknown(),
        },
        Source::ServerTool => Classified::unknown(),
        Source::AgentInterface => agent_interface_class(ctx, action),
        // A model turn or a usage read: compute, nothing written outside the account.
        Source::Builtin => match action.tool.as_str() {
            "inference.execute_routed_turn" | "inference.get_routed_usage" => {
                Classified::known(ActionClass::Read, Condition::NONE, "builtin_table")
            }
            _ => Classified::unknown(),
        },
    }
}

/// What the tool path does next.
#[derive(Clone, Debug)]
pub enum Decision {
    /// Run the tool. `receipt_id` is `None` only in `off` mode or when shadow mode could not write.
    Allow { receipt_id: Option<String>, scope_guard: Option<super::scope::ScopeRoot> },
    /// Do not run it.
    Deny(AuthorityError),
    /// Do not run it: a person has to approve this exact action first.
    NeedsToken {
        request_id: Option<String>,
        action_hash: String,
        action_class: ActionClass,
        receipt_id: String,
        scope_root: Option<PathBuf>,
        /// AllternitOS image, `ask` rule only: what to mint at os/authority ([`super::os_tokens::approval_hint`]).
        os_approval: Option<Value>,
    },
}

fn enum_str<T: Serialize>(v: T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl Decision {
    pub fn allowed(&self) -> bool {
        matches!(self, Decision::Allow { .. })
    }

    /// The refusal as a tool error: a JSON string with `code`, `message`, `receipt_id` and, when an
    /// approval is needed, `approval_request_id` and `action_hash`.
    pub fn refusal(&self) -> Option<Value> {
        match self {
            Decision::Allow { .. } => None,
            Decision::Deny(e) => Some(json!({
                "code": enum_str(e.code), "error": "denied by the authority kernel", "message": e.message,
                "receipt_id": e.receipt_id,
            })),
            Decision::NeedsToken { request_id, action_hash, action_class, receipt_id, scope_root, os_approval } => {
                let message = match request_id {
                    Some(id) => format!("This action needs a person's approval. Approve request {id} in Allternit, then retry the same call with approval_token set to the token it returns."),
                    None => "This action needs a person's approval. Request one with POST /api/v1/kernel/approvals/request for this action_hash, then retry with approval_token.".to_string(),
                };
                Some(json!({
                    "code": APPROVAL_REQUIRED, "error": APPROVAL_REQUIRED, "message": message,
                    "approval_request_id": request_id, "action_hash": action_hash, "action_class": enum_str(*action_class),
                    "receipt_id": receipt_id, "retry_with": "approval_token",
                    "scope_root": scope_root, "os_approval": os_approval,
                }))
            }
        }
    }

    /// `Ok(())` when the tool may run, else the refusal as a JSON string.
    pub fn into_tool_result(self) -> Result<(), String> {
        match self.refusal() {
            None => Ok(()),
            Some(v) => Err(v.to_string()),
        }
    }
}

/// Shadow-mode failures since the process started: no signing key (Desktop has not handed it
/// over), and anything else (store unreachable, task failure).
static SHADOW_NO_KEY: AtomicU64 = AtomicU64::new(0);
static SHADOW_OTHER: AtomicU64 = AtomicU64::new(0);

/// Shadow-mode failure counts `(no_key, other)` since the process started.
pub fn shadow_failure_counts() -> (u64, u64) {
    (SHADOW_NO_KEY.load(Ordering::Relaxed), SHADOW_OTHER.load(Ordering::Relaxed))
}

/// A kernel failure: deny in enforce mode, log and run in shadow mode.
fn failure(mode: Mode, e: AuthorityError) -> Decision {
    failure_counted(mode, e, &SHADOW_OTHER, "kernel check unavailable")
}

/// Same, counted in `counter`: the first one in the process is a warning, later ones are debug
/// lines with the running count, so shadow mode does not log a warning on every tool call.
fn failure_counted(mode: Mode, e: AuthorityError, counter: &AtomicU64, what: &str) -> Decision {
    if mode == Mode::Enforce {
        return Decision::Deny(e);
    }
    let n = counter.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 {
        tracing::warn!(code = ?e.code, error = %e.message, "{what} (shadow mode: tools run; logged once per process, later ones at debug)");
    } else {
        tracing::debug!(code = ?e.code, error = %e.message, count = n, "{what} (shadow mode: tool runs)");
    }
    Decision::Allow { receipt_id: None, scope_guard: None }
}

// ---- D9: machine-control consent gate ----

/// What the machine-control consent gate says about one lease on one machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachineGate {
    /// A live consent, or the kernel check is `off`.
    Pass,
    /// Shadow mode and no live consent: the lease goes on; enforce would have refused it.
    ShadowWouldRefuse,
    /// Enforce mode and no live consent: refuse the lease.
    Refuse,
}

impl MachineGate {
    /// For the lease receipt: `live`, `shadow_missing` or `missing`.
    pub fn as_str(self) -> &'static str {
        match self {
            MachineGate::Pass => "live",
            MachineGate::ShadowWouldRefuse => "shadow_missing",
            MachineGate::Refuse => "missing",
        }
    }
}

/// Shadow-mode leases that had no machine_control consent, since the process started.
static SHADOW_NO_MACHINE_CONSENT: AtomicU64 = AtomicU64::new(0);
/// Scopes (`tenant/principal/computer:<id>`) that already logged their shadow warning.
static SHADOW_MACHINE_SCOPES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
/// Past this many scopes, later first misses log at debug (bounded memory).
const MAX_SHADOW_MACHINE_SCOPES: usize = 10_000;

/// Shadow-mode machine-control leases without consent since the process started.
pub fn shadow_machine_consent_misses() -> u64 {
    SHADOW_NO_MACHINE_CONSENT.load(Ordering::Relaxed)
}

/// True the first time `scope` misses in this process (so it gets the one warning).
fn first_shadow_machine_miss(scope: &str) -> bool {
    let set = SHADOW_MACHINE_SCOPES.get_or_init(|| Mutex::new(HashSet::new()));
    let mut seen = set.lock().unwrap_or_else(|p| p.into_inner());
    if seen.contains(scope) || seen.len() >= MAX_SHADOW_MACHINE_SCOPES {
        return false;
    }
    seen.insert(scope.to_string())
}

/// D9: may this machine-control lease go on? `consented` = a live machine_control consent for
/// `machine_id` in the `(principal, tenant)` chain. Enforce refuses without one; shadow allows and
/// logs once per scope what enforce would have done; off passes.
pub fn machine_control_gate(mode: Mode, consented: bool, principal: &str, tenant: &str, machine_id: &str) -> MachineGate {
    if consented || mode == Mode::Off {
        return MachineGate::Pass;
    }
    if mode == Mode::Enforce {
        tracing::info!(principal, tenant, machine_id, "machine-control lease refused: no live machine_control consent (enforce)");
        return MachineGate::Refuse;
    }
    let n = SHADOW_NO_MACHINE_CONSENT.fetch_add(1, Ordering::Relaxed) + 1;
    let scope = format!("{tenant}/{principal}/computer:{machine_id}");
    if first_shadow_machine_miss(&scope) {
        tracing::warn!(%scope, "machine-control lease without a live machine_control consent (shadow mode: the lease goes on, enforce would refuse it; logged once per scope, later ones at debug)");
    } else {
        tracing::debug!(%scope, count = n, "machine-control lease without consent (shadow mode: lease goes on)");
    }
    MachineGate::ShadowWouldRefuse
}

fn rule_str(rule: Rule) -> &'static str {
    match rule {
        Rule::Allow => "allow",
        Rule::Ask => "ask",
        Rule::HumanOnly => "human_only",
    }
}

/// `check(ctx, action)`: classify, apply autonomy, redeem a token if one came with the call, write
/// the receipt, answer. Runs the store work on a blocking thread.
pub async fn check(ctx: &CheckCtx, action: &Action) -> Decision {
    let mode = ctx.mode();
    if mode == Mode::Off {
        return Decision::Allow { receipt_id: None, scope_guard: None };
    }
    let signer = match tokens::kernel_signer(&ctx.data_dir()) {
        Ok(s) => s,
        Err(e) => return failure_counted(mode, e, &SHADOW_NO_KEY, "kernel signing key unavailable"),
    };
    let (ctx, action) = (ctx.clone(), action.clone());
    match tokio::task::spawn_blocking(move || check_blocking(&ctx, &action, mode, signer, Utc::now())).await {
        Ok(d) => d,
        Err(e) => failure(mode, AuthorityError::kernel_unavailable(format!("kernel check task: {e}"))),
    }
}

/// The decision itself, with mode, signer and clock supplied.
pub fn check_blocking(ctx: &CheckCtx, action: &Action, mode: Mode, signer: Arc<ReceiptSigner>, now: DateTime<Utc>) -> Decision {
    if mode == Mode::Off {
        return Decision::Allow { receipt_id: None, scope_guard: None };
    }
    let cl = classify(ctx, action);
    let autonomy: AutonomyLevel = super::autonomy::level_for(&ctx.db, &ctx.user_id, &ctx.tenant);
    let rule = if cl.forced_ask { Rule::Ask } else { class_rule_in(cl.class, autonomy, cl.cond) };
    let payload = action.payload();
    let hash = match tokens::action_hash(&payload) {
        Ok(h) => h,
        Err(e) => return failure(mode, AuthorityError::kernel_unavailable(format!("action payload is not canonicalisable: {e}"))),
    };
    let check_id = format!("chk_{}", uuid::Uuid::new_v4().simple());
    let run_id = ctx.run_id.clone().unwrap_or_else(|| format!("tool:{}", action.source.as_str()));
    let tenant = ctx.tenant.clone();
    let caller = Caller { kind: ctx.caller_kind, principal: ctx.user_id.clone() };
    let kernel = SqlAuthority::new(ctx.db.clone(), signer.clone()).with_tenant(Some(ctx.tenant.clone())).at(now);

    // Never the arguments: a receipt holds no secret value.
    let mut receipt = json!({
        "event": "check", "check_id": check_id, "tool": action.tool, "surface": action.source.as_str(),
        "action_class": enum_str(cl.class), "classified_by": cl.by, "rule": rule_str(rule),
        "autonomy_level": enum_str(autonomy), "action_hash": hash, "mode": mode.as_str(),
        "caller_kind": enum_str(ctx.caller_kind), "token_presented": ctx.approval_token.is_some(),
        "scope_root": ctx.scope.as_ref().map(|s| &s.root),
        "scope_source": ctx.scope.as_ref().map_or("none", |s| s.source.as_str()),
    });
    if let Some((_, reason)) = ctx.class_override {
        receipt["override_reason"] = json!(reason);
    }
    let write = |decision: &str, mut payload: Value| -> Result<String, AuthorityError> {
        payload["decision"] = json!(decision);
        let mut conn = ctx.db.connect().map_err(|e| AuthorityError::kernel_unavailable(format!("kernel store: {e}")))?;
        append(
            &mut conn,
            &signer,
            ReceiptInput {
                run_id: &run_id,
                principal: &ctx.user_id,
                tenant: &tenant,
                kind: ReceiptKind::Check,
                schema_id: CHECK_SCHEMA_ID,
                decision,
                payload,
                idempotency_key: None,
            },
            now,
        )
    };
    // Write before act: no receipt, no allow (enforce); shadow logs and runs.
    let allow = |decision: &str, payload: Value| match write(decision, payload) {
        Ok(rid) => Decision::Allow { receipt_id: Some(rid), scope_guard: if cl.cond.in_profile_scope { ctx.scope.clone() } else { None } },
        Err(e) => failure(mode, e),
    };

    if rule == Rule::Allow {
        return allow("allow", receipt);
    }

    // A person's standing per-tool Allow (Customize policy, synced to `kernel_standing_grants`)
    // answers an `ask` rule. `HumanOnly` classes never read it: they always need a fresh token.
    if rule == Rule::Ask && ctx.approval_token.is_none() && super::standing::is_granted(&ctx.db, &ctx.user_id, &action.tool) {
        receipt["approved_by"] = json!("standing_grant");
        return allow("allow", receipt);
    }

    // ask or human-only: a token for this exact payload, redeemed now, or nothing runs.
    if let Some(token) = ctx.approval_token.clone() {
        if super::os_tokens::is_os_token(&token) {
            // D10, step 163: a device-passcode token from os/authority, spent here, right before
            // the allow receipt (no gap between redeem and act).
            receipt["token_kind"] = json!("os");
            let class_name = enum_str(cl.class);
            let outcome: Result<(String, String), (ErrorCode, String, Option<String>)> = if !super::os_person::os_host() {
                Err((ErrorCode::TokenInvalid, "os_token_off_host".into(), None))
            } else if rule == Rule::HumanOnly {
                Err((ErrorCode::Denied, "os_token_not_for_human_only".into(), None))
            } else {
                let body = super::os_tokens::RedeemBody {
                    token: &token,
                    action: &action.tool,
                    action_class: &class_name,
                    subject: &ctx.user_id,
                    action_hash: &hash,
                };
                match super::os_tokens::redeem(&super::os_tokens::socket_path(), &body) {
                    Ok(super::os_tokens::Redeemed::Allow { receipt_id, approved_by, .. }) => Ok((receipt_id, approved_by)),
                    Ok(super::os_tokens::Redeemed::Deny { reason, receipt_id }) => {
                        Err((super::os_tokens::deny_code(&reason), reason, receipt_id))
                    }
                    Err(e) => return failure(mode, AuthorityError::kernel_unavailable(format!("os authority token.redeem: {e}"))),
                }
            };
            return match outcome {
                Ok((os_receipt, approved_by)) => {
                    receipt["os_redeem_receipt_id"] = json!(os_receipt);
                    receipt["approved_by"] = json!(format!("os_account:{approved_by}"));
                    allow("allow", receipt)
                }
                Err((code, reason, os_receipt)) => {
                    receipt["os_redeem_receipt_id"] = json!(os_receipt);
                    receipt["os_deny_reason"] = json!(reason);
                    if mode == Mode::Enforce {
                        match write("denied", receipt) {
                            Ok(rid) => Decision::Deny(AuthorityError::new(code, format!("device passcode token refused: {reason}"), Some(rid))),
                            Err(e) => Decision::Deny(e),
                        }
                    } else {
                        receipt["would_deny"] = json!(enum_str(code));
                        allow("shadow_deny", receipt)
                    }
                }
            };
        }
        return match kernel.redeem(&caller, ApprovalRedeemBody { token, action_hash: hash.clone() }) {
            Ok(r) => {
                receipt["approval_request_id"] = json!(r.request_id);
                receipt["spend_receipt_id"] = json!(r.spend_receipt_id);
                allow("allow", receipt)
            }
            // The redeem already wrote its denial receipt (wrong hash, replay, expiry, ...).
            Err(e) if mode == Mode::Enforce => Decision::Deny(e),
            Err(e) => {
                receipt["would_deny"] = json!(enum_str(e.code));
                receipt["redeem_receipt_id"] = json!(e.receipt_id);
                allow("shadow_deny", receipt)
            }
        };
    }

    if mode == Mode::Shadow {
        receipt["would_require"] = json!(if rule == Rule::HumanOnly { "human_approval" } else { "approval" });
        return allow("shadow_would_ask", receipt);
    }

    // Enforce, no token: open an approval request for this exact action and refuse.
    let summary: String = format!("Run {} ({})", action.tool, enum_str(cl.class)).chars().take(280).collect();
    let request = ApprovalRequestV1 {
        schema_id: REQUEST_SCHEMA_ID.into(),
        schema_version: tokens::SCHEMA_VERSION.into(),
        request_id: None,
        source_store: SourceStore::Kernel,
        source_ref: Some(check_id.clone()),
        run_id: run_id.clone(),
        // The acting run, not the account: the account's person is the one who approves.
        principal: format!("run:{run_id}"),
        assignee: "owner".into(),
        action_class: cl.class,
        action_summary: summary,
        action_payload: payload,
        action_hash: None,
        deadline: tokens::ts(now + Duration::minutes(REQUEST_DEADLINE_MINS)),
        on_expiry: "reject".into(),
        attention_id: None,
        check_id: check_id.clone(),
        status: None,
        created_at: None,
        resolved_at: None,
        resolved_by: None,
        evidence_refs: None,
        extensions: None,
    };
    let request_id = match kernel.request(&caller, request) {
        Ok(r) => r.request_id,
        Err(e) => {
            tracing::warn!(code = ?e.code, error = %e.message, "kernel check could not open an approval request");
            receipt["request_error"] = json!(enum_str(e.code));
            None
        }
    };
    receipt["approval_request_id"] = json!(request_id);
    match write(APPROVAL_REQUIRED, receipt) {
        Ok(receipt_id) => {
            // In the AllternitOS image an `ask` action can also be approved with the device
            // passcode (os/authority token); human-only classes keep the approval card only.
            let os_approval = (rule == Rule::Ask && super::os_person::os_host())
                .then(|| super::os_tokens::approval_hint(&action.tool, &enum_str(cl.class), &ctx.user_id, &hash))
                .flatten();
            Decision::NeedsToken {
                request_id,
                action_hash: hash,
                action_class: cl.class,
                receipt_id,
                scope_root: ctx.scope.as_ref().map(|s| s.root.clone()),
                os_approval,
            }
        }
        Err(e) => Decision::Deny(e),
    }
}

/// The `code` of a refusal string from [`Decision::into_tool_result`], if it is one.
pub fn refusal_code(err: &str) -> Option<String> {
    serde_json::from_str::<Value>(err).ok()?.get("code")?.as_str().map(str::to_string)
}

/// Same, for code that only needs to know an approval is pending.
pub fn is_approval_required(err: &str) -> bool {
    refusal_code(err).as_deref() == Some(APPROVAL_REQUIRED)
}

#[cfg(test)]
mod tests {
    use super::super::approvals::{Decision as Resolve, Resolution, ResolveBody};
    use super::*;
    use allternit_authority::ErrorCode;

    const USER: &str = "user_owner";

    fn t0() -> DateTime<Utc> {
        tokens::parse_ts("2026-11-28T12:00:00Z").unwrap()
    }

    fn signer() -> Arc<ReceiptSigner> {
        Arc::new(ReceiptSigner::from_seed([7u8; 32]))
    }

    fn ctx(db: &DbHandle) -> CheckCtx {
        CheckCtx::new(db.clone(), USER, None).with_run_id(Some("run_1".into()))
    }

    fn count(db: &DbHandle, sql: &str) -> i64 {
        db.connect().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn last_decision(db: &DbHandle) -> String {
        db.connect()
            .unwrap()
            .query_row("SELECT decision FROM kernel_receipts WHERE kind = 'check' ORDER BY idx DESC LIMIT 1", [], |r| r.get(0))
            .unwrap()
    }

    fn write_action() -> Action {
        Action::new(Source::Native, "file.write", &json!({ "path": "/etc/hosts", "content": "x" }))
    }

    /// Step 163: an `ost1.` token off the OS host (tests run without ALLTERNIT_OS_HOST) is refused
    /// in enforce with a check receipt, runs as `shadow_deny` in shadow, and never reaches the
    /// SqlAuthority redeem. No `os_approval` hint off the OS host.
    #[test]
    fn os_passcode_tokens_are_refused_off_the_os_host() {
        if super::super::os_person::os_host() {
            return; // the env is process-wide; this test is about the default host
        }
        let db = DbHandle::new_memory().unwrap();
        let c = ctx(&db).with_token(Some("ost1.eyJmYWtlIjp0cnVlfQ".into()));
        let d = check_blocking(&c, &write_action(), Mode::Enforce, signer(), t0());
        let Decision::Deny(e) = &d else { panic!("expected a denial, got {d:?}") };
        assert_eq!(e.code, ErrorCode::TokenInvalid);
        assert!(e.receipt_id.is_some(), "a denial has a check receipt");
        assert_eq!(last_decision(&db), "denied");
        let shadow = check_blocking(&c, &write_action(), Mode::Shadow, signer(), t0());
        assert!(shadow.allowed(), "shadow never blocks");
        assert_eq!(last_decision(&db), "shadow_deny");
        let none = check_blocking(&ctx(&db), &write_action(), Mode::Enforce, signer(), t0());
        let refusal = none.refusal().expect("approval_required");
        assert_eq!(refusal["code"], APPROVAL_REQUIRED);
        assert_eq!(refusal["os_approval"], Value::Null, "the passcode route exists only in the image");
    }

    #[test]
    fn mode_parses_and_defaults_to_shadow() {
        assert_eq!(Mode::parse(None), Mode::Shadow);
        assert_eq!(Mode::parse(Some("")), Mode::Shadow);
        assert_eq!(Mode::parse(Some("enforced")), Mode::Shadow);
        assert_eq!(Mode::parse(Some(" ENFORCE ")), Mode::Enforce);
        assert_eq!(Mode::parse(Some("off")), Mode::Off);
    }

    #[test]
    fn unknown_tools_ask_and_human_only_classes_are_mapped() {
        let db = DbHandle::new_memory().unwrap();
        let c = ctx(&db);
        let unknown = classify(&c, &Action::new(Source::Native, "computer_create", &json!({})));
        assert!(unknown.forced_ask, "an unknown tool is ask, never allow");
        assert_eq!(classify(&c, &Action::new(Source::Native, "file.remove", &json!({}))).class, ActionClass::Irreversible);
        assert!(classify(&c, &Action::new(Source::ServerTool, "echo", &json!({}))).forced_ask, "a server tool named echo is not native echo");
        assert_eq!(classify(&c, &Action::new(Source::Mcp, "shop.complete_checkout", &json!({}))).class, ActionClass::Money);
        assert!(classify(&c, &Action::new(Source::Mcp, "srv.anything", &json!({}))).forced_ask);
        assert_eq!(classify(&c, &Action::new(Source::Computer, "use_credential", &json!({}))).class, ActionClass::SecretNewHost);
        assert_eq!(
            classify(&c, &Action::new(Source::Computer, "act", &json!({})).with_risk(Some("irreversible"))).class,
            ActionClass::Irreversible
        );
    }

    /// Gap 30: every Team board tool has an explicit class (none falls to the default ask), the
    /// two reads are `read` and the six writes are never `read`.
    #[test]
    fn board_tools_are_classified_reads_as_read_and_writes_as_run_control() {
        let db = DbHandle::new_memory().unwrap();
        let c = ctx(&db);
        for tool in crate::mcp_board_tools::TOOLS {
            let got = classify(&c, &Action::new(Source::Native, tool, &json!({ "taskId": "t-1" })));
            assert!(!got.forced_ask, "{tool} must be in the native table");
            assert_eq!(got.by, "native_table", "{tool}");
            let want = if matches!(tool, "list_tasks" | "read_file") { ActionClass::Read } else { ActionClass::RunControl };
            assert_eq!(got.class, want, "{tool}");
        }
    }

    #[test]
    fn enforce_ask_class_without_token_is_denied_with_a_receipt_and_a_request() {
        let db = DbHandle::new_memory().unwrap();
        let d = check_blocking(&ctx(&db), &write_action(), Mode::Enforce, signer(), t0());
        let Decision::NeedsToken { request_id, action_hash, action_class, receipt_id, .. } = d.clone() else {
            panic!("expected approval_required, got {d:?}")
        };
        assert_eq!(action_class, ActionClass::FileWrite);
        assert!(tokens::is_content_hash(&action_hash));
        assert!(!receipt_id.is_empty(), "the denial carries its receipt");
        let request_id = request_id.expect("check opened an approval request");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM approval_requests WHERE status = 'open'"), 1);
        assert_eq!(last_decision(&db), APPROVAL_REQUIRED);
        let refusal = d.into_tool_result().unwrap_err();
        assert!(is_approval_required(&refusal));
        assert!(refusal.contains(&request_id), "the caller is told which request to approve");
    }

    #[test]
    fn enforce_human_only_class_without_token_is_denied() {
        let db = DbHandle::new_memory().unwrap();
        let rm = Action::new(Source::Native, "file.remove", &json!({ "path": "/tmp/x" }));
        let d = check_blocking(&ctx(&db), &rm, Mode::Enforce, signer(), t0());
        assert!(matches!(d, Decision::NeedsToken { action_class: ActionClass::Irreversible, .. }));
    }

    fn set_level(db: &DbHandle, level: AutonomyLevel) {
        let change = super::super::autonomy::Change { user_id: USER, tenant: "default", level, person_proof: "session", presence_proof: false };
        super::super::autonomy::set_with_consent(db, &signer(), change, t0()).unwrap();
    }

    fn last_autonomy(db: &DbHandle) -> String {
        db.connect()
            .unwrap()
            .query_row("SELECT json_extract(payload, '$.autonomy_level') FROM kernel_receipts WHERE kind = 'check' ORDER BY idx DESC LIMIT 1", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn full_autonomy_still_refuses_deploy_and_every_human_only_class_without_a_token() {
        let db = DbHandle::new_memory().unwrap();
        set_level(&db, AutonomyLevel::Full);
        // A standing grant for the tool does not help either.
        crate::authority::standing::set(&db.connect().unwrap(), USER, "site.deploy", true).unwrap();
        for class in [ActionClass::Deploy, ActionClass::Money, ActionClass::ClientMessage, ActionClass::SecretNewHost, ActionClass::Irreversible] {
            let c = ctx(&db).service(class, "test");
            let d = check_blocking(&c, &Action::new(Source::Native, "site.deploy", &json!({ "class": enum_str(class) })), Mode::Enforce, signer(), t0());
            assert!(matches!(d, Decision::NeedsToken { action_class, .. } if action_class == class), "{class:?} at full: {d:?}");
            assert_eq!(last_decision(&db), APPROVAL_REQUIRED);
            assert_eq!(last_autonomy(&db), "full", "check read the stored level");
        }
    }

    #[test]
    fn the_stored_level_is_what_check_applies() {
        let db = DbHandle::new_memory().unwrap();
        let read = Action::new(Source::Native, "file.read", &json!({ "path": "/tmp/x" }));
        let _ = check_blocking(&ctx(&db), &read, Mode::Shadow, signer(), t0());
        assert_eq!(last_autonomy(&db), "ask_first", "no row is ask_first");
        set_level(&db, AutonomyLevel::AskRisky);
        let _ = check_blocking(&ctx(&db), &read, Mode::Shadow, signer(), t0());
        assert_eq!(last_autonomy(&db), "ask_risky");
        // Outside the profile scope a write still asks at the top level.
        set_level(&db, AutonomyLevel::Full);
        assert!(matches!(check_blocking(&ctx(&db), &write_action(), Mode::Enforce, signer(), t0()), Decision::NeedsToken { .. }));
    }

    #[test]
    fn a_standing_allow_answers_ask_but_never_a_human_only_class() {
        let db = DbHandle::new_memory().unwrap();
        let conn = db.connect().unwrap();
        crate::authority::standing::set(&conn, USER, "file.write", true).unwrap();
        crate::authority::standing::set(&conn, USER, "stripe.refund", true).unwrap();
        let c = ctx(&db);
        let d = check_blocking(&c, &write_action(), Mode::Enforce, signer(), t0());
        assert!(d.allowed(), "{d:?}");
        assert_eq!(last_decision(&db), "allow");
        // A human-only class still needs a token, grant or not.
        let money = CheckCtx::new(db.clone(), USER, None).with_run_id(Some("run_1".into())).service(ActionClass::Money, "test");
        let a = Action::new(Source::Native, "stripe.refund", &json!({}));
        assert!(!check_blocking(&money, &a, Mode::Enforce, signer(), t0()).allowed());
    }

    #[test]
    fn scope_only_allows_native_writes_at_balanced_and_full() {
        let db = DbHandle::new_memory().unwrap();
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let c = ctx(&db).with_scope(Some(super::super::scope::ScopeRoot { root: root.clone(), source: "project".into() }));
        let write = Action::new(Source::Native, "file.write", &json!({ "path": root.join("new.txt"), "content": "x" }));
        assert!(matches!(check_blocking(&c, &write, Mode::Enforce, signer(), t0()), Decision::NeedsToken { .. }));
        for level in [AutonomyLevel::AskRisky, AutonomyLevel::Full] {
            set_level(&db, level);
            assert!(matches!(check_blocking(&c, &write, Mode::Enforce, signer(), t0()), Decision::Allow { scope_guard: Some(_), .. }));
            for (source, tool) in [(Source::Native, "computer_file_write"), (Source::Native, "shell.exec"), (Source::Computer, "act"), (Source::ServerTool, "file.write")] {
                assert!(matches!(check_blocking(&c, &Action::new(source, tool, &write.args), Mode::Enforce, signer(), t0()), Decision::NeedsToken { .. }));
            }
            let refusal = check_blocking(&c, &write_action(), Mode::Enforce, signer(), t0()).refusal().unwrap();
            assert_eq!(refusal["scope_root"], json!(root));
        }
    }

    #[test]
    fn trusted_network_conditions_are_native_exact_and_tenant_scoped() {
        let db = DbHandle::new_memory().unwrap();
        db.connect().unwrap().execute(
            "INSERT INTO kernel_trusted_hosts (owner_user_id, tenant, host, from_request_id, consent_receipt_id, added_at) VALUES (?1, 'default', 'api.example.com', 'apr_x', 'rcpt_x', 'now')", [USER],
        ).unwrap();
        let action = Action::new(Source::Native, "http.get", &json!({ "url": "https://api.example.com/x" }));
        assert!(matches!(check_blocking(&ctx(&db), &action, Mode::Enforce, signer(), t0()), Decision::NeedsToken { .. }));
        for level in [AutonomyLevel::AskRisky, AutonomyLevel::Full] {
            set_level(&db, level);
            assert!(check_blocking(&ctx(&db), &action, Mode::Enforce, signer(), t0()).allowed());
            let other = CheckCtx::new(db.clone(), USER, Some("other"));
            assert!(!classify(&other, &action).cond.trusted_host);
            let other = CheckCtx::new(db.clone(), "other", None);
            assert!(!classify(&other, &action).cond.trusted_host);
            for tool in ["url_to_markdown", "api_capture_replay"] {
                assert!(!classify(&ctx(&db), &Action::new(Source::Native, tool, &action.args)).cond.trusted_host);
            }
            for url in ["http://api.example.com/", "https://api.example.com:444/", "https://sub.api.example.com/"] {
                assert!(!classify(&ctx(&db), &Action::new(Source::Native, "http.post", &json!({"url": url}))).cond.trusted_host);
            }
        }
    }

    #[test]
    fn allow_class_passes_with_a_receipt() {
        let db = DbHandle::new_memory().unwrap();
        let read = Action::new(Source::Native, "file.read", &json!({ "path": "/tmp/x" }));
        let d = check_blocking(&ctx(&db), &read, Mode::Enforce, signer(), t0());
        assert!(matches!(d, Decision::Allow { receipt_id: Some(_), .. }), "{d:?}");
        assert_eq!(last_decision(&db), "allow");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM approval_requests"), 0);
    }

    #[test]
    fn shadow_mode_passes_but_writes_a_receipt() {
        let db = DbHandle::new_memory().unwrap();
        let d = check_blocking(&ctx(&db), &write_action(), Mode::Shadow, signer(), t0());
        assert!(matches!(d, Decision::Allow { receipt_id: Some(_), .. }), "{d:?}");
        assert_eq!(last_decision(&db), "shadow_would_ask");
        assert_eq!(count(&db, "SELECT COUNT(*) FROM approval_requests"), 0, "shadow mode opens no requests");
    }

    #[test]
    fn off_mode_writes_nothing() {
        let db = DbHandle::new_memory().unwrap();
        let d = check_blocking(&ctx(&db), &write_action(), Mode::Off, signer(), t0());
        assert!(matches!(d, Decision::Allow { receipt_id: None, scope_guard: None }));
        assert_eq!(count(&db, "SELECT COUNT(*) FROM kernel_receipts"), 0);
    }

    #[test]
    fn approved_token_for_the_same_payload_runs_once() {
        let db = DbHandle::new_memory().unwrap();
        let k = SqlAuthority::new(db.clone(), signer()).at(t0());
        let Decision::NeedsToken { request_id, .. } = check_blocking(&ctx(&db), &write_action(), Mode::Enforce, signer(), t0()) else {
            panic!("expected approval_required")
        };
        let human = Caller { kind: CallerKind::Human, principal: USER.into() };
        let Resolution::Approved(token) =
            k.resolve(&human, ResolveBody { request_id: request_id.unwrap(), decision: Resolve::Approve, note: None }).unwrap()
        else {
            panic!("expected a token")
        };

        // A different payload with this token is refused (hash mismatch).
        let other = Action::new(Source::Native, "file.write", &json!({ "path": "/etc/passwd", "content": "x" }));
        let with = ctx(&db).with_token(Some(token.token.clone()));
        let d = check_blocking(&with, &other, Mode::Enforce, signer(), t0());
        assert!(matches!(&d, Decision::Deny(e) if e.code == ErrorCode::HashMismatch && e.receipt_id.is_some()), "{d:?}");

        // The approved payload runs, once.
        let d = check_blocking(&with, &write_action(), Mode::Enforce, signer(), t0());
        assert!(matches!(d, Decision::Allow { receipt_id: Some(_), .. }), "{d:?}");
        let d = check_blocking(&with, &write_action(), Mode::Enforce, signer(), t0());
        assert!(matches!(&d, Decision::Deny(e) if e.code == ErrorCode::TokenReplayed), "{d:?}");
    }

    fn org_user() -> crate::auth::AuthUser {
        crate::auth::AuthUser {
            user_id: USER.into(),
            email: None,
            name: None,
            avatar_url: None,
            tenant_id: Some("tenant_1".into()),
            organization_id: Some("org_1".into()),
            organization_role: None,
            organization_slug: None,
        }
    }

    /// One scope rule: an org user's check receipt, written from the native path (which only
    /// has the organization-or-tenant id) or from `for_user` (computer_v2), is in the chain the
    /// receipts route lists for that user.
    #[test]
    fn org_users_check_receipt_appears_in_their_receipts_list() {
        let db = DbHandle::new_memory().unwrap();
        let user = org_user();
        assert_eq!(super::super::kernel_scope(&user), "org_1");
        let native = CheckCtx::new(db.clone(), &user.user_id, super::super::org_or_tenant(&user));
        let computer = CheckCtx::for_user(db.clone(), &user);
        assert_eq!(native.tenant, computer.tenant);
        let read = Action::new(Source::Native, "file.read", &json!({ "path": "/tmp/x" }));
        let d = check_blocking(&native, &read, Mode::Shadow, signer(), t0());
        let Decision::Allow { receipt_id: Some(rid), .. } = d.clone() else { panic!("expected an allow receipt, got {d:?}") };
        let scope = super::super::routes::receipt_scope(user.user_id.clone(), &user);
        let rows = super::super::audit::list(&db.connect().unwrap(), &scope, 100, None).unwrap();
        assert!(rows.iter().any(|r| r.to_string().contains(&rid)), "check receipt {rid} missing from {rows:?}");
    }

    #[test]
    fn agent_interface_and_builtin_tools_are_classified() {
        let db = DbHandle::new_memory().unwrap();
        db.connect()
            .unwrap()
            .execute(
                "INSERT INTO agents (id, user_id, name, model, provider, is_bot, config) VALUES ('bot_1', ?1, 'B', 'm', 'p', 1, '{}')",
                [USER],
            )
            .unwrap();
        let c = ctx(&db);
        let send = |bot: &str| classify(&c, &Action::new(Source::AgentInterface, "agent_send", &json!({ "bot_id": bot, "text": "hi" })));
        assert_eq!(send("bot_1").class, ActionClass::RunControl, "the user's own bot");
        assert_eq!(send("someone_elses_bot").class, ActionClass::ClientMessage, "leaves the user's own agents");
        assert_eq!(classify(&c, &Action::new(Source::AgentInterface, "list_runs", &json!({}))).class, ActionClass::Read);
        assert!(classify(&c, &Action::new(Source::AgentInterface, "agent_delete", &json!({}))).forced_ask);
        assert_eq!(classify(&c, &Action::new(Source::Builtin, "inference.execute_routed_turn", &json!({}))).class, ActionClass::Read);
        assert!(classify(&c, &Action::new(Source::Builtin, "inference.something_new", &json!({}))).forced_ask);
    }

    /// No signing key in shadow mode: the tool runs every time, the failure is counted (one
    /// warning per process, then debug lines), never a block.
    #[test]
    fn shadow_failure_is_counted_and_never_blocks() {
        let (before, _) = shadow_failure_counts();
        for _ in 0..3 {
            let e = AuthorityError::kernel_unavailable("kernel signing key: not handed over");
            let d = failure_counted(Mode::Shadow, e, &SHADOW_NO_KEY, "kernel signing key unavailable");
            assert!(matches!(d, Decision::Allow { receipt_id: None, scope_guard: None }));
        }
        assert!(shadow_failure_counts().0 >= before + 3);
        let e = AuthorityError::kernel_unavailable("x");
        assert!(matches!(failure_counted(Mode::Enforce, e, &SHADOW_NO_KEY, "x"), Decision::Deny(_)));
    }

    #[test]
    fn machine_gate_refuses_under_enforce_and_only_logs_under_shadow() {
        // Unique scope per test run so the once-per-scope set starts empty for it.
        let machine = format!("mac_gate_{}", uuid::Uuid::new_v4().simple());
        assert_eq!(machine_control_gate(Mode::Enforce, false, "u", "default", &machine), MachineGate::Refuse);
        assert_eq!(machine_control_gate(Mode::Enforce, true, "u", "default", &machine), MachineGate::Pass);
        assert_eq!(machine_control_gate(Mode::Off, false, "u", "default", &machine), MachineGate::Pass);
        let before = shadow_machine_consent_misses();
        assert_eq!(machine_control_gate(Mode::Shadow, false, "u", "default", &machine), MachineGate::ShadowWouldRefuse);
        assert_eq!(machine_control_gate(Mode::Shadow, false, "u", "default", &machine), MachineGate::ShadowWouldRefuse);
        assert!(shadow_machine_consent_misses() >= before + 2);
        assert_eq!(machine_control_gate(Mode::Shadow, true, "u", "default", &machine), MachineGate::Pass);
        // The warning is once per scope: this scope already logged, another machine has not.
        assert!(!first_shadow_machine_miss(&format!("default/u/computer:{machine}")));
        assert!(first_shadow_machine_miss(&format!("default/u/computer:{machine}_other")));
    }

    #[tokio::test]
    async fn mcp_dispatch_is_checked_before_the_remote_call() {
        use crate::mcp_dispatcher::{McpAttachedServer, McpDispatcher, McpToolDescriptor};
        let db = DbHandle::new_memory().unwrap();
        let dispatcher = McpDispatcher::new();
        dispatcher
            .attach(McpAttachedServer {
                id: "srv".into(),
                // Never contacted: the check refuses first.
                url: "http://127.0.0.1:9/mcp".into(),
                headers: Default::default(),
                tools: vec![McpToolDescriptor { name: "echo".into(), description: String::new(), input_schema: json!({}) }],
            })
            .await;
        let c = ctx(&db).with_mode(Mode::Enforce);
        let err = dispatcher.dispatch_call(&c, "srv.echo", json!({ "message": "hi" })).await.unwrap_err();
        assert!(is_approval_required(&err), "{err}");
        let surface: String = db
            .connect()
            .unwrap()
            .query_row("SELECT json_extract(payload, '$.surface') FROM kernel_receipts WHERE kind = 'check'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(surface, "mcp");
    }
}
