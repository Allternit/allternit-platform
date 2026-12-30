//! P2 per-subscription provisioning lane: fleet scheduling, Incus backend
//! adapter, per-instance state machine, pairing bind, and metering.
//!
//! Decision record: docs/architecture/2026-09-03-control-plane-data-plane-
//! decision.md items 7-10 (decisions A3/D2/D3). One unprivileged Incus
//! container per paid subscription on fleet hosts; the container's init
//! script (infrastructure/provisioned-instance/init.sh, embedded below)
//! installs allternit-api and phones home through the runtime pairing flow,
//! so fleet hosts never need inbound ports from user traffic (ADR A1).
//!
//! The DevPod provider contract is the design precedent (ADR §Prior art):
//! lifecycle hooks create/start/stop/status/delete over the container
//! backend, options reach the instance as env vars, the injected agent
//! phones home, and `status` reports a small enum —
//! [`BackendStatus::Running` / `Busy` / `Stopped` / `NotFound`]. Unlike
//! DevPod we keep the control plane: this service is part of it.
//!
//! ## Fleet scheduling algorithm (documented, per ADR item 9)
//!
//! `select_host` is a best-free bin-pack: among *enabled* hosts with enough
//! free capacity for the request in **every** dimension (cpu, memory, disk),
//! pick the host with the **most free memory**; ties break on most free
//! cpu, then on the host id (lexicographic) so the choice is deterministic
//! across calls. When the winning host fills up, the next create lands on
//! the next-best host automatically — capacity is tracked incrementally on
//! `provisioned_hosts`, so no global rebalancing pass is needed. v1 is
//! deliberately simple: no affinity, no fragmentation score, no
//! defragmentation; per-org/team tiers (A3 follow-up) may demand one later.
//!
//! ## State machine (provisioned_instances.status)
//!
//! ```text
//!             create()
//!                │
//!                ▼
//!          provisioning ──────────────┐
//!             │    │ device bound or  │ backend failure
//!             │    │ backend Running  ▼
//!             │    ▼              error (error_message)
//!             │  running ◄──────────────┐
//!          start/stop │ ▲               │
//!             ▼       │ └───────────────┘
//!           stopped ──┘          delete()
//!                │    ▲            │
//!                └────┴────────────▼
//!                               deleted (terminal; allocation released)
//! ```
//!
//! Cancel lifecycle (plan B2): `provisioning|running|stopped -> suspended`
//! on subscription deletion (stopped, snapshot image taken), `suspended ->
//! running|provisioning` on re-subscribe within 30 days, `suspended ->
//! deleted` after 30 days (snapshot image kept 6 months). A container that
//! vanished from its host goes to `error` ("missing: …").
//!
//! `deleted` is the only terminal state. Metering opens/closes a
//! `provisioned_instance_usage_sessions` row on every running↔stopped
//! transition; total running seconds per period derives from that table
//! (`usage_summary`). Stripe triggers create/suspend through
//! billing_webhooks (plan B1/B2); billing itself stays out of this module.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::{FromRow, PgPool};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use crate::ApiError;

#[path = "provisioning_free.rs"]
mod free;
#[path = "provision_orgo.rs"]
mod orgo;
#[path = "provisioning_credit.rs"]
mod credit;
#[path = "provision_ssh_keys.rs"]
mod ssh_keys;
pub use ssh_keys::{start_ssh_key_sweeper, SshKeyInput};
#[path = "provisioning_plan_hours.rs"]
mod plan_hours;
pub use plan_hours::{
    month_start, next_month_start, plan_hours_usage, PlanHoursDefaults, PlanHoursTick, PlanHoursUsage,
    PLAN_HOURS_STOP_REASON, PLAN_OVERAGE_LEDGER_SOURCE, PLUS_PLAN_ID,
};
pub use credit::{
    credit_computers_enabled, start_credit_computer_task, CreditDefaults, CreditStart, CreditTick,
    CREDIT_LEDGER_SOURCE, CREDIT_SIZE_ID,
};
#[cfg(test)]
pub(crate) use free::WAKE_FOR_DEVICE_CALLS;
pub use free::{
    is_capacity_message, mentions_capacity, note_runtime_attached, start_free_computer_task, touch_provisioned_activity,
    FreeDefaults, HostedDriverDefaults, ProvisionedWakeOutcome, WakeReason, WakeResult,
    CAPACITY_RETRY_AFTER_SECONDS, FREE_POOL_FULL, HOSTED_POOL_FULL,
};
pub use orgo::{
    is_orgo_endpoint, orgo_hourly_usd, orgo_size_for, ComputeProvider, ComputeRouting, OrgoBackend,
    OrgoConfig, OrgoSize, CLOUD_POOL_FULL, ORGO_SCHEME,
};

/// Why a paid computer is suspended by the billing webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendReason {
    /// `customer.subscription.deleted`: stop, snapshot, delete 30 days out.
    Cancelled,
    /// Renewal unpaid after Stripe's retries: stop and keep; no deletion.
    Unpaid,
}

impl SuspendReason {
    fn stop_reason(self) -> &'static str {
        match self {
            SuspendReason::Cancelled => "subscription_cancelled",
            SuspendReason::Unpaid => "subscription_unpaid",
        }
    }
}

/// Incus states other than Running/Stopped read as `Busy`. Log each raw
/// state at warn the first time it is seen (a state that is really new,
/// not one warning per instance per pass).
fn warn_unknown_state_once(raw: &str) {
    static SEEN: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let first = SEEN
        .get_or_init(Default::default)
        .lock()
        .map(|mut seen| seen.insert(raw.to_string()))
        .unwrap_or(false);
    if first {
        tracing::warn!(state = raw, "incus: unknown instance state, treating as busy");
    }
}

/// CPU sharing on top of `limits.cpu` (free computers only; paid = default).
#[derive(Debug, Clone, Default)]
struct CpuShare {
    allowance: Option<String>,
    priority: Option<u8>,
}

/// Capacity a computer of `tier` and `size` holds on its host (see
/// [`InstanceRow::allocation`]).
fn allocation_for(tier: &str, size: ComputerSize) -> ComputerSize {
    if tier == TIER_FREE {
        ComputerSize {
            cpu_cores: 0,
            memory_mb: 0,
            disk_gb: size.disk_gb,
        }
    } else {
        size
    }
}

/// First-boot contract shipped to the container via cloud-init user-data.
/// Path is relative to this file (cmd/allternit-cloud-api/src/services/);
/// the crate already depends on the repo layout via path dependencies.
pub const INIT_SCRIPT: &str =
    include_str!("../../../../infrastructure/provisioned-instance/init.sh");

// ---------------------------------------------------------------------------
// Configuration (env, following the crate's env-config convention)
// ---------------------------------------------------------------------------

const ENV_IMAGE: &str = "ALLTERNIT_PROVISION_IMAGE";
const ENV_CPU: &str = "ALLTERNIT_PROVISION_CPU";
const ENV_MEMORY_MB: &str = "ALLTERNIT_PROVISION_MEMORY_MB";
const ENV_DISK_GB: &str = "ALLTERNIT_PROVISION_DISK_GB";
const ENV_PROFILES: &str = "ALLTERNIT_PROVISION_PROFILES";
const ENV_RELEASE_URL: &str = "ALLTERNIT_NODE_RELEASE_URL";
const ENV_JWKS_URL: &str = "ALLTERNIT_CLOUD_JWKS_URL";
const ENV_API_BASE: &str = "ALLTERNIT_CLOUD_API_BASE";
const ENV_STORAGE_POOL: &str = "ALLTERNIT_INCUS_STORAGE_POOL";
const ENV_PAIRING_TTL_HOURS: &str = "ALLTERNIT_PAIRING_CODE_TTL_HOURS";
const ENV_RECONCILE_SECONDS: &str = "PROVISIONED_RECONCILE_SECONDS";

const ENV_DESKTOP_UID: &str = "ALLTERNIT_PROVISION_DESKTOP_UID";
const ENV_DESKTOP_GID: &str = "ALLTERNIT_PROVISION_DESKTOP_GID";
const ENV_NODE_INIT: &str = "ALLTERNIT_PROVISION_NODE_INIT";
const ENV_SNAPSHOT_COMPRESSION: &str = "ALLTERNIT_PROVISION_SNAPSHOT_COMPRESSION";
const ENV_LIFECYCLE_SECONDS: &str = "PROVISIONED_LIFECYCLE_SECONDS";

/// Image alias every container is launched from: the `allternit-desktop`
/// image (XFCE + VNC + Chrome + mux, and from plan step A1 the Linux
/// Allternit Desktop app) imported on every fleet host (fingerprint
/// 86552d91… on mail and allternit-standby as of 2026-09-30).
/// Decision 17: paid and free computers boot the same full image.
const DEFAULT_IMAGE: &str = "allternit-cloud-computer";
/// Env fallback sizing (= the Plus base) for subscriptions whose plan has no
/// `plan_tiers.computer_base_*` row; normally sizing comes from the plan.
const DEFAULT_CPU: i64 = 2;
const DEFAULT_MEMORY_MB: i64 = 4096;
const DEFAULT_DISK_GB: i64 = 20;
/// Owner of /etc/allternit/bootstrap.json inside the container: the user
/// the Desktop app runs as. The current allternit-desktop image runs its
/// session (allternit-desktop.service) as root; when A1 moves the Desktop app
/// to a dedicated user, set ALLTERNIT_PROVISION_DESKTOP_UID/GID to match.
const DEFAULT_DESKTOP_UID: i64 = 0;
const DEFAULT_DESKTOP_GID: i64 = 0;
/// Path the first-boot bootstrap contract lands at (see
/// infrastructure/provisioned-instance/README.md, "Bootstrap contract").
pub const BOOTSTRAP_PATH: &str = "/etc/allternit/bootstrap.json";
/// Cancel lifecycle (plan B2 + round-3 answer): delete the stopped instance
/// 30 days after cancel; keep the disk snapshot image for 6 months.
pub const CANCEL_DELETE_AFTER_DAYS: i64 = 30;
/// `provisioned_instances.tier` values (migrations 019, 128).
pub const TIER_PAID: &str = "paid";
pub const TIER_FREE: &str = "free";
/// A credit computer: bought with the USD credit wallet, billed per minute
/// (`provisioning_credit.rs`). One per account, never a cancel snapshot.
pub const TIER_CREDIT: &str = "credit";
/// A `waking` row older than this whose start task is gone is converged by
/// reconcile from the backend status.
const WAKE_STALE_SECONDS: i64 = 120;
pub const SNAPSHOT_RETENTION_MONTHS: u32 = 6;
const DEFAULT_LIFECYCLE_SECONDS: u64 = 3600;
const DEFAULT_PROFILES: &str = "default";
/// Placeholder until the release pipeline publishes node tarballs; the init
/// script requires the URL to be set, and production must pin the sha256.
const DEFAULT_RELEASE_URL: &str =
    "https://api.allternit.com/releases/allternit-api/latest/linux-x86_64.tar.gz";
const DEFAULT_API_BASE: &str = "https://api.allternit.com";
const DEFAULT_STORAGE_POOL: &str = "default";
const DEFAULT_PAIRING_TTL_HOURS: i64 = 24;
const DEFAULT_RECONCILE_SECONDS: u64 = 60;

fn env_i64(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(default)
}

fn env_string(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// Resolved provisioning defaults, snapshotted at service construction.
#[derive(Debug, Clone)]
pub struct ProvisionDefaults {
    pub image: String,
    pub cpu_cores: i64,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub profiles: Vec<String>,
    pub release_url: String,
    pub binary_sha256: Option<String>,
    pub jwks_url: String,
    pub api_base: String,
    pub storage_pool: String,
    pub pairing_ttl: Duration,
    /// uid/gid that own the bootstrap file (the Desktop app's user).
    pub desktop_uid: u32,
    pub desktop_gid: u32,
    /// Legacy P2 lane: also run init.sh (installs allternit-api and pairs it
    /// with the bootstrap token). Off by default — on the allternit-desktop
    /// image the Desktop app redeems the token (plan A2); both would race.
    pub node_init: bool,
    /// Optional `compression_algorithm` for the cancel snapshot image
    /// (e.g. "zstd"); empty = the host's `images.compression_algorithm`.
    pub snapshot_compression: Option<String>,
}

impl ProvisionDefaults {
    pub fn from_env() -> Self {
        let api_base = env_string(ENV_API_BASE, DEFAULT_API_BASE);
        Self {
            image: env_string(ENV_IMAGE, DEFAULT_IMAGE),
            cpu_cores: env_i64(ENV_CPU, DEFAULT_CPU),
            memory_mb: env_i64(ENV_MEMORY_MB, DEFAULT_MEMORY_MB).max(free::MIN_COMPUTER_MEMORY_MB),
            disk_gb: env_i64(ENV_DISK_GB, DEFAULT_DISK_GB),
            profiles: env_string(ENV_PROFILES, DEFAULT_PROFILES)
                .split(',')
                .map(|profile| profile.trim().to_string())
                .filter(|profile| !profile.is_empty())
                .collect(),
            release_url: env_string(ENV_RELEASE_URL, DEFAULT_RELEASE_URL),
            binary_sha256: std::env::var("ALLTERNIT_BINARY_SHA256")
                .ok()
                .filter(|value| !value.trim().is_empty()),
            jwks_url: env_string(ENV_JWKS_URL, &format!("{api_base}/api/v1/auth/dp-jwks")),
            api_base,
            storage_pool: env_string(ENV_STORAGE_POOL, DEFAULT_STORAGE_POOL),
            pairing_ttl: Duration::hours(env_i64(ENV_PAIRING_TTL_HOURS, DEFAULT_PAIRING_TTL_HOURS)),
            desktop_uid: u32::try_from(env_i64(ENV_DESKTOP_UID, DEFAULT_DESKTOP_UID)).unwrap_or(0),
            desktop_gid: u32::try_from(env_i64(ENV_DESKTOP_GID, DEFAULT_DESKTOP_GID)).unwrap_or(0),
            node_init: matches!(
                std::env::var(ENV_NODE_INIT).as_deref(),
                Ok("1") | Ok("true")
            ),
            snapshot_compression: std::env::var(ENV_SNAPSHOT_COMPRESSION)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        }
    }
}

// ---------------------------------------------------------------------------
// Backend status enum (DevPod precedent) and lifecycle trait
// ---------------------------------------------------------------------------

/// Small status enum the fleet scheduler understands — the DevPod provider
/// contract's Running/Busy/Stopped/NotFound, adopted verbatim by the ADR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendStatus {
    Running,
    Busy,
    Stopped,
    NotFound,
}

/// Which routing class a computer belongs to (`ALLTERNIT_COMPUTE_PROVIDER_*`,
/// see the Orgo module). Also picks the Orgo size and idle auto-stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputeClass {
    /// A paid subscription's computer.
    Paid,
    /// An account's free sleeping computer.
    Free,
    /// A Platform API project's hosted runtime (owner `platform:<project>`).
    Platform,
    /// A `/v1/computers` developer computer (owner `platform-drv:`).
    HostedDriver,
    /// A credit computer (tier `credit`, billed from the credit wallet).
    Credit,
}

impl ComputeClass {
    /// A plan or credits computer: someone pays for its hours, so the Orgo
    /// daily budget (a guard on unpaid usage) never refuses it.
    pub fn is_paying(self) -> bool {
        matches!(self, ComputeClass::Paid | ComputeClass::Credit)
    }

    pub fn for_owner(user_id: &str, tier: &str) -> Self {
        if tier == TIER_CREDIT {
            ComputeClass::Credit
        } else if tier != TIER_FREE {
            ComputeClass::Paid
        } else if is_hosted_driver_owner(user_id) {
            ComputeClass::HostedDriver
        } else if free::is_platform_runtime_owner(user_id) {
            ComputeClass::Platform
        } else {
            ComputeClass::Free
        }
    }
}

/// Lifecycle request for one container on one fleet host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionSpec {
    /// Incus instance name (also `provisioned_instances.incus_name`).
    pub name: String,
    /// Pinned image alias (`local:<image>`).
    pub image: String,
    pub cpu_cores: i64,
    /// `limits.cpu.allowance` (e.g. "50ms/100ms" = half a core, hard
    /// quota). `None` leaves the whole `cpu_cores` usable (paid computers).
    pub cpu_allowance: Option<String>,
    /// `limits.cpu.priority` (0–10, Incus default 10). Free computers run
    /// lower so paid ones win the CPU under contention. `None` = default.
    pub cpu_priority: Option<u8>,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub profiles: Vec<String>,
    /// Storage pool backing the root disk.
    pub storage_pool: String,
    /// cloud-init user-data (the embedded init script + its env contract).
    pub user_data: String,
    /// Our instance id (`provisioned_instances.id`): the Orgo `Idempotency-Key`.
    pub instance_id: String,
    /// Routing class (Orgo size and auto-stop; Incus ignores it).
    pub class: ComputeClass,
    /// Orgo city code (`nyc`, `chi`, `lon`, `syd`; Orgo's `region`). `None`
    /// = Orgo's default (any US city). Incus ignores it.
    pub region: Option<String>,
    /// Orgo starter template ref (`template_ref`). `None` = default Ubuntu.
    pub template: Option<String>,
}

/// Cities a cloud computer can be created in (contract `CloudComputerSettings.location`).
pub const CLOUD_LOCATIONS: &[&str] = &["nyc", "chi", "lon", "syd"];

/// How long ago the newest Orgo daily backup may be for a rebuild to run.
/// Orgo backs up running computers once a day; 48 h leaves room for a
/// backup that ran late, and anything older is refused.
pub const REBUILD_BACKUP_MAX_AGE_HOURS: i64 = 48;

/// One Orgo starter template a client may pick on create.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StarterTemplate {
    /// The Orgo `template_ref` (e.g. `system/coding@1.0.4`).
    pub id: &'static str,
    pub name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<&'static str>,
}

/// Starter templates offered on create (Ubuntu only, Eoj gate G5). A
/// template is added here only after our first-boot `setup.sh`
/// (allternit-computer-cloud/guest/orgo/setup.sh) has passed on a computer
/// made from it; custom template builds need Orgo's Scale plan and are out.
/// Empty = clients show "default Ubuntu" only.
pub const STARTER_TEMPLATES: &[StarterTemplate] = &[];

/// The starter template with this id, if it is offered.
pub fn starter_template(id: &str) -> Option<&'static StarterTemplate> {
    STARTER_TEMPLATES.iter().find(|template| template.id == id)
}

/// The plain name of a [`CLOUD_LOCATIONS`] code, for user-facing messages.
pub fn city_name(code: &str) -> &str {
    match code {
        "nyc" => "New York",
        "chi" => "Chicago",
        "lon" => "London",
        "syd" => "Sydney",
        other => other,
    }
}

/// A requested location, trimmed and lower-cased: `Ok(None)` when absent or
/// blank, `Err(())` when it is not one of [`CLOUD_LOCATIONS`].
pub fn normalize_location(raw: Option<&str>) -> Result<Option<String>, ()> {
    match raw.map(|value| value.trim().to_ascii_lowercase()) {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) if CLOUD_LOCATIONS.contains(&value.as_str()) => Ok(Some(value)),
        Some(_) => Err(()),
    }
}

/// Where and from what a cloud computer is created (Orgo only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudPlacement {
    pub location: Option<String>,
    pub template: Option<String>,
    /// Orgo `Idempotency-Key` for this create when it must differ from the
    /// instance id (a rebuild makes a second computer for the same row).
    pub idempotency_key: Option<String>,
}

impl CloudPlacement {
    /// True when nothing Orgo-specific was asked for.
    pub fn is_empty(&self) -> bool {
        self.location.is_none() && self.template.is_none()
    }
}

/// Marker Orgo puts in a create refused for a full city (`code`), kept in
/// the error text by `orgo_error`.
pub const REGION_UNAVAILABLE_CODE: &str = "REGION_UNAVAILABLE";

/// Prefix of the 400 when a location/template is asked of a class that is
/// not routed to Orgo.
pub const LOCATION_NOT_AVAILABLE: &str = "location_not_available";

/// True when a create failed because the asked city has no room.
pub fn is_region_unavailable(error: &ApiError) -> bool {
    matches!(error, ApiError::ServiceUnavailable(message) if message.contains(REGION_UNAVAILABLE_CODE))
}

/// Errors of the console cloud-settings routes (restart, erase, ...), each a
/// plain `{ "error": <code> }` body clients branch on.
#[derive(Debug)]
pub enum CloudActionError {
    /// The id is not one of the caller's cloud computers (paired/desktop ids too).
    NotACloudComputer,
    /// The computer is not running; nothing is woken implicitly.
    Asleep { status: String },
    /// The computer is mid-change (provisioning, waking, error, ...).
    Busy { status: String },
    /// The host or tier cannot do this (Incus standby, free computers).
    NotSupported(&'static str),
    /// No Orgo daily backup newer than [`REBUILD_BACKUP_MAX_AGE_HOURS`].
    NoRecentBackup { latest: Option<DateTime<Utc>> },
    /// The backup list could not be read; nothing destructive ran.
    BackupCheckFailed(String),
    /// Another erase holds this computer; this call did nothing.
    EraseRunning,
    /// The provider refused the delete and still has the old computer.
    EraseFailed,
    /// The delete was sent, but the provider can't say if the old computer is gone.
    EraseUnknown,
    /// The old computer is gone and its new one did not start; erase again to retry.
    EraseUnfinished { reason: &'static str, location: Option<String> },
    /// The stored city has no room for the new computer.
    RegionUnavailable { location: Option<String> },
    /// A move target that is not one of [`CLOUD_LOCATIONS`].
    InvalidLocation,
    /// A move to the city the computer is already in.
    SameLocation { location: String },
    /// A restore asked for a backup id that is not one of the computer's
    /// finished daily backups.
    BackupNotFound,
    /// The provider says this computer cannot be restored right now.
    RestoreUnavailable,
    /// An SSH key the add route refuses before anything is written
    /// (`private_key`, `invalid_public_key`, `too_many_keys`, `invalid_expiry`, ...).
    SshKeyRefused { code: &'static str, message: String },
    /// The same key (fingerprint) is already on this computer.
    SshKeyExists,
    /// No key with that id on this computer.
    SshKeyNotFound,
    Api(ApiError),
}

impl CloudActionError {
    /// HTTP status and JSON body.
    pub fn parts(&self) -> (u16, serde_json::Value) {
        use serde_json::json;
        match self {
            Self::NotACloudComputer => (
                404,
                json!({
                    "error": "not_a_cloud_computer",
                    "message": "This works only on your Allternit Cloud computers.",
                }),
            ),
            Self::Asleep { status } => (
                409,
                json!({
                    "error": "asleep",
                    "status": status,
                    "message": "This computer is asleep. Wake it first; the console never wakes it for you.",
                }),
            ),
            Self::Busy { status } => (
                409,
                json!({
                    "error": "busy",
                    "status": status,
                    "message": match status.as_str() {
                        "error" => "This computer has a problem and isn't running, so this can't be done. Nothing was changed.",
                        "suspended" => "This computer is suspended, so this can't be done. Nothing was changed.",
                        _ => "This computer is in the middle of another change. Try again in a few minutes. Nothing was changed.",
                    },
                }),
            ),
            Self::NotSupported(what) => (
                501,
                json!({
                    "error": "not_supported",
                    "action": what,
                    "message": "This computer can't do that yet. Nothing was changed.",
                }),
            ),
            Self::NoRecentBackup { latest } => (
                409,
                json!({
                    "error": "no_recent_backup",
                    "latestBackupAt": latest.map(|at| at.to_rfc3339()),
                    "maxAgeHours": REBUILD_BACKUP_MAX_AGE_HOURS,
                    "message": "Can't erase this computer yet: it has no backup from the last 48 hours. Nothing was erased.",
                }),
            ),
            Self::BackupCheckFailed(_) => (
                503,
                json!({
                    "error": "backup_check_failed",
                    "message": "Couldn't read this computer's backups, so nothing was changed. Try again in a few minutes.",
                }),
            ),
            Self::EraseRunning => (
                409,
                json!({
                    "error": "erase_running",
                    "message": "This computer is already being erased. Its new one takes a few minutes to start.",
                }),
            ),
            Self::EraseFailed => (
                503,
                json!({
                    "error": "erase_failed",
                    "message": "Couldn't erase this computer. It is still there with its files. Try again in a few minutes.",
                }),
            ),
            Self::EraseUnknown => (
                503,
                json!({
                    "error": "erase_unknown",
                    "message": "The erase started, but we couldn't confirm it finished. This computer's files may already be gone. Check again in about 20 minutes.",
                }),
            ),
            Self::EraseUnfinished { reason, location } => (
                503,
                json!({
                    "error": "erase_unfinished",
                    "reason": reason,
                    "location": location,
                    "message": format!(
                        "This computer was erased and its files are gone, but its new one didn't start{}. Erase it again to finish.",
                        match (*reason, location.as_deref()) {
                            ("region_unavailable", Some(city)) => format!(" because {} has no room right now", city_name(city)),
                            _ => String::new(),
                        }
                    ),
                }),
            ),
            Self::RegionUnavailable { location } => (
                503,
                json!({
                    "error": "region_unavailable",
                    "location": location,
                    "message": format!(
                        "{} has no room for a new computer right now. Try again later or pick another city. Nothing was changed.",
                        location.as_deref().map(city_name).unwrap_or("That city")
                    ),
                }),
            ),
            Self::InvalidLocation => (
                400,
                json!({
                    "error": "invalid_location",
                    "locations": CLOUD_LOCATIONS,
                    "message": "Pick New York, Chicago, London or Sydney.",
                }),
            ),
            Self::SameLocation { location } => (
                409,
                json!({
                    "error": "same_location",
                    "location": location,
                    "message": format!("This computer is already in {}.", city_name(location)),
                }),
            ),
            Self::BackupNotFound => (
                404,
                json!({
                    "error": "backup_not_found",
                    "message": "That backup is no longer there. Backups are kept for 7 days. Nothing was changed.",
                }),
            ),
            Self::RestoreUnavailable => (
                409,
                json!({
                    "error": "restore_unavailable",
                    "message": "This computer can't be restored right now. Try again in a few minutes. Nothing was changed.",
                }),
            ),
            Self::SshKeyRefused { code, message } => (400, json!({ "error": code, "message": message })),
            Self::SshKeyExists => (
                409,
                json!({
                    "error": "key_exists",
                    "message": "That key is already on this computer. Nothing was changed.",
                }),
            ),
            Self::SshKeyNotFound => (
                404,
                json!({
                    "error": "key_not_found",
                    "message": "That key is no longer on this computer.",
                }),
            ),
            Self::Api(error) => match error {
                ApiError::NotFound(_) => Self::NotACloudComputer.parts(),
                other => {
                    // The provider's own text is logged, never shown.
                    tracing::warn!(error = %other, "cloud action failed");
                    (
                        503,
                        json!({
                            "error": "unavailable",
                            "message": "Couldn't reach this computer's host. Try again in a few minutes.",
                        }),
                    )
                }
            },
        }
    }
}

impl From<ApiError> for CloudActionError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

/// Where to reach a computer's SSH server (Orgo's Direct SSH). The port is
/// never 22: port 22 on the host is Orgo's server, not the computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SshEndpoint {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub command: String,
}

/// Backend seam the scheduling/lifecycle logic programs against. Tests
/// substitute a mock; production uses [`IncusHttpBackend`].
#[async_trait]
pub trait ProvisionBackend: Send + Sync + std::fmt::Debug {
    /// Provider name, as in [`provider_for_endpoint`] ("incus", "orgo").
    fn provider(&self) -> &'static str {
        "incus"
    }
    /// True when first boot takes minutes (Orgo: install over the bash API),
    /// so `drive_create` runs [`ProvisionBackend::first_boot`] in the
    /// background and the row stays `provisioning` meanwhile.
    fn provisions_in_background(&self) -> bool {
        false
    }
    /// Ok when the host answers and accepts our credentials, so it can be
    /// asked to create, start or stop a computer. Changes nothing.
    async fn ping(&self) -> Result<(), ProvisionError> {
        Err(unsupported("pings"))
    }
    /// After `create`: write `files` (the bootstrap contract) and start the
    /// computer. Orgo also runs its first-boot setup here.
    async fn first_boot(&self, name: &str, files: &[InstanceFile]) -> Result<(), ProvisionError> {
        for file in files {
            self.push_file(name, file).await?;
        }
        self.start(name).await
    }
    async fn create(&self, spec: &ProvisionSpec) -> Result<(), ProvisionError>;
    async fn start(&self, name: &str) -> Result<(), ProvisionError>;
    async fn stop(&self, name: &str) -> Result<(), ProvisionError>;
    async fn status(&self, name: &str) -> Result<BackendStatus, ProvisionError>;
    async fn delete(&self, name: &str) -> Result<(), ProvisionError>;
    /// Apply a plan change to an existing instance: CPU and memory limits
    /// (a running container picks them up live) and the root disk size on
    /// `storage_pool`.
    async fn resize(
        &self,
        name: &str,
        size: ComputerSize,
        storage_pool: &str,
    ) -> Result<(), ProvisionError>;
    /// Take a disk-only (stateless, no CRIU) snapshot of a stopped instance
    /// and publish it as a compressed local image under `alias`, then drop
    /// the instance snapshot. Images outlive their source instance, which
    /// instance snapshots and backups do not — so the cancel snapshot can be
    /// kept 6 months while the instance itself is deleted after 30 days.
    async fn snapshot_to_image(
        &self,
        name: &str,
        alias: &str,
        compression: Option<&str>,
    ) -> Result<(), ProvisionError>;
    /// Delete the image behind `alias`. A missing alias is success.
    async fn delete_image(&self, alias: &str) -> Result<(), ProvisionError>;
    /// Write a file into a (stopped or running) instance through the Incus
    /// file API, creating its parent directory with the same owner (0700).
    /// Used for the bootstrap contract: it does not depend on cloud-init
    /// running inside the image.
    async fn push_file(&self, name: &str, file: &InstanceFile) -> Result<(), ProvisionError>;
    /// Read one file out of a (stopped or running) instance, at most
    /// `max_bytes`. `Ok(None)` when the file does not exist. Used by the
    /// meeting reaper to save a bot account's Chrome profile back.
    async fn pull_file(&self, _name: &str, _path: &str, _max_bytes: usize) -> Result<Option<Vec<u8>>, ProvisionError> {
        Err(unsupported("file reads"))
    }
    /// Reboot a running computer in place (Orgo `POST /computers/{id}/restart`).
    async fn restart(&self, _name: &str) -> Result<(), ProvisionError> {
        Err(unsupported("restarts"))
    }
    /// When the newest finished daily backup was taken; `Ok(None)` when
    /// there is none. Read before a rebuild.
    async fn latest_backup_at(&self, _name: &str) -> Result<Option<DateTime<Utc>>, ProvisionError> {
        Err(unsupported("daily backups"))
    }
    /// The provider's daily backups (Orgo `GET /computers/{id}/backups`).
    async fn list_backups(&self, _name: &str) -> Result<CloudBackupList, ProvisionError> {
        Err(unsupported("daily backups"))
    }
    /// Put the computer's disk back to daily backup `backup_id`, in place
    /// (same computer, same id). Never a restore as a new computer.
    async fn restore_backup(&self, _name: &str, _backup_id: &str) -> Result<(), ProvisionError> {
        Err(unsupported("backup restores"))
    }
    /// Replace the computer's SSH public keys with `keys` (one OpenSSH line
    /// each) and turn SSH on (Orgo `POST /computers/{id}/ssh`). Returns true
    /// when the provider needs one restart before the keys work.
    async fn set_ssh_keys(&self, _name: &str, _keys: &[String]) -> Result<bool, ProvisionError> {
        Err(unsupported("SSH keys"))
    }
    /// Turn SSH off and remove every key (Orgo `DELETE /computers/{id}/ssh`).
    async fn disable_ssh(&self, _name: &str) -> Result<(), ProvisionError> {
        Err(unsupported("SSH keys"))
    }
    /// Where to connect (Orgo `GET /computers/{id}/ssh`); `Ok(None)` while SSH is off.
    async fn ssh_endpoint(&self, _name: &str) -> Result<Option<SshEndpoint>, ProvisionError> {
        Err(unsupported("SSH keys"))
    }

    // -- Customer restore points and downloadable copies -------------------
    // Defaults report "unsupported" so backends without them still compile.

    /// Instance snapshots, oldest first.
    async fn list_snapshots(&self, _name: &str) -> Result<Vec<InstanceSnapshot>, ProvisionError> {
        Err(unsupported("snapshots"))
    }
    /// Disk-only (stateless) snapshot. Cheap on the btrfs pool.
    async fn create_snapshot(&self, _name: &str, _snapshot: &str) -> Result<(), ProvisionError> {
        Err(unsupported("snapshots"))
    }
    /// Roll the instance's disk back to `snapshot`. The caller stops a
    /// running instance first and starts it again afterwards.
    async fn restore_snapshot(&self, _name: &str, _snapshot: &str) -> Result<(), ProvisionError> {
        Err(unsupported("snapshots"))
    }
    /// Delete one snapshot. A missing snapshot is success.
    async fn delete_snapshot(&self, _name: &str, _snapshot: &str) -> Result<(), ProvisionError> {
        Err(unsupported("snapshots"))
    }
    /// Start an `incus export`-style backup (instance only, zstd) that the
    /// daemon deletes on its own after `expires_at`. Returns the Incus
    /// operation path to poll; the export itself runs in the background.
    async fn start_backup(
        &self,
        _name: &str,
        _backup: &str,
        _expires_at: DateTime<Utc>,
    ) -> Result<String, ProvisionError> {
        Err(unsupported("exports"))
    }
    /// Where a backup started by [`ProvisionBackend::start_backup`] is.
    async fn backup_state(
        &self,
        _name: &str,
        _backup: &str,
        _operation: &str,
    ) -> Result<BackupState, ProvisionError> {
        Err(unsupported("exports"))
    }
    /// Stream a finished backup's tarball.
    async fn download_backup(
        &self,
        _name: &str,
        _backup: &str,
    ) -> Result<reqwest::Response, ProvisionError> {
        Err(unsupported("exports"))
    }
}

fn unsupported(what: &str) -> ProvisionError {
    ProvisionError::Api {
        status: 501,
        message: format!("{what} are not supported on this host"),
    }
}

/// One instance snapshot as the owner sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSnapshot {
    pub name: String,
    pub created_at: String,
}

/// One provider daily backup (Orgo `GET /computers/{id}/backups`), as the
/// console shows it: `{ id, createdAt, sizeBytes?, kind }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudBackup {
    pub id: String,
    #[serde(serialize_with = "serialize_rfc3339")]
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// `daily` unless the provider names another kind.
    pub kind: String,
    /// False while the backup is still being made, after it failed, or when
    /// its status is one we do not know. Unfinished backups are never shown,
    /// restored from, or counted by the rebuild check.
    #[serde(skip)]
    pub finished: bool,
}

fn serialize_rfc3339<S: serde::Serializer>(at: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// A provider's backup list: the backups, newest first, and whether the
/// provider says the computer can be restored now (`None` = not said).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudBackupList {
    pub backups: Vec<CloudBackup>,
    pub can_restore: Option<bool>,
}

impl CloudBackupList {
    /// Finished backups only, newest first.
    pub fn finished(&self) -> impl Iterator<Item = &CloudBackup> {
        self.backups.iter().filter(|backup| backup.finished)
    }

    /// When the newest finished backup was taken.
    pub fn newest_finished_at(&self) -> Option<DateTime<Utc>> {
        self.finished().map(|backup| backup.created_at).max()
    }
}

/// Progress of a downloadable copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupState {
    Preparing,
    Ready,
    Failed(String),
}

/// One file pushed into an instance by [`ProvisionBackend::push_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceFile {
    pub path: String,
    pub content: Vec<u8>,
    pub uid: u32,
    pub gid: u32,
    /// Octal mode, e.g. "0600".
    pub mode: String,
}

/// Errors out of a backend. Surfaced to callers as 503/4xx via `to_api_error`.
#[derive(Debug, thiserror::Error)]
pub enum ProvisionError {
    #[error("backend request failed: {0}")]
    Request(String),
    #[error("backend api error {status}: {message}")]
    Api { status: u16, message: String },
    #[error("instance not found on backend: {0}")]
    NotFound(String),
    #[error("backend operation timed out")]
    Timeout,
}

impl ProvisionError {
    pub fn to_api_error(&self) -> ApiError {
        match self {
            ProvisionError::NotFound(message) => ApiError::NotFound(message.clone()),
            // A capacity refusal keeps its message (it must start with the
            // pool-full text so it maps to `computer_capacity`).
            ProvisionError::Api { message, .. } if free::is_capacity_message(message) => {
                ApiError::ServiceUnavailable(message.clone())
            }
            other => ApiError::ServiceUnavailable(other.to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// Incus HTTP backend (client-cert auth, same convention as the Desktop Cloud
// lane: INCUS_CLIENT_CERT / INCUS_CLIENT_KEY / INCUS_CA_CERT /
// INCUS_INSECURE_SKIP_VERIFY)
// ---------------------------------------------------------------------------

/// Minimal async HTTP seam so the Incus adapter itself is unit-testable with
/// canned responses (mirrors the HttpClient seam in allternit-computer-cloud's
/// substrate, kept local to avoid a crate dependency).
#[async_trait]
pub(crate) trait IncusTransport: Send + Sync {
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, serde_json::Value), ProvisionError>;

    /// Raw-body request with extra headers (the Incus file API).
    async fn request_raw(
        &self,
        method: reqwest::Method,
        path: &str,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Result<(u16, serde_json::Value), ProvisionError>;

    /// GET whose body is streamed to the caller (backup downloads, several GB).
    async fn stream(&self, _path: &str) -> Result<reqwest::Response, ProvisionError> {
        Err(unsupported("streams"))
    }
}

pub(crate) struct ReqwestIncusTransport {
    client: reqwest::Client,
    /// Same TLS identity, no whole-request timeout: a download can run for
    /// many minutes. Only a connect timeout applies.
    stream_client: reqwest::Client,
    base: String,
}

#[async_trait]
impl IncusTransport for ReqwestIncusTransport {
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, serde_json::Value), ProvisionError> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let mut request = self.client.request(method, &url);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ProvisionError::Request(error.to_string()))?;
        let status = response.status().as_u16();
        let json = response
            .json()
            .await
            .unwrap_or(serde_json::Value::Null);
        Ok((status, json))
    }

    async fn request_raw(
        &self,
        method: reqwest::Method,
        path: &str,
        headers: Vec<(&'static str, String)>,
        body: Vec<u8>,
    ) -> Result<(u16, serde_json::Value), ProvisionError> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let mut request = self
            .client
            .request(method, &url)
            .header("Content-Type", "application/octet-stream")
            .body(body);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request
            .send()
            .await
            .map_err(|error| ProvisionError::Request(error.to_string()))?;
        let status = response.status().as_u16();
        let json = response
            .json()
            .await
            .unwrap_or(serde_json::Value::Null);
        Ok((status, json))
    }

    async fn stream(&self, path: &str) -> Result<reqwest::Response, ProvisionError> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let response = self
            .stream_client
            .get(&url)
            .send()
            .await
            .map_err(|error| ProvisionError::Request(error.to_string()))?;
        let status = response.status().as_u16();
        if !is_success(status) {
            let json = response.json().await.unwrap_or(serde_json::Value::Null);
            return Err(error_from_status(status, &json));
        }
        Ok(response)
    }
}

/// Incus daemon adapter over the `/1.0` HTTP API. Talks to per-host endpoints
/// (`provisioned_hosts.incus_endpoint`) with the same client-certificate
/// trust model as the existing Desktop Cloud deploy (see
/// infrastructure/vps-desktop-cloud/api.env.template).
pub struct IncusHttpBackend {
    transport: Box<dyn IncusTransport>,
}

impl std::fmt::Debug for IncusHttpBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("IncusHttpBackend").finish_non_exhaustive()
    }
}

impl IncusHttpBackend {
    pub fn new(endpoint: &str) -> Result<Self, ProvisionError> {
        // Generous timeout: create/wait operations can block for tens of
        // seconds while the image unpacks (same rationale as the substrate).
        let client = Self::client_builder(
            reqwest::Client::builder().timeout(std::time::Duration::from_secs(180)),
        )?;
        let stream_client = Self::client_builder(
            reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20)),
        )?;
        Ok(Self {
            transport: Box::new(ReqwestIncusTransport {
                client,
                stream_client,
                base: endpoint.to_string(),
            }),
        })
    }

    fn client_builder(mut builder: reqwest::ClientBuilder) -> Result<reqwest::Client, ProvisionError> {
        if let (Ok(cert_path), Ok(key_path)) = (
            std::env::var("INCUS_CLIENT_CERT"),
            std::env::var("INCUS_CLIENT_KEY"),
        ) {
            let mut pem = std::fs::read(&cert_path)
                .map_err(|error| ProvisionError::Request(format!("cert read: {error}")))?;
            pem.extend_from_slice(
                &std::fs::read(&key_path)
                    .map_err(|error| ProvisionError::Request(format!("key read: {error}")))?,
            );
            let identity = reqwest::Identity::from_pem(&pem)
                .map_err(|error| ProvisionError::Request(format!("identity from_pem: {error}")))?;
            builder = builder.identity(identity).use_rustls_tls();
        }
        if let Ok(ca_path) = std::env::var("INCUS_CA_CERT") {
            let ca = std::fs::read(&ca_path)
                .map_err(|error| ProvisionError::Request(format!("ca cert read: {error}")))?;
            let certificate = reqwest::Certificate::from_pem(&ca)
                .map_err(|error| ProvisionError::Request(format!("ca cert parse: {error}")))?;
            builder = builder.add_root_certificate(certificate);
        } else if std::env::var("INCUS_INSECURE_SKIP_VERIFY").as_deref() == Ok("true") {
            builder = builder.danger_accept_invalid_certs(true);
        }
        builder
            .build()
            .map_err(|error| ProvisionError::Request(format!("reqwest client build: {error}")))
    }

    #[cfg(test)]
    pub(crate) fn with_transport(transport: Box<dyn IncusTransport>) -> Self {
        Self { transport }
    }

    /// Create a brain runner box (services::brain_runners), not started:
    /// first its home volume (a custom volume, so the CLI homes have a real
    /// quota that does not count the shared image blocks), then the
    /// container with the runner program as its first process. Unlike a
    /// computer: nesting off, hard memory limit, no swap, a process cap and
    /// no cloud-init. An existing home volume is reused (a retry after a
    /// failed instance create).
    pub async fn create_runner(&self, spec: &RunnerSpec) -> Result<(), ProvisionError> {
        let volumes = format!("/1.0/storage-pools/{}/volumes", spec.storage_pool);
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::POST,
                &volumes,
                Some(serde_json::json!({
                    "name": spec.home_volume,
                    "type": "custom",
                    "content_type": "filesystem",
                    "config": { "size": format!("{}MiB", spec.home_size_mb) },
                })),
            )
            .await?;
        if status != 409 {
            if !is_success(status) {
                return Err(error_from_status(status, &json));
            }
            self.wait_operation(&json).await?;
        }

        let mut config = serde_json::Map::new();
        for (key, value) in runner_instance_config(spec) {
            config.insert(key, serde_json::Value::from(value));
        }
        let body = serde_json::json!({
            "name": spec.name,
            "source": { "type": "image", "alias": spec.image.strip_prefix("local:").unwrap_or(&spec.image) },
            "type": "container",
            "config": config,
            "profiles": spec.profiles,
            "devices": {
                "root": { "type": "disk", "path": "/", "pool": spec.storage_pool },
                "home": {
                    "type": "disk",
                    "path": RUNNER_HOME,
                    "pool": spec.storage_pool,
                    "source": spec.home_volume,
                },
            },
        });
        let (status, json) = self
            .transport
            .request(reqwest::Method::POST, "/1.0/instances", Some(body))
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    /// Delete a brain runner box and its home volume. Missing pieces are
    /// success, so a half-made box can always be removed.
    pub async fn delete_runner(&self, name: &str, storage_pool: &str, home_volume: &str) -> Result<(), ProvisionError> {
        match ProvisionBackend::delete(self, name).await {
            Ok(()) | Err(ProvisionError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let path = format!("/1.0/storage-pools/{storage_pool}/volumes/custom/{home_volume}");
        let (status, json) = self.transport.request(reqwest::Method::DELETE, &path, None).await?;
        if status == 404 {
            return Ok(());
        }
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn wait_operation(&self, response: &serde_json::Value) -> Result<(), ProvisionError> {
        let Some(operation) = response
            .get("operation")
            .and_then(|value| value.as_str())
        else {
            return Ok(());
        };
        let wait_path = format!("{}/wait?timeout=60", operation.trim_end_matches('/'));
        let (status, json) = self
            .transport
            .request(reqwest::Method::GET, &wait_path, None)
            .await
            .or_else(|error| match error {
                // Incus removes completed operations quickly; a 404 wait means
                // the operation already finished.
                ProvisionError::NotFound(_) => Ok((200, serde_json::json!({ "data": {} }))),
                other => Err(other),
            })?;
        if status == 404 {
            return Ok(());
        }
        let payload = json.get("data").unwrap_or(&json);
        if payload.get("status").and_then(|value| value.as_str()) == Some("Failure") {
            let message = payload
                .get("err")
                .and_then(|error| error.as_str())
                .unwrap_or("unknown Incus operation failure");
            return Err(ProvisionError::Api {
                status: 500,
                message: message.to_string(),
            });
        }
        Ok(())
    }

    async fn state_action(&self, name: &str, action: &str) -> Result<(), ProvisionError> {
        let path = format!("/1.0/instances/{name}/state");
        // Incus 6.0 implements instance state changes as PUT (LXD-compatible).
        // POST /1.0/instances/{name}/state returns 501 not implemented.
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::PUT,
                &path,
                Some(serde_json::json!({ "action": action })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

fn error_from_status(status: u16, json: &serde_json::Value) -> ProvisionError {
    if status == 404 {
        ProvisionError::NotFound(json.to_string())
    } else {
        ProvisionError::Api {
            status,
            message: json.to_string(),
        }
    }
}

/// Deterministic Incus instance name for a `(user, subscription)` pair:
/// `allternit-<user slug, ≤28>-<12 hex of sha256(user:subscription)>`.
/// Stable across retries (Stripe redelivers), DNS-safe (lowercase
/// alphanumerics and single hyphens, starts with a letter, no trailing
/// hyphen) and ≤ 51 chars, under Incus's 63-char limit.
pub fn incus_name_for(user_id: &str, subscription_id: Option<&str>) -> String {
    incus_name_with_prefix("allternit", user_id, subscription_id.unwrap_or(""))
}

/// Deterministic Incus name of an account's free computer:
/// `allternit-free-<user slug, ≤28>-<12 hex of sha256(user:free)>` (≤ 56
/// chars). One free computer per account, so the user id alone fixes it.
pub fn free_incus_name_for(user_id: &str) -> String {
    incus_name_with_prefix("allternit-free", user_id, "free")
}

/// Deterministic name of an account's credit computer:
/// `allternit-credit-<user slug, ≤28>-<12 hex>` (≤ 58 chars, one per account).
pub fn credit_incus_name_for(user_id: &str) -> String {
    incus_name_with_prefix("allternit-credit", user_id, "credit")
}

fn incus_name_with_prefix(prefix: &str, user_id: &str, discriminator: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut slug = String::new();
    for ch in user_id.chars() {
        let ch = ch.to_ascii_lowercase();
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let digest = Sha256::digest(format!("{user_id}:{discriminator}").as_bytes());
    let hash = hex::encode(digest);
    if slug.is_empty() {
        format!("{prefix}-{}", &hash[..12])
    } else {
        format!("{prefix}-{slug}-{}", &hash[..12])
    }
}

/// Deterministic name of an account's brain runner box:
/// `allternit-runner-<user slug, ≤28>-<12 hex>` (≤ 58 chars, one per account).
pub fn runner_incus_name_for(user_id: &str) -> String {
    incus_name_with_prefix("allternit-runner", user_id, "runner")
}

/// Where a brain runner's home volume is mounted (the CLI homes).
pub const RUNNER_HOME: &str = "/home/runner";

/// A brain runner box (services::brain_runners). Never placed through
/// `provisioned_hosts` bin-packing: the host is fixed by
/// `ALLTERNIT_RUNNER_HOST` and the RAM budget is the runner ledger's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerSpec {
    pub name: String,
    /// Image alias (`ALLTERNIT_RUNNER_IMAGE`), `local:` prefix optional.
    pub image: String,
    pub storage_pool: String,
    pub profiles: Vec<String>,
    /// Custom volume mounted at [`RUNNER_HOME`].
    pub home_volume: String,
    pub home_size_mb: u32,
    pub memory_mb: u32,
    pub cpu_cores: u32,
    pub max_processes: u32,
    /// The runner program, run as the container's first process.
    pub init_cmd: String,
    /// `environment.*` keys (socket URL and token).
    pub environment: Vec<(String, String)>,
}

/// The Incus config keys of a brain runner box, in a fixed order.
/// Unprivileged, nesting off (nothing inside needs bwrap), hard memory limit
/// with no swap (the host has none), one CPU, a process cap, and the runner
/// as `lxc.init.cmd` so no systemd (and none of its inotify watches) runs.
pub fn runner_instance_config(spec: &RunnerSpec) -> Vec<(String, String)> {
    let mut config = vec![
        ("security.privileged".to_string(), "false".to_string()),
        ("security.nesting".to_string(), "false".to_string()),
        ("limits.cpu".to_string(), spec.cpu_cores.to_string()),
        ("limits.memory".to_string(), format!("{}MiB", spec.memory_mb)),
        ("limits.memory.enforce".to_string(), "hard".to_string()),
        ("limits.memory.swap".to_string(), "false".to_string()),
        ("limits.processes".to_string(), spec.max_processes.to_string()),
        ("raw.lxc".to_string(), format!("lxc.init.cmd = {}", spec.init_cmd)),
        ("user.allternit.kind".to_string(), "brain-runner".to_string()),
    ];
    for (key, value) in &spec.environment {
        config.push((format!("environment.{key}"), value.clone()));
    }
    config
}

/// Synthetic owners of hosted-driver computers (`/v1/computers`): computers
/// outside developers drive, never a person's own account.
pub const HOSTED_DRIVER_OWNER_PREFIX: &str = "platform-drv:";

pub fn is_hosted_driver_owner(user_id: &str) -> bool {
    user_id.starts_with(HOSTED_DRIVER_OWNER_PREFIX)
}

fn env_list(name: &str) -> Vec<String> {
    std::env::var(name)
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Host pool rule. `ALLTERNIT_HOSTED_DRIVER_HOSTS` (comma-separated host ids)
/// names the hosts outside-developer computers run on. When set, those hosts
/// take only hosted-driver computers and hosted-driver computers go only
/// there. Unset: one shared pool (the separation is then the profile below).
pub fn host_in_pool(host_id: &str, hosted_driver: bool) -> bool {
    host_in_pool_with(&env_list("ALLTERNIT_HOSTED_DRIVER_HOSTS"), host_id, hosted_driver)
}

pub fn host_in_pool_with(pool: &[String], host_id: &str, hosted_driver: bool) -> bool {
    if pool.is_empty() {
        return true;
    }
    pool.iter().any(|h| h == host_id) == hosted_driver
}

/// Incus profiles for a new instance. Hosted-driver computers (their Incus
/// name starts `allternit-free-platform-drv-`) use
/// `ALLTERNIT_HOSTED_DRIVER_PROFILES` (default `default,allternit-hosted-driver`):
/// the second profile puts eth0 on the egress-filtered network (no RFC1918,
/// CGNAT/mesh or link-local/metadata; see deploy/incus/hosted-driver-egress.sh).
pub fn profiles_for_instance(defaults: &[String], incus_name: &str) -> Vec<String> {
    if !incus_name.starts_with("allternit-free-platform-drv-") {
        return defaults.to_vec();
    }
    let configured = env_list("ALLTERNIT_HOSTED_DRIVER_PROFILES");
    if configured.is_empty() {
        vec!["default".to_string(), "allternit-hosted-driver".to_string()]
    } else {
        configured
    }
}

/// Security keys every cloud computer container carries, set on create and
/// re-applied after a restore (an Incus restore brings back the snapshot's
/// config, which may predate a key).
///
/// - `security.privileged=false`: ADR A3/v1, unprivileged containers,
///   explicit rather than the host default.
/// - `security.nesting=true`: gizzi's bash tool and the run_code sandbox run
///   bwrap inside the container. Without nesting the default AppArmor profile
///   blocks the mount calls bwrap needs ("Failed to make / slave: Permission
///   denied"). Nesting relaxes those mount rules only; on an unprivileged
///   container root inside stays an unprivileged host uid, so this is safe
///   together with `security.privileged=false`. Never set nesting on a
///   privileged container.
pub const CONTAINER_SECURITY_CONFIG: [(&str, &str); 2] =
    [("security.privileged", "false"), ("security.nesting", "true")];

fn container_security_config() -> serde_json::Map<String, serde_json::Value> {
    CONTAINER_SECURITY_CONFIG
        .iter()
        .map(|(key, value)| (key.to_string(), serde_json::Value::from(*value)))
        .collect()
}

/// Alias of the cancel-snapshot image for an instance name.
pub fn snapshot_alias_for(incus_name: &str) -> String {
    format!("allternit-snap-{incus_name}")
}

#[async_trait]
impl ProvisionBackend for IncusHttpBackend {
    async fn ping(&self) -> Result<(), ProvisionError> {
        let (status, json) = self.transport.request(reqwest::Method::GET, "/1.0", None).await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        // Incus answers `/1.0` with 200 to a client it does not trust, and
        // refuses that client everywhere else.
        if json.pointer("/metadata/auth").and_then(|value| value.as_str()) != Some("trusted") {
            return Err(ProvisionError::Api {
                status: 403,
                message: "Incus does not trust the client certificate".to_string(),
            });
        }
        Ok(())
    }

    async fn create(&self, spec: &ProvisionSpec) -> Result<(), ProvisionError> {
        let alias = spec.image.strip_prefix("local:").unwrap_or(&spec.image);
        let mut config = serde_json::json!({
            "limits.cpu": spec.cpu_cores.to_string(),
            "limits.memory": format!("{}MiB", spec.memory_mb),
            // Incus 6 consumes cloud-init.user-data (config-drive). user.user-data
            // is kept for older LXD-compatible daemons and is otherwise inert.
            "cloud-init.user-data": spec.user_data,
            "user.user-data": spec.user_data,
        });
        if let Some(sha256) = spec
            .user_data
            .lines()
            .find_map(|line| line.strip_prefix("# allternit sha256: "))
        {
            config["user.allternit.binary-sha256"] = sha256.trim().into();
        }
        // Unprivileged + nesting (see CONTAINER_SECURITY_CONFIG).
        for (key, value) in container_security_config() {
            config[key] = value;
        }
        if let Some(allowance) = &spec.cpu_allowance {
            config["limits.cpu.allowance"] = allowance.as_str().into();
        }
        if let Some(priority) = spec.cpu_priority {
            config["limits.cpu.priority"] = priority.to_string().into();
        }
        let body = serde_json::json!({
            "name": spec.name,
            "source": { "type": "image", "alias": alias },
            "type": "container",
            "config": config,
            "profiles": spec.profiles,
            "devices": {
                "root": {
                    "type": "disk",
                    "path": "/",
                    "pool": spec.storage_pool,
                    "size": format!("{}GiB", spec.disk_gb),
                }
            },
        });
        let (status, json) = self
            .transport
            .request(reqwest::Method::POST, "/1.0/instances", Some(body))
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn resize(
        &self,
        name: &str,
        size: ComputerSize,
        storage_pool: &str,
    ) -> Result<(), ProvisionError> {
        // PATCH merges: only these keys change; the rest of the config and
        // the profile devices stay as they are.
        let body = serde_json::json!({
            "config": {
                "limits.cpu": size.cpu_cores.to_string(),
                "limits.memory": format!("{}MiB", size.memory_mb),
            },
            "devices": {
                "root": {
                    "type": "disk",
                    "path": "/",
                    "pool": storage_pool,
                    "size": format!("{}GiB", size.disk_gb),
                }
            },
        });
        let (status, json) = self
            .transport
            .request(reqwest::Method::PATCH, &format!("/1.0/instances/{name}"), Some(body))
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn start(&self, name: &str) -> Result<(), ProvisionError> {
        self.state_action(name, "start").await
    }

    async fn stop(&self, name: &str) -> Result<(), ProvisionError> {
        self.state_action(name, "stop").await
    }

    async fn status(&self, name: &str) -> Result<BackendStatus, ProvisionError> {
        let path = format!("/1.0/instances/{name}");
        let (status, json) = self
            .transport
            .request(reqwest::Method::GET, &path, None)
            .await?;
        // Incus answers a missing instance with HTTP 404. This used to be
        // turned into Err(NotFound), which reconcile logged and skipped —
        // so a vanished container left a "running" ghost row (the 09-05
        // prod row). It is a status, not an error.
        if status == 404 {
            return Ok(BackendStatus::NotFound);
        }
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        let payload = json.get("metadata").unwrap_or(&json);
        Ok(match payload.get("status").and_then(|value| value.as_str()) {
            Some("Running") => BackendStatus::Running,
            Some("Stopped") => BackendStatus::Stopped,
            other => {
                warn_unknown_state_once(other.unwrap_or("<none>"));
                BackendStatus::Busy
            }
        })
    }

    async fn delete(&self, name: &str) -> Result<(), ProvisionError> {
        // Incus refuses to delete a running instance (400 "Instance is
        // running"), so deleting a computer that was awake always failed.
        if matches!(
            self.status(name).await?,
            BackendStatus::Running | BackendStatus::Busy
        ) {
            let (status, json) = self
                .transport
                .request(
                    reqwest::Method::PUT,
                    &format!("/1.0/instances/{name}/state"),
                    Some(serde_json::json!({ "action": "stop", "force": true })),
                )
                .await?;
            if !is_success(status) {
                return Err(error_from_status(status, &json));
            }
            self.wait_operation(&json).await?;
        }
        let path = format!("/1.0/instances/{name}");
        let (status, json) = self
            .transport
            .request(reqwest::Method::DELETE, &path, None)
            .await?;
        if is_success(status) {
            self.wait_operation(&json).await
        } else {
            Err(error_from_status(status, &json))
        }
    }

    async fn snapshot_to_image(
        &self,
        name: &str,
        alias: &str,
        compression: Option<&str>,
    ) -> Result<(), ProvisionError> {
        // Re-running after a partial failure: an existing alias means the
        // image was already published.
        let (status, _) = self
            .transport
            .request(reqwest::Method::GET, &format!("/1.0/images/aliases/{alias}"), None)
            .await?;
        if is_success(status) {
            return Ok(());
        }
        let snapshot = "allternit-cancel";
        // Drop a leftover snapshot of the same name from an earlier attempt.
        let leftover = format!("/1.0/instances/{name}/snapshots/{snapshot}");
        let (status, json) = self
            .transport
            .request(reqwest::Method::DELETE, &leftover, None)
            .await?;
        if is_success(status) {
            self.wait_operation(&json).await?;
        }
        // 1. Disk-only snapshot (stateful=false: no CRIU, plan B2).
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::POST,
                &format!("/1.0/instances/{name}/snapshots"),
                Some(serde_json::json!({ "name": snapshot, "stateful": false })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await?;
        // 2. Publish it as a compressed image with the alias.
        let mut body = serde_json::json!({
            "source": { "type": "snapshot", "name": format!("{name}/{snapshot}") },
            "aliases": [{ "name": alias, "description": format!("cancel snapshot of {name}") }],
            "properties": {
                "description": format!("Allternit cloud computer cancel snapshot of {name}"),
                "allternit.source-instance": name,
            },
            "public": false,
        });
        if let Some(algorithm) = compression {
            body["compression_algorithm"] = algorithm.into();
        }
        let (status, json) = self
            .transport
            .request(reqwest::Method::POST, "/1.0/images", Some(body))
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await?;
        // 3. The image is self-contained; free the snapshot's disk (on the
        //    dir pool a snapshot is a full copy).
        let (status, json) = self
            .transport
            .request(reqwest::Method::DELETE, &leftover, None)
            .await?;
        if is_success(status) {
            self.wait_operation(&json).await?;
        }
        Ok(())
    }

    async fn delete_image(&self, alias: &str) -> Result<(), ProvisionError> {
        let (status, json) = self
            .transport
            .request(reqwest::Method::GET, &format!("/1.0/images/aliases/{alias}"), None)
            .await?;
        if status == 404 {
            return Ok(());
        }
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        let payload = json.get("metadata").unwrap_or(&json);
        let Some(fingerprint) = payload.get("target").and_then(|value| value.as_str()) else {
            return Err(ProvisionError::Api {
                status,
                message: format!("image alias {alias} has no target"),
            });
        };
        let (status, json) = self
            .transport
            .request(reqwest::Method::DELETE, &format!("/1.0/images/{fingerprint}"), None)
            .await?;
        if status == 404 {
            return Ok(());
        }
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn list_snapshots(&self, name: &str) -> Result<Vec<InstanceSnapshot>, ProvisionError> {
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::GET,
                &format!("/1.0/instances/{name}/snapshots?recursion=1"),
                None,
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        let mut snapshots: Vec<InstanceSnapshot> = json
            .get("metadata")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        Some(InstanceSnapshot {
                            name: item.get("name")?.as_str()?.to_string(),
                            created_at: item
                                .get("created_at")
                                .and_then(|value| value.as_str())
                                .unwrap_or_default()
                                .to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        snapshots.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        Ok(snapshots)
    }

    async fn create_snapshot(&self, name: &str, snapshot: &str) -> Result<(), ProvisionError> {
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::POST,
                &format!("/1.0/instances/{name}/snapshots"),
                Some(serde_json::json!({ "name": snapshot, "stateful": false })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn restore_snapshot(&self, name: &str, snapshot: &str) -> Result<(), ProvisionError> {
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::PUT,
                &format!("/1.0/instances/{name}"),
                Some(serde_json::json!({ "restore": snapshot })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await?;
        // The restore brings back the snapshot's config. A restore point taken
        // before nesting was turned on would drop it, and bwrap (bash tool,
        // run_code) would fail again. PATCH merges only these keys back.
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::PATCH,
                &format!("/1.0/instances/{name}"),
                Some(serde_json::json!({ "config": container_security_config() })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn delete_snapshot(&self, name: &str, snapshot: &str) -> Result<(), ProvisionError> {
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::DELETE,
                &format!("/1.0/instances/{name}/snapshots/{snapshot}"),
                None,
            )
            .await?;
        if status == 404 {
            return Ok(());
        }
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        self.wait_operation(&json).await
    }

    async fn start_backup(
        &self,
        name: &str,
        backup: &str,
        expires_at: DateTime<Utc>,
    ) -> Result<String, ProvisionError> {
        let (status, json) = self
            .transport
            .request(
                reqwest::Method::POST,
                &format!("/1.0/instances/{name}/backups"),
                Some(serde_json::json!({
                    "name": backup,
                    "expires_at": expires_at.to_rfc3339(),
                    "instance_only": true,
                    "optimized_storage": false,
                    "compression_algorithm": "zstd",
                })),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        json.get("operation")
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .ok_or_else(|| ProvisionError::Api {
                status,
                message: "backup started without an operation".to_string(),
            })
    }

    async fn backup_state(
        &self,
        name: &str,
        backup: &str,
        operation: &str,
    ) -> Result<BackupState, ProvisionError> {
        let (status, json) = self
            .transport
            .request(reqwest::Method::GET, operation, None)
            .await
            .or_else(|error| match error {
                ProvisionError::NotFound(_) => Ok((404, serde_json::Value::Null)),
                other => Err(other),
            })?;
        if is_success(status) {
            let payload = json.get("metadata").unwrap_or(&json);
            match payload.get("status").and_then(|value| value.as_str()) {
                Some("Success") => return Ok(BackupState::Ready),
                Some("Failure") | Some("Cancelled") => {
                    let message = payload
                        .get("err")
                        .and_then(|value| value.as_str())
                        .unwrap_or("export failed");
                    return Ok(BackupState::Failed(message.to_string()));
                }
                _ => return Ok(BackupState::Preparing),
            }
        }
        // Incus forgets finished operations after a while; the backup
        // record existing then means it completed.
        let (status, _) = self
            .transport
            .request(
                reqwest::Method::GET,
                &format!("/1.0/instances/{name}/backups/{backup}"),
                None,
            )
            .await?;
        if is_success(status) {
            Ok(BackupState::Ready)
        } else {
            Ok(BackupState::Failed("the export is no longer on the host".to_string()))
        }
    }

    async fn download_backup(
        &self,
        name: &str,
        backup: &str,
    ) -> Result<reqwest::Response, ProvisionError> {
        self.transport
            .stream(&format!("/1.0/instances/{name}/backups/{backup}/export"))
            .await
    }

    async fn push_file(&self, name: &str, file: &InstanceFile) -> Result<(), ProvisionError> {
        let owner = |kind: &str, mode: &str| {
            vec![
                ("X-Incus-type", kind.to_string()),
                ("X-Incus-uid", file.uid.to_string()),
                ("X-Incus-gid", file.gid.to_string()),
                ("X-Incus-mode", mode.to_string()),
            ]
        };
        if let Some((parent, _)) = file.path.rsplit_once('/').filter(|(parent, _)| !parent.is_empty()) {
            let (status, json) = self
                .transport
                .request_raw(
                    reqwest::Method::POST,
                    &format!("/1.0/instances/{name}/files?path={parent}"),
                    owner("directory", "0700"),
                    Vec::new(),
                )
                .await?;
            if !is_success(status) {
                return Err(error_from_status(status, &json));
            }
        }
        let mut headers = owner("file", &file.mode);
        headers.push(("X-Incus-write", "overwrite".to_string()));
        let (status, json) = self
            .transport
            .request_raw(
                reqwest::Method::POST,
                &format!("/1.0/instances/{name}/files?path={}", file.path),
                headers,
                file.content.clone(),
            )
            .await?;
        if !is_success(status) {
            return Err(error_from_status(status, &json));
        }
        Ok(())
    }

    async fn pull_file(&self, name: &str, path: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, ProvisionError> {
        let url = format!("/1.0/instances/{name}/files?path={}", urlencoding::encode(path));
        let mut response = match self.transport.stream(&url).await {
            Ok(response) => response,
            Err(ProvisionError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let too_big = || ProvisionError::Api { status: 413, message: format!("{path} is over {max_bytes} bytes") };
        if response.content_length().is_some_and(|len| len > max_bytes as u64) {
            return Err(too_big());
        }
        let mut out = Vec::new();
        let read = async {
            while let Some(chunk) = response.chunk().await.map_err(|error| ProvisionError::Request(error.to_string()))? {
                if out.len() + chunk.len() > max_bytes {
                    return Err(too_big());
                }
                out.extend_from_slice(&chunk);
            }
            Ok(())
        };
        // The stream client has no whole-request timeout.
        tokio::time::timeout(std::time::Duration::from_secs(300), read).await.map_err(|_| ProvisionError::Timeout)??;
        Ok(Some(out))
    }
}

// ---------------------------------------------------------------------------
// Fleet scheduling (pure functions — the seam the scheduling tests target)
// ---------------------------------------------------------------------------

/// One host's capacity ledger row, as the scheduler sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCapacity {
    pub id: String,
    pub enabled: bool,
    pub cpu_total: i64,
    pub memory_total: i64,
    pub disk_total: i64,
    pub cpu_used: i64,
    pub memory_used: i64,
    pub disk_used: i64,
}

impl HostCapacity {
    pub fn free_cpu(&self) -> i64 {
        self.cpu_total - self.cpu_used
    }
    pub fn free_memory(&self) -> i64 {
        self.memory_total - self.memory_used
    }
    pub fn free_disk(&self) -> i64 {
        self.disk_total - self.disk_used
    }

    fn fits(&self, cpu: i64, memory_mb: i64, disk_gb: i64) -> bool {
        self.free_cpu() >= cpu && self.free_memory() >= memory_mb && self.free_disk() >= disk_gb
    }
}

/// Hosts that serve something else and never take a computer, even when they
/// are registered and enabled: always `host_mail` (the production mail VPS),
/// plus any ids in `ALLTERNIT_RESERVED_HOSTS` (comma-separated).
pub const ALWAYS_RESERVED_HOSTS: &[&str] = &["host_mail"];

fn reserved_hosts() -> Vec<String> {
    let mut hosts = env_list("ALLTERNIT_RESERVED_HOSTS");
    hosts.extend(ALWAYS_RESERVED_HOSTS.iter().map(|h| h.to_string()));
    hosts
}

/// True when `host_id` must never receive a computer (see [`ALWAYS_RESERVED_HOSTS`]).
pub fn is_reserved_host_with(reserved: &[String], host_id: &str) -> bool {
    reserved.iter().any(|h| h.eq_ignore_ascii_case(host_id.trim()))
}

/// Best-free bin-pack (see module header for the full algorithm
/// description): most free memory wins, tie → most free cpu, tie → lowest
/// host id for determinism. Returns `None` when no enabled host fits.
pub fn select_host(
    hosts: &[HostCapacity],
    cpu: i64,
    memory_mb: i64,
    disk_gb: i64,
) -> Option<String> {
    let reserved = reserved_hosts();
    hosts
        .iter()
        .filter(|host| host.enabled && host.fits(cpu, memory_mb, disk_gb))
        .filter(|host| !is_reserved_host_with(&reserved, &host.id))
        .max_by(|a, b| {
            a.free_memory()
                .cmp(&b.free_memory())
                .then_with(|| a.free_cpu().cmp(&b.free_cpu()))
                .then_with(|| b.id.cmp(&a.id)) // reversed: max_by keeps the LAST max, so invert the id order
        })
        .map(|host| host.id.clone())
}

/// How many customer hosts [`ProvisioningService::probe_hosts`] called, and
/// how many of them did not answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostReach {
    pub checked: usize,
    pub unreachable: usize,
}

/// How long one host may take to answer [`ProvisioningService::probe_hosts`].
const HOST_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

// ---------------------------------------------------------------------------
// State machine
// ---------------------------------------------------------------------------

/// Legal `provisioned_instances.status` transitions. `error` is reachable
/// from any active state; `deleted` is reachable from any non-deleted state.
pub fn can_transition(from: &str, to: &str) -> bool {
    match (from, to) {
        // deleted is terminal: no transition leaves it.
        ("deleted", _) => false,
        ("provisioning", "running") => true,
        ("provisioning", "error") => true,
        ("running", "stopped") => true,
        ("running", "error") => true,
        ("stopped", "running") => true,
        ("error", "deleted") => true,
        // Cancel lifecycle (plan B2): suspended = stopped awaiting deletion.
        ("provisioning" | "running" | "stopped", "suspended") => true,
        ("suspended", "provisioning" | "running" | "error") => true,
        ("stopped", "error") => true,
        // Free computers (decision 16): idle sweep sleeps, a wake starts.
        ("running", "sleeping") => true,
        ("sleeping", "waking" | "running" | "error") => true,
        ("waking", "running" | "sleeping" | "error") => true,
        ("sleeping" | "waking", "deleted") => true,
        ("provisioning" | "running" | "stopped" | "suspended", "deleted") => true,
        _ => from == to,
    }
}

// ---------------------------------------------------------------------------
// Row views
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, FromRow)]
pub struct InstanceRow {
    pub id: String,
    pub user_id: String,
    pub subscription_id: Option<String>,
    pub host_id: Option<String>,
    pub incus_name: String,
    pub status: String,
    pub device_id: Option<String>,
    pub cpu_cores: i32,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub error_message: Option<String>,
    pub last_started_at: Option<DateTime<Utc>>,
    pub last_stopped_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub plan_id: Option<String>,
    pub cancelled_at: Option<DateTime<Utc>>,
    pub delete_after: Option<DateTime<Utc>>,
    pub snapshot_image: Option<String>,
    pub snapshot_expires_at: Option<DateTime<Utc>>,
    pub tier: String,
    pub last_activity_at: Option<DateTime<Utc>>,
    pub last_owner_activity_at: Option<DateTime<Utc>>,
    pub next_wake_at: Option<DateTime<Utc>>,
    pub replaced_by: Option<String>,
}

/// Column list matching [`InstanceRow`] (one place to keep in sync).
const INSTANCE_COLUMNS: &str = "id, user_id, subscription_id, host_id, incus_name, status, device_id, \
     cpu_cores, memory_mb, disk_gb, error_message, last_started_at, last_stopped_at, \
     created_at, updated_at, plan_id, cancelled_at, delete_after, snapshot_image, \
     snapshot_expires_at, tier, last_activity_at, last_owner_activity_at, next_wake_at, \
     replaced_by";

/// Base size of one cloud computer (plan C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComputerSize {
    pub cpu_cores: i64,
    pub memory_mb: i64,
    pub disk_gb: i64,
}

impl InstanceRow {
    fn size(&self) -> ComputerSize {
        ComputerSize {
            cpu_cores: i64::from(self.cpu_cores),
            memory_mb: self.memory_mb,
            disk_gb: self.disk_gb,
        }
    }

    pub fn is_free(&self) -> bool {
        self.tier == TIER_FREE
    }

    /// What this computer holds in its host's capacity ledger. A paid
    /// computer reserves its full size. A free one reserves only its disk:
    /// it sleeps most of the time, and RAM/CPU for the awake ones is capped
    /// by the per-host awake limit instead (`ALLTERNIT_FREE_MAX_AWAKE_PER_HOST`).
    fn allocation(&self) -> ComputerSize {
        allocation_for(&self.tier, self.size())
    }
}

/// Every path that retires an instance (delete, the 30-day lifecycle, a
/// failed or missing container) revokes its device here, so this is also
/// where its self-pairing as a Factory peer computer goes
/// (`routes::paired_computers`, `/paired/self`).
async fn revoke_device(db: &PgPool, device_id: &str) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE runtime_devices SET status = 'revoked', revoked_at = CURRENT_TIMESTAMP WHERE id = $1 AND revoked_at IS NULL",
    )
    .bind(device_id)
    .execute(db)
    .await?;
    sqlx::query(
        "DELETE FROM paired_computers WHERE provisioned_instance_id IN
           (SELECT id FROM provisioned_instances WHERE device_id = $1)",
    )
    .bind(device_id)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceView {
    pub id: String,
    pub user_id: String,
    pub subscription_id: Option<String>,
    pub host_id: Option<String>,
    pub incus_name: String,
    pub status: String,
    pub device_id: Option<String>,
    pub cpu_cores: i32,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub error_message: Option<String>,
    pub last_started_at: Option<DateTime<Utc>>,
    pub last_stopped_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub plan_id: Option<String>,
    /// Set while `suspended`: when the stopped computer gets deleted.
    pub delete_after: Option<DateTime<Utc>>,
    /// When the cancel snapshot (restorable on re-subscribe) expires.
    pub snapshot_expires_at: Option<DateTime<Utc>>,
    /// "free" (sleeps when idle) or "paid".
    pub tier: String,
    /// Last user-driven traffic (the idle sweep's clock).
    pub last_activity_at: Option<DateTime<Utc>>,
    /// Next runtime-reported scheduled job; the computer wakes shortly before.
    pub next_wake_at: Option<DateTime<Utc>>,
    /// Free computer replaced by this paid computer on upgrade.
    pub replaced_by: Option<String>,
    /// The ready signal: the computer's runtime device holds a live relay
    /// connection. Filled in by the routes from the relay hub; `false` here.
    pub runtime_online: bool,
    /// Where it runs: "incus" or "orgo"; read from the host endpoint scheme
    /// (`orgo://...` reads "orgo"), see [`provider_for_endpoint`].
    pub provider: String,
    /// True for free computers and every computer on Orgo (the idle sweeps
    /// sleep them); paid computers on Incus stay on.
    pub sleeps_when_idle: bool,
    /// "waking" while a start is in flight, "queued" when waiting for a slot;
    /// null otherwise.
    pub state_detail: Option<String>,
    /// Seconds to wait when a start was refused for capacity; null otherwise
    /// (a refusal is an error response, so a stored computer never has one).
    pub retry_after_seconds: Option<u64>,
}

/// Provider name for a host endpoint: the URL scheme when it is not an HTTP
/// one (`e2b://x` -> "e2b"), else "incus".
pub fn provider_for_endpoint(endpoint: &str) -> String {
    match endpoint.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase()) {
        Some(scheme) if !matches!(scheme.as_str(), "http" | "https" | "") => scheme,
        _ => "incus".to_string(),
    }
}

impl From<InstanceRow> for InstanceView {
    fn from(row: InstanceRow) -> Self {
        let sleeps_when_idle = row.is_free();
        let state_detail = matches!(row.status.as_str(), "waking" | "provisioning").then(|| "waking".to_string());
        Self {
            provider: "incus".to_string(),
            sleeps_when_idle,
            state_detail,
            retry_after_seconds: None,
            id: row.id,
            user_id: row.user_id,
            subscription_id: row.subscription_id,
            host_id: row.host_id,
            incus_name: row.incus_name,
            status: row.status,
            device_id: row.device_id,
            cpu_cores: row.cpu_cores,
            memory_mb: row.memory_mb,
            disk_gb: row.disk_gb,
            error_message: row.error_message,
            last_started_at: row.last_started_at,
            last_stopped_at: row.last_stopped_at,
            created_at: row.created_at,
            plan_id: row.plan_id,
            delete_after: row.delete_after,
            snapshot_expires_at: row.snapshot_expires_at,
            tier: row.tier,
            last_activity_at: row.last_activity_at,
            next_wake_at: row.next_wake_at,
            replaced_by: row.replaced_by,
            runtime_online: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Backend registry (one backend per fleet host, cached)
// ---------------------------------------------------------------------------

/// Resolves a backend for a fleet host. Production builds an
/// [`IncusHttpBackend`] (or an [`OrgoBackend`] for an `orgo://` endpoint)
/// from the host's endpoint, cached per host id; tests substitute a static
/// registry with a mock.
#[async_trait]
pub trait BackendRegistry: Send + Sync + std::fmt::Debug {
    async fn backend(
        &self,
        host_id: &str,
        endpoint: &str,
    ) -> Result<Arc<dyn ProvisionBackend>, ApiError>;
}

#[derive(Debug, Default)]
pub struct IncusBackendRegistry {
    cache: Mutex<HashMap<String, Arc<dyn ProvisionBackend>>>,
}

#[async_trait]
impl BackendRegistry for IncusBackendRegistry {
    async fn backend(
        &self,
        host_id: &str,
        endpoint: &str,
    ) -> Result<Arc<dyn ProvisionBackend>, ApiError> {
        if let Some(backend) = self.cache.lock().unwrap().get(host_id) {
            return Ok(backend.clone());
        }
        // `orgo://<workspace>` hosts are Orgo; everything else is Incus.
        let backend: Arc<dyn ProvisionBackend> = if is_orgo_endpoint(endpoint) {
            Arc::new(OrgoBackend::from_endpoint(endpoint).map_err(|error| {
                ApiError::ServiceUnavailable(format!("Orgo backend for host {host_id}: {error}"))
            })?)
        } else {
            Arc::new(IncusHttpBackend::new(endpoint).map_err(|error| {
                ApiError::ServiceUnavailable(format!("Incus backend for host {host_id}: {error}"))
            })?)
        };
        self.cache
            .lock()
            .unwrap()
            .insert(host_id.to_string(), backend.clone());
        Ok(backend)
    }
}

// ---------------------------------------------------------------------------
// cloud-init user-data (init script + options-as-env runcmd)
// ---------------------------------------------------------------------------

/// First-boot bootstrap contract (plan A2). Serialized to
/// [`BOOTSTRAP_PATH`] inside the container; the Desktop app redeems `token`
/// through the runtime-pairing endpoints (`runtimeType: "provisioned"`, see
/// infrastructure/provisioned-instance/README.md). Single use, expires at
/// `expires_at`, bound to `instance_id`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BootstrapContract {
    pub api: String,
    pub token: String,
    pub instance_id: String,
    pub user_id: String,
    pub expires_at: String,
}

/// Renders the `#cloud-config` user-data:
/// 1. writes the bootstrap contract to [`BOOTSTRAP_PATH`] (0600, owned by
///    the Desktop app's uid/gid). This is the second delivery path: the
///    primary one is the Incus file API push in `drive_create`, because the
///    current allternit-desktop image never runs cloud-init's network stage
///    (where write_files lives) — see the README;
/// 2. only when `node_init` is given (legacy P2 lane), also writes the
///    embedded init.sh and runs it once with the parameters as env vars.
pub fn build_user_data(
    bootstrap: &BootstrapContract,
    owner: (u32, u32),
    node_init: Option<&HashMap<String, String>>,
) -> String {
    let (uid, gid) = owner;
    let bootstrap_json = serde_json::to_string(bootstrap).unwrap_or_default();
    let mut lines = vec![
        "#cloud-config".to_string(),
        "write_files:".to_string(),
        format!("  - path: {BOOTSTRAP_PATH}"),
        "    owner: root:root".to_string(),
        "    permissions: '0600'".to_string(),
        "    content: |".to_string(),
        format!("      {bootstrap_json}"),
    ];
    if let Some(params) = node_init {
        lines.extend([
            "  - path: /usr/local/sbin/allternit-node-init".to_string(),
            "    owner: root:root".to_string(),
            "    permissions: '0755'".to_string(),
            "    content: |".to_string(),
        ]);
        // Sha256 pin must sit *after* the shebang so the written file stays
        // executable as bash (`env ... /usr/local/sbin/allternit-node-init`).
        let mut script_lines: Vec<String> = INIT_SCRIPT.lines().map(str::to_string).collect();
        if let Some(sha256) = params.get("ALLTERNIT_BINARY_SHA256") {
            let pin = format!("# allternit sha256: {sha256}");
            let insert_at = if script_lines.first().is_some_and(|line| line.starts_with("#!")) {
                1
            } else {
                0
            };
            script_lines.insert(insert_at, pin);
        }
        for script_line in script_lines {
            lines.push(format!("      {script_line}"));
        }
    }
    lines.push("runcmd:".to_string());
    lines.push(format!(
        "  - [sh, -c, \"chown {uid}:{gid} /etc/allternit {BOOTSTRAP_PATH}; chmod 0700 /etc/allternit; chmod 0600 {BOOTSTRAP_PATH}\"]"
    ));
    if let Some(params) = node_init {
        let mut env_args = params
            .iter()
            .map(|(key, value)| format!("{key}='{value}'"))
            .collect::<Vec<_>>();
        env_args.sort();
        lines.push(format!(
            "  - env {} bash /usr/local/sbin/allternit-node-init",
            env_args.join(" ")
        ));
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// Metering (sessions table; no Stripe — ADR item 9)
// ---------------------------------------------------------------------------

/// Open a run interval for the instance (idempotent: at most one open
/// session per instance via the partial unique index).
pub async fn record_instance_started(db: &PgPool, instance_id: &str) -> Result<(), ApiError> {
    let Some(user_id) = user_id_for_instance(db, instance_id).await? else {
        return Err(ApiError::NotFound("Provisioned instance not found".to_string()));
    };
    let session_id = format!("pus_{}", Uuid::new_v4().simple());
    let opened = sqlx::query(
        r#"
        INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id, started_at)
        VALUES ($1, $2, $3, CURRENT_TIMESTAMP)
        ON CONFLICT DO NOTHING
        "#,
    )
    .bind(&session_id)
    .bind(instance_id)
    .bind(&user_id)
    .execute(db)
    .await?
    .rows_affected();
    if opened == 1 {
        crate::routes::allternit_events::emit_computer_status(db, &user_id, instance_id, "running", None, &format!("{session_id}:running")).await;
    }
    Ok(())
}

/// Close the open run interval, freezing its duration. Repeated calls are
/// no-ops — closing is idempotent per session.
pub async fn record_instance_stopped(
    db: &PgPool,
    instance_id: &str,
    reason: &str,
) -> Result<(), ApiError> {
    let closed: Vec<(String, String)> = sqlx::query_as(
        r#"
        UPDATE provisioned_instance_usage_sessions
        SET ended_at = CURRENT_TIMESTAMP,
            duration_seconds = GREATEST(
                0,
                EXTRACT(EPOCH FROM NOW())::BIGINT - EXTRACT(EPOCH FROM started_at)::BIGINT
            ),
            stop_reason = $1
        WHERE instance_id = $2 AND ended_at IS NULL
        RETURNING id, user_id
        "#,
    )
    .bind(reason)
    .bind(instance_id)
    .fetch_all(db)
    .await?;
    // Only a session that was open ends: a repeated stop emits nothing.
    for (session_id, user_id) in closed {
        crate::routes::allternit_events::emit_computer_status(db, &user_id, instance_id, "stopped", Some(reason), &format!("{session_id}:stopped")).await;
    }
    Ok(())
}

/// Total running seconds for the instance since `since`: closed intervals
/// plus the still-open one (counted to now). This is the quantity per-minute
/// desktop-style billing multiplies by the period rate.
pub async fn usage_summary(
    db: &PgPool,
    instance_id: &str,
    since: DateTime<Utc>,
) -> Result<i64, ApiError> {
    let total: i64 = sqlx::query_scalar(
        r#"
        SELECT COALESCE(SUM(
            CASE WHEN ended_at IS NULL
                THEN GREATEST(0, EXTRACT(EPOCH FROM NOW())::BIGINT - EXTRACT(EPOCH FROM started_at)::BIGINT)
                ELSE COALESCE(duration_seconds, 0)
            END
        ), 0)::BIGINT
        FROM provisioned_instance_usage_sessions
        WHERE instance_id = $1 AND started_at >= $2
        "#,
    )
    .bind(instance_id)
    .bind(since)
    .fetch_one(db)
    .await?;
    Ok(total)
}

/// Release a host allocation after error/delete (floor at zero). Logs, never
/// fails: the ledger is best effort next to the row state.
pub(crate) async fn release_host_allocation(db: &PgPool, host_id: &str, size: ComputerSize) {
    if let Err(error) = sqlx::query(
        r#"
        UPDATE provisioned_hosts
        SET cpu_cores_allocated = GREATEST(0, cpu_cores_allocated - $1),
            memory_mb_allocated = GREATEST(0, memory_mb_allocated - $2),
            disk_gb_allocated = GREATEST(0, disk_gb_allocated - $3),
            updated_at = CURRENT_TIMESTAMP
        WHERE id = $4
        "#,
    )
    .bind(size.cpu_cores as i32)
    .bind(size.memory_mb)
    .bind(size.disk_gb)
    .bind(host_id)
    .execute(db)
    .await
    {
        tracing::warn!(%host_id, %error, "failed to release provisioned host allocation");
    }
}

async fn user_id_for_instance(db: &PgPool, instance_id: &str) -> Result<Option<String>, ApiError> {
    sqlx::query_scalar("SELECT user_id FROM provisioned_instances WHERE id = $1")
        .bind(instance_id)
        .fetch_optional(db)
        .await
        .map_err(ApiError::from)
}

// ---------------------------------------------------------------------------
// Pairing bind (called from runtime_pairing::exchange_pairing)
// ---------------------------------------------------------------------------

/// Validates a one-time provisioned bootstrap token exactly like the hosted
/// lane validates its bootstrap token: the instance row must exist and be
/// live, unbound, unexpired, and the sha256 of the presented code must match
/// `pairing_code_hash`. Returns the owning user for the pre-approved pairing.
pub async fn validate_provisioned_bootstrap(
    db: &PgPool,
    instance_id: Option<&str>,
    token: Option<&str>,
) -> Result<String, ApiError> {
    use crate::routes::runtime_pairing::sha256_hex;
    let instance_id = instance_id
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::BadRequest("provisioned_instance_id is required".to_string()))?;
    let token = token
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::Unauthorized("provisioned_bootstrap_token is required".to_string()))?;

    let row: Option<(String, Option<String>, Option<DateTime<Utc>>, Option<String>, String)> =
        sqlx::query_as(
            r#"
            SELECT user_id, pairing_code_hash, pairing_expires_at, device_id, status
            FROM provisioned_instances
            WHERE id = $1 AND status != 'deleted'
            "#,
        )
        .bind(instance_id)
        .fetch_optional(db)
        .await?;
    let Some((user_id, code_hash, expires_at, device_id, status)) = row else {
        tracing::warn!(%instance_id, "provisioned bootstrap rejected: no matching instance row");
        return Err(ApiError::Unauthorized("Invalid provisioned instance".to_string()));
    };
    if !matches!(
        status.as_str(),
        "provisioning" | "running" | "stopped" | "sleeping" | "waking"
    ) {
        return Err(ApiError::Unauthorized(
            "Provisioned instance is not live".to_string(),
        ));
    }
    if device_id.is_some() {
        return Err(ApiError::Unauthorized(
            "Provisioned instance is already registered".to_string(),
        ));
    }
    let expected = code_hash.ok_or_else(|| {
        tracing::warn!(%instance_id, "provisioned bootstrap rejected: no pairing code on row");
        ApiError::Unauthorized("Provisioned instance has no pairing code".to_string())
    })?;
    if expected != sha256_hex(token.as_bytes()) {
        tracing::warn!(%instance_id, "provisioned bootstrap rejected: code hash mismatch");
        return Err(ApiError::Unauthorized(
            "Invalid provisioned bootstrap token".to_string(),
        ));
    }
    // Checked in Rust: sqlx stores DateTime<Utc> as RFC3339 text, which does
    // not compare cleanly against CURRENT_TIMESTAMP in SQL (same note as in
    // runtime_pairing::previous_credential_for_token).
    if expires_at.map(|expires| expires <= Utc::now()).unwrap_or(true) {
        return Err(ApiError::TokenExpired(
            "Provisioned pairing code expired".to_string(),
        ));
    }
    Ok(user_id)
}

/// Resolves a bare bootstrap token (the Desktop's `bootstrapToken` /
/// `X-Allternit-Bootstrap-Token`) to its provisioned instance. Expiry,
/// liveness and unbound are then checked by [`validate_provisioned_bootstrap`].
pub async fn provisioned_instance_for_bootstrap_token(
    db: &PgPool,
    token: &str,
) -> Result<String, ApiError> {
    use crate::routes::runtime_pairing::sha256_hex;
    let instance_id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM provisioned_instances WHERE pairing_code_hash = $1 AND status <> 'deleted' LIMIT 1",
    )
    .bind(sha256_hex(token.as_bytes()))
    .fetch_optional(db)
    .await?;
    instance_id.ok_or_else(|| {
        tracing::warn!("provisioned bootstrap rejected: token matches no live instance");
        ApiError::Unauthorized("Invalid bootstrap token".to_string())
    })
}

/// Transactional half of the pairing bind: claims the device slot on the
/// instance row. Runs inside `exchange_pairing`'s transaction; a second
/// exchange racing the same instance loses (`rows_affected != 1`) and the
/// whole exchange rolls back, mirroring the hosted-instance link.
pub async fn bind_device_slot(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    instance_id: &str,
    device_id: &str,
) -> Result<(), ApiError> {
    let bound = sqlx::query(
        r#"
        UPDATE provisioned_instances
        SET device_id = $1, updated_at = CURRENT_TIMESTAMP
        WHERE id = $2 AND device_id IS NULL
        "#,
    )
    .bind(device_id)
    .bind(instance_id)
    .execute(&mut **transaction)
    .await?
    .rows_affected();
    if bound != 1 {
        return Err(ApiError::Unauthorized(
            "Provisioned instance was already registered".to_string(),
        ));
    }
    Ok(())
}

/// Post-commit half of the pairing bind: consume the one-time code, flip the
/// instance to `running`, stamp metering, and open its run interval. Safe to
/// call exactly once per successful exchange.
pub async fn activate_registered_device(
    db: &PgPool,
    instance_id: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        r#"
        UPDATE provisioned_instances
        SET status = CASE WHEN status = 'provisioning' THEN 'running' ELSE status END,
            pairing_code_hash = NULL,
            pairing_expires_at = NULL,
            last_started_at = COALESCE(last_started_at, CURRENT_TIMESTAMP),
            updated_at = CURRENT_TIMESTAMP
        WHERE id = $1
        "#,
    )
    .bind(instance_id)
    .execute(db)
    .await?;
    record_instance_started(db, instance_id).await
}

// ---------------------------------------------------------------------------
// The provisioning service
// ---------------------------------------------------------------------------

/// Per-subscription provisioning lane. Owns fleet scheduling, the
/// create/start/stop/status/delete lifecycle over the per-host
/// [`ProvisionBackend`], the state machine, and metering hooks.
#[derive(Debug)]
pub struct ProvisioningService {
    db: PgPool,
    defaults: ProvisionDefaults,
    free: FreeDefaults,
    hosted: HostedDriverDefaults,
    /// Provider per class and the Orgo guards (`ALLTERNIT_COMPUTE_PROVIDER_*`).
    routing: ComputeRouting,
    /// Credit computer size, prices and retention (`ALLTERNIT_CREDIT_COMPUTER_*`).
    credit: CreditDefaults,
    /// Plan computer included hours and the overage flag (`ALLTERNIT_PLAN_OVERAGE`).
    plan_hours: PlanHoursDefaults,
    registry: Arc<dyn BackendRegistry>,
    /// Downloadable copies being prepared or ready, by export id. In memory:
    /// Incus deletes the file itself after a day, and a restart only means
    /// the owner asks for a new copy.
    exports: Mutex<HashMap<String, ExportJob>>,
}

/// Restore points an owner can keep per computer. Snapshots are copy-on-write
/// on the btrfs pool, but each one pins the blocks changed since, so the
/// count is capped.
pub const MAX_USER_SNAPSHOTS: usize = 5;
/// Owner-made snapshots carry this prefix; internal ones (the cancel
/// snapshot) are never listed, restored or deleted through the owner routes.
const USER_SNAPSHOT_PREFIX: &str = "user-";
/// Incus deletes a downloadable copy this long after it was requested.
const EXPORT_TTL_HOURS: i64 = 24;
/// A download link works this long after it is handed out.
const DOWNLOAD_LINK_MINUTES: i64 = 60;

#[derive(Debug, Clone)]
struct ExportJob {
    id: String,
    instance_id: String,
    user_id: String,
    incus_name: String,
    backup: String,
    operation: String,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    failed: Option<String>,
    download_token: Option<(String, DateTime<Utc>)>,
}

/// What the owner sees about a downloadable copy.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportView {
    pub id: String,
    /// `preparing`, `ready` or `failed`.
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Path (relative to the API origin) that streams the file without a
    /// session header, so a plain link or `<a download>` works. Present only
    /// when ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_expires_at: Option<DateTime<Utc>>,
}

/// A finished copy, resolved from a download token.
pub struct ExportDownload {
    pub response: reqwest::Response,
    pub file_name: String,
}

fn snapshot_capable(status: &str) -> bool {
    matches!(status, "running" | "stopped" | "sleeping")
}

fn random_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

impl ProvisioningService {
    pub fn new(db: PgPool) -> Self {
        Self::with_registry(db, Arc::new(IncusBackendRegistry::default()))
    }

    pub fn with_registry(db: PgPool, registry: Arc<dyn BackendRegistry>) -> Self {
        Self {
            db,
            defaults: ProvisionDefaults::from_env(),
            free: FreeDefaults::from_env(),
            hosted: HostedDriverDefaults::from_env(),
            routing: ComputeRouting::from_env(),
            credit: CreditDefaults::from_env(),
            plan_hours: PlanHoursDefaults::from_env(),
            registry,
            exports: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    fn with_defaults(mut self, defaults: ProvisionDefaults) -> Self {
        self.defaults = defaults;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_free_defaults(mut self, free: FreeDefaults) -> Self {
        self.free = free;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_routing(mut self, routing: ComputeRouting) -> Self {
        self.routing = routing;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_credit_defaults(mut self, credit: CreditDefaults) -> Self {
        self.credit = credit;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_plan_hours_defaults(mut self, plan_hours: PlanHoursDefaults) -> Self {
        self.plan_hours = plan_hours;
        self
    }

    /// The credit computer settings (size, prices, minimum start, retention).
    pub fn credit_defaults(&self) -> &CreditDefaults {
        &self.credit
    }

    /// The free-computer settings (sizes, idle window, limits).
    pub fn free_defaults(&self) -> &FreeDefaults {
        &self.free
    }

    /// Base size for the subscription's plan (`plan_tiers.computer_base_*`,
    /// keyed by `billing_subscriptions.plan_id`), falling back to the env
    /// defaults when the plan has no sizing row (or the lookup fails).
    pub async fn plan_size(&self, subscription_id: Option<&str>) -> (Option<String>, ComputerSize) {
        let fallback = ComputerSize {
            cpu_cores: self.defaults.cpu_cores,
            memory_mb: self.defaults.memory_mb,
            disk_gb: self.defaults.disk_gb,
        };
        let Some(subscription_id) = subscription_id else {
            return (None, fallback);
        };
        type PlanSizeRow = (Option<String>, Option<i32>, Option<i64>, Option<i64>);
        let row: Result<Option<PlanSizeRow>, _> =
            sqlx::query_as(
                r#"
                SELECT b.plan_id, p.computer_base_vcpu, p.computer_base_memory_mb,
                       p.computer_base_disk_gb
                FROM billing_subscriptions b
                LEFT JOIN plan_tiers p ON p.id = b.plan_id
                WHERE b.stripe_subscription_id = $1
                "#,
            )
            .bind(subscription_id)
            .fetch_optional(&self.db)
            .await;
        match row {
            Ok(Some((plan_id, Some(cpu), Some(memory_mb), Some(disk_gb)))) => (
                plan_id,
                ComputerSize {
                    cpu_cores: i64::from(cpu),
                    memory_mb,
                    disk_gb,
                },
            ),
            Ok(Some((plan_id, ..))) => {
                tracing::warn!(?plan_id, %subscription_id, "plan has no computer sizing; using env defaults");
                (plan_id, fallback)
            }
            Ok(None) => (None, fallback),
            Err(error) => {
                tracing::warn!(%subscription_id, %error, "plan sizing lookup failed; using env defaults");
                (None, fallback)
            }
        }
    }

    /// Ensure the cloud computer for `(user_id, subscription_id)` exists.
    /// Idempotent — Stripe redelivers, so every repeat returns the same
    /// instance instead of an error or a duplicate:
    ///
    /// 1. a live row for this subscription is returned as-is (a `suspended`
    ///    one is resumed: the subscription came back within 30 days);
    /// 2. failed attempts for this subscription are torn down first;
    /// 3. a re-subscribe resumes the user's suspended computer from an
    ///    earlier subscription, or restores the newest unexpired cancel
    ///    snapshot onto its host;
    /// 4. otherwise a fresh plan-sized container is created on the best-free
    ///    host. Backend failures leave the row in `error`, capacity released.
    pub async fn create(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
    ) -> Result<InstanceView, ApiError> {
        self.create_placed(user_id, subscription_id, &CloudPlacement::default())
            .await
    }

    /// [`Self::create`] with a city and/or starter template (Orgo only).
    pub async fn create_placed(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        placement: &CloudPlacement,
    ) -> Result<InstanceView, ApiError> {
        let view = self
            .create_tier_placed(user_id, subscription_id, TIER_PAID, placement)
            .await?;
        // Upgrade path (decision 16): the paid computer replaces the
        // account's free one, which is kept sleeping until it is deleted.
        if let Err(error) = self.retire_free_on_upgrade(user_id, &view.id).await {
            tracing::warn!(%user_id, %error, "upgrade: free computer not marked replaced; next create retries");
        }
        Ok(view)
    }

    /// Shared create for every tier. `tier` is [`TIER_PAID`] (per
    /// subscription, plan-sized, always on, cancel snapshot), [`TIER_CREDIT`]
    /// or [`TIER_FREE`] (one per account, same image, small, sleeps, no snapshots).
    ///
    /// Capacity fallback: when the class is routed to Orgo and Orgo has no
    /// room (Orgo's own `insufficient_memory`, the running cap, the daily
    /// budget or the orgo:// host ledger: every [`orgo::CLOUD_POOL_FULL`]
    /// refusal), the computer is placed on the standby (Incus) pool instead,
    /// under that pool's usual admission (host ledger, memory admission and
    /// idle sleep for free computers). Only when standby has no room either
    /// does the caller get the `computer_capacity` 503. A wake never moves a
    /// computer: its disk lives on the provider that made it.
    pub(crate) async fn create_tier(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        tier: &str,
    ) -> Result<InstanceView, ApiError> {
        self.create_tier_placed(user_id, subscription_id, tier, &CloudPlacement::default())
            .await
    }

    /// [`Self::create_tier`] with a placement. A computer asked for a city or
    /// template never falls back to the standby pool (which has neither).
    pub(crate) async fn create_tier_placed(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        tier: &str,
        placement: &CloudPlacement,
    ) -> Result<InstanceView, ApiError> {
        let class = ComputeClass::for_owner(user_id, tier);
        let routed_to_orgo = self.routing.provider_for(class) == ComputeProvider::Orgo;
        match self
            .create_tier_on(user_id, subscription_id, tier, false, placement)
            .await
        {
            Err(ApiError::ServiceUnavailable(message))
                if routed_to_orgo
                    && placement.is_empty()
                    && message.starts_with(orgo::CLOUD_POOL_FULL) =>
            {
                tracing::warn!(%user_id, ?class, "orgo at capacity; placing the computer on the standby pool");
                match self
                    .create_tier_on(user_id, subscription_id, tier, true, &CloudPlacement::default())
                    .await
                {
                    Ok(view) => Ok(view),
                    Err(fallback) => {
                        tracing::warn!(%user_id, ?class, error = %fallback, "standby pool has no room either");
                        Err(ApiError::ServiceUnavailable(message))
                    }
                }
            }
            other => other,
        }
    }

    /// One placement attempt of [`Self::create_tier`]. `standby_only` skips
    /// Orgo routing and places on the Incus (standby) hosts.
    async fn create_tier_on(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        tier: &str,
        standby_only: bool,
        placement: &CloudPlacement,
    ) -> Result<InstanceView, ApiError> {
        let free = tier == TIER_FREE;
        // Developer computers (the hosted driver) ride the free lane with
        // their own image, size and pool cap.
        let hosted = free && is_hosted_driver_owner(user_id);
        let platform = free && free::is_platform_runtime_owner(user_id);
        let assignment = crate::routes::account_cloud_target::managed(user_id)?;
        if let Some(row) = self.live_row_for(user_id, subscription_id, tier).await? {
            if assignment.is_some_and(|pin| tier != TIER_PAID || pin != row.id.as_str()) {
                return Err(ApiError::Forbidden("Use the assigned managed computer.".into()));
            }
            if row.status == "suspended" {
                if let Some(view) = self.resume(row, subscription_id).await? {
                    return Ok(view);
                }
            } else if !free && subscription_id.is_some() {
                // Same subscription, maybe a new plan (changed in the Stripe
                // billing portal): bring the computer to the plan's size.
                return self.resize_to_plan(row, subscription_id).await;
            } else {
                return Ok(self.view_of(row).await);
            }
        }
        if assignment.is_some() {
            return Err(ApiError::Forbidden("Managed computer requires operator recovery.".into()));
        }
        let class = ComputeClass::for_owner(user_id, tier);
        let want_orgo = !standby_only && self.routing.provider_for(class) == ComputeProvider::Orgo;
        if !placement.is_empty() && !want_orgo {
            return Err(ApiError::BadRequest(format!(
                "{LOCATION_NOT_AVAILABLE}: a location or template needs an Orgo cloud computer"
            )));
        }
        // A first boot that failed on Orgo minutes ago: wait before buying
        // another computer (a bad .deb URL would otherwise buy one per call).
        if want_orgo && self.orgo_first_boot_backoff(user_id, tier).await? {
            return Err(ApiError::ServiceUnavailable(
                "This cloud computer's setup failed a few minutes ago; it is retried shortly".to_string(),
            ));
        }
        self.retire_failed_attempts(user_id, subscription_id, tier).await?;

        if !free && subscription_id.is_some() {
            let suspended = sqlx::query_as::<_, InstanceRow>(&format!(
                "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
                 WHERE user_id = $1 AND tier = 'paid' AND status = 'suspended' ORDER BY cancelled_at DESC NULLS LAST LIMIT 1"
            ))
            .bind(user_id)
            .fetch_optional(&self.db)
            .await?;
            if let Some(row) = suspended {
                if let Some(view) = self.resume(row, subscription_id).await? {
                    return Ok(view);
                }
            }
        }

        let (plan_id, size) = if tier == TIER_CREDIT {
            (None, self.credit.size())
        } else if free {
            let size = if hosted {
                self.hosted.size()
            } else if platform {
                free::platform_runtime_spec(&self.free).1
            } else {
                self.free.size()
            };
            (None, size)
        } else {
            self.plan_size(subscription_id).await
        };
        let allocation = allocation_for(tier, size);
        // Free and credit computers never restore from (or get) a cancel
        // snapshot: only paid computers take one.
        let restore: Option<(String, String, String)> = if tier != TIER_PAID {
            None
        } else {
            sqlx::query_as(
            r#"
            SELECT id, host_id, snapshot_image FROM provisioned_instances
            WHERE user_id = $1 AND tier = 'paid' AND status = 'deleted' AND host_id IS NOT NULL
              AND snapshot_image IS NOT NULL AND snapshot_deleted_at IS NULL
              AND snapshot_expires_at > $2
            ORDER BY cancelled_at DESC NULLS LAST
            LIMIT 1
            "#,
        )
        .bind(user_id)
        .bind(Utc::now())
        .fetch_optional(&self.db)
        .await?
        };

        let instance_id = format!("pi_{}", Uuid::new_v4().simple());
        let incus_name = if free {
            free_incus_name_for(user_id)
        } else if tier == TIER_CREDIT {
            credit_incus_name_for(user_id)
        } else {
            incus_name_for(user_id, subscription_id)
        };
        let pairing_code = crate::routes::runtime_pairing::random_secret(24);
        let pairing_code_hash = crate::routes::runtime_pairing::sha256_hex(pairing_code.as_bytes());
        let pairing_expires_at = Utc::now() + self.defaults.pairing_ttl;

        // 1. Allocate a host (best-free bin-pack under row locks). A restore
        //    is pinned to the host holding its snapshot image.
        if free && !want_orgo {
            self.make_room_for_new_free(user_id, size.memory_mb).await?;
        }
        let mut transaction = self.db.begin().await?;
        let host_rows = sqlx::query_as::<_, HostCapacityRow>(
            r#"
            SELECT id, enabled, cpu_cores_total, memory_mb_total, disk_gb_total,
                   cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated, incus_endpoint
            FROM provisioned_hosts
            WHERE enabled = TRUE
            ORDER BY id
            FOR UPDATE
            "#,
        )
        .fetch_all(&mut *transaction)
        .await?;
        // A new free computer starts awake: only hosts under the awake cap.
        let full_hosts: Vec<String> = if free {
            sqlx::query_scalar(
                r#"
                SELECT host_id FROM provisioned_instances
                WHERE tier = 'free' AND host_id IS NOT NULL
                  AND status IN ('provisioning', 'running', 'waking')
                GROUP BY host_id HAVING COUNT(*) >= $1
                "#,
            )
            .bind(self.free.max_awake_per_host)
            .fetch_all(&mut *transaction)
            .await?
        } else {
            Vec::new()
        };
        if hosted && free::hosted_awake(&mut *transaction).await? >= self.hosted.max_running {
            transaction.rollback().await?;
            return Err(self.hosted.full_error());
        }
        // Orgo hosts take exactly the classes routed to Orgo. A restore stays
        // on the Incus host that holds its snapshot image.
        let orgo_hosts: Vec<String> = host_rows
            .iter()
            .filter(|host| is_orgo_endpoint(&host.incus_endpoint))
            .map(|host| host.id.clone())
            .collect();
        // Awake free computers also need host memory (paid ones reserve
        // theirs). Orgo computers use no host memory: the Orgo guards apply.
        let mut memory_blocked: Vec<String> = Vec::new();
        if free && !want_orgo {
            for host in &host_rows {
                if orgo_hosts.contains(&host.id) {
                    continue;
                }
                if !free::host_memory_fits(&mut *transaction, &host.id, size.memory_mb).await? {
                    memory_blocked.push(host.id.clone());
                }
            }
        }
        let hosts: Vec<HostCapacity> = host_rows
            .into_iter()
            .map(HostCapacityRow::into_capacity)
            .filter(|host| match &restore {
                Some((_, snapshot_host, _)) => &host.id == snapshot_host,
                None => orgo_hosts.contains(&host.id) == want_orgo,
            })
            // The per-host awake cap is an Incus limit; Orgo has its own.
            .filter(|host| !full_hosts.contains(&host.id) || orgo_hosts.contains(&host.id))
            .filter(|host| !memory_blocked.contains(&host.id))
            // Outside-developer computers (the hosted driver) get their own pool.
            .filter(|host| host_in_pool(&host.id, is_hosted_driver_owner(user_id)))
            .collect();
        let Some(host_id) =
            select_host(&hosts, allocation.cpu_cores, allocation.memory_mb, allocation.disk_gb)
        else {
            transaction.rollback().await?;
            if free && !memory_blocked.is_empty() {
                return Err(free::memory_full_error());
            }
            if want_orgo && restore.is_none() {
                if orgo_hosts.is_empty() {
                    return Err(ApiError::ServiceUnavailable(format!(
                        "No enabled orgo:// host is registered for {class:?} computers"
                    )));
                }
                // The Orgo host's ledger is the pool size: full = capacity.
                return Err(orgo::cloud_capacity_error());
            }
            return Err(ApiError::ServiceUnavailable(match &restore {
                Some((_, snapshot_host, _)) => format!(
                    "Fleet host {snapshot_host} holding this account's snapshot has no capacity"
                ),
                None if free => "No fleet host has room for another awake free computer; retry later".to_string(),
                None => "No provisioned fleet host has capacity for this instance".to_string(),
            }));
        };
        if orgo_hosts.contains(&host_id) {
            if let Err(error) = orgo::orgo_admits(&mut *transaction, &self.routing, class).await {
                transaction.rollback().await?;
                return Err(error);
            }
        }
        sqlx::query(
            r#"
            UPDATE provisioned_hosts
            SET cpu_cores_allocated = cpu_cores_allocated + $1,
                memory_mb_allocated = memory_mb_allocated + $2,
                disk_gb_allocated = disk_gb_allocated + $3,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = $4
            "#,
        )
        .bind(allocation.cpu_cores as i32)
        .bind(allocation.memory_mb)
        .bind(allocation.disk_gb)
        .bind(&host_id)
        .execute(&mut *transaction)
        .await?;
        let inserted = sqlx::query(
            r#"
            INSERT INTO provisioned_instances (
                id, user_id, subscription_id, host_id, incus_name, status,
                pairing_code_hash, pairing_expires_at,
                cpu_cores, memory_mb, disk_gb, plan_id, restored_from, tier,
                last_activity_at, last_owner_activity_at, location, template
            ) VALUES ($1, $2, $3, $4, $5, 'provisioning', $6, $7, $8, $9, $10, $11, $12, $13,
                      CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, $14, $15)
            "#,
        )
        .bind(&instance_id)
        .bind(user_id)
        .bind(subscription_id)
        .bind(&host_id)
        .bind(&incus_name)
        .bind(&pairing_code_hash)
        .bind(pairing_expires_at)
        .bind(size.cpu_cores as i32)
        .bind(size.memory_mb)
        .bind(size.disk_gb)
        .bind(plan_id.as_deref())
        .bind(restore.as_ref().map(|(id, _, _)| id.as_str()))
        .bind(tier)
        .bind(placement.location.as_deref())
        .bind(placement.template.as_deref())
        .execute(&mut *transaction)
        .await;
        if let Err(error) = inserted {
            // A concurrent delivery for the same subscription won the
            // one-live-per-subscription index: return its instance.
            let unique_violation = error
                .as_database_error()
                .and_then(|db_error| db_error.code())
                .is_some_and(|code| code == "23505");
            transaction.rollback().await?;
            if unique_violation {
                if let Some(row) = self.live_row_for(user_id, subscription_id, tier).await? {
                    return Ok(self.view_of(row).await);
                }
            }
            return Err(error.into());
        }
        transaction.commit().await?;

        // 2. Drive the backend. On failure: error status + release the slot.
        let image = match &restore {
            Some((_, _, alias)) => alias.clone(),
            None if hosted => self.hosted.image.clone(),
            None if platform => free::platform_runtime_spec(&self.free).0,
            None if free => self.free.image.clone(),
            None => self.defaults.image.clone(),
        };
        let cpu = if hosted {
            CpuShare { allowance: None, priority: self.hosted.cpu_priority }
        } else if free {
            CpuShare {
                allowance: self.free.cpu_allowance.clone(),
                priority: self.free.cpu_priority,
            }
        } else {
            CpuShare::default()
        };
        let bootstrap = BootstrapContract {
            api: self.defaults.api_base.clone(),
            token: pairing_code.clone(),
            instance_id: instance_id.clone(),
            user_id: user_id.to_string(),
            expires_at: pairing_expires_at.to_rfc3339(),
        };
        let result = self
            .drive_create(
                &instance_id,
                &host_id,
                &incus_name,
                &image,
                size,
                allocation,
                class,
                cpu,
                &bootstrap,
                placement,
            )
            .await;
        if let Err(error) = result {
            if is_region_unavailable(&error) {
                // Orgo made nothing: drop the row instead of leaving an
                // `error` computer the user never got.
                tracing::info!(%instance_id, "asked city is full; create undone");
                sqlx::query("DELETE FROM provisioned_instances WHERE id = $1 AND device_id IS NULL")
                    .bind(&instance_id)
                    .execute(&self.db)
                    .await?;
                self.release_allocation(&host_id, allocation).await;
                return Err(error);
            }
            tracing::warn!(%instance_id, %error, "provisioned instance create failed; marking error");
            let message = format!("{error}");
            sqlx::query(
                "UPDATE provisioned_instances SET status = 'error', error_message = $1, updated_at = CURRENT_TIMESTAMP WHERE id = $2",
            )
            .bind(&message)
            .bind(&instance_id)
            .execute(&self.db)
            .await?;
            self.release_allocation(&host_id, allocation).await;
            return Err(error);
        }

        self.get_for_user(&instance_id, user_id).await
    }

    /// The live (non-terminal, non-error) row for `(user, subscription)` of
    /// the given tier. A replaced free computer (kept sleeping after an
    /// upgrade) no longer counts as the account's live free computer.
    /// Plan change on a live paid computer: apply the plan's CPU, memory
    /// and disk. Growth must fit in its host's free capacity; when it does
    /// not, the computer keeps its size and a later delivery retries. The
    /// disk never shrinks (a root volume can't be shrunk safely), so a
    /// downgrade keeps the larger disk. A computer still being created is
    /// left alone.
    async fn resize_to_plan(
        &self,
        row: InstanceRow,
        subscription_id: Option<&str>,
    ) -> Result<InstanceView, ApiError> {
        if !matches!(row.status.as_str(), "running" | "stopped") {
            return Ok(self.view_of(row).await);
        }
        let (plan_id, plan) = self.plan_size(subscription_id).await;
        let current = row.size();
        let target = ComputerSize {
            disk_gb: plan.disk_gb.max(current.disk_gb),
            ..plan
        };
        if target == current {
            if plan_id.is_some() && plan_id != row.plan_id {
                sqlx::query(
                    "UPDATE provisioned_instances SET plan_id = $2, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
                )
                .bind(&row.id)
                .bind(&plan_id)
                .execute(&self.db)
                .await?;
            }
            return self.get_for_user(&row.id, &row.user_id).await;
        }
        let Some(host_id) = row.host_id.clone() else {
            return Ok(self.view_of(row).await);
        };
        let delta = ComputerSize {
            cpu_cores: target.cpu_cores - current.cpu_cores,
            memory_mb: target.memory_mb - current.memory_mb,
            disk_gb: target.disk_gb - current.disk_gb,
        };
        let reserved = sqlx::query(
            r#"
            UPDATE provisioned_hosts
            SET cpu_cores_allocated = GREATEST(0, cpu_cores_allocated + $1),
                memory_mb_allocated = GREATEST(0, memory_mb_allocated + $2),
                disk_gb_allocated = GREATEST(0, disk_gb_allocated + $3),
                updated_at = CURRENT_TIMESTAMP
            WHERE id = $4
              AND ($1 <= 0 OR cpu_cores_allocated + $1 <= cpu_cores_total)
              AND ($2 <= 0 OR memory_mb_allocated + $2 <= memory_mb_total)
              AND ($3 <= 0 OR disk_gb_allocated + $3 <= disk_gb_total)
            "#,
        )
        .bind(delta.cpu_cores as i32)
        .bind(delta.memory_mb)
        .bind(delta.disk_gb)
        .bind(&host_id)
        .execute(&self.db)
        .await?;
        if reserved.rows_affected() == 0 {
            tracing::warn!(
                instance_id = %row.id, %host_id, ?plan_id, ?current, ?target,
                "plan change: host has no room to resize this computer; keeping its size"
            );
            crate::services::ops_alert::send_once(
                &format!("resize:{}:{}", row.id, plan_id.as_deref().unwrap_or("?")),
                format!(
                    "Cloud computer upgrade waiting for room: {} on {host_id}",
                    plan_id.as_deref().unwrap_or("new plan")
                ),
                format!(
                    "A customer changed plans but their server has no room to resize their cloud computer.\n\n\
                     User: {}\nInstance: {} ({})\nPlan: {}\nNow: {} vCPU / {} MB / {} GB\nNeeds: {} vCPU / {} MB / {} GB\n\n\
                     They are billed for the new plan. Free room on {host_id} or move the computer to a bigger server.",
                    row.user_id, row.id, row.incus_name, plan_id.as_deref().unwrap_or("?"),
                    current.cpu_cores, current.memory_mb, current.disk_gb,
                    target.cpu_cores, target.memory_mb, target.disk_gb,
                ),
            );
            return Ok(self.view_of(row).await);
        }
        let backend = self.backend_for_row(&row).await?;
        if let Err(error) = backend
            .resize(&row.incus_name, target, &self.defaults.storage_pool)
            .await
        {
            // Undo the reservation; the computer is unchanged.
            self.release_allocation(&host_id, delta).await;
            return Err(error.to_api_error());
        }
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET cpu_cores = $2, memory_mb = $3, disk_gb = $4,
                plan_id = COALESCE($5, plan_id), updated_at = CURRENT_TIMESTAMP
            WHERE id = $1
            "#,
        )
        .bind(&row.id)
        .bind(target.cpu_cores as i32)
        .bind(target.memory_mb)
        .bind(target.disk_gb)
        .bind(&plan_id)
        .execute(&self.db)
        .await?;
        tracing::info!(
            instance_id = %row.id, ?plan_id, ?current, ?target,
            "plan change: cloud computer resized"
        );
        self.get_for_user(&row.id, &row.user_id).await
    }

    async fn live_row_for(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        tier: &str,
    ) -> Result<Option<InstanceRow>, ApiError> {
        Ok(sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE user_id = $1 AND subscription_id IS NOT DISTINCT FROM $2 AND tier = $3 \
               AND status IN ('provisioning', 'running', 'stopped', 'sleeping', 'waking', 'suspended') \
               AND replaced_by IS NULL \
             ORDER BY created_at DESC LIMIT 1"
        ))
        .bind(user_id)
        .bind(subscription_id)
        .bind(tier)
        .fetch_optional(&self.db)
        .await?)
    }

    /// Tear down `error` rows for `(user, subscription)` so the
    /// deterministic name is free for a fresh attempt. A host that cannot
    /// confirm the delete keeps the row (and fails this create) rather than
    /// risking a name collision with a half-created container.
    async fn retire_failed_attempts(
        &self,
        user_id: &str,
        subscription_id: Option<&str>,
        tier: &str,
    ) -> Result<(), ApiError> {
        let rows = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE user_id = $1 AND subscription_id IS NOT DISTINCT FROM $2 AND tier = $3 AND status = 'error'"
        ))
        .bind(user_id)
        .bind(subscription_id)
        .bind(tier)
        .fetch_all(&self.db)
        .await?;
        for row in rows {
            if row.host_id.is_some() {
                let backend = self.backend_for_row(&row).await?;
                match backend.delete(&row.incus_name).await {
                    Ok(()) | Err(ProvisionError::NotFound(_)) => {}
                    Err(error) => return Err(error.to_api_error()),
                }
            }
            sqlx::query(
                "UPDATE provisioned_instances SET status = 'deleted', deleted_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
            )
            .bind(&row.id)
            .execute(&self.db)
            .await?;
            if let Some(device_id) = &row.device_id {
                revoke_device(&self.db, device_id).await?;
            }
        }
        Ok(())
    }

    /// Bring a suspended (cancelled < 30 days ago) computer back for a new or
    /// reactivated subscription: start it, re-bind the subscription, clear
    /// the pending deletion, and drop the now-stale cancel snapshot. Returns
    /// `None` when the container is gone, so the caller falls through to a
    /// restore/fresh create.
    async fn resume(
        &self,
        row: InstanceRow,
        subscription_id: Option<&str>,
    ) -> Result<Option<InstanceView>, ApiError> {
        let backend = self.backend_for_row(&row).await?;
        match backend.start(&row.incus_name).await {
            Ok(()) => {}
            Err(ProvisionError::NotFound(_)) => {
                self.mark_missing(&row).await?;
                return Ok(None);
            }
            Err(error) => return Err(error.to_api_error()),
        }
        if let Some(alias) = &row.snapshot_image {
            if let Err(error) = backend.delete_image(alias).await {
                tracing::warn!(id = %row.id, %error, "resume: stale cancel snapshot not deleted; lifecycle sweep expires it");
            } else {
                sqlx::query(
                    "UPDATE provisioned_instances SET snapshot_image = NULL, snapshot_expires_at = NULL WHERE id = $1",
                )
                .bind(&row.id)
                .execute(&self.db)
                .await?;
            }
        }
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET status = CASE WHEN device_id IS NULL THEN 'provisioning' ELSE 'running' END,
                subscription_id = COALESCE($2, subscription_id),
                cancelled_at = NULL, delete_after = NULL, error_message = NULL,
                last_started_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP
            WHERE id = $1 AND status = 'suspended'
            "#,
        )
        .bind(&row.id)
        .bind(subscription_id)
        .execute(&self.db)
        .await?;
        if row.device_id.is_some() {
            record_instance_started(&self.db, &row.id).await?;
        }
        tracing::info!(id = %row.id, "suspended cloud computer resumed");
        Ok(Some(self.get_for_user(&row.id, &row.user_id).await?))
    }

    #[allow(clippy::too_many_arguments)]
    async fn drive_create(
        &self,
        instance_id: &str,
        host_id: &str,
        incus_name: &str,
        image: &str,
        size: ComputerSize,
        allocation: ComputerSize,
        class: ComputeClass,
        cpu: CpuShare,
        bootstrap: &BootstrapContract,
        placement: &CloudPlacement,
    ) -> Result<(), ApiError> {
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT incus_endpoint, region FROM provisioned_hosts WHERE id = $1",
        )
        .bind(host_id)
        .fetch_optional(&self.db)
        .await?;
        let Some((endpoint, _region)) = row else {
            return Err(ApiError::ServiceUnavailable(format!(
                "Fleet host {host_id} disappeared between allocation and create"
            )));
        };
        let endpoint = endpoint.trim_end_matches('/');
        let backend = self.registry.backend(host_id, endpoint).await?;

        // Legacy P2 lane only (init.sh installs allternit-api and pairs it
        // with the same one-time code); off by default — see `node_init`.
        let node_init = self.defaults.node_init.then(|| {
            let mut params: HashMap<String, String> = HashMap::new();
            params.insert(
                "ALLTERNIT_PROVISIONED_INSTANCE_ID".to_string(),
                instance_id.to_string(),
            );
            params.insert("ALLTERNIT_PAIRING_CODE".to_string(), bootstrap.token.clone());
            params.insert(
                "ALLTERNIT_CLOUD_API_BASE".to_string(),
                self.defaults.api_base.clone(),
            );
            params.insert("ALLTERNIT_CLOUD_JWKS_URL".to_string(), self.defaults.jwks_url.clone());
            params.insert(
                "ALLTERNIT_NODE_RELEASE_URL".to_string(),
                self.defaults.release_url.clone(),
            );
            if let Some(sha256) = &self.defaults.binary_sha256 {
                params.insert("ALLTERNIT_BINARY_SHA256".to_string(), sha256.clone());
            }
            params.insert(
                "ALLTERNIT_NODE_DATA_DIR".to_string(),
                "/var/lib/allternit-node".to_string(),
            );
            params
        });

        let spec = ProvisionSpec {
            name: incus_name.to_string(),
            image: format!("local:{image}"),
            cpu_cores: size.cpu_cores,
            cpu_allowance: cpu.allowance,
            cpu_priority: cpu.priority,
            memory_mb: size.memory_mb,
            disk_gb: size.disk_gb,
            profiles: profiles_for_instance(&self.defaults.profiles, incus_name),
            storage_pool: self.defaults.storage_pool.clone(),
            user_data: build_user_data(
                bootstrap,
                (self.defaults.desktop_uid, self.defaults.desktop_gid),
                node_init.as_ref(),
            ),
            // The Orgo Idempotency-Key: the instance id, or a fresh key when
            // the same row gets a second computer (rebuild).
            instance_id: placement
                .idempotency_key
                .clone()
                .unwrap_or_else(|| instance_id.to_string()),
            class,
            region: placement.location.clone(),
            template: placement.template.clone(),
        };
        backend.create(&spec).await.map_err(|error| error.to_api_error())?;
        let files = vec![InstanceFile {
            path: BOOTSTRAP_PATH.to_string(),
            content: serde_json::to_vec(bootstrap).unwrap_or_default(),
            uid: self.defaults.desktop_uid,
            gid: self.defaults.desktop_gid,
            mode: "0600".to_string(),
        }];
        if backend.provisions_in_background() {
            // Minutes of setup (Orgo): the row stays `provisioning`, the
            // runtime pairing moves it on; a failure marks it `error`.
            let db = self.db.clone();
            let instance_id = instance_id.to_string();
            let host_id = host_id.to_string();
            let name = incus_name.to_string();
            // Only an erase or a move gives a row a second computer.
            let after_erase = placement.idempotency_key.is_some();
            tokio::spawn(async move {
                match backend.first_boot(&name, &files).await {
                    Ok(()) => tracing::info!(%instance_id, %name, "cloud computer first boot finished"),
                    Err(error) => {
                        // Stop it so a broken computer does not bill at the running rate.
                        if let Err(stop_error) = backend.stop(&name).await {
                            tracing::warn!(%instance_id, %stop_error, "failed computer not stopped");
                        }
                        orgo::fail_background_create(&db, &instance_id, &host_id, &name, allocation, after_erase, &error.to_string())
                            .await;
                    }
                }
            });
            return Ok(());
        }
        backend
            .first_boot(incus_name, &files)
            .await
            .map_err(|error| error.to_api_error())
    }

    /// Release a host allocation after error/delete (floor at zero).
    async fn release_allocation(&self, host_id: &str, size: ComputerSize) {
        release_host_allocation(&self.db, host_id, size).await;
    }

    /// Reconcile/resume found no container: the row becomes `error` with a
    /// "missing" message (never a "running" ghost), metering closes, the
    /// allocation is released and the bound device revoked. A row whose
    /// cancel snapshot exists is retired as `deleted` instead, so the
    /// snapshot stays restorable.
    async fn mark_missing(&self, row: &InstanceRow) -> Result<(), ApiError> {
        if row.status == "suspended" && row.snapshot_image.is_some() {
            sqlx::query(
                "UPDATE provisioned_instances SET status = 'deleted', deleted_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
            )
            .bind(&row.id)
            .execute(&self.db)
            .await?;
        } else {
            // An erase or a move deletes the computer on purpose: its claimed
            // row is not missing, whatever `row` (read earlier) says.
            let marked = sqlx::query(
                "UPDATE provisioned_instances SET status = 'error', error_message = $1, updated_at = CURRENT_TIMESTAMP \
                 WHERE id = $2 AND status <> 'deleted' \
                   AND (status = 'suspended' OR NOT (COALESCE(error_message, '') LIKE ANY($3)))",
            )
            .bind(format!(
                "missing: computer {} not found on host {}",
                row.incus_name,
                row.host_id.as_deref().unwrap_or("?")
            ))
            .bind(&row.id)
            .bind(orgo::claim_patterns())
            .execute(&self.db)
            .await?;
            if marked.rows_affected() == 0 {
                return Ok(());
            }
        }
        record_instance_stopped(&self.db, &row.id, "backend_removed").await?;
        if let Some(host_id) = &row.host_id {
            self.release_allocation(host_id, row.allocation()).await;
        }
        if let Some(device_id) = &row.device_id {
            revoke_device(&self.db, device_id).await?;
        }
        tracing::warn!(id = %row.id, incus_name = %row.incus_name, "provisioned instance missing on its host");
        Ok(())
    }

    /// Cancel (plan B2): stop the computer at once, mark it `suspended` with
    /// deletion scheduled 30 days out, close metering, and take the disk
    /// snapshot image (kept 6 months). Idempotent: a repeat finds the row
    /// suspended and only retries a missing snapshot. Returns `None` when the
    /// subscription has no computer.
    pub async fn suspend_for_subscription(
        &self,
        user_id: &str,
        subscription_id: &str,
        reason: SuspendReason,
    ) -> Result<Option<InstanceView>, ApiError> {
        let Some(row) = self.live_row_for(user_id, Some(subscription_id), TIER_PAID).await? else {
            return Ok(None);
        };
        let cancelled = reason == SuspendReason::Cancelled;
        // Suspended for an unpaid renewal, now finally cancelled: start the
        // deletion clock; the snapshot is taken below.
        if row.status == "suspended" && cancelled && row.cancelled_at.is_none() {
            let now = Utc::now();
            sqlx::query(
                "UPDATE provisioned_instances SET cancelled_at = $2, delete_after = $3, updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND status = 'suspended'",
            )
            .bind(&row.id)
            .bind(now)
            .bind(now + Duration::days(CANCEL_DELETE_AFTER_DAYS))
            .execute(&self.db)
            .await?;
            tracing::info!(id = %row.id, "unpaid cloud computer cancelled; deletion scheduled");
        }
        if row.status != "suspended" {
            let backend = self.backend_for_row(&row).await?;
            match backend.status(&row.incus_name).await {
                Ok(BackendStatus::NotFound) => {
                    self.mark_missing(&row).await?;
                    return Ok(Some(self.get_for_user(&row.id, user_id).await?));
                }
                Ok(BackendStatus::Stopped) => {}
                _ => match backend.stop(&row.incus_name).await {
                    Ok(()) => {}
                    Err(ProvisionError::NotFound(_)) => {
                        self.mark_missing(&row).await?;
                        return Ok(Some(self.get_for_user(&row.id, user_id).await?));
                    }
                    Err(error) => return Err(error.to_api_error()),
                },
            }
            let now = Utc::now();
            // Unpaid (Eoj 2026-10-01): stopped and kept, no deletion date and
            // no snapshot; paying resumes it, a final cancel schedules both.
            sqlx::query(
                r#"
                UPDATE provisioned_instances
                SET status = 'suspended', cancelled_at = $2, delete_after = $3,
                    last_stopped_at = $4, updated_at = CURRENT_TIMESTAMP
                WHERE id = $1 AND status IN ('provisioning', 'running', 'stopped')
                "#,
            )
            .bind(&row.id)
            .bind(cancelled.then_some(now))
            .bind(cancelled.then(|| now + Duration::days(CANCEL_DELETE_AFTER_DAYS)))
            .bind(now)
            .execute(&self.db)
            .await?;
            record_instance_stopped(&self.db, &row.id, reason.stop_reason()).await?;
            tracing::info!(id = %row.id, reason = reason.stop_reason(), "cloud computer suspended");
        }
        let row = self.fetch_row(&row.id, None).await?;
        if cancelled && row.snapshot_image.is_none() {
            if let Err(error) = self.take_cancel_snapshot(&row).await {
                // Retried by the lifecycle sweep; deletion waits for it.
                tracing::warn!(id = %row.id, %error, "cancel snapshot failed; lifecycle sweep will retry");
            }
        }
        Ok(Some(self.get_for_user(&row.id, user_id).await?))
    }

    async fn take_cancel_snapshot(&self, row: &InstanceRow) -> Result<(), ApiError> {
        let backend = self.backend_for_row(row).await?;
        // Orgo has no images: the stopped computer itself is kept as the copy
        // (and so is never deleted by the 30-day sweep). Nothing to retry.
        if backend.provider() == ORGO_SCHEME {
            return Ok(());
        }
        let alias = snapshot_alias_for(&row.incus_name);
        if let Err(error) = backend
            .snapshot_to_image(
                &row.incus_name,
                &alias,
                self.defaults.snapshot_compression.as_deref(),
            )
            .await
        {
            sqlx::query("UPDATE provisioned_instances SET error_message = $1 WHERE id = $2")
                .bind(format!("cancel snapshot failed: {error}"))
                .bind(&row.id)
                .execute(&self.db)
                .await?;
            return Err(error.to_api_error());
        }
        let base = row.cancelled_at.unwrap_or_else(Utc::now);
        let expires = base
            .checked_add_months(chrono::Months::new(SNAPSHOT_RETENTION_MONTHS))
            .unwrap_or(base + Duration::days(183));
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET snapshot_image = $1, snapshot_expires_at = $2, snapshot_deleted_at = NULL,
                error_message = NULL, updated_at = CURRENT_TIMESTAMP
            WHERE id = $3
            "#,
        )
        .bind(&alias)
        .bind(expires)
        .bind(&row.id)
        .execute(&self.db)
        .await?;
        tracing::info!(id = %row.id, %alias, "cancel snapshot image published");
        Ok(())
    }

    /// One pass of the cancel lifecycle (scheduled hourly next to reconcile):
    /// retry missing cancel snapshots, delete suspended instances past
    /// `delete_after` (only once their snapshot exists — never lose the only
    /// copy), and delete snapshot images past their 6-month expiry.
    pub async fn sweep_lifecycle(&self, now: DateTime<Utc>) -> Result<(), ApiError> {
        let pending_snapshots = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE tier = 'paid' AND status = 'suspended' AND snapshot_image IS NULL \
               AND cancelled_at IS NOT NULL"
        ))
        .fetch_all(&self.db)
        .await?;
        for row in pending_snapshots {
            if let Err(error) = self.take_cancel_snapshot(&row).await {
                tracing::warn!(id = %row.id, %error, "lifecycle: cancel snapshot retry failed");
            }
        }

        let due = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE tier = 'paid' AND status = 'suspended' AND snapshot_image IS NOT NULL AND delete_after <= $1"
        ))
        .bind(now)
        .fetch_all(&self.db)
        .await?;
        for row in due {
            let backend = match self.backend_for_row(&row).await {
                Ok(backend) => backend,
                Err(error) => {
                    tracing::warn!(id = %row.id, %error, "lifecycle: backend unavailable");
                    continue;
                }
            };
            match backend.delete(&row.incus_name).await {
                Ok(()) | Err(ProvisionError::NotFound(_)) => {}
                Err(error) => {
                    tracing::warn!(id = %row.id, %error, "lifecycle: delete after 30 days failed");
                    continue;
                }
            }
            sqlx::query(
                "UPDATE provisioned_instances SET status = 'deleted', deleted_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND status = 'suspended'",
            )
            .bind(&row.id)
            .execute(&self.db)
            .await?;
            if let Some(host_id) = &row.host_id {
                self.release_allocation(host_id, row.allocation()).await;
            }
            if let Some(device_id) = &row.device_id {
                revoke_device(&self.db, device_id).await?;
            }
            tracing::info!(id = %row.id, "lifecycle: cancelled computer deleted; snapshot kept");
        }

        let expired = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE snapshot_image IS NOT NULL AND snapshot_deleted_at IS NULL \
               AND snapshot_expires_at <= $1"
        ))
        .bind(now)
        .fetch_all(&self.db)
        .await?;
        for row in expired {
            let backend = match self.backend_for_row(&row).await {
                Ok(backend) => backend,
                Err(error) => {
                    tracing::warn!(id = %row.id, %error, "lifecycle: backend unavailable");
                    continue;
                }
            };
            let alias = row.snapshot_image.clone().unwrap_or_default();
            if let Err(error) = backend.delete_image(&alias).await {
                tracing::warn!(id = %row.id, %error, "lifecycle: snapshot expiry delete failed");
                continue;
            }
            sqlx::query(
                "UPDATE provisioned_instances SET snapshot_deleted_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
            )
            .bind(&row.id)
            .execute(&self.db)
            .await?;
            tracing::info!(id = %row.id, %alias, "lifecycle: 6-month snapshot expired and deleted");
        }
        Ok(())
    }

    pub async fn get_for_user(&self, instance_id: &str, user_id: &str) -> Result<InstanceView, ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        let mut views = vec![InstanceView::from(row)];
        self.fill_providers(&mut views).await;
        Ok(views.remove(0))
    }

    /// One row as the owner sees it, with its provider filled in.
    pub(crate) async fn view_of(&self, row: InstanceRow) -> InstanceView {
        let mut views = vec![InstanceView::from(row)];
        self.fill_providers(&mut views).await;
        views.remove(0)
    }

    /// Sets each view's `provider` (and `sleeps_when_idle` for Orgo) from its
    /// host's endpoint (best effort: a failed lookup leaves the defaults).
    async fn fill_providers(&self, views: &mut [InstanceView]) {
        let endpoints: Vec<(String, String)> =
            sqlx::query_as("SELECT id, incus_endpoint FROM provisioned_hosts")
                .fetch_all(&self.db)
                .await
                .unwrap_or_default();
        for view in views {
            if let Some((_, endpoint)) = endpoints.iter().find(|(id, _)| Some(id) == view.host_id.as_ref()) {
                view.provider = provider_for_endpoint(endpoint);
                if view.provider == ORGO_SCHEME {
                    view.sleeps_when_idle = true;
                }
            }
        }
    }

    pub async fn list_for_user(&self, user_id: &str) -> Result<Vec<InstanceView>, ApiError> {
        let rows = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE user_id = $1 AND status != 'deleted' ORDER BY created_at DESC"
        ))
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        let mut views: Vec<InstanceView> = rows.into_iter().map(InstanceView::from).collect();
        self.fill_providers(&mut views).await;
        Ok(views)
    }

    /// Start a stopped instance: backend start first, then the row transition
    /// and an open metering session. The transition guard (`WHERE status =
    /// 'stopped'`) keeps racing starts idempotent.
    pub async fn start(&self, instance_id: &str, user_id: &str) -> Result<InstanceView, ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        if row.is_free() {
            return Err(ApiError::BadRequest(
                "A free computer is started with POST /api/v1/provisioned-instances/:id/wake".to_string(),
            ));
        }
        // A paid computer on Orgo sleeps when idle; starting it is a wake.
        if !matches!(row.status.as_str(), "stopped" | "sleeping") {
            return Err(ApiError::BadRequest(format!(
                "Instance cannot start from status '{}'",
                row.status
            )));
        }
        let backend = self.backend_for_row(&row).await?;
        if backend.provider() == ORGO_SCHEME {
            let mut transaction = self.db.begin().await?;
            sqlx::query("SELECT id FROM provisioned_hosts WHERE id = $1 FOR UPDATE")
                .bind(row.host_id.as_deref())
                .execute(&mut *transaction)
                .await?;
            let class = ComputeClass::for_owner(&row.user_id, &row.tier);
            if let Err(error) = orgo::orgo_admits(&mut *transaction, &self.routing, class).await {
                transaction.rollback().await?;
                return Err(error);
            }
            transaction.commit().await?;
        }
        backend.start(&row.incus_name).await.map_err(|error| error.to_api_error())?;
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET status = 'running', last_started_at = CURRENT_TIMESTAMP,
                last_activity_at = CURRENT_TIMESTAMP,
                error_message = NULL, updated_at = CURRENT_TIMESTAMP
            WHERE id = $1 AND status IN ('stopped', 'sleeping')
            "#,
        )
        .bind(instance_id)
        .execute(&self.db)
        .await?;
        record_instance_started(&self.db, instance_id).await?;
        self.get_for_user(instance_id, user_id).await
    }

    /// Stop a running instance: backend stop, row transition, and a closed
    /// metering interval with frozen duration.
    pub async fn stop(&self, instance_id: &str, user_id: &str) -> Result<InstanceView, ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        if row.is_free() && row.status == "running" {
            // Stopping a free computer is putting it to sleep early.
            self.sleep_row(&row, "user_stopped").await?;
            return self.get_for_user(instance_id, user_id).await;
        }
        if row.status != "running" {
            return Err(ApiError::BadRequest(format!(
                "Instance cannot stop from status '{}'",
                row.status
            )));
        }
        let backend = self.backend_for_row(&row).await?;
        backend.stop(&row.incus_name).await.map_err(|error| error.to_api_error())?;
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET status = 'stopped', last_stopped_at = CURRENT_TIMESTAMP,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = $1 AND status = 'running'
            "#,
        )
        .bind(instance_id)
        .execute(&self.db)
        .await?;
        record_instance_stopped(&self.db, instance_id, "user_stopped").await?;
        self.get_for_user(instance_id, user_id).await
    }

    /// Delete the container and retire the row. Allocation is released, the
    /// metering interval closes, and the bound runtime_devices row (if any)
    /// is revoked so node resolution stops routing to a deleted node.
    pub async fn delete(&self, instance_id: &str, user_id: &str) -> Result<InstanceView, ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        let backend = self.backend_for_row(&row).await?;
        match backend.delete(&row.incus_name).await {
            Ok(()) => {}
            // Already gone from the host is still a successful delete.
            Err(ProvisionError::NotFound(_)) => {}
            Err(error) => return Err(error.to_api_error()),
        }
        sqlx::query(
            r#"
            UPDATE provisioned_instances
            SET status = 'deleted', deleted_at = CURRENT_TIMESTAMP,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = $1 AND status != 'deleted'
            "#,
        )
        .bind(instance_id)
        .execute(&self.db)
        .await?;
        // An `error` row already released its allocation when it failed.
        if let (Some(host_id), true) = (row.host_id.as_ref(), row.status != "error") {
            self.release_allocation(host_id, row.allocation()).await;
        }
        record_instance_stopped(&self.db, instance_id, "deleted").await?;
        if let Some(device_id) = &row.device_id {
            revoke_device(&self.db, device_id).await?;
        }
        self.get_for_user(instance_id, user_id).await
    }

    /// Account erase: deletes every computer the user has and every kept
    /// snapshot. A row that never reached a host only needs closing.
    pub async fn delete_all_for_user(&self, user_id: &str) -> Result<(), ApiError> {
        let rows = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances WHERE user_id = $1"
        ))
        .bind(user_id)
        .fetch_all(&self.db)
        .await?;
        for row in rows {
            if row.status != "deleted" && row.host_id.is_some() {
                self.delete(&row.id, user_id).await?;
            }
            // Tolerates an image that is already gone, so a retry is safe.
            if let (Some(alias), true) = (row.snapshot_image.as_deref(), row.host_id.is_some()) {
                let backend = self.backend_for_row(&row).await?;
                backend.delete_image(alias).await.map_err(|error| error.to_api_error())?;
            }
        }
        Ok(())
    }

    /// Total running seconds since `since` (closed intervals + the open one
    /// counted to now) — the metering input for per-minute billing.
    pub async fn usage(
        &self,
        instance_id: &str,
        user_id: &str,
        since: DateTime<Utc>,
    ) -> Result<i64, ApiError> {
        self.fetch_row(instance_id, Some(user_id)).await?;
        usage_summary(&self.db, instance_id, since).await
    }

    // -- Restore points ------------------------------------------------------

    async fn snapshot_row(
        &self,
        instance_id: &str,
        user_id: &str,
    ) -> Result<(InstanceRow, Arc<dyn ProvisionBackend>), ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        if !snapshot_capable(&row.status) {
            return Err(ApiError::Conflict(format!(
                "Restore points aren't available while the computer is {}",
                row.status
            )));
        }
        let backend = self.backend_for_row(&row).await?;
        Ok((row, backend))
    }

    /// The owner's restore points, oldest first.
    pub async fn list_snapshots(
        &self,
        instance_id: &str,
        user_id: &str,
    ) -> Result<Vec<InstanceSnapshot>, ApiError> {
        let (row, backend) = self.snapshot_row(instance_id, user_id).await?;
        let snapshots = backend
            .list_snapshots(&row.incus_name)
            .await
            .map_err(|error| error.to_api_error())?;
        Ok(snapshots
            .into_iter()
            .filter(|snapshot| snapshot.name.starts_with(USER_SNAPSHOT_PREFIX))
            .collect())
    }

    /// Take a restore point now. 409 at [`MAX_USER_SNAPSHOTS`].
    pub async fn create_snapshot(
        &self,
        instance_id: &str,
        user_id: &str,
    ) -> Result<InstanceSnapshot, ApiError> {
        let existing = self.list_snapshots(instance_id, user_id).await?;
        if existing.len() >= MAX_USER_SNAPSHOTS {
            return Err(ApiError::Conflict(format!(
                "You can keep {MAX_USER_SNAPSHOTS} restore points. Delete one to take another."
            )));
        }
        let (row, backend) = self.snapshot_row(instance_id, user_id).await?;
        let name = format!("{USER_SNAPSHOT_PREFIX}{}", Utc::now().format("%Y%m%d-%H%M%S"));
        backend
            .create_snapshot(&row.incus_name, &name)
            .await
            .map_err(|error| error.to_api_error())?;
        let created = backend
            .list_snapshots(&row.incus_name)
            .await
            .map_err(|error| error.to_api_error())?
            .into_iter()
            .find(|snapshot| snapshot.name == name)
            .unwrap_or(InstanceSnapshot { name, created_at: Utc::now().to_rfc3339() });
        Ok(created)
    }

    async fn require_user_snapshot(
        &self,
        instance_id: &str,
        user_id: &str,
        snapshot: &str,
    ) -> Result<(), ApiError> {
        if !snapshot.starts_with(USER_SNAPSHOT_PREFIX)
            || !self
                .list_snapshots(instance_id, user_id)
                .await?
                .iter()
                .any(|existing| existing.name == snapshot)
        {
            return Err(ApiError::NotFound("Restore point not found".to_string()));
        }
        Ok(())
    }

    /// Roll the computer back to a restore point. A running computer is
    /// stopped for the restore and started again, so its status and
    /// metering end where they began.
    pub async fn restore_snapshot(
        &self,
        instance_id: &str,
        user_id: &str,
        snapshot: &str,
    ) -> Result<InstanceView, ApiError> {
        self.require_user_snapshot(instance_id, user_id, snapshot).await?;
        let (row, backend) = self.snapshot_row(instance_id, user_id).await?;
        let was_running = row.status == "running";
        if was_running {
            backend.stop(&row.incus_name).await.map_err(|error| error.to_api_error())?;
        }
        let restored = backend.restore_snapshot(&row.incus_name, snapshot).await;
        if was_running {
            // Start again even when the restore failed: never leave a paid
            // computer down because of a failed rollback.
            backend.start(&row.incus_name).await.map_err(|error| error.to_api_error())?;
        }
        restored.map_err(|error| error.to_api_error())?;
        self.get_for_user(instance_id, user_id).await
    }

    pub async fn delete_snapshot(
        &self,
        instance_id: &str,
        user_id: &str,
        snapshot: &str,
    ) -> Result<(), ApiError> {
        self.require_user_snapshot(instance_id, user_id, snapshot).await?;
        let (row, backend) = self.snapshot_row(instance_id, user_id).await?;
        backend
            .delete_snapshot(&row.incus_name, snapshot)
            .await
            .map_err(|error| error.to_api_error())
    }

    // -- Downloadable copies ---------------------------------------------------

    /// Start preparing a downloadable copy of the computer, or return the
    /// one already preparing / ready for it.
    pub async fn start_export(&self, instance_id: &str, user_id: &str) -> Result<ExportView, ApiError> {
        let (row, backend) = self.snapshot_row(instance_id, user_id).await?;
        let now = Utc::now();
        let current = {
            let mut exports = self.exports.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            exports.retain(|_, job| job.expires_at > now);
            exports
                .values()
                .find(|job| job.instance_id == instance_id && job.failed.is_none())
                .map(|job| job.id.clone())
        };
        if let Some(export_id) = current {
            return self.export_status(instance_id, user_id, &export_id).await;
        }
        let backup = format!("user-export-{}", now.format("%Y%m%d-%H%M%S"));
        let expires_at = now + Duration::hours(EXPORT_TTL_HOURS);
        let operation = backend
            .start_backup(&row.incus_name, &backup, expires_at)
            .await
            .map_err(|error| error.to_api_error())?;
        let job = ExportJob {
            id: format!("exp_{}", Uuid::new_v4().simple()),
            instance_id: instance_id.to_string(),
            user_id: user_id.to_string(),
            incus_name: row.incus_name.clone(),
            backup,
            operation,
            created_at: now,
            expires_at,
            failed: None,
            download_token: None,
        };
        let export_id = job.id.clone();
        self.exports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(export_id.clone(), job);
        self.export_status(instance_id, user_id, &export_id).await
    }

    /// Progress of a copy; once ready it carries a download link.
    pub async fn export_status(
        &self,
        instance_id: &str,
        user_id: &str,
        export_id: &str,
    ) -> Result<ExportView, ApiError> {
        let row = self.fetch_row(instance_id, Some(user_id)).await?;
        let job = self
            .exports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(export_id)
            .filter(|job| job.instance_id == instance_id && job.user_id == user_id)
            .cloned()
            .ok_or_else(|| ApiError::NotFound("Download not found. Ask for a new one.".to_string()))?;
        let state = match &job.failed {
            Some(message) => BackupState::Failed(message.clone()),
            None => {
                let backend = self.backend_for_row(&row).await?;
                backend
                    .backup_state(&job.incus_name, &job.backup, &job.operation)
                    .await
                    .map_err(|error| error.to_api_error())?
            }
        };
        let now = Utc::now();
        let mut exports = self.exports.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(stored) = exports.get_mut(export_id) else {
            return Err(ApiError::NotFound("Download not found. Ask for a new one.".to_string()));
        };
        let mut view = ExportView {
            id: stored.id.clone(),
            status: "preparing".to_string(),
            created_at: stored.created_at,
            expires_at: stored.expires_at,
            error: None,
            download_path: None,
            download_expires_at: None,
        };
        match state {
            BackupState::Preparing => {}
            BackupState::Failed(message) => {
                stored.failed = Some(message.clone());
                view.status = "failed".to_string();
                view.error = Some(message);
            }
            BackupState::Ready => {
                let (token, until) = match &stored.download_token {
                    Some((token, until)) if *until > now + Duration::minutes(5) => (token.clone(), *until),
                    _ => {
                        let until = (now + Duration::minutes(DOWNLOAD_LINK_MINUTES)).min(stored.expires_at);
                        (random_token(), until)
                    }
                };
                stored.download_token = Some((token.clone(), until));
                view.status = "ready".to_string();
                view.download_path = Some(format!("/api/v1/computer-exports/{token}"));
                view.download_expires_at = Some(until);
            }
        }
        Ok(view)
    }

    /// Resolve a download link to the file stream. The token is the only
    /// credential, so it is long, random and short-lived.
    pub async fn open_export_download(&self, token: &str) -> Result<ExportDownload, ApiError> {
        let now = Utc::now();
        let job = self
            .exports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .find(|job| {
                matches!(&job.download_token, Some((known, until)) if known == token && *until > now)
            })
            .cloned()
            .ok_or_else(|| ApiError::NotFound("This download link has expired. Ask for a new one.".to_string()))?;
        let row = self.fetch_row(&job.instance_id, Some(&job.user_id)).await?;
        let backend = self.backend_for_row(&row).await?;
        let response = backend
            .download_backup(&job.incus_name, &job.backup)
            .await
            .map_err(|error| error.to_api_error())?;
        Ok(ExportDownload {
            response,
            file_name: format!("allternit-computer-{}.tar.zst", job.created_at.format("%Y-%m-%d")),
        })
    }

    async fn fetch_row(
        &self,
        instance_id: &str,
        user_id: Option<&str>,
    ) -> Result<InstanceRow, ApiError> {
        let row = match user_id {
            Some(user_id) => sqlx::query_as::<_, InstanceRow>(&format!(
                "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances WHERE id = $1 AND user_id = $2"
            ))
            .bind(instance_id)
            .bind(user_id)
            .fetch_optional(&self.db)
            .await?,
            None => sqlx::query_as::<_, InstanceRow>(&format!(
                "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances WHERE id = $1"
            ))
            .bind(instance_id)
            .fetch_optional(&self.db)
            .await?,
        };
        row.ok_or_else(|| ApiError::NotFound("Provisioned instance not found".to_string()))
    }

    async fn backend_for_row(&self, row: &InstanceRow) -> Result<Arc<dyn ProvisionBackend>, ApiError> {
        let Some(host_id) = row.host_id.as_ref() else {
            return Err(ApiError::ServiceUnavailable(
                "Instance has no fleet host (pre-create failure?)".to_string(),
            ));
        };
        let endpoint: Option<String> =
            sqlx::query_scalar("SELECT incus_endpoint FROM provisioned_hosts WHERE id = $1")
                .bind(host_id)
                .fetch_optional(&self.db)
                .await?;
        let Some(endpoint) = endpoint else {
            return Err(ApiError::ServiceUnavailable(format!(
                "Fleet host {host_id} no longer exists"
            )));
        };
        self.registry.backend(host_id, endpoint.trim_end_matches('/')).await
    }

    /// Call every enabled Incus host that takes customer computers, all at
    /// once. Reserved hosts (see [`ALWAYS_RESERVED_HOSTS`]) are left out: they
    /// answer while every customer computer is out of reach. Orgo hosts are
    /// left out too; they are a vendor API, not a server of ours.
    pub async fn probe_hosts(&self) -> Result<HostReach, ApiError> {
        let hosts: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, incus_endpoint FROM provisioned_hosts WHERE enabled = TRUE ORDER BY id",
        )
        .fetch_all(&self.db)
        .await?;
        let reserved = reserved_hosts();
        let probes = hosts
            .into_iter()
            .filter(|(id, endpoint)| !is_reserved_host_with(&reserved, id) && !is_orgo_endpoint(endpoint))
            .map(|(id, endpoint)| async move {
                let ping = async {
                    let backend = self
                        .registry
                        .backend(&id, endpoint.trim_end_matches('/'))
                        .await
                        .map_err(|error| error.to_string())?;
                    backend.ping().await.map_err(|error| error.to_string())
                };
                let result = tokio::time::timeout(HOST_PROBE_TIMEOUT, ping)
                    .await
                    .unwrap_or_else(|_| Err("no answer in time".to_string()));
                if let Err(error) = &result {
                    tracing::warn!(host_id = %id, %error, "cloud computer host is unreachable");
                }
                result.is_ok()
            });
        let answers = futures::future::join_all(probes).await;
        Ok(HostReach {
            checked: answers.len(),
            unreachable: answers.iter().filter(|ok| !**ok).count(),
        })
    }

    /// One reconciliation pass: poll the backend for every live instance and
    /// converge the row status + metering. Started as a background task by
    /// `start_provisioning_reconcile_task`.
    ///
    /// A row whose container no longer exists on its host is marked `error`
    /// ("missing: …") — never left `running` (the 2026-09-05 ghost). A
    /// `provisioning` row whose container runs becomes `running` but keeps
    /// its one-time bootstrap token: only the pairing exchange consumes it.
    pub async fn reconcile_all(&self) -> Result<(), ApiError> {
        let rows = sqlx::query_as::<_, InstanceRow>(&format!(
            "SELECT {INSTANCE_COLUMNS} FROM provisioned_instances \
             WHERE status IN ('provisioning', 'running', 'stopped', 'sleeping', 'waking', 'suspended') \
             ORDER BY id"
        ))
        .fetch_all(&self.db)
        .await?;

        for row in rows {
            // One bad row (DB or backend failure) must not stop the pass.
            if let Err(error) = self.reconcile_row(&row).await {
                tracing::warn!(id = %row.id, %error, "reconcile: row failed, continuing with the next");
            }
        }
        Ok(())
    }

    /// Converge one row from the backend's status (see [`Self::reconcile_all`]).
    async fn reconcile_row(&self, row: &InstanceRow) -> Result<(), ApiError> {
        if orgo::row_claim(row).is_some() {
            return self.settle_stale_claim(row).await;
        }
        {
            // A wake whose start task died with the process (restart while
            // `waking`): converge from the backend once it is clearly stale.
            let stale_wake = row.status == "waking"
                && Utc::now() - row.updated_at > Duration::seconds(WAKE_STALE_SECONDS);
            let id = row.id.clone();
            let backend = match self.backend_for_row(row).await {
                Ok(backend) => backend,
                Err(error) => {
                    tracing::warn!(%id, %error, "reconcile: backend unavailable, skipping");
                    return Ok(());
                }
            };
            let status = row.status.as_str();
            // Free computers, and every computer on Orgo, sleep (wakeable)
            // rather than stop; one found running gets a fresh idle window.
            let sleeps = row.is_free() || backend.provider() == ORGO_SCHEME;
            match backend.status(&row.incus_name).await {
                Ok(BackendStatus::NotFound) => self.mark_missing(row).await?,
                Ok(BackendStatus::Running) if status == "provisioning" => {
                    sqlx::query(
                        "UPDATE provisioned_instances SET status = 'running', last_started_at = COALESCE(last_started_at, CURRENT_TIMESTAMP), updated_at = CURRENT_TIMESTAMP WHERE id = $1 AND status = 'provisioning'",
                    )
                    .bind(&id)
                    .execute(&self.db)
                    .await?;
                    record_instance_started(&self.db, &id).await?;
                    tracing::info!(%id, "reconcile: provisioning -> running");
                }
                Ok(BackendStatus::Running)
                    if status == "stopped" || status == "sleeping" || stale_wake =>
                {
                    // A sleeping free computer found running (started outside
                    // the wake path) gets a fresh idle window.
                    sqlx::query(
                        "UPDATE provisioned_instances SET status = 'running', last_started_at = CURRENT_TIMESTAMP, last_activity_at = CASE WHEN $2 THEN CURRENT_TIMESTAMP ELSE last_activity_at END, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
                    )
                    .bind(&id)
                    .bind(sleeps)
                    .execute(&self.db)
                    .await?;
                    record_instance_started(&self.db, &id).await?;
                }
                Ok(BackendStatus::Stopped) if status == "running" || stale_wake => {
                    // A free (or Orgo) computer that stopped is asleep (wakeable).
                    sqlx::query(
                        "UPDATE provisioned_instances SET status = CASE WHEN $2 THEN 'sleeping' ELSE 'stopped' END, last_stopped_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP WHERE id = $1",
                    )
                    .bind(&id)
                    .bind(sleeps)
                    .execute(&self.db)
                    .await?;
                    record_instance_stopped(&self.db, &id, "provider_stopped").await?;
                }
                Ok(_) => {}
                Err(ProvisionError::NotFound(_)) => self.mark_missing(row).await?,
                Err(error) => {
                    tracing::warn!(%id, %error, "reconcile: status poll failed, skipping");
                }
            }
        }
        Ok(())
    }

    /// Email the team that a paid computer could not be created. "No host
    /// has capacity" means a server has to be added; anything else is a
    /// fault to look at. The waiting-computer sweep keeps retrying either way.
    async fn alert_create_failed(&self, user_id: &str, subscription_id: &str, error: &ApiError) {
        let (plan_id, size) = self.plan_size(Some(subscription_id)).await;
        let plan = plan_id.as_deref().unwrap_or("?");
        let message = error.to_string();
        let no_room = message.contains("capacity");
        let orgo_full = message.contains(CLOUD_POOL_FULL);
        let subject = if no_room {
            format!("New {plan} cloud computer is waiting for a server")
        } else {
            format!("New {plan} cloud computer failed to create")
        };
        let next = if orgo_full {
            "The Orgo pool is full: the running cap (ALLTERNIT_ORGO_MAX_RUNNING), the daily budget \
             (ALLTERNIT_ORGO_DAILY_BUDGET_USD) or the orgo:// host's ledger is used up. Raise the limit or wait; \
             the computer is retried every 5 minutes."
        } else if no_room {
            "No server has room for it. Buy a server, set it up like allternit-standby (see infrastructure/provisioned-instance/README.md), \
             and register it in provisioned_hosts. The computer is created within 5 minutes of the server being added."
        } else {
            "Check the cloud-api log on mail. The computer is retried every 5 minutes."
        };
        crate::services::ops_alert::send_once(
            &format!("create:{subscription_id}"),
            subject,
            format!(
                "A customer paid, but their cloud computer could not be created.\n\n\
                 User: {user_id}\nSubscription: {subscription_id}\nPlan: {plan} ({} vCPU / {} MB / {} GB)\nError: {message}\n\n{next}",
                size.cpu_cores, size.memory_mb, size.disk_gb,
            ),
        );
    }

    /// Paid subscriptions (active or trialing) that have no live computer:
    /// the create failed (usually no server had room) or never ran. Each is
    /// created now; one that still can't be created alerts again (deduped).
    /// Runs every few minutes while the payment trigger is on, and right
    /// after a server is registered.
    pub async fn ensure_waiting_paid(&self) -> Result<usize, ApiError> {
        // Store subscriptions use provider keys, not Stripe ids. Roll out
        // separately so an upgrade cannot cause an unreviewed capacity spike.
        let stores = std::env::var("ALLTERNIT_PROVISION_STORE_PLANS").as_deref() == Ok("1");
        self.ensure_waiting_plans(stores).await
    }

    async fn ensure_waiting_plans(&self, stores: bool) -> Result<usize, ApiError> {
        let waiting: Vec<(String, String)> = sqlx::query_as(
            r#"
            SELECT b.user_id, b.stripe_subscription_id
            FROM billing_subscriptions b
            WHERE b.status IN ('active', 'trialing')
              AND b.plan_id IN ('plus', 'super', 'ultra')
              AND ((b.provider='stripe' AND b.stripe_subscription_id LIKE 'sub\_%')
                OR ($1 AND b.store_environment='production' AND b.current_period_end > now()
                    AND ((b.provider='apple' AND b.stripe_subscription_id LIKE 'apple:_%')
                      OR (b.provider='google' AND b.stripe_subscription_id LIKE 'google:_%'))))
              AND NOT EXISTS (
                  SELECT 1 FROM provisioned_instances i
                  WHERE i.subscription_id = b.stripe_subscription_id
                    AND i.user_id = b.user_id AND i.replaced_by IS NULL AND i.tier = 'paid'
                    AND i.status IN ('provisioning', 'running', 'stopped', 'sleeping', 'waking', 'suspended')
              )
            ORDER BY b.stripe_subscription_id
            "#,
        )
        .bind(stores)
        .fetch_all(&self.db)
        .await?;
        let mut count = 0;
        for (user_id, subscription_id) in waiting {
            if crate::routes::account_cloud_target::managed(&user_id)?.is_some() {
                continue;
            }
            count += 1;
            match self.create(&user_id, Some(&subscription_id)).await {
                Ok(view) => tracing::info!(
                    %user_id, %subscription_id, instance_id = %view.id,
                    "waiting cloud computer created"
                ),
                Err(error) => {
                    tracing::warn!(%user_id, %subscription_id, %error, "waiting cloud computer still not created");
                    self.alert_create_failed(&user_id, &subscription_id, &error).await;
                }
            }
        }
        Ok(count)
    }

    /// Fire-and-forget create for the Stripe webhook (plan B1). The webhook
    /// answers Stripe immediately; "already exists" is success because
    /// `create` is idempotent per subscription. The handle is returned so
    /// tests can await it.
    pub fn spawn_ensure_for_subscription(
        self: &Arc<Self>,
        user_id: &str,
        subscription_id: &str,
    ) -> tokio::task::JoinHandle<()> {
        let service = Arc::clone(self);
        let user_id = user_id.to_string();
        let subscription_id = subscription_id.to_string();
        tokio::spawn(async move {
            if !matches!(
                crate::routes::account_cloud_target::managed(&user_id),
                Ok(None)
            ) {
                return;
            }
            match service.create(&user_id, Some(&subscription_id)).await {
                Ok(view) => tracing::info!(
                    %user_id, %subscription_id, instance_id = %view.id, status = %view.status,
                    "cloud computer ensured for subscription"
                ),
                Err(error) => {
                    tracing::error!(
                        %user_id, %subscription_id, %error,
                        "cloud computer provisioning failed; the waiting-computer sweep retries"
                    );
                    service.alert_create_failed(&user_id, &subscription_id, &error).await;
                }
            }
        })
    }

    /// Fire-and-forget suspend (plan B2 cancel, or an unpaid renewal) for
    /// the Stripe webhook.
    pub fn spawn_suspend_for_subscription(
        self: &Arc<Self>,
        user_id: &str,
        subscription_id: &str,
        reason: SuspendReason,
    ) -> tokio::task::JoinHandle<()> {
        let service = Arc::clone(self);
        let user_id = user_id.to_string();
        let subscription_id = subscription_id.to_string();
        tokio::spawn(async move {
            match service.suspend_for_subscription(&user_id, &subscription_id, reason).await {
                Ok(Some(view)) => tracing::info!(
                    %user_id, %subscription_id, instance_id = %view.id, status = %view.status,
                    reason = reason.stop_reason(),
                    "cloud computer suspended for subscription"
                ),
                Ok(None) => {}
                Err(error) => tracing::error!(
                    %user_id, %subscription_id, %error,
                    "cloud computer suspend failed"
                ),
            }
        })
    }
}

#[derive(sqlx::FromRow)]
struct HostCapacityRow {
    id: String,
    enabled: bool,
    cpu_cores_total: i32,
    memory_mb_total: i64,
    disk_gb_total: i64,
    cpu_cores_allocated: i32,
    memory_mb_allocated: i64,
    disk_gb_allocated: i64,
    /// `orgo://…` hosts take only the classes routed to Orgo.
    incus_endpoint: String,
}

impl HostCapacityRow {
    fn into_capacity(self) -> HostCapacity {
        HostCapacity {
            id: self.id,
            enabled: self.enabled,
            cpu_total: i64::from(self.cpu_cores_total),
            memory_total: self.memory_mb_total,
            disk_total: self.disk_gb_total,
            cpu_used: i64::from(self.cpu_cores_allocated),
            memory_used: self.memory_mb_allocated,
            disk_used: self.disk_gb_allocated,
        }
    }
}

/// Background reconciler, mirroring the hosted-runtime lifecycle task: keeps
/// row statuses honest against the backends and converges metering. Interval
/// is `PROVISIONED_RECONCILE_SECONDS` (default 60, floor 15).
/// Cancel lifecycle task (plan B2): hourly by default
/// (`PROVISIONED_LIFECYCLE_SECONDS`, floor 60) — deletes suspended computers
/// 30 days after cancel and snapshot images 6 months after cancel.
pub fn start_provisioning_lifecycle_task(state: Arc<crate::ApiState>) {
    let interval_seconds = std::env::var(ENV_LIFECYCLE_SECONDS)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value >= 60)
        .unwrap_or(DEFAULT_LIFECYCLE_SECONDS);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tracing::info!(interval_seconds, "Provisioned instance lifecycle task started");
        loop {
            interval.tick().await;
            if let Err(error) = state.provisioning_service.sweep_lifecycle(Utc::now()).await {
                tracing::error!("Provisioned instance lifecycle sweep failed: {}", error);
            }
            // Brain runner boxes unused for 90 days are destroyed (their
            // own ledger, never provisioned_instances).
            let runners = crate::services::brain_runners::shared(&state.db);
            if let Err(error) = runners.sweep_unused(Utc::now()).await {
                tracing::error!("Brain runner 90-day sweep failed: {}", error);
            }
        }
    });
}

/// Seconds between waiting-computer sweeps (paid subscriptions without a
/// computer, see [`ProvisioningService::ensure_waiting_paid`]).
const WAITING_SWEEP_SECONDS: u64 = 300;

/// Whether a paid subscription creates its cloud computer
/// (`ALLTERNIT_PROVISION_ON_PAYMENT=1`, the go-live switch).
pub fn provision_on_payment_enabled() -> bool {
    matches!(
        std::env::var("ALLTERNIT_PROVISION_ON_PAYMENT").as_deref(),
        Ok("1") | Ok("true")
    )
}

/// Retries paid computers that are waiting (no server had room, or the
/// create failed) every [`WAITING_SWEEP_SECONDS`], while the payment trigger
/// is on.
pub fn start_waiting_computer_task(state: Arc<crate::ApiState>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(WAITING_SWEEP_SECONDS));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tracing::info!(interval_seconds = WAITING_SWEEP_SECONDS, "Waiting cloud computer sweep started");
        loop {
            interval.tick().await;
            if !provision_on_payment_enabled() {
                continue;
            }
            if let Err(error) = state.provisioning_service.ensure_waiting_paid().await {
                tracing::error!("Waiting cloud computer sweep failed: {}", error);
            }
        }
    });
}

pub fn start_provisioning_reconcile_task(state: Arc<crate::ApiState>) {
    let interval_seconds = std::env::var(ENV_RECONCILE_SECONDS)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value >= 15)
        .unwrap_or(DEFAULT_RECONCILE_SECONDS);

    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(interval_seconds));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tracing::info!(interval_seconds, "Provisioned instance reconcile task started");
        loop {
            interval.tick().await;
            if let Err(error) = state.provisioning_service.reconcile_all().await {
                tracing::error!("Provisioned instance reconciliation failed: {}", error);
            }
            // Brain runner boxes idle for 5 minutes are stopped, freeing
            // their share of ALLTERNIT_RUNNER_RAM_BUDGET_MB.
            let runners = crate::services::brain_runners::shared(&state.db);
            if let Err(error) = runners.sweep_idle(Utc::now()).await {
                tracing::error!("Brain runner idle sweep failed: {}", error);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    // ---- pure scheduling ---------------------------------------------------

    fn host(id: &str, cpu_total: i64, mem_total: i64, disk_total: i64) -> HostCapacity {
        HostCapacity {
            id: id.to_string(),
            enabled: true,
            cpu_total,
            memory_total: mem_total,
            disk_total,
            cpu_used: 0,
            memory_used: 0,
            disk_used: 0,
        }
    }

    #[test]
    fn select_host_empty_fleet_has_no_placement() {
        assert_eq!(select_host(&[], 2, 2048, 20), None);
    }

    #[test]
    fn select_host_skips_full_and_disabled_hosts() {
        let mut full = host("full", 4, 4096, 100);
        full.memory_used = 4096; // no free memory left
        let mut disabled = host("off", 16, 16384, 500);
        disabled.enabled = false;
        let live = host("live", 4, 4096, 100);
        let hosts = vec![full, disabled, live.clone()];
        assert_eq!(select_host(&hosts, 2, 2048, 20), Some(live.id));

        // When every host is full (or disabled), placement is None — the
        // next subscription must wait for capacity, not oversubscribe.
        let mut full2 = host("full2", 4, 4096, 100);
        full2.memory_used = 4096;
        assert_eq!(select_host(&[full2], 2, 2048, 20), None);
    }

    #[test]
    fn select_host_picks_most_free_memory_then_cpu_then_lowest_id() {
        // Bin-pack: the emptiest host wins so hosts fill one at a time.
        let mut a = host("a", 8, 8192, 100);
        a.memory_used = 4096; // 4096 free
        let mut b = host("b", 8, 16384, 100);
        b.memory_used = 2048; // 14336 free -> wins
        assert_eq!(select_host(&[a.clone(), b.clone()], 2, 2048, 20), Some("b".to_string()));

        // Memory tie: most free cpu wins.
        let mut c = host("c", 16, 8192, 100);
        c.memory_used = 4096; // 4096 free mem, 16 free cpu
        let mut d = host("d", 8, 8192, 100);
        d.memory_used = 4096; // 4096 free mem, 8 free cpu
        assert_eq!(select_host(&[d, c], 2, 2048, 20), Some("c".to_string()));

        // Full tie (including capacity shapes): lowest id, deterministically.
        let e1 = host("host-1", 8, 8192, 100);
        let e2 = host("host-2", 8, 8192, 100);
        assert_eq!(select_host(&[e2, e1.clone()], 2, 2048, 20), Some("host-1".to_string()));
        assert_eq!(select_host(&[e1, host("host-2", 8, 8192, 100)], 2, 2048, 20), Some("host-1".to_string()));

        // A request bigger than any single host fits nowhere, even with
        // aggregate capacity across the fleet.
        let fleet = vec![host("a", 4, 4096, 100), host("b", 4, 4096, 100)];
        assert_eq!(select_host(&fleet, 6, 2048, 20), None);
    }

    #[test]
    fn select_host_fills_hosts_one_at_a_time() {
        // When the best host has exactly one slot left, the next create()
        // lands on the next host (ADR item 9 "when a host fills, land on the
        // next") — the allocation ledger does this incrementally, so the
        // pure function only needs to see the updated `*_used` values.
        let mut a = host("a", 4, 4096, 100);
        a.memory_used = 2048; // one 2048 slot left
        let b = host("b", 4, 4096, 100); // fully free, but less free than... it IS the emptiest
        // "b" has 4096 free > "a"'s 2048 free -> new subs land on b first.
        assert_eq!(select_host(&[a.clone(), b.clone()], 2, 2048, 20), Some("b".to_string()));
        // Fill b's memory; now a's remaining slot is the only fit.
        let mut b_full = b.clone();
        b_full.memory_used = 4096;
        assert_eq!(select_host(&[a, b_full], 2, 2048, 20), Some("a".to_string()));
    }

    // ---- state machine -----------------------------------------------------

    #[test]
    fn state_machine_follows_the_documented_transitions() {
        // The happy path.
        assert!(can_transition("provisioning", "running"));
        assert!(can_transition("running", "stopped"));
        assert!(can_transition("stopped", "running"));
        for from in ["provisioning", "running", "stopped", "error"] {
            assert!(can_transition(from, "deleted"), "{from} -> deleted");
        }
        assert!(can_transition("running", "error"));
        assert!(can_transition("provisioning", "error"));

        // Illegal hops.
        assert!(!can_transition("stopped", "provisioning"));
        assert!(!can_transition("running", "provisioning"));
        assert!(!can_transition("error", "running"));
        assert!(!can_transition("deleted", "running"));
        assert!(!can_transition("deleted", "deleted"), "deleted is terminal");

        // Same-state is always allowed (idempotent writes).
        assert!(can_transition("running", "running"));
    }

    // ---- init-script contract -----------------------------------------------

    #[test]
    fn init_script_contract_is_embedded_and_reviewable() {
        assert!(INIT_SCRIPT.starts_with("#!/usr/bin/env bash"));
        assert!(INIT_SCRIPT.contains("set -euo pipefail"));
        assert!(INIT_SCRIPT.contains("ALLTERNIT_PAIRING_CODE"));
        assert!(INIT_SCRIPT.contains("/api/v1/runtime-pairings/exchange"));
        assert!(INIT_SCRIPT.contains("ALLTERNIT_CLOUD_JWKS_URL"));
        assert!(INIT_SCRIPT.contains("/var/lib/allternit-node"));
        assert!(INIT_SCRIPT.contains("heartbeat"));
        assert!(INIT_SCRIPT.contains("allternit-node-backup"));
    }

    fn contract() -> BootstrapContract {
        BootstrapContract {
            api: "https://api.allternit.com".to_string(),
            token: "code123".to_string(),
            instance_id: "pi_abc".to_string(),
            user_id: "user_1".to_string(),
            expires_at: "2026-10-02T00:00:00+00:00".to_string(),
        }
    }

    #[test]
    fn user_data_writes_the_bootstrap_contract_for_the_desktop_app_owner() {
        let user_data = build_user_data(&contract(), (1000, 1001), None);
        assert!(user_data.starts_with("#cloud-config"));
        assert!(user_data.contains("path: /etc/allternit/bootstrap.json"));
        assert!(user_data.contains("permissions: '0600'"));
        let json_line = user_data
            .lines()
            .find(|line| line.trim_start().starts_with('{'))
            .expect("bootstrap json line");
        let parsed: serde_json::Value = serde_json::from_str(json_line.trim()).unwrap();
        assert_eq!(parsed["api"], "https://api.allternit.com");
        assert_eq!(parsed["token"], "code123");
        assert_eq!(parsed["instance_id"], "pi_abc");
        assert_eq!(parsed["user_id"], "user_1");
        assert!(user_data.contains("chown 1000:1001 /etc/allternit /etc/allternit/bootstrap.json"));
        // The legacy node init is off by default: the Desktop app redeems the token.
        assert!(!user_data.contains("allternit-node-init"));
    }

    #[test]
    fn legacy_node_init_carries_script_and_options_as_env() {
        let mut params = HashMap::new();
        params.insert("ALLTERNIT_PROVISIONED_INSTANCE_ID".to_string(), "pi_abc".to_string());
        params.insert("ALLTERNIT_PAIRING_CODE".to_string(), "code123".to_string());
        params.insert("ALLTERNIT_BINARY_SHA256".to_string(), "deadbeef".to_string());
        let user_data = build_user_data(&contract(), (0, 0), Some(&params));
        assert!(user_data.contains("path: /usr/local/sbin/allternit-node-init"));
        assert!(user_data.contains("      #!/usr/bin/env bash"), "script lines are indented into content: |");
        assert!(user_data.contains("# allternit sha256: deadbeef"));
        assert!(user_data.contains("runcmd:"));
        assert!(user_data.contains("ALLTERNIT_PROVISIONED_INSTANCE_ID='pi_abc'"));
        assert!(user_data.contains("ALLTERNIT_PAIRING_CODE='code123'"));
        // Values are single-quoted so shell metacharacters cannot escape.
        assert!(!user_data.contains("ALLTERNIT_PAIRING_CODE=code123'"));
    }

    #[test]
    fn incus_names_are_deterministic_dns_safe_and_distinct_per_subscription() {
        let name = incus_name_for("user_3IBvYk8VabcDEF", Some("sub_1PqRsT"));
        assert_eq!(name, incus_name_for("user_3IBvYk8VabcDEF", Some("sub_1PqRsT")), "stable across retries");
        assert!(name.starts_with("allternit-user-3ibvyk8vabcdef-"), "{name}");
        assert!(name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
        assert!(!name.ends_with('-') && !name.contains("--"));
        assert!(name.len() <= 63);
        assert_ne!(name, incus_name_for("user_3IBvYk8VabcDEF", Some("sub_other")));
        assert_ne!(name, incus_name_for("user_other", Some("sub_1PqRsT")));
        let long = incus_name_for(&"U_".repeat(80), None);
        assert!(long.len() <= 63, "{long}");
        assert!(!long.contains("--"), "{long}");
        let symbols = incus_name_for("___", Some("s"));
        assert!(symbols.starts_with("allternit-") && symbols.len() == "allternit-".len() + 12);
    }

    // ---- Incus adapter over a mock transport -------------------------------

    #[derive(Debug, Default)]
    struct MockTransport {
        responses: Mutex<VecDeque<(u16, serde_json::Value)>>,
        requests: Mutex<Vec<(String, String, Option<serde_json::Value>)>>,
    }

    #[async_trait]
    impl IncusTransport for MockTransport {
        async fn request(
            &self,
            method: reqwest::Method,
            path: &str,
            body: Option<serde_json::Value>,
        ) -> Result<(u16, serde_json::Value), ProvisionError> {
            self.requests
                .lock()
                .unwrap()
                .push((method.to_string(), path.to_string(), body));
            Ok(self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or((200, serde_json::json!({}))))
        }

        async fn request_raw(
            &self,
            method: reqwest::Method,
            path: &str,
            _headers: Vec<(&'static str, String)>,
            body: Vec<u8>,
        ) -> Result<(u16, serde_json::Value), ProvisionError> {
            self.request(
                method,
                path,
                Some(serde_json::Value::String(String::from_utf8_lossy(&body).into_owned())),
            )
            .await
        }
    }

    /// Wrap a shared mock so requests are recorded on the Arc the test keeps.
    struct SharedTransport(Arc<MockTransport>);

    #[async_trait]
    impl IncusTransport for SharedTransport {
        async fn request(
            &self,
            method: reqwest::Method,
            path: &str,
            body: Option<serde_json::Value>,
        ) -> Result<(u16, serde_json::Value), ProvisionError> {
            self.0
                .requests
                .lock()
                .unwrap()
                .push((method.to_string(), path.to_string(), body));
            Ok(self
                .0
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or((200, serde_json::json!({}))))
        }

        async fn request_raw(
            &self,
            method: reqwest::Method,
            path: &str,
            _headers: Vec<(&'static str, String)>,
            body: Vec<u8>,
        ) -> Result<(u16, serde_json::Value), ProvisionError> {
            self.request(
                method,
                path,
                Some(serde_json::Value::String(String::from_utf8_lossy(&body).into_owned())),
            )
            .await
        }
    }

    #[tokio::test]
    async fn incus_ping_needs_a_trusted_certificate() {
        for (auth, ok) in [("trusted", true), ("untrusted", false)] {
            let mock = Arc::new(MockTransport::default());
            mock.responses
                .lock()
                .unwrap()
                .push_back((200, serde_json::json!({ "metadata": { "auth": auth } })));
            let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock)));
            assert_eq!(backend.ping().await.is_ok(), ok, "{auth}");
        }
    }

    fn create_operation_response(name: &str) -> (u16, serde_json::Value) {
        (
            200,
            serde_json::json!({
                "operation": "/1.0/operations/op-1",
                "metadata": { "resources": { "instances": [format!("/1.0/instances/{name}")] } }
            }),
        )
    }

    fn spec(name: &str) -> ProvisionSpec {
        ProvisionSpec {
            name: name.to_string(),
            image: "local:allternit-desktop".to_string(),
            cpu_cores: 2,
            cpu_allowance: None,
            cpu_priority: None,
            memory_mb: 2048,
            disk_gb: 20,
            profiles: vec!["default".to_string()],
            storage_pool: "default".to_string(),
            user_data: "#cloud-config\nruncmd: [init]\n".to_string(),
            instance_id: "pi_test".to_string(),
            class: ComputeClass::Paid,
            region: None,
            template: None,
        }
    }

    /// The brain runner box must stay sealed: nesting off, a hard memory cap
    /// with no swap (the runner host has none), a process cap, the runner as
    /// the first process, and the CLI homes on their own quota'd volume.
    #[tokio::test]
    async fn brain_runners_incus_create_makes_a_sealed_box_with_its_home_volume() {
        let mock = Arc::new(MockTransport::default());
        mock.responses.lock().unwrap().extend([
            (201, serde_json::json!({})), // volume create (sync)
            create_operation_response("allternit-runner-u-abc"),
        ]);
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        let spec = RunnerSpec {
            name: "allternit-runner-u-abc".to_string(),
            image: "local:allternit-brain-runner".to_string(),
            storage_pool: "runner".to_string(),
            profiles: vec!["brain-runner".to_string()],
            home_volume: "allternit-runner-u-abc-home".to_string(),
            home_size_mb: 256,
            memory_mb: 768,
            cpu_cores: 1,
            max_processes: 256,
            init_cmd: "/usr/local/bin/allternit-runner-init".to_string(),
            environment: vec![("ALLTERNIT_RUNNER_TOKEN".to_string(), "tok".to_string())],
        };

        backend.create_runner(&spec).await.unwrap();

        let requests = mock.requests.lock().unwrap();
        let (method, path, volume) = &requests[0];
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/1.0/storage-pools/runner/volumes"));
        let volume = volume.as_ref().unwrap();
        assert_eq!(volume["type"], "custom");
        assert_eq!(volume["config"]["size"], "256MiB");
        let (method, path, body) = &requests[1];
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/1.0/instances"));
        let body = body.as_ref().unwrap();
        let config = &body["config"];
        assert_eq!(config["security.nesting"], "false");
        assert_eq!(config["security.privileged"], "false");
        assert_eq!(config["limits.memory"], "768MiB");
        assert_eq!(config["limits.memory.enforce"], "hard");
        assert_eq!(config["limits.memory.swap"], "false");
        assert_eq!(config["limits.cpu"], "1");
        assert_eq!(config["limits.processes"], "256");
        assert_eq!(config["raw.lxc"], "lxc.init.cmd = /usr/local/bin/allternit-runner-init");
        assert_eq!(config["environment.ALLTERNIT_RUNNER_TOKEN"], "tok");
        assert!(config.get("cloud-init.user-data").is_none(), "runners never run cloud-init");
        assert_eq!(body["source"]["alias"], "allternit-brain-runner");
        assert_eq!(body["profiles"], serde_json::json!(["brain-runner"]));
        assert_eq!(body["devices"]["home"]["source"], "allternit-runner-u-abc-home");
        assert_eq!(body["devices"]["home"]["path"], "/home/runner");
        assert_eq!(body["devices"]["root"]["pool"], "runner");
    }

    #[tokio::test]
    async fn incus_create_sends_free_cpu_priority_and_allowance() {
        let mock = Arc::new(MockTransport::default());
        mock.responses
            .lock()
            .unwrap()
            .push_back(create_operation_response("allternit-free-x"));
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        let free_spec = ProvisionSpec {
            cpu_priority: Some(2),
            cpu_allowance: Some("50%".to_string()),
            ..spec("allternit-free-x")
        };

        backend.create(&free_spec).await.unwrap();

        let requests = mock.requests.lock().unwrap();
        let body = requests[0].2.as_ref().unwrap();
        assert_eq!(body["config"]["limits.cpu"], "2");
        assert_eq!(body["config"]["limits.cpu.priority"], "2");
        assert_eq!(body["config"]["limits.cpu.allowance"], "50%");
    }

    #[tokio::test]
    async fn incus_create_posts_an_unprivileged_container_with_cloud_init_and_waits() {
        let mock = Arc::new(MockTransport::default());
        mock.responses
            .lock()
            .unwrap()
            .push_back(create_operation_response("allternit-sub-y"));
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));

        backend.create(&spec("allternit-sub-y")).await.unwrap();

        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 2, "create + operation wait");
        let (method, path, body) = &requests[0];
        assert_eq!(method, "POST");
        assert_eq!(path, "/1.0/instances");
        let body = body.as_ref().unwrap();
        assert_eq!(body["name"], "allternit-sub-y");
        assert_eq!(body["type"], "container");
        assert_eq!(body["source"]["alias"], "allternit-desktop");
        assert_eq!(body["config"]["security.privileged"], "false");
        // bwrap (bash tool, run_code sandbox) needs nesting in the container.
        assert_eq!(body["config"]["security.nesting"], "true");
        assert_eq!(body["config"]["limits.cpu"], "2");
        assert_eq!(body["config"]["limits.memory"], "2048MiB");
        // Paid computers keep the Incus CPU defaults.
        assert!(body["config"].get("limits.cpu.priority").is_none());
        assert!(body["config"].get("limits.cpu.allowance").is_none());
        assert_eq!(body["config"]["user.user-data"], "#cloud-config\nruncmd: [init]\n");
        assert_eq!(body["config"]["cloud-init.user-data"], "#cloud-config\nruncmd: [init]\n");
        assert_eq!(body["devices"]["root"]["pool"], "default");
        assert_eq!(body["devices"]["root"]["size"], "20GiB");
        assert_eq!(requests[1].1, "/1.0/operations/op-1/wait?timeout=60");
    }

    #[tokio::test]
    async fn incus_create_free_computer_is_also_unprivileged_with_nesting() {
        let mock = Arc::new(MockTransport::default());
        mock.responses
            .lock()
            .unwrap()
            .push_back(create_operation_response("allternit-free-z"));
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        let free_spec = ProvisionSpec {
            cpu_priority: Some(2),
            ..spec("allternit-free-z")
        };

        backend.create(&free_spec).await.unwrap();

        let requests = mock.requests.lock().unwrap();
        let config = &requests[0].2.as_ref().unwrap()["config"];
        assert_eq!(config["security.privileged"], "false");
        assert_eq!(config["security.nesting"], "true");
    }

    #[tokio::test]
    async fn incus_restore_snapshot_reapplies_nesting_after_the_restore() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));

        backend.restore_snapshot("n1", "before-update").await.unwrap();

        let requests = mock.requests.lock().unwrap();
        let calls: Vec<(&str, &str)> = requests
            .iter()
            .map(|(method, path, _)| (method.as_str(), path.as_str()))
            .collect();
        assert_eq!(
            calls,
            vec![("PUT", "/1.0/instances/n1"), ("PATCH", "/1.0/instances/n1")]
        );
        assert_eq!(requests[0].2.as_ref().unwrap()["restore"], "before-update");
        let patch = requests[1].2.as_ref().unwrap();
        assert_eq!(patch["config"]["security.privileged"], "false");
        assert_eq!(patch["config"]["security.nesting"], "true");
        // Only the security keys: limits and devices stay as restored.
        assert_eq!(patch["config"].as_object().unwrap().len(), 2);
        assert!(patch.get("devices").is_none());
    }

    #[tokio::test]
    async fn incus_create_surfaces_api_errors() {
        let mock = Arc::new(MockTransport::default());
        mock.responses.lock().unwrap().push_back((
            409,
            serde_json::json!({ "error": "Instance 'allternit-sub-y' already exists" }),
        ));
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock)));
        let error = backend.create(&spec("allternit-sub-y")).await.unwrap_err();
        assert!(
            matches!(error, ProvisionError::Api { status: 409, .. }),
            "create conflict must surface as an Api error, got {error}"
        );
    }

    #[tokio::test]
    async fn incus_start_stop_delete_wrap_state_actions() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));

        for action in ["start", "stop"] {
            mock.responses
                .lock()
                .unwrap()
                .push_back(create_operation_response("n1"));
            match action {
                "start" => backend.start("n1").await.unwrap(),
                _ => backend.stop("n1").await.unwrap(),
            }
        }
        mock.responses.lock().unwrap().push_back((
            200,
            serde_json::json!({ "metadata": { "status": "Stopped" } }),
        ));
        mock.responses
            .lock()
            .unwrap()
            .push_back(create_operation_response("n1"));
        backend.delete("n1").await.unwrap();

        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests[0].0, "PUT");
        assert_eq!(requests[0].1, "/1.0/instances/n1/state");
        assert_eq!(requests[0].2.as_ref().unwrap()["action"], "start");
        assert_eq!(requests[2].2.as_ref().unwrap()["action"], "stop");
        // A stopped instance is deleted straight away.
        assert_eq!(requests[4].0, "GET");
        assert_eq!(requests[4].1, "/1.0/instances/n1");
        assert_eq!(requests[5].0, "DELETE");
        assert_eq!(requests[5].1, "/1.0/instances/n1");
    }

    #[tokio::test]
    async fn incus_delete_force_stops_a_running_instance_first() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        mock.responses.lock().unwrap().push_back((
            200,
            serde_json::json!({ "metadata": { "status": "Running" } }),
        ));

        backend.delete("n1").await.unwrap();

        let requests = mock.requests.lock().unwrap();
        let calls: Vec<(&str, &str)> = requests
            .iter()
            .map(|(method, path, _)| (method.as_str(), path.as_str()))
            .collect();
        assert_eq!(
            calls,
            vec![
                ("GET", "/1.0/instances/n1"),
                ("PUT", "/1.0/instances/n1/state"),
                ("DELETE", "/1.0/instances/n1"),
            ]
        );
        let stop = requests[1].2.as_ref().unwrap();
        assert_eq!(stop["action"], "stop");
        assert_eq!(stop["force"], true);
    }

    #[tokio::test]
    async fn incus_status_maps_the_devpod_enum() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));

        for (incus_status, expected) in [
            ("Running", BackendStatus::Running),
            ("Stopped", BackendStatus::Stopped),
            ("Freezing", BackendStatus::Busy), // in-flight transitions are Busy
            ("Error", BackendStatus::Busy),    // unrecognized states are Busy, never silent Running
        ] {
            mock.responses.lock().unwrap().push_back((
                200,
                serde_json::json!({ "metadata": { "status": incus_status } }),
            ));
            assert_eq!(
                backend.status("n1").await.unwrap(),
                expected,
                "Incus status {incus_status}"
            );
        }

        // HTTP 404 is the NotFound *status* (reconcile's "missing" signal),
        // not an error — an Err here is what left the 09-05 ghost row.
        mock.responses
            .lock()
            .unwrap()
            .push_back((404, serde_json::json!({ "error": "Instance not found" })));
        assert_eq!(backend.status("n1").await.unwrap(), BackendStatus::NotFound);
    }

    #[tokio::test]
    async fn incus_state_changes_use_put_never_post() {
        // Incus 6.0.0 (verified on allternit-standby 2026-10-01):
        // POST /1.0/instances/<name>/state -> "not implemented" (HTTP 501),
        // PUT is the implemented verb. This was the 09-05 prod failure.
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        backend.start("n1").await.unwrap();
        backend.stop("n1").await.unwrap();
        let requests = mock.requests.lock().unwrap();
        for (method, path, _) in requests.iter().filter(|(_, path, _)| path.ends_with("/state")) {
            assert_eq!(method, "PUT", "{path}");
        }
    }

    #[tokio::test]
    async fn incus_cancel_snapshot_is_disk_only_and_published_as_an_image() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        {
            let mut responses = mock.responses.lock().unwrap();
            responses.push_back((404, serde_json::json!({ "error": "not found" }))); // alias lookup
            responses.push_back((404, serde_json::json!({ "error": "not found" }))); // leftover snapshot
            responses.push_back(create_operation_response("n1")); // snapshot
            responses.push_back((200, serde_json::json!({}))); // wait
            responses.push_back(create_operation_response("n1")); // publish
            responses.push_back((200, serde_json::json!({}))); // wait
            responses.push_back((200, serde_json::json!({}))); // drop snapshot
        }
        backend
            .snapshot_to_image("n1", "allternit-snap-n1", Some("zstd"))
            .await
            .unwrap();
        let requests = mock.requests.lock().unwrap().clone();
        let snapshot = requests
            .iter()
            .find(|(method, path, _)| method == "POST" && path == "/1.0/instances/n1/snapshots")
            .expect("snapshot request");
        assert_eq!(snapshot.2.as_ref().unwrap()["stateful"], false, "no CRIU memory state");
        let publish = requests
            .iter()
            .find(|(method, path, _)| method == "POST" && path == "/1.0/images")
            .expect("publish request");
        let body = publish.2.as_ref().unwrap();
        assert_eq!(body["source"]["type"], "snapshot");
        assert_eq!(body["source"]["name"], "n1/allternit-cancel");
        assert_eq!(body["aliases"][0]["name"], "allternit-snap-n1");
        assert_eq!(body["compression_algorithm"], "zstd");
        assert_eq!(
            requests.last().map(|(method, path, _)| (method.as_str(), path.as_str())),
            Some(("DELETE", "/1.0/instances/n1/snapshots/allternit-cancel")),
            "the instance snapshot is dropped once the image exists"
        );

        // Already published (retry after a partial failure): no new work.
        mock.requests.lock().unwrap().clear();
        mock.responses.lock().unwrap().push_back((200, serde_json::json!({ "metadata": { "target": "fp1" } })));
        backend.snapshot_to_image("n1", "allternit-snap-n1", None).await.unwrap();
        assert_eq!(mock.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn incus_delete_image_resolves_the_alias_and_tolerates_missing() {
        let mock = Arc::new(MockTransport::default());
        let backend = IncusHttpBackend::with_transport(Box::new(SharedTransport(mock.clone())));
        mock.responses
            .lock()
            .unwrap()
            .push_back((200, serde_json::json!({ "metadata": { "target": "abc123" } })));
        backend.delete_image("allternit-snap-n1").await.unwrap();
        assert!(mock
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|(method, path, _)| method == "DELETE" && path == "/1.0/images/abc123"));
        mock.responses
            .lock()
            .unwrap()
            .push_back((404, serde_json::json!({ "error": "not found" })));
        backend.delete_image("gone").await.unwrap();
    }
}

// ---------------------------------------------------------------------------
// Live-PG tests: the service against migrations_pg/014 in a scratch schema,
// following the schema-per-test pattern from node_resolution::tests.
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod pg_tests {
    use super::*;
    use std::collections::VecDeque;

    const MIGRATION_014: &str = include_str!("../../migrations_pg/014_provisioned_fleet.sql");
    const MIGRATION_018: &str =
        include_str!("../../migrations_pg/018_cloud_computer_provisioning.sql");
    const MIGRATION_019: &str = include_str!("../../migrations_pg/019_free_sleeping_computer.sql");
    // Retiring an instance removes its self-pairing (revoke_device).
    const MIGRATION_017: &str = include_str!("../../migrations_pg/017_paired_computers.sql");
    const MIGRATION_066: &str = include_str!("../../migrations_pg/066_paired_computer_orgs.sql");
    const MIGRATION_081: &str = include_str!("../../migrations_pg/081_paired_cloud_computers.sql");
    const MIGRATION_CREDIT: &str = include_str!("../../migrations_pg/132_credit_computers.sql");
    const MIGRATION_SSH_KEYS: &str = include_str!("../../migrations_pg/156_computer_ssh_keys.sql");
    const MIGRATION_PLAN_HOURS: &str = include_str!("../../migrations_pg/134_plan_computer_hours.sql");
    const MIGRATION_153: &str = include_str!("../../migrations_pg/153_computers_console.sql");

    async fn test_pool() -> PgPool {
        let url = "postgres://allternit:allternit_pg_2026@localhost:5432/allternit_test";
        let schema = format!("test_{}", uuid::Uuid::new_v4().simple());
        let schema_for_hook = schema.clone();
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(move |conn, _meta| {
                let schema = schema_for_hook.clone();
                Box::pin(async move {
                    sqlx::query(&format!("CREATE SCHEMA IF NOT EXISTS {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    sqlx::query(&format!("SET search_path TO {}", schema))
                        .execute(&mut *conn)
                        .await?;
                    Ok(())
                })
            })
            .connect(url)
            .await
            .unwrap()
    }

    /// Applies a migrations_pg file statement-by-statement to the scratch
    /// schema (same helper pattern as node_resolution::tests).
    async fn apply_migration_sql(pool: &PgPool, schema: &str, sql: &str) {
        let without_comments = sql
            .lines()
            .map(|line| line.split_once("--").map(|(code, _)| code).unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let rewritten = without_comments.replace("public.", &format!("{schema}."));
        for statement in rewritten.split(';') {
            let statement = statement.trim();
            if statement.is_empty() || statement.contains("OWNER TO") {
                continue;
            }
            sqlx::query(statement).execute(pool).await.unwrap();
        }
    }

    /// Stubs the FK targets of migration 014 and applies it — twice, proving
    /// the IF NOT EXISTS statements are idempotent — returning a pool whose
    /// schema carries the real migration DDL.
    async fn migrated_pool() -> PgPool {
        let pool = test_pool().await;
        sqlx::query("CREATE TABLE users (id TEXT PRIMARY KEY)").execute(&pool).await.unwrap();
        sqlx::query(
            "CREATE TABLE billing_subscriptions (stripe_subscription_id TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users(id), status TEXT NOT NULL DEFAULT 'active', plan_id TEXT, provider TEXT NOT NULL DEFAULT 'stripe', store_environment TEXT, current_period_end TIMESTAMPTZ)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("CREATE TABLE runtime_pairings (id TEXT PRIMARY KEY)")
            .execute(&pool)
            .await
            .unwrap();
        // The delete/bind paths touch runtime_devices (device revocation).
        sqlx::query(
            r#"
            CREATE TABLE runtime_devices (
                id TEXT PRIMARY KEY,
                user_id TEXT,
                name TEXT,
                status TEXT NOT NULL DEFAULT 'offline',
                credential_expires_at TIMESTAMPTZ,
                revoked_at TIMESTAMPTZ,
                created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let schema: String =
            sqlx::query_scalar("SELECT current_schema()").fetch_one(&pool).await.unwrap();
        sqlx::query("CREATE TABLE plan_tiers (id TEXT PRIMARY KEY, display_name TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        apply_migration_sql(&pool, &schema, MIGRATION_014).await;
        apply_migration_sql(&pool, &schema, MIGRATION_014).await;
        apply_migration_sql(&pool, &schema, MIGRATION_018).await;
        apply_migration_sql(&pool, &schema, MIGRATION_018).await;
        apply_migration_sql(&pool, &schema, MIGRATION_019).await;
        apply_migration_sql(&pool, &schema, MIGRATION_019).await;
        apply_migration_sql(&pool, &schema, MIGRATION_CREDIT).await;
        apply_migration_sql(&pool, &schema, MIGRATION_CREDIT).await;
        for sql in [MIGRATION_017, MIGRATION_066, MIGRATION_081] {
            apply_migration_sql(&pool, &schema, sql).await;
        }
        // Computers console columns (location, template) the create path writes.
        apply_migration_sql(&pool, &schema, MIGRATION_153).await;
        create_schedules_stub(&pool).await;
        sqlx::query("INSERT INTO users (id) VALUES ('user_1'), ('user_2')")
            .execute(&pool)
            .await
            .unwrap();
        // FK targets for the subscription ids the tests provision against.
        sqlx::query(
            "INSERT INTO billing_subscriptions (stripe_subscription_id, user_id, status) VALUES ('sub_1', 'user_1', 'active'), ('sub_2', 'user_1', 'active'), ('sub_9', 'user_2', 'active'), ('sub_s', 'user_2', 'active')",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    /// The cloud `schedules` columns the free-computer sweep reads.
    async fn create_schedules_stub(pool: &PgPool) {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS schedules (id TEXT PRIMARY KEY, owner_id TEXT, enabled BOOLEAN DEFAULT TRUE, next_run_at TIMESTAMPTZ)",
        )
        .execute(pool)
        .await
        .unwrap();
    }

    async fn insert_host(pool: &PgPool, id: &str, cpu: i64, mem: i64, disk: i64) {
        sqlx::query(
            r#"
            INSERT INTO provisioned_hosts (
                id, name, incus_endpoint, cpu_cores_total, memory_mb_total, disk_gb_total
            ) VALUES ($1, $1, 'https://incus.example.com:8443', $2, $3, $4)
            "#,
        )
        .bind(id)
        .bind(cpu as i32)
        .bind(mem)
        .bind(disk)
        .execute(pool)
        .await
        .unwrap();
    }

    /// Fixed defaults so the tests are immune to the outer environment.
    fn test_defaults() -> ProvisionDefaults {
        ProvisionDefaults {
            image: "allternit-desktop".to_string(),
            cpu_cores: 2,
            memory_mb: 2048,
            disk_gb: 20,
            profiles: vec!["default".to_string()],
            release_url: "https://releases.example.com/allternit-api.tar.gz".to_string(),
            binary_sha256: Some("abc123".to_string()),
            jwks_url: "https://api.allternit.com/api/v1/auth/dp-jwks".to_string(),
            api_base: "https://api.allternit.com".to_string(),
            storage_pool: "default".to_string(),
            pairing_ttl: Duration::hours(24),
            desktop_uid: 0,
            desktop_gid: 0,
            node_init: false,
            snapshot_compression: None,
        }
    }

    #[derive(Debug, Default)]
    pub(crate) struct MockBackend {
        pub(crate) created: Mutex<Vec<ProvisionSpec>>,
        pub(crate) calls: Mutex<Vec<String>>,
        statuses: Mutex<VecDeque<Result<BackendStatus, ProvisionError>>>,
        files: Mutex<Vec<InstanceFile>>,
        fail_create: bool,
        /// Reports provider "orgo" (as the registry's Orgo backend would).
        orgo: bool,
        /// First boot runs in the background, as on Orgo.
        background: bool,
        fail_start: bool,
        fail_ping: bool,
    }

    #[async_trait]
    impl ProvisionBackend for MockBackend {
        fn provider(&self) -> &'static str {
            if self.orgo {
                ORGO_SCHEME
            } else {
                "incus"
            }
        }
        fn provisions_in_background(&self) -> bool {
            self.background
        }
        async fn ping(&self) -> Result<(), ProvisionError> {
            if self.fail_ping {
                return Err(ProvisionError::Request("no route to host".to_string()));
            }
            Ok(())
        }
        async fn create(&self, spec: &ProvisionSpec) -> Result<(), ProvisionError> {
            self.created.lock().unwrap().push(spec.clone());
            if self.fail_create {
                return Err(ProvisionError::Api {
                    status: 500,
                    message: "mock create failure".to_string(),
                });
            }
            Ok(())
        }
        async fn start(&self, name: &str) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("start:{name}"));
            if self.fail_start {
                return Err(ProvisionError::Api { status: 502, message: "mock first boot failure".to_string() });
            }
            Ok(())
        }
        async fn stop(&self, name: &str) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("stop:{name}"));
            Ok(())
        }
        async fn status(&self, _name: &str) -> Result<BackendStatus, ProvisionError> {
            self.statuses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(BackendStatus::Running))
        }
        async fn resize(
            &self,
            name: &str,
            size: ComputerSize,
            _storage_pool: &str,
        ) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!(
                "resize:{name}:{}c/{}m/{}g",
                size.cpu_cores, size.memory_mb, size.disk_gb
            ));
            Ok(())
        }

        async fn delete(&self, name: &str) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("delete:{name}"));
            Ok(())
        }
        async fn snapshot_to_image(
            &self,
            name: &str,
            alias: &str,
            _compression: Option<&str>,
        ) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("snapshot:{name}->{alias}"));
            Ok(())
        }
        async fn delete_image(&self, alias: &str) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("delete_image:{alias}"));
            Ok(())
        }
        async fn push_file(&self, name: &str, file: &InstanceFile) -> Result<(), ProvisionError> {
            self.calls.lock().unwrap().push(format!("push:{name}:{}", file.path));
            self.files.lock().unwrap().push(file.clone());
            Ok(())
        }
    }

    #[derive(Debug)]
    struct StaticRegistry {
        backend: Arc<MockBackend>,
    }

    #[async_trait]
    impl BackendRegistry for StaticRegistry {
        async fn backend(
            &self,
            _host_id: &str,
            _endpoint: &str,
        ) -> Result<Arc<dyn ProvisionBackend>, ApiError> {
            Ok(self.backend.clone())
        }
    }

    /// Adds the provisioning schema (migrations 014 + 018) to another test
    /// module's scratch pool, which must already have users,
    /// billing_subscriptions (with plan_id) and plan_tiers.
    pub(crate) async fn add_provisioning_schema(pool: &PgPool) {
        sqlx::query("CREATE TABLE IF NOT EXISTS runtime_pairings (id TEXT PRIMARY KEY)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS runtime_devices (id TEXT PRIMARY KEY, status TEXT, revoked_at TIMESTAMPTZ)",
        )
        .execute(pool)
        .await
        .unwrap();
        let schema: String =
            sqlx::query_scalar("SELECT current_schema()").fetch_one(pool).await.unwrap();
        apply_migration_sql(pool, &schema, MIGRATION_014).await;
        apply_migration_sql(pool, &schema, MIGRATION_018).await;
        apply_migration_sql(pool, &schema, MIGRATION_019).await;
        // Migration 153's provisioned_instances columns (location, template); its
        // paired_computers half needs tables this helper does not create.
        for col in ["location", "template"] {
            sqlx::query(&format!("ALTER TABLE provisioned_instances ADD COLUMN IF NOT EXISTS {col} TEXT"))
                .execute(pool)
                .await
                .unwrap();
        }
        create_schedules_stub(pool).await;
        insert_host(pool, "host_a", 16, 32768, 200).await;
    }

    pub(crate) fn service(pool: PgPool, backend: Arc<MockBackend>) -> ProvisioningService {
        ProvisioningService::with_registry(pool, Arc::new(StaticRegistry { backend }))
            .with_defaults(test_defaults())
            .with_routing(ComputeRouting::default())
    }

    #[tokio::test]
    async fn migration_014_applies_idempotently() {
        let pool = migrated_pool().await;
        // Real DDL round-trips: insert a host + instance + an open session.
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        sqlx::query(
            r#"
            INSERT INTO provisioned_instances (id, user_id, host_id, incus_name, status)
            VALUES ('pi_1', 'user_1', 'host_a', 'allternit-sub-pi1', 'running')
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id) VALUES ('pus_1', 'pi_1', 'user_1')",
        )
        .execute(&pool)
        .await
        .unwrap();
        // The one-open-session partial unique index holds.
        let result = sqlx::query(
            "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id) VALUES ('pus_2', 'pi_1', 'user_1')",
        )
        .execute(&pool)
        .await;
        assert!(result.is_err(), "a second open session must violate the partial unique index");
        // The status vocabulary is pinned by the CHECK.
        let result = sqlx::query(
            "UPDATE provisioned_instances SET status = 'bogus' WHERE id = 'pi_1'",
        )
        .execute(&pool)
        .await;
        assert!(result.is_err(), "the status CHECK must reject unknown states");
        // The pairing-link column landed on runtime_pairings.
        let column: Option<String> = sqlx::query_scalar(
            "SELECT column_name FROM information_schema.columns WHERE table_name = 'runtime_pairings' AND column_name = 'provisioned_instance_id'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert_eq!(column.as_deref(), Some("provisioned_instance_id"));
    }

    #[tokio::test]
    async fn create_allocates_best_host_and_feeds_init_parameters() {
        let pool = migrated_pool().await;
        // Host b has more free memory -> bin-pack lands there first.
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        insert_host(&pool, "host_b", 8, 16384, 100).await;
        sqlx::query("UPDATE provisioned_hosts SET memory_mb_allocated = 2048 WHERE id = 'host_b'")
            .execute(&pool)
            .await
            .unwrap();
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());

        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(view.status, "provisioning");
        assert_eq!(view.host_id.as_deref(), Some("host_b"));
        assert!(view.device_id.is_none());

        // The backend got the full spec: the allternit-desktop image, a
        // deterministic name, and cloud-init carrying the bootstrap contract
        // (the legacy init.sh is off by default).
        let created = backend.created.lock().unwrap();
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].name, view.incus_name);
        assert_eq!(created[0].name, incus_name_for("user_1", Some("sub_1")));
        assert_eq!(created[0].image, "local:allternit-desktop");
        let user_data = &created[0].user_data;
        assert!(user_data.contains("#cloud-config"));
        assert!(user_data.contains(BOOTSTRAP_PATH));
        assert!(user_data.contains(&format!("\"instance_id\":\"{}\"", view.id)));
        assert!(!user_data.contains("allternit-node-init"));
        drop(created);
        // The bootstrap file is pushed through the Incus file API before
        // the first start, so it does not depend on cloud-init.
        let calls = backend.calls.lock().unwrap().clone();
        let push = calls.iter().position(|call| call == &format!("push:{}:{BOOTSTRAP_PATH}", view.incus_name));
        let start = calls.iter().position(|call| call == &format!("start:{}", view.incus_name));
        assert!(push.is_some() && start.is_some() && push < start, "{calls:?}");
        let file = backend.files.lock().unwrap()[0].clone();
        assert_eq!(file.mode, "0600");
        let contract: serde_json::Value = serde_json::from_slice(&file.content).unwrap();
        assert_eq!(contract["api"], "https://api.allternit.com");
        assert_eq!(contract["instance_id"], view.id.as_str());
        assert_eq!(contract["user_id"], "user_1");
        let token = contract["token"].as_str().unwrap().to_string();

        // The instance row holds the *hash* of the one-time code, never the code.
        let code_hash: Option<String> =
            sqlx::query_scalar("SELECT pairing_code_hash FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        let code_hash = code_hash.expect("a fresh pairing code hash is stored");
        assert_eq!(code_hash.len(), 64, "sha256 hex");
        assert_eq!(code_hash, crate::routes::runtime_pairing::sha256_hex(token.as_bytes()));

        // The allocation ledger moved by exactly one default slot.
        let allocated: (i32, i64, i64) =
            sqlx::query_as("SELECT cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated FROM provisioned_hosts WHERE id = 'host_b'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(allocated, (2, 4096, 20));
    }

    #[tokio::test]
    async fn create_refuses_duplicates_and_empty_fleet() {
        let pool = migrated_pool().await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend);

        let error = service.create("user_1", Some("sub_1")).await.unwrap_err();
        assert!(
            matches!(error, ApiError::ServiceUnavailable(_)),
            "no fleet hosts -> ServiceUnavailable, got {error}"
        );

        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        // Idempotent: a repeat (Stripe redelivery) returns the same instance.
        let again = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(again.id, view.id, "one instance per subscription, no error");
        // A different subscription for the same user is a different instance;
        // capacity permitting.
        let other = service.create("user_1", Some("sub_2")).await.unwrap();
        assert_ne!(view.id, other.id);
    }

    #[tokio::test]
    async fn create_backend_failure_marks_error_and_releases_capacity() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend {
            fail_create: true,
            ..Default::default()
        });
        let service = service(pool.clone(), backend);

        let error = service.create("user_1", Some("sub_1")).await.unwrap_err();
        assert!(matches!(error, ApiError::ServiceUnavailable(_)));

        let (status, message): (String, Option<String>) = sqlx::query_as(
            "SELECT status, error_message FROM provisioned_instances WHERE user_id = 'user_1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(status, "error");
        assert!(message.unwrap().contains("mock create failure"));

        // The failed attempt must not hold capacity hostage.
        let allocated: (i32, i64, i64) = sqlx::query_as(
            "SELECT cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated FROM provisioned_hosts WHERE id = 'host_a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(allocated, (0, 0, 0));
    }

    #[tokio::test]
    async fn start_stop_drive_state_machine_and_metering() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();

        // provisioning cannot be started/stopped directly.
        assert!(matches!(
            service.start(&view.id, "user_1").await.unwrap_err(),
            ApiError::BadRequest(_)
        ));

        // Simulate the pairing bind flipping the instance to running.
        crate::services::provisioning::activate_registered_device(&pool, &view.id)
            .await
            .unwrap();
        let open_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open_sessions, 1, "bind opens exactly one run interval");

        // stop: backend stop, transition, closed interval, timestamps.
        let stopped = service.stop(&view.id, "user_1").await.unwrap();
        assert_eq!(stopped.status, "stopped");
        assert!(stopped.last_stopped_at.is_some());
        assert!(backend.calls.lock().unwrap().contains(&format!("stop:{}", view.incus_name)));
        let open_sessions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open_sessions, 0);
        let closed: (Option<DateTime<Utc>>, String) = sqlx::query_as(
            "SELECT ended_at, stop_reason FROM provisioned_instance_usage_sessions WHERE instance_id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(closed.0.is_some());
        assert_eq!(closed.1, "user_stopped");

        // start again: new open interval; usage sums closed + open seconds.
        let started = service.start(&view.id, "user_1").await.unwrap();
        assert_eq!(started.status, "running");
        assert!(started.last_started_at.is_some());
        let usage = service
            .usage(&view.id, "user_1", Utc::now() - Duration::hours(1))
            .await
            .unwrap();
        assert!(usage >= 0);

        // Wrong user sees nothing (no cross-tenant existence leak).
        assert!(matches!(
            service.stop(&view.id, "user_2").await.unwrap_err(),
            ApiError::NotFound(_)
        ));
    }

    #[tokio::test]
    async fn usage_summary_counts_closed_and_open_sessions_per_period() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        sqlx::query(
            r#"
            INSERT INTO provisioned_instances (id, user_id, incus_name, status)
            VALUES ('pi_1', 'user_1', 'allternit-sub-pi1', 'running')
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        // Closed hour-long session within the period, another outside it,
        // and one still-open interval counted to now.
        for (id, started, ended, duration) in [
            ("pus_in", "1 hour", "30 minutes", 1800_i64),
            ("pus_out", "10 days", "9 days", 3600_i64),
        ] {
            sqlx::query(
                r#"
                INSERT INTO provisioned_instance_usage_sessions
                    (id, instance_id, user_id, started_at, ended_at, duration_seconds)
                VALUES ($1, 'pi_1', 'user_1', NOW() - $2::interval, NOW() - $3::interval, $4)
                "#,
            )
            .bind(id)
            .bind(started)
            .bind(ended)
            .bind(duration)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id, started_at) VALUES ('pus_open', 'pi_1', 'user_1', NOW() - interval '90 seconds')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let total = usage_summary(&pool, "pi_1", Utc::now() - Duration::hours(24)).await.unwrap();
        assert!(total >= 1800 + 89, "closed 1800s + ~90s open, got {total}");
        assert!(total <= 1800 + 95, "the out-of-period session must not count, got {total}");

        // Period query: since-now excludes everything older than a moment ago.
        let recent = usage_summary(&pool, "pi_1", Utc::now()).await.unwrap();
        assert!(recent <= 95, "only the fresh open interval counts, got {recent}");
    }

    #[tokio::test]
    async fn delete_tears_down_backend_row_session_device_and_allocation() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();

        // Bind a device row the delete must revoke.
        sqlx::query(
            r#"
            INSERT INTO runtime_devices (id, user_id, name, credential_expires_at, status)
            VALUES ('rt_1', 'user_1', 'provisioned', CURRENT_TIMESTAMP + interval '30 days', 'online')
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        bind_device_slot(&mut tx, &view.id, "rt_1").await.unwrap();
        tx.commit().await.unwrap();
        activate_registered_device(&pool, &view.id).await.unwrap();
        // Its self-pairing as a Factory peer goes with it; a hand-paired
        // computer of the same owner stays.
        sqlx::query(
            "INSERT INTO paired_computers (id, user_id, name, secret_hash, provisioned_instance_id)
             VALUES ('pc_cloud', 'user_1', 'Cloud computer', 'x', $1), ('pc_mac', 'user_1', 'Mac', 'y', NULL)",
        )
        .bind(&view.id)
        .execute(&pool)
        .await
        .unwrap();

        let deleted = service.delete(&view.id, "user_1").await.unwrap();
        let paired: Vec<String> = sqlx::query_scalar("SELECT id FROM paired_computers ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(paired, ["pc_mac"], "the cloud computer's pairing is removed with it");
        assert_eq!(deleted.status, "deleted");
        assert!(backend.calls.lock().unwrap().contains(&format!("delete:{}", view.incus_name)));

        let device_status: String =
            sqlx::query_scalar("SELECT status FROM runtime_devices WHERE id = 'rt_1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(device_status, "revoked", "the bound node must stop resolving");
        let allocated: (i32, i64) =
            sqlx::query_as("SELECT cpu_cores_allocated, memory_mb_allocated FROM provisioned_hosts WHERE id = 'host_a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(allocated, (0, 0));
        let stop_reason: String = sqlx::query_scalar(
            "SELECT stop_reason FROM provisioned_instance_usage_sessions WHERE instance_id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stop_reason, "deleted");
    }

    #[tokio::test]
    async fn pairing_bind_flow_validates_consumes_and_activates() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend);
        let view = service.create("user_1", Some("sub_1")).await.unwrap();

        // create() stores only the hash of the one-time code, so for the
        // accept paths point the row at a known code's hash (the reject
        // paths work against whatever hash is stored).
        let error = validate_provisioned_bootstrap(&pool, Some(&view.id), Some("wrong-code"))
            .await
            .unwrap_err();
        assert!(matches!(error, ApiError::Unauthorized(_)));

        let known_code = "known-bootstrap-code";
        sqlx::query("UPDATE provisioned_instances SET pairing_code_hash = $1 WHERE id = $2")
            .bind(crate::routes::runtime_pairing::sha256_hex(known_code.as_bytes()))
            .bind(&view.id)
            .execute(&pool)
            .await
            .unwrap();

        let user = validate_provisioned_bootstrap(&pool, Some(&view.id), Some(known_code))
            .await
            .unwrap();
        assert_eq!(user, "user_1");

        // A second device cannot steal the slot.
        let mut tx = pool.begin().await.unwrap();
        bind_device_slot(&mut tx, &view.id, "rt_1").await.unwrap();
        tx.commit().await.unwrap();
        let error = validate_provisioned_bootstrap(&pool, Some(&view.id), Some(known_code))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ApiError::Unauthorized(_)),
            "a bound instance rejects further bootstrap codes, got {error}"
        );

        // Expired codes are rejected and the slot still cannot be claimed by
        // a fresh (unbound) instance whose code lapsed.
        let view2 = service.create("user_2", Some("sub_9")).await.unwrap();
        sqlx::query(
            "UPDATE provisioned_instances SET pairing_expires_at = NOW() - interval '1 minute' WHERE id = $1",
        )
        .bind(&view2.id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE provisioned_instances SET pairing_code_hash = $1 WHERE id = $2")
            .bind(crate::routes::runtime_pairing::sha256_hex(known_code.as_bytes()))
            .bind(&view2.id)
            .execute(&pool)
            .await
            .unwrap();
        let error = validate_provisioned_bootstrap(&pool, Some(&view2.id), Some(known_code))
            .await
            .unwrap_err();
        assert!(matches!(error, ApiError::TokenExpired(_)));

        // Activation flips the row to running, consumes the code, opens the
        // run interval.
        activate_registered_device(&pool, &view.id).await.unwrap();
        let row: (String, Option<String>, Option<DateTime<Utc>>) = sqlx::query_as(
            "SELECT status, pairing_code_hash, last_started_at FROM provisioned_instances WHERE id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row.0, "running");
        assert!(row.1.is_none(), "the one-time code is consumed at bind");
        assert!(row.2.is_some());
    }

    #[tokio::test]
    async fn reconcile_converges_status_and_metering_from_backend_truth() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());

        // provisioning + backend Running -> running (backend truth wins when
        // the pairing exchange has not fired yet).
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        service.reconcile_all().await.unwrap();
        let status: String =
            sqlx::query_scalar("SELECT status FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "running");

        // running + backend Stopped -> stopped, interval closed.
        backend
            .statuses
            .lock()
            .unwrap()
            .push_back(Ok(BackendStatus::Stopped));
        service.reconcile_all().await.unwrap();
        let status: String =
            sqlx::query_scalar("SELECT status FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "stopped");
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open, 0);

        // stopped + backend Running -> running again, fresh interval.
        backend
            .statuses
            .lock()
            .unwrap()
            .push_back(Ok(BackendStatus::Running));
        service.reconcile_all().await.unwrap();
        let status: String =
            sqlx::query_scalar("SELECT status FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "running");

        // NotFound -> error "missing" (never a running ghost), capacity freed.
        backend
            .statuses
            .lock()
            .unwrap()
            .push_back(Ok(BackendStatus::NotFound));
        service.reconcile_all().await.unwrap();
        let (status, message): (String, Option<String>) =
            sqlx::query_as("SELECT status, error_message FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "error");
        assert!(message.unwrap().starts_with("missing:"));
        let allocated: i64 =
            sqlx::query_scalar("SELECT memory_mb_allocated FROM provisioned_hosts WHERE id = 'host_a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(allocated, 0);
    }

    async fn pairing_hash(pool: &PgPool, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT pairing_code_hash FROM provisioned_instances WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    async fn status_of(pool: &PgPool, id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM provisioned_instances WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn create_sizes_from_the_plan_and_is_idempotent() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        sqlx::query("UPDATE billing_subscriptions SET plan_id = 'super' WHERE stripe_subscription_id = 'sub_1'")
            .execute(&pool)
            .await
            .unwrap();
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());

        let first = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!((first.cpu_cores, first.memory_mb, first.disk_gb), (4, 8192, 40), "Max base");
        assert_eq!(first.plan_id.as_deref(), Some("super"));
        let spec = backend.created.lock().unwrap()[0].clone();
        assert_eq!((spec.cpu_cores, spec.memory_mb, spec.disk_gb), (4, 8192, 40));

        for _ in 0..3 {
            let again = service.create("user_1", Some("sub_1")).await.unwrap();
            assert_eq!(again.id, first.id);
        }
        assert_eq!(backend.created.lock().unwrap().len(), 1, "no duplicate container");
        let allocated: (i32, i64, i64) = sqlx::query_as(
            "SELECT cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated FROM provisioned_hosts WHERE id = 'host_a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(allocated, (4, 8192, 40), "allocated once");

        // Plans without sizing fall back to the env defaults.
        let (_, size) = service.plan_size(Some("sub_2")).await;
        assert_eq!(size, ComputerSize { cpu_cores: 2, memory_mb: 2048, disk_gb: 20 });
        for (plan, expected) in [("plus", (2, 4096, 20)), ("ultra", (8, 16384, 80))] {
            sqlx::query("UPDATE billing_subscriptions SET plan_id = $1 WHERE stripe_subscription_id = 'sub_2'")
                .bind(plan)
                .execute(&pool)
                .await
                .unwrap();
            let (_, size) = service.plan_size(Some("sub_2")).await;
            assert_eq!((size.cpu_cores, size.memory_mb, size.disk_gb), expected, "{plan}");
        }
        let burst: (i32, i64) = sqlx::query_as(
            "SELECT computer_burst_vcpu, computer_burst_memory_mb FROM plan_tiers WHERE id = 'ultra'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(burst, (16, 32768));
    }

    #[tokio::test]
    async fn a_paid_computer_waits_for_a_server_then_gets_created() {
        let pool = migrated_pool().await;
        // Only plan subscriptions count; give sub_1 a plan, leave the rest planless.
        sqlx::query("UPDATE billing_subscriptions SET plan_id = 'plus' WHERE stripe_subscription_id = 'sub_1'")
            .execute(&pool)
            .await
            .unwrap();
        // A hand-made comp row (not a Stripe subscription) is never picked up.
        sqlx::query(
            "INSERT INTO billing_subscriptions (stripe_subscription_id, user_id, status, plan_id) VALUES ('admin-comp-ultra', 'user_2', 'active', 'ultra')",
        )
        .execute(&pool)
        .await
        .unwrap();
        // A server too small for Plus (2 vCPU / 4 GB).
        insert_host(&pool, "host_small", 1, 1024, 10).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());

        assert!(service.create("user_1", Some("sub_1")).await.is_err(), "no room");
        assert_eq!(service.ensure_waiting_paid().await.unwrap(), 1, "still waiting");
        assert!(backend.created.lock().unwrap().is_empty());

        // A server is added: the next sweep creates it.
        insert_host(&pool, "host_new", 8, 16384, 200).await;
        assert_eq!(service.ensure_waiting_paid().await.unwrap(), 1);
        let created = backend.created.lock().unwrap().clone();
        assert_eq!(created.len(), 1);
        assert_eq!((created[0].cpu_cores, created[0].memory_mb), (2, 4096));

        // Sleeping or waking computers retain their disk and subscription.
        for status in ["running", "sleeping", "waking"] {
            sqlx::query("UPDATE provisioned_instances SET status=$1 WHERE subscription_id='sub_1'")
                .bind(status)
                .execute(&pool)
                .await
                .unwrap();
            assert_eq!(service.ensure_waiting_paid().await.unwrap(), 0);
        }
        assert_eq!(backend.created.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn only_current_production_store_plans_enter_the_opt_in_sweep() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_store", 8, 16384, 200).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        sqlx::query("INSERT INTO billing_subscriptions
            (user_id, stripe_subscription_id, status, plan_id, provider, store_environment,current_period_end) VALUES
            ('user_1','apple:eligible','active','plus','apple','production',now()+interval '1 day'),
            ('user_2','google:expired','active','plus','google','production',now()-interval '1 day'),
            ('user_2','apple:test','active','plus','apple','sandbox',now()+interval '1 day')")
            .execute(&pool).await.unwrap();
        assert_eq!(service.ensure_waiting_plans(false).await.unwrap(), 0);
        assert_eq!(service.ensure_waiting_plans(true).await.unwrap(), 1);
        assert_eq!(service.ensure_waiting_plans(true).await.unwrap(), 0);
        assert_eq!(backend.created.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_plan_change_resizes_the_live_computer() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        let set_plan = |plan: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query("UPDATE billing_subscriptions SET plan_id = $1 WHERE stripe_subscription_id = 'sub_1'")
                    .bind(plan)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        let allocated = || {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (i32, i64, i64)>(
                    "SELECT cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated FROM provisioned_hosts WHERE id = 'host_a'",
                )
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        set_plan("plus").await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let first = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!((first.cpu_cores, first.memory_mb, first.disk_gb), (2, 4096, 20));
        // A computer still being created is left alone; by the time anyone
        // changes plans it is running.
        set_plan("super").await;
        let still_creating = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(still_creating.cpu_cores, 2);
        sqlx::query("UPDATE provisioned_instances SET status = 'running' WHERE id = $1")
            .bind(&first.id)
            .execute(&pool)
            .await
            .unwrap();

        // Upgrade in the billing portal: the next delivery resizes in place.
        set_plan("super").await;
        let upgraded = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(upgraded.id, first.id);
        assert_eq!((upgraded.cpu_cores, upgraded.memory_mb, upgraded.disk_gb), (4, 8192, 40));
        assert_eq!(upgraded.plan_id.as_deref(), Some("super"));
        assert_eq!(allocated().await, (4, 8192, 40));
        assert!(backend
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call.starts_with("resize:") && call.ends_with(":4c/8192m/40g")));
        assert_eq!(backend.created.lock().unwrap().len(), 1, "resized, not re-created");

        // Downgrade: CPU and memory shrink, the disk keeps its size.
        set_plan("plus").await;
        let downgraded = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!((downgraded.cpu_cores, downgraded.memory_mb, downgraded.disk_gb), (2, 4096, 40));
        assert_eq!(allocated().await, (2, 4096, 40));

        // No room on the host: the computer keeps its size.
        sqlx::query("UPDATE provisioned_hosts SET cpu_cores_total = 3 WHERE id = 'host_a'")
            .execute(&pool)
            .await
            .unwrap();
        set_plan("ultra").await;
        let kept = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!((kept.cpu_cores, kept.memory_mb, kept.disk_gb), (2, 4096, 40));
        assert_eq!(allocated().await, (2, 4096, 40));
    }

    #[tokio::test]
    async fn create_retires_a_failed_attempt_and_reuses_the_name() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let failing = Arc::new(MockBackend {
            fail_create: true,
            ..MockBackend::default()
        });
        assert!(service(pool.clone(), failing).create("user_1", Some("sub_1")).await.is_err());
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(view.status, "provisioning");
        assert_eq!(view.incus_name, incus_name_for("user_1", Some("sub_1")));
        assert!(backend.calls.lock().unwrap()[0].starts_with("delete:"), "half-created container removed first");
        let statuses: Vec<String> = sqlx::query_scalar(
            "SELECT status FROM provisioned_instances WHERE subscription_id = 'sub_1' ORDER BY created_at",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(statuses, vec!["deleted".to_string(), "provisioning".to_string()]);
    }

    #[tokio::test]
    async fn bootstrap_token_survives_reconcile_and_is_single_use() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        let file = backend.files.lock().unwrap()[0].clone();
        let contract: serde_json::Value = serde_json::from_slice(&file.content).unwrap();
        let token = contract["token"].as_str().unwrap().to_string();

        // The container boots before the Desktop redeems: reconcile flips the
        // row to running but must not burn the token.
        service.reconcile_all().await.unwrap();
        assert_eq!(status_of(&pool, &view.id).await, "running");
        assert!(pairing_hash(&pool, &view.id).await.is_some());

        // Redeem: the bare token resolves to its instance and validates; a
        // crash before exchange can retry (validation does not consume).
        let resolved = provisioned_instance_for_bootstrap_token(&pool, &token).await.unwrap();
        assert_eq!(resolved, view.id);
        for _ in 0..2 {
            let user = validate_provisioned_bootstrap(&pool, Some(&view.id), Some(&token)).await.unwrap();
            assert_eq!(user, "user_1");
        }
        assert!(provisioned_instance_for_bootstrap_token(&pool, "wrong").await.is_err());

        // Exchange binds the device and consumes the token.
        let mut transaction = pool.begin().await.unwrap();
        bind_device_slot(&mut transaction, &view.id, "rt_1").await.unwrap();
        transaction.commit().await.unwrap();
        activate_registered_device(&pool, &view.id).await.unwrap();
        assert!(pairing_hash(&pool, &view.id).await.is_none());
        assert!(provisioned_instance_for_bootstrap_token(&pool, &token).await.is_err());
        assert!(validate_provisioned_bootstrap(&pool, Some(&view.id), Some(&token)).await.is_err());
        let mut transaction = pool.begin().await.unwrap();
        assert!(bind_device_slot(&mut transaction, &view.id, "rt_2").await.is_err());
    }

    #[tokio::test]
    async fn unpaid_stops_and_keeps_the_computer_until_paid_or_cancelled() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        service.reconcile_all().await.unwrap(); // running
        let name = view.incus_name.clone();
        let alias = snapshot_alias_for(&name);

        // Unpaid: stopped, kept, no deletion date, no snapshot.
        let suspended = service
            .suspend_for_subscription("user_1", "sub_1", SuspendReason::Unpaid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(suspended.status, "suspended");
        assert!(suspended.delete_after.is_none());
        {
            let calls = backend.calls.lock().unwrap();
            assert!(calls.contains(&format!("stop:{name}")));
            assert!(!calls.iter().any(|call| call.starts_with("snapshot:")), "{calls:?}");
        }
        // The lifecycle sweep neither snapshots nor deletes it, even much later.
        service.sweep_lifecycle(Utc::now() + Duration::days(90)).await.unwrap();
        assert_eq!(status_of(&pool, &view.id).await, "suspended");
        assert!(!backend.calls.lock().unwrap().iter().any(|call| call.starts_with("snapshot:") || call.starts_with("delete:")));

        // Paying again resumes it (create finds the suspended row).
        let resumed = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(resumed.id, view.id);
        assert_ne!(status_of(&pool, &view.id).await, "suspended");

        // Unpaid again, then the final cancel: deletion scheduled + snapshot.
        service.suspend_for_subscription("user_1", "sub_1", SuspendReason::Unpaid).await.unwrap();
        let cancelled = service
            .suspend_for_subscription("user_1", "sub_1", SuspendReason::Cancelled)
            .await
            .unwrap()
            .unwrap();
        let days = (cancelled.delete_after.expect("deletion scheduled on cancel") - Utc::now()).num_days();
        assert!((29..=30).contains(&days), "{days}");
        assert!(backend.calls.lock().unwrap().contains(&format!("snapshot:{name}->{alias}")));
    }

    #[tokio::test]
    async fn cancel_stops_snapshots_deletes_after_30_days_and_expires_snapshot_after_6_months() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        service.reconcile_all().await.unwrap(); // running

        assert!(service.suspend_for_subscription("user_1", "sub_none", SuspendReason::Cancelled).await.unwrap().is_none());
        let suspended = service.suspend_for_subscription("user_1", "sub_1", SuspendReason::Cancelled).await.unwrap().unwrap();
        assert_eq!(suspended.status, "suspended");
        let name = view.incus_name.clone();
        let alias = snapshot_alias_for(&name);
        {
            let calls = backend.calls.lock().unwrap();
            assert!(calls.contains(&format!("stop:{name}")));
            assert!(calls.contains(&format!("snapshot:{name}->{alias}")));
        }
        let delete_after = suspended.delete_after.expect("deletion scheduled");
        let days = (delete_after - Utc::now()).num_days();
        assert!((29..=30).contains(&days), "{days}");
        let snapshot_expires = suspended.snapshot_expires_at.expect("snapshot expiry");
        let snapshot_days = (snapshot_expires - Utc::now()).num_days();
        assert!((180..=185).contains(&snapshot_days), "{snapshot_days}");
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open, 0, "metering stops at cancel");

        // Redelivered cancel: no second stop or snapshot.
        let calls_before = backend.calls.lock().unwrap().len();
        service.suspend_for_subscription("user_1", "sub_1", SuspendReason::Cancelled).await.unwrap();
        assert_eq!(backend.calls.lock().unwrap().len(), calls_before);

        // Day 29: nothing. Day 31: instance deleted, snapshot kept.
        service.sweep_lifecycle(Utc::now() + Duration::days(29)).await.unwrap();
        assert_eq!(status_of(&pool, &view.id).await, "suspended");
        service.sweep_lifecycle(Utc::now() + Duration::days(31)).await.unwrap();
        assert_eq!(status_of(&pool, &view.id).await, "deleted");
        assert!(backend.calls.lock().unwrap().contains(&format!("delete:{name}")));
        assert!(!backend.calls.lock().unwrap().contains(&format!("delete_image:{alias}")));
        let allocated: i64 =
            sqlx::query_scalar("SELECT memory_mb_allocated FROM provisioned_hosts WHERE id = 'host_a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(allocated, 0);

        // Month 7: snapshot image deleted.
        service.sweep_lifecycle(Utc::now() + Duration::days(200)).await.unwrap();
        assert!(backend.calls.lock().unwrap().contains(&format!("delete_image:{alias}")));
        let gone: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT snapshot_deleted_at FROM provisioned_instances WHERE id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(gone.is_some());
    }

    #[tokio::test]
    async fn resubscribe_resumes_within_30_days_and_restores_from_snapshot_after() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        insert_host(&pool, "host_b", 8, 16384, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = service(pool.clone(), backend.clone());

        // Within 30 days: the same computer comes back on the new subscription.
        let view = service.create("user_2", Some("sub_9")).await.unwrap();
        service.suspend_for_subscription("user_2", "sub_9", SuspendReason::Cancelled).await.unwrap();
        let resumed = service.create("user_2", Some("sub_s")).await.unwrap();
        assert_eq!(resumed.id, view.id);
        assert_eq!(resumed.subscription_id.as_deref(), Some("sub_s"));
        assert_eq!(resumed.status, "provisioning", "never paired -> still awaiting its Desktop");
        assert!(resumed.delete_after.is_none());
        assert!(backend.calls.lock().unwrap().contains(&format!("start:{}", view.incus_name)));
        assert_eq!(backend.created.lock().unwrap().len(), 1, "no new container");

        // After deletion: a new container from the snapshot image, on its host.
        service.suspend_for_subscription("user_2", "sub_s", SuspendReason::Cancelled).await.unwrap();
        service.sweep_lifecycle(Utc::now() + Duration::days(31)).await.unwrap();
        assert_eq!(status_of(&pool, &view.id).await, "deleted");
        let restored = service.create("user_2", Some("sub_9")).await.unwrap();
        assert_ne!(restored.id, view.id);
        assert_eq!(restored.host_id, view.host_id, "pinned to the snapshot's host");
        let restored_from: Option<String> =
            sqlx::query_scalar("SELECT restored_from FROM provisioned_instances WHERE id = $1")
                .bind(&restored.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(restored_from.as_deref(), Some(view.id.as_str()));
        let spec = backend.created.lock().unwrap().last().unwrap().clone();
        assert_eq!(spec.image, format!("local:{}", snapshot_alias_for(&view.incus_name)));
        // A fresh one-time token rides along for the restored computer.
        let file = backend.files.lock().unwrap().last().unwrap().clone();
        let contract: serde_json::Value = serde_json::from_slice(&file.content).unwrap();
        assert_eq!(contract["instance_id"], restored.id.as_str());
    }

    // ── Free sleeping computers (decision 17) ──────────────────────────

    fn test_free_defaults() -> FreeDefaults {
        FreeDefaults {
            enabled: true,
            image: "allternit-cloud-computer".to_string(),
            cpu_cores: 2,
            cpu_allowance: None,
            cpu_priority: Some(2),
            memory_mb: 2048,
            disk_gb: 10,
            idle: Duration::minutes(15),
            max_awake_per_host: 10,
            max_wakes_per_hour: 12,
            delete_after: Duration::days(30),
            wake_lead: Duration::seconds(120),
        }
    }

    fn free_service(
        pool: PgPool,
        backend: Arc<MockBackend>,
        free: FreeDefaults,
    ) -> Arc<ProvisioningService> {
        Arc::new(service(pool, backend).with_free_defaults(free))
    }

    async fn set_status(pool: &PgPool, id: &str, status: &str) {
        sqlx::query("UPDATE provisioned_instances SET status = $2 WHERE id = $1")
            .bind(id)
            .bind(status)
            .execute(pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn free_create_is_idempotent_and_free_sized() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());

        let first = service.create_free("user_1").await.unwrap();
        let second = service.create_free("user_1").await.unwrap();
        assert_eq!(first.id, second.id, "a second create returns the live free computer");
        assert_eq!(first.tier, TIER_FREE);
        assert_eq!(first.incus_name, free_incus_name_for("user_1"));

        let created = backend.created.lock().unwrap();
        assert_eq!(created.len(), 1, "the backend is asked to create exactly once");
        // Decision 17: the same full image as paid, at the free size.
        assert_eq!(created[0].image, "local:allternit-cloud-computer");
        assert_eq!((created[0].cpu_cores, created[0].memory_mb, created[0].disk_gb), (2, 2048, 10));
        // Low CPU priority so paid computers win under contention.
        assert_eq!(created[0].cpu_priority, Some(2));
        drop(created);

        // A free computer reserves only its disk on the host.
        let allocated: (i32, i64, i64) = sqlx::query_as(
            "SELECT cpu_cores_allocated, memory_mb_allocated, disk_gb_allocated FROM provisioned_hosts WHERE id = 'host_a'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(allocated, (0, 0, 10));
    }

    #[tokio::test]
    async fn idle_free_computer_sleeps_and_recent_or_due_ones_stay_up() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let idle = service.create_free("user_1").await.unwrap();
        let active = service.create_free("user_2").await.unwrap();
        let now = Utc::now();
        for (id, last_activity, next_wake) in [
            (&idle.id, now - Duration::minutes(20), None::<DateTime<Utc>>),
            (&active.id, now - Duration::minutes(5), None),
        ] {
            sqlx::query(
                "UPDATE provisioned_instances SET status = 'running', last_activity_at = $2, next_wake_at = $3 WHERE id = $1",
            )
            .bind(id)
            .bind(last_activity)
            .bind(next_wake)
            .execute(&pool)
            .await
            .unwrap();
        }

        service.sweep_free(now).await.unwrap();
        assert_eq!(service.fetch_row(&idle.id, None).await.unwrap().status, "sleeping");
        assert_eq!(service.fetch_row(&active.id, None).await.unwrap().status, "running");
        let calls = backend.calls.lock().unwrap().clone();
        assert!(calls.contains(&format!("stop:{}", idle.incus_name)), "{calls:?}");
        assert!(!calls.contains(&format!("stop:{}", active.incus_name)), "{calls:?}");

        // An idle computer with a job due inside the wake lead is not slept.
        sqlx::query(
            "UPDATE provisioned_instances SET last_activity_at = $2, next_wake_at = $3 WHERE id = $1",
        )
        .bind(&active.id)
        .bind(now - Duration::minutes(30))
        .bind(now + Duration::seconds(60))
        .execute(&pool)
        .await
        .unwrap();
        service.sweep_free(now).await.unwrap();
        assert_eq!(service.fetch_row(&active.id, None).await.unwrap().status, "running");
    }

    #[tokio::test]
    async fn wake_raises_a_small_free_computer_to_the_memory_floor() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let view = service.create_free("user_1").await.unwrap();
        assert_eq!(view.memory_mb, 2048);
        set_status(&pool, &view.id, "sleeping").await;

        let result = service.wake(&view.id, Some("user_1"), WakeReason::Owner).await.unwrap();
        result.task.expect("a start task").await.unwrap();
        let resizes: Vec<String> = backend
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.starts_with("resize:"))
            .cloned()
            .collect();
        assert_eq!(resizes, vec![format!("resize:{}:2c/4096m/10g", view.incus_name)]);
        assert_eq!(service.fetch_row(&view.id, None).await.unwrap().memory_mb, 4096);

        // Already at the floor: a second sleep and wake resizes nothing more.
        set_status(&pool, &view.id, "sleeping").await;
        let again = service.wake(&view.id, Some("user_1"), WakeReason::Owner).await.unwrap();
        again.task.expect("a start task").await.unwrap();
        let count = backend.calls.lock().unwrap().iter().filter(|c| c.starts_with("resize:")).count();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn wake_checks_admission_with_the_floored_size() {
        let pool = migrated_pool().await;
        // Fits at 2048 but not at 4096: the wake must be refused, not admitted.
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let view = service.create_free("user_1").await.unwrap();
        set_status(&pool, &view.id, "sleeping").await;
        sqlx::query("UPDATE provisioned_hosts SET memory_mb_total = 3000 WHERE id = 'host_a'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(service.wake(&view.id, Some("user_1"), WakeReason::Owner).await.is_err());
    }

    #[tokio::test]
    async fn wake_starts_a_sleeping_free_computer_once() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let view = service.create_free("user_1").await.unwrap();
        set_status(&pool, &view.id, "sleeping").await;

        // Another user cannot wake it.
        assert!(service.wake(&view.id, Some("user_2"), WakeReason::Owner).await.is_err());

        let result = service.wake(&view.id, Some("user_1"), WakeReason::Owner).await.unwrap();
        assert!(result.woke);
        assert_eq!(result.view.status, "waking");
        result.task.expect("a start task").await.unwrap();
        assert_eq!(service.fetch_row(&view.id, None).await.unwrap().status, "running");
        let starts = backend
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| **call == format!("start:{}", view.incus_name))
            .count();

        // Waking a running computer is a no-op and counts no wake.
        let again = service.wake(&view.id, Some("user_1"), WakeReason::Owner).await.unwrap();
        assert!(!again.woke && again.task.is_none());
        let starts_after = backend
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| **call == format!("start:{}", view.incus_name))
            .count();
        assert_eq!(starts, starts_after);
        let wakes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_wakes WHERE instance_id = $1 AND reason = 'owner'",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(wakes, 1);
    }

    #[tokio::test]
    async fn relay_wake_for_device_follows_the_instance_state() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let view = service.create_free("user_1").await.unwrap();
        sqlx::query("UPDATE provisioned_instances SET device_id = 'dev_free', status = 'sleeping' WHERE id = $1")
            .bind(&view.id)
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(
            service.wake_for_device("dev_unknown").await.unwrap(),
            ProvisionedWakeOutcome::NotProvisioned
        );
        assert_eq!(
            service.wake_for_device("dev_free").await.unwrap(),
            ProvisionedWakeOutcome::Waking
        );
        let reason: String = sqlx::query_scalar(
            "SELECT reason FROM provisioned_instance_wakes WHERE instance_id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(reason, "relay");
        // Already waking: no second wake is issued. (The mock start is
        // instant, so pin the state rather than race the start task.)
        set_status(&pool, &view.id, "waking").await;
        assert_eq!(
            service.wake_for_device("dev_free").await.unwrap(),
            ProvisionedWakeOutcome::Waking
        );
        let wakes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_wakes WHERE instance_id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(wakes, 1);
        set_status(&pool, &view.id, "running").await;
        assert_eq!(
            service.wake_for_device("dev_free").await.unwrap(),
            ProvisionedWakeOutcome::AlreadyActive
        );
        set_status(&pool, &view.id, "error").await;
        assert_eq!(
            service.wake_for_device("dev_free").await.unwrap(),
            ProvisionedWakeOutcome::NotWakeable
        );
    }

    #[tokio::test]
    async fn wake_respects_the_host_awake_cap_and_hourly_limit() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 8192, 100).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(
            pool.clone(),
            backend.clone(),
            FreeDefaults {
                max_awake_per_host: 1,
                max_wakes_per_hour: 2,
                ..test_free_defaults()
            },
        );
        // Create checks the cap too, so put the first one to sleep before
        // the second is created.
        let mine = service.create_free("user_1").await.unwrap();
        set_status(&pool, &mine.id, "sleeping").await;
        let theirs = service.create_free("user_2").await.unwrap();
        set_status(&pool, &theirs.id, "running").await;

        // Host cap: one free computer already awake → 503, no wake counted.
        let error = service.wake(&mine.id, Some("user_1"), WakeReason::Owner).await.unwrap_err();
        assert!(matches!(error, ApiError::ServiceUnavailable(_)), "{error:?}");
        set_status(&pool, &theirs.id, "sleeping").await;

        // Hourly limit: two wakes pass, the third is 429.
        for _ in 0..2 {
            let result = service.wake(&mine.id, Some("user_1"), WakeReason::Owner).await.unwrap();
            assert!(result.woke);
            result.task.unwrap().await.unwrap();
            set_status(&pool, &mine.id, "sleeping").await;
        }
        let error = service.wake(&mine.id, Some("user_1"), WakeReason::Owner).await.unwrap_err();
        assert!(matches!(error, ApiError::TooManyRequests(_)), "{error:?}");
        assert_eq!(service.fetch_row(&mine.id, None).await.unwrap().status, "sleeping");
    }

    #[test]
    fn provider_reads_the_endpoint_scheme() {
        assert_eq!(provider_for_endpoint("https://incus.example.com:8443"), "incus");
        assert_eq!(provider_for_endpoint("unix:///var/lib/incus/unix.socket"), "unix");
        assert_eq!(provider_for_endpoint("e2b://team"), "e2b");
        assert_eq!(provider_for_endpoint("host.example.com:8443"), "incus");
    }

    #[tokio::test]
    async fn one_failing_row_does_not_stop_the_reconcile_pass() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 8, 32768, 200).await;
        let backend = Arc::new(MockBackend::default());
        let service = free_service(pool.clone(), backend.clone(), test_free_defaults());
        let bad = service.create_free("user_1").await.unwrap();
        let good = service.create_free("user_2").await.unwrap();
        // Rows are visited in id order; make the first one's update fail in the DB.
        let (first, second) = if bad.id < good.id { (&bad, &good) } else { (&good, &bad) };
        for id in [&first.id, &second.id] {
            set_status(&pool, id, "stopped").await;
        }
        sqlx::query(
            "CREATE FUNCTION fail_bad_row() RETURNS trigger AS $$ BEGIN RAISE EXCEPTION 'boom'; END $$ LANGUAGE plpgsql",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "CREATE TRIGGER fail_bad_row BEFORE UPDATE ON provisioned_instances \
             FOR EACH ROW WHEN (OLD.id = '{}') EXECUTE FUNCTION fail_bad_row()",
            first.id
        ))
        .execute(&pool)
        .await
        .unwrap();

        // The backend says Running for both: each wants stopped -> running.
        service.reconcile_all().await.unwrap();
        assert_eq!(service.fetch_row(&first.id, None).await.unwrap().status, "stopped");
        assert_eq!(service.fetch_row(&second.id, None).await.unwrap().status, "running");
    }

    // ---- Orgo routing, guards, idle and first boot ---------------------------

    /// 2026-12-19 to 12-30: standby was unreachable for 11 days while the
    /// health check said ok. The mail host and Orgo must not hide that.
    #[tokio::test]
    async fn probe_hosts_reports_an_unreachable_customer_host() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_standby", 8, 16384, 200).await;
        insert_host(&pool, "host_mail", 8, 16384, 200).await;
        insert_orgo_host(&pool, "host_orgo", 40, 163840, 400).await;
        for (fail_ping, unreachable) in [(true, 1), (false, 0)] {
            let backend = Arc::new(MockBackend { fail_ping, ..Default::default() });
            let service =
                ProvisioningService::with_registry(pool.clone(), Arc::new(StaticRegistry { backend }));
            assert_eq!(service.probe_hosts().await.unwrap(), HostReach { checked: 1, unreachable });
        }
    }

    async fn insert_orgo_host(pool: &PgPool, id: &str, cpu: i64, mem: i64, disk: i64) {
        sqlx::query(
            r#"
            INSERT INTO provisioned_hosts (
                id, name, incus_endpoint, cpu_cores_total, memory_mb_total, disk_gb_total
            ) VALUES ($1, $1, 'orgo://ws_test', $2, $3, $4)
            "#,
        )
        .bind(id)
        .bind(cpu as i32)
        .bind(mem)
        .bind(disk)
        .execute(pool)
        .await
        .unwrap();
    }

    fn orgo_routing(free: bool, paid: bool) -> ComputeRouting {
        let pick = |orgo: bool| if orgo { ComputeProvider::Orgo } else { ComputeProvider::Incus };
        ComputeRouting {
            platform: ComputeProvider::Incus,
            paid: pick(paid),
            free: pick(free),
            credit: ComputeProvider::Orgo,
            orgo_max_running: 10,
            orgo_daily_budget_usd: 1000.0,
            orgo_paid_idle: Duration::minutes(30),
            orgo_min_hourly_usd: 0.055,
        }
    }

    fn orgo_service(pool: &PgPool, backend: &Arc<MockBackend>, routing: ComputeRouting) -> Arc<ProvisioningService> {
        Arc::new(
            service(pool.clone(), backend.clone())
                .with_free_defaults(test_free_defaults())
                .with_routing(routing),
        )
    }

    #[tokio::test]
    async fn orgo_hosts_take_only_the_classes_routed_to_them() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        // More free memory than host_a: without routing it would win the bin-pack.
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());

        let incus_only = orgo_service(&pool, &backend, ComputeRouting::default());
        let paid = incus_only.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(paid.host_id.as_deref(), Some("host_a"));
        assert_eq!(paid.provider, "incus");
        assert!(!paid.sleeps_when_idle);

        let free_on_orgo = orgo_service(&pool, &backend, orgo_routing(true, false));
        let free = free_on_orgo.create_free("user_2").await.unwrap();
        assert_eq!(free.host_id.as_deref(), Some("host_o"));
        assert_eq!(free.provider, "orgo");
        assert!(free.sleeps_when_idle);
        // Orgo's idempotency key is our instance id; the class picks its size.
        let spec = backend.created.lock().unwrap().last().cloned().unwrap();
        assert_eq!(spec.instance_id, free.id);
        assert_eq!(spec.class, ComputeClass::Free);

        // A class routed to Orgo with no orgo:// host fails plainly (no Incus fallback).
        sqlx::query("UPDATE provisioned_hosts SET enabled = FALSE WHERE id = 'host_o'")
            .execute(&pool)
            .await
            .unwrap();
        let paid_on_orgo = orgo_service(&pool, &backend, orgo_routing(false, true));
        let error = paid_on_orgo.create("user_2", Some("sub_9")).await.unwrap_err();
        assert!(error.to_string().contains("orgo://"), "{error}");
    }

    #[tokio::test]
    async fn orgo_skips_host_memory_but_obeys_the_running_cap() {
        let pool = migrated_pool().await;
        // 1 GB: Incus memory admission would refuse a 2 GB free computer here.
        insert_orgo_host(&pool, "host_o", 64, 1024, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let routing = ComputeRouting { orgo_max_running: 1, ..orgo_routing(true, false) };
        let service = orgo_service(&pool, &backend, routing);

        let first = service.create_free("user_1").await.unwrap();
        assert_eq!(first.host_id.as_deref(), Some("host_o"));

        let error = service.create_free("user_2").await.unwrap_err();
        assert!(
            matches!(&error, ApiError::ServiceUnavailable(m) if is_capacity_message(m)),
            "the running cap is a computer_capacity 503: {error:?}"
        );
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provisioned_instances WHERE user_id = 'user_2'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 0, "a refused create leaves no row");

        // Asleep, it no longer counts.
        set_status(&pool, &first.id, "sleeping").await;
        service.create_free("user_2").await.unwrap();
    }

    #[tokio::test]
    async fn orgo_spend_counts_todays_running_time_and_first_boot_and_the_budget_refuses() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = orgo_service(&pool, &backend, orgo_routing(true, false));
        // Free 2 vCPU / 2 GB maps to Orgo 2 cpu / 4 GB: priced as Medium, $0.055/h.
        let on_orgo = service.create_free("user_1").await.unwrap();
        let on_incus = service.create("user_2", Some("sub_9")).await.unwrap();
        assert_eq!(on_incus.host_id.as_deref(), Some("host_a"));
        set_status(&pool, &on_orgo.id, "running").await;

        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        for (id, instance, user, started, ended) in [
            // 4 h of it fall inside 2026-11-13.
            ("pus_1", &on_orgo.id, "user_1", "2026-11-12T22:00:00Z", Some("2026-11-13T04:00:00Z")),
            // Open: 2 h up to noon.
            ("pus_2", &on_orgo.id, "user_1", "2026-11-13T10:00:00Z", None),
            // Incus time is free of Orgo charges.
            ("pus_3", &on_incus.id, "user_2", "2026-11-13T00:00:00Z", None),
        ] {
            sqlx::query(
                "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id, started_at, ended_at) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(id)
            .bind(instance)
            .bind(user)
            .bind(at(started))
            .bind(ended.map(at))
            .execute(&pool)
            .await
            .unwrap();
        }
        let noon = at("2026-11-13T12:00:00Z");
        let mut conn = pool.acquire().await.unwrap();
        let spent = orgo::orgo_spend_today_usd(&mut conn, noon, 0.0).await.unwrap();
        assert!((spent - 6.0 * 0.055).abs() < 1e-6, "{spent}");
        // The account bills every computer at least as Medium: the floor applies.
        let floored = orgo::orgo_spend_today_usd(&mut conn, noon, 0.1).await.unwrap();
        assert!((floored - 6.0 * 0.1).abs() < 1e-6, "{floored}");
        // The test pool has one connection: give it back before the next query.
        drop(conn);

        // Time in first boot is billed by Orgo too: provisioning since 11:00.
        sqlx::query("UPDATE provisioned_instances SET status = 'provisioning', created_at = $2 WHERE id = $1")
            .bind(&on_orgo.id)
            .bind(at("2026-11-13T11:00:00Z"))
            .execute(&pool)
            .await
            .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let spent = orgo::orgo_spend_today_usd(&mut conn, noon, 0.0).await.unwrap();
        assert!((spent - 7.0 * 0.055).abs() < 1e-6, "{spent}");
        drop(conn);

        // A used-up budget refuses Orgo; with standby full too, the capacity 503.
        sqlx::query("UPDATE provisioned_hosts SET enabled = FALSE WHERE id = 'host_a'")
            .execute(&pool)
            .await
            .unwrap();
        let broke = orgo_service(&pool, &backend, ComputeRouting { orgo_daily_budget_usd: 0.0, ..orgo_routing(true, false) });
        let error = broke.create_free("user_3").await.unwrap_err();
        assert!(matches!(&error, ApiError::ServiceUnavailable(m) if is_capacity_message(m)), "{error:?}");
    }

    #[test]
    fn select_host_never_places_on_the_mail_host() {
        // host_mail has far more room, so the bin-pack would pick it.
        let host = |id: &str, cpu_total: i64, memory_total: i64, disk_total: i64| HostCapacity {
            id: id.to_string(),
            enabled: true,
            cpu_total,
            memory_total,
            disk_total,
            cpu_used: 0,
            memory_used: 0,
            disk_used: 0,
        };
        let hosts = vec![
            host("host_mail", 64, 262_144, 4000),
            host("host_a", 4, 8192, 100),
        ];
        assert_eq!(select_host(&hosts, 2, 2048, 20).as_deref(), Some("host_a"));
        // Alone, it takes nothing.
        assert_eq!(select_host(&hosts[..1], 1, 1024, 10), None);
        // Extra reserved ids come from ALLTERNIT_RESERVED_HOSTS; host_mail is always in.
        let reserved = vec!["host_b".to_string(), "host_mail".to_string()];
        assert!(is_reserved_host_with(&reserved, "host_b"));
        assert!(is_reserved_host_with(&reserved, "HOST_MAIL"));
        assert!(!is_reserved_host_with(&reserved, "host_a"));
        assert!(ALWAYS_RESERVED_HOSTS.contains(&"host_mail"));
    }

    #[tokio::test]
    async fn orgo_daily_budget_never_refuses_a_paying_computer() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        // Budget used up from the start; no standby host to fall back to.
        let routing = ComputeRouting { orgo_daily_budget_usd: 0.0, ..orgo_routing(true, true) };
        let service = orgo_service(&pool, &backend, routing);

        let plan = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(plan.host_id.as_deref(), Some("host_o"), "a plan computer is not refused by the budget");
        let credit = service.create_tier("user_2", None, TIER_CREDIT).await.unwrap();
        assert_eq!(credit.host_id.as_deref(), Some("host_o"), "a credits computer is not refused by the budget");

        // Unpaid usage is still guarded.
        let error = service.create_free("user_free").await.unwrap_err();
        assert!(matches!(&error, ApiError::ServiceUnavailable(m) if is_capacity_message(m)), "{error:?}");

        // A paying computer's hours never count toward the unpaid budget.
        set_status(&pool, &plan.id, "running").await;
        sqlx::query(
            "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id, started_at) VALUES ('pus_p', $1, 'user_1', $2)",
        )
        .bind(&plan.id)
        .bind(Utc::now() - Duration::hours(3))
        .execute(&pool)
        .await
        .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let spent = orgo::orgo_spend_today_usd(&mut conn, Utc::now(), 0.055).await.unwrap();
        assert_eq!(spent, 0.0);
        drop(conn);
        assert!(ComputeClass::Paid.is_paying() && ComputeClass::Credit.is_paying());
        assert!(!ComputeClass::Free.is_paying() && !ComputeClass::Platform.is_paying());
    }

    /// orgo:// hosts get the real Orgo backend on a fake Orgo API; every
    /// other host gets the mock (the standby Incus pool).
    struct SplitRegistry {
        orgo: Arc<dyn ProvisionBackend>,
        standby: Arc<MockBackend>,
    }

    impl std::fmt::Debug for SplitRegistry {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("SplitRegistry")
        }
    }

    #[async_trait]
    impl BackendRegistry for SplitRegistry {
        async fn backend(&self, _host_id: &str, endpoint: &str) -> Result<Arc<dyn ProvisionBackend>, ApiError> {
            Ok(if is_orgo_endpoint(endpoint) { self.orgo.clone() } else { self.standby.clone() })
        }
    }

    fn console_service(pool: &PgPool, orgo: Arc<dyn ProvisionBackend>) -> Arc<ProvisioningService> {
        Arc::new(
            ProvisioningService::with_registry(
                pool.clone(),
                Arc::new(SplitRegistry { orgo, standby: Arc::new(MockBackend::default()) }),
            )
            .with_defaults(test_defaults())
            .with_free_defaults(test_free_defaults())
            .with_routing(orgo_routing(false, true)),
        )
    }

    async fn stored_location(pool: &PgPool, id: &str) -> Option<String> {
        sqlx::query_scalar("SELECT location FROM provisioned_instances WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_city_is_sent_and_stored_and_a_full_city_leaves_nothing() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, seen, _) = orgo::tests::console_orgo(false).await;
        let service = console_service(&pool, orgo);
        let placement = CloudPlacement { location: Some("lon".to_string()), ..Default::default() };
        let view = service.create_placed("user_1", Some("sub_1"), &placement).await.unwrap();
        assert_eq!(view.provider, "orgo");
        assert_eq!(stored_location(&pool, &view.id).await.as_deref(), Some("lon"));
        let create = seen().into_iter().find(|(m, p, _, _)| m == "POST" && p == "/computers").unwrap();
        assert_eq!(create.3["region"], "lon");

        // A full city: 503 region_unavailable, no row, no held allocation.
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (full, _, _) = orgo::tests::console_orgo(true).await;
        let service = console_service(&pool, full);
        let error = service.create_placed("user_1", Some("sub_1"), &placement).await.unwrap_err();
        assert!(is_region_unavailable(&error), "{error:?}");
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM provisioned_instances")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 0, "nothing is left half-created");
        let allocated: i32 = sqlx::query_scalar("SELECT cpu_cores_allocated FROM provisioned_hosts WHERE id = 'host_o'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(allocated, 0);
    }

    #[tokio::test]
    async fn restart_and_rebuild_act_only_on_the_owners_cloud_computer() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, seen, set_backups) = orgo::tests::console_orgo(false).await;
        let service = console_service(&pool, orgo);
        let placement = CloudPlacement { location: Some("chi".to_string()), ..Default::default() };
        let view = service.create_placed("user_1", Some("sub_1"), &placement).await.unwrap();
        let id = view.id.clone();
        // Let the background first boot finish (the fake answers at once).
        for _ in 0..200 {
            if seen().iter().any(|(_, _, _, body)| {
                body["command"].as_str().is_some_and(|c| c.contains("allternit-orgo-ensure"))
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        set_status(&pool, &id, "running").await;

        // Paired/desktop ids and other users' computers: 404 not_a_cloud_computer.
        for (computer, user) in [("pc_box", "user_1"), (id.as_str(), "user_2")] {
            for error in [
                service.restart_cloud(computer, user).await.unwrap_err(),
                service.rebuild_cloud(computer, user).await.unwrap_err(),
            ] {
                assert_eq!(error.parts().0, 404);
                assert_eq!(error.parts().1["error"], "not_a_cloud_computer");
                assert!(error.parts().1["message"].is_string());
            }
        }

        // Restart reaches Orgo while running; a stopped computer is asleep, not woken.
        service.restart_cloud(&id, "user_1").await.unwrap();
        assert!(seen().iter().any(|(m, p, _, _)| m == "POST" && p.ends_with("/restart")));
        set_status(&pool, &id, "stopped").await;
        let asleep = service.restart_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!(asleep.parts().0, 409);
        assert_eq!(asleep.parts().1["error"], "asleep");
        set_status(&pool, &id, "running").await;

        // The check has the same owner rule and says 404 like a missing computer.
        for (computer, user) in [("pc_box", "user_1"), (id.as_str(), "user_2")] {
            assert_eq!(service.rebuild_check(computer, user).await.unwrap_err().parts().0, 404);
        }

        // Rebuild with only an old backup: 409 no_recent_backup, nothing deleted.
        let old = (Utc::now() - Duration::hours(72)).to_rfc3339();
        set_backups(serde_json::json!({ "backups": [{ "id": "b1", "created_at": old }] }));
        let check = service.rebuild_check(&id, "user_1").await.unwrap();
        assert!(check.last_backup_at.is_some(), "the old backup's time is still told");
        assert_eq!(check.refusal.unwrap().parts().1["error"], "no_recent_backup");
        let held = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!(held.parts().0, 409);
        assert_eq!(held.parts().1["error"], "no_recent_backup");
        assert!(!seen().iter().any(|(m, _, _, _)| m == "DELETE"), "no destructive call");
        set_backups(serde_json::Value::Null);
        let none = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!(none.parts().1["error"], "no_recent_backup");
        assert!(!seen().iter().any(|(m, _, _, _)| m == "DELETE"));
        // An answer we can't read is "couldn't check" (503), not "no backup",
        // and a recent backup in an unknown state does not count.
        set_backups(serde_json::json!({ "snapshots": [{ "when": "today" }] }));
        let unreadable = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!(unreadable.parts().0, 503);
        assert_eq!(unreadable.parts().1["error"], "backup_check_failed");
        let recent_pending = (Utc::now() - Duration::hours(1)).to_rfc3339();
        set_backups(serde_json::json!({ "backups": [{ "id": "b9", "created_at": recent_pending, "status": "uploading" }] }));
        let pending = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!(pending.parts().1["error"], "no_recent_backup");
        assert!(!seen().iter().any(|(m, _, _, _)| m == "DELETE"));

        // A free computer is never erased here, however fresh its backup.
        let recent = (Utc::now() - Duration::hours(2)).to_rfc3339();
        set_backups(serde_json::json!({ "backups": [{ "id": "b2", "created_at": recent }] }));
        sqlx::query("UPDATE provisioned_instances SET tier = 'free' WHERE id = $1").bind(&id).execute(&pool).await.unwrap();
        let free = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!((free.parts().0, free.parts().1["error"].clone()), (501, serde_json::json!("not_supported")));
        assert!(!seen().iter().any(|(m, _, _, _)| m == "DELETE"));
        sqlx::query("UPDATE provisioned_instances SET tier = 'paid' WHERE id = $1").bind(&id).execute(&pool).await.unwrap();

        // A backup from 2 hours ago: delete + create in the same city, same row id.
        sqlx::query("UPDATE provisioned_instances SET device_id = 'rt_old' WHERE id = $1")
            .bind(&id)
            .execute(&pool)
            .await
            .unwrap();
        let check = service.rebuild_check(&id, "user_1").await.unwrap();
        assert!(check.refusal.is_none() && !check.unfinished && check.last_backup_at.is_some());
        let rebuilt = service.rebuild_cloud(&id, "user_1").await.unwrap();
        assert_eq!(rebuilt.id, id, "the console row id is kept");
        assert_eq!(rebuilt.status, "provisioning");
        let log = seen();
        assert!(log.iter().any(|(m, _, _, _)| m == "DELETE"));
        let creates: Vec<_> = log.iter().filter(|(m, p, _, _)| m == "POST" && p == "/computers").collect();
        assert_eq!(creates.len(), 2);
        assert_eq!(creates[1].3["region"], "chi");
        assert_eq!(creates[1].3["name"], creates[0].3["name"]);
        assert_ne!(creates[1].2, creates[0].2, "a second launch gets its own idempotency key");
        assert_eq!(stored_location(&pool, &id).await.as_deref(), Some("chi"));
        let (device, live): (Option<String>, i64) = sqlx::query_as(
            "SELECT device_id, (SELECT COUNT(*) FROM provisioned_instances WHERE user_id = 'user_1' AND status <> 'deleted') FROM provisioned_instances WHERE id = $1",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(device, None, "the new computer pairs again");
        assert_eq!(live, 1, "still one computer");
    }

    /// A running computer of user_1, first boot finished, with a fresh backup
    /// on a fake Orgo.
    async fn erasable(
        pool: &PgPool,
        service: &ProvisioningService,
        seen: &impl Fn() -> orgo::tests::SeenLog,
        set_backups: &impl Fn(serde_json::Value),
    ) -> String {
        insert_orgo_host(pool, "host_o", 64, 262_144, 2000).await;
        let placement = CloudPlacement { location: Some("chi".to_string()), ..Default::default() };
        let id = service.create_placed("user_1", Some("sub_1"), &placement).await.unwrap().id;
        for _ in 0..200 {
            if seen().iter().any(|(_, _, _, body)| {
                body["command"].as_str().is_some_and(|c| c.contains("allternit-orgo-ensure"))
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        set_status(pool, &id, "running").await;
        let recent = (Utc::now() - Duration::hours(2)).to_rfc3339();
        set_backups(serde_json::json!({ "backups": [{ "id": "b1", "created_at": recent }] }));
        id
    }

    async fn status_and_message(pool: &PgPool, id: &str) -> (String, Option<String>) {
        sqlx::query_as("SELECT status, error_message FROM provisioned_instances WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    async fn allocated_cpu(pool: &PgPool) -> i32 {
        sqlx::query_scalar("SELECT cpu_cores_allocated FROM provisioned_hosts WHERE id = 'host_o'")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    /// (computers deleted, computers created) at the fake Orgo.
    fn deletes_and_creates(log: &orgo::tests::SeenLog) -> (usize, usize) {
        (
            log.iter().filter(|(m, _, _, _)| m == "DELETE").count(),
            log.iter().filter(|(m, p, _, _)| m == "POST" && p == "/computers").count(),
        )
    }

    #[tokio::test]
    async fn two_erases_at_once_delete_one_computer() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, _) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let (a, b) = tokio::join!(service.rebuild_cloud(&id, "user_1"), service.rebuild_cloud(&id, "user_1"));
        let lost = match (a, b) {
            (Ok(_), Err(lost)) | (Err(lost), Ok(_)) => lost,
            other => panic!("exactly one erase runs: {other:?}"),
        };
        // Usually the claim; a slow loser can find the backups already gone.
        let code = lost.parts().1["error"].as_str().unwrap().to_string();
        assert!(["erase_running", "busy", "backup_check_failed"].contains(&code.as_str()), "{code}");
        assert_eq!(deletes_and_creates(&seen()), (1, 2), "one delete, and one create after the first");
    }

    #[tokio::test]
    async fn an_erase_whose_create_fails_is_finished_by_a_retry_that_deletes_nothing() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, refuse) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let held = allocated_cpu(&pool).await;

        // Deleted, then no new computer: the answer and the row both say so.
        refuse(true, false);
        let failed = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!((failed.parts().0, failed.parts().1["error"].clone()), (503, serde_json::json!("erase_unfinished")));
        assert_eq!(failed.parts().1["reason"], "create_failed");
        assert_eq!(deletes_and_creates(&seen()).0, 1);
        assert_eq!(status_and_message(&pool, &id).await.0, "error");
        assert_eq!(allocated_cpu(&pool).await, 0, "no computer holds no capacity");

        // Allowed again with no backup to show: that disk is already gone.
        set_backups(serde_json::Value::Null);
        let check = service.rebuild_check(&id, "user_1").await.unwrap();
        assert!(check.refusal.is_none() && check.unfinished);

        // Still refusing: still unfinished. Then it works. Never a second delete.
        assert_eq!(service.rebuild_cloud(&id, "user_1").await.unwrap_err().parts().1["error"], "erase_unfinished");
        assert_eq!(allocated_cpu(&pool).await, 0);
        refuse(false, false);
        let done = service.rebuild_cloud(&id, "user_1").await.unwrap();
        assert_eq!((done.id.as_str(), done.status.as_str()), (id.as_str(), "provisioning"));
        assert_eq!(deletes_and_creates(&seen()).0, 1);
        assert_eq!(allocated_cpu(&pool).await, held);

        // Any other computer in error stays refused.
        sqlx::query("UPDATE provisioned_instances SET status = 'error', error_message = 'missing' WHERE id = $1")
            .bind(&id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(service.rebuild_cloud(&id, "user_1").await.unwrap_err().parts().1["error"], "busy");
    }

    #[tokio::test]
    async fn a_refused_delete_keeps_the_computer_and_says_so() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, refuse) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        refuse(false, true);
        let failed = service.rebuild_cloud(&id, "user_1").await.unwrap_err();
        assert_eq!((failed.parts().0, failed.parts().1["error"].clone()), (503, serde_json::json!("erase_failed")));
        assert_eq!(status_and_message(&pool, &id).await, ("running".to_string(), None));
        assert_eq!(deletes_and_creates(&seen()).1, 1, "no second computer");
    }

    #[tokio::test]
    async fn reconcile_leaves_a_running_erase_alone_and_settles_a_dead_one() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, _) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo.clone());
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let before = service.console_cloud_row(&id, "user_1").await.unwrap();
        // An erase that deleted the computer and has not created the new one.
        orgo.delete(&before.incus_name).await.unwrap();
        let claim = "UPDATE provisioned_instances SET status = 'provisioning', error_message = $2, updated_at = $3 WHERE id = $1";
        let set_claim = |at: DateTime<Utc>| sqlx::query(claim).bind(&id).bind(orgo::ERASE_DELETING).bind(at).execute(&pool);
        set_claim(Utc::now()).await.unwrap();
        service.reconcile_all().await.unwrap();
        // A pass that read the row before the claim doesn't call it missing either.
        service.mark_missing(&before).await.unwrap();
        assert_eq!(status_and_message(&pool, &id).await, ("provisioning".to_string(), Some(orgo::ERASE_DELETING.to_string())));
        assert_eq!(service.rebuild_cloud(&id, "user_1").await.unwrap_err().parts().1["error"], "erase_running");

        // The process died: once stale, the row says so and a retry finishes it.
        set_claim(Utc::now() - Duration::hours(1)).await.unwrap();
        service.reconcile_all().await.unwrap();
        assert!(service.rebuild_check(&id, "user_1").await.unwrap().unfinished);
        assert_eq!(service.rebuild_cloud(&id, "user_1").await.unwrap().status, "provisioning");
    }

    #[tokio::test]
    async fn a_first_boot_that_fails_after_an_erase_is_unfinished_and_the_retry_starts_clean() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, set_setup) = orgo::tests::console_orgo_setup().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let held = allocated_cpu(&pool).await;

        set_setup("failed download");
        service.rebuild_cloud(&id, "user_1").await.unwrap();
        for _ in 0..500 {
            if status_and_message(&pool, &id).await.0 == "error" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let (status, message) = status_and_message(&pool, &id).await;
        assert_eq!(status, "error");
        assert!(message.unwrap().starts_with("first boot failed after an erase: "));
        // The answer is "unfinished, erase again", not `busy`.
        let check = service.rebuild_check(&id, "user_1").await.unwrap();
        assert!(check.refusal.is_none() && check.unfinished);
        // The sweep's back-off still counts it.
        assert!(service.orgo_first_boot_backoff("user_1", TIER_PAID).await.unwrap());

        // The half-made computer is deleted before the new create, never adopted.
        set_setup("done");
        let done = service.rebuild_cloud(&id, "user_1").await.unwrap();
        assert_eq!((done.id.as_str(), done.status.as_str()), (id.as_str(), "provisioning"));
        assert_eq!(deletes_and_creates(&seen()), (2, 3));
        assert_eq!(allocated_cpu(&pool).await, held);
    }

    #[tokio::test]
    async fn a_move_and_an_erase_at_once_leave_one_computer() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, _) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let (moved, erased) = tokio::join!(service.move_cloud(&id, "user_1", "syd"), service.rebuild_cloud(&id, "user_1"));
        assert!(moved.is_ok() != erased.is_ok(), "exactly one runs: {moved:?} {erased:?}");
        assert_eq!(deletes_and_creates(&seen()), (1, 2));
        assert_eq!(status_and_message(&pool, &id).await.1, None, "the claim is released");
    }

    #[tokio::test]
    async fn a_claimed_row_refuses_move_restore_and_erase_and_a_dead_claim_is_settled() {
        let pool = migrated_pool().await;
        let (orgo, seen, set_backups, refuse) = orgo::tests::console_orgo_refusing().await;
        let service = console_service(&pool, orgo);
        let id = erasable(&pool, &service, &seen, &set_backups).await;
        let row = service.console_cloud_row(&id, "user_1").await.unwrap();
        let set_claim = |claim: String, at: DateTime<Utc>| {
            sqlx::query("UPDATE provisioned_instances SET status = 'running', error_message = $2, updated_at = $3 WHERE id = $1")
                .bind(&id)
                .bind(claim)
                .bind(at)
                .execute(&pool)
        };
        let moving = format!("{}{}-syd", orgo::MOVING, row.incus_name);
        for (claim, code) in [
            (moving.clone(), "busy"),
            (orgo::RESTORING.to_string(), "busy"),
            (orgo::ERASE_DELETING.to_string(), "erase_running"),
        ] {
            // Even while something else has set the row back to `running`.
            set_claim(claim.clone(), Utc::now()).await.unwrap();
            for refused in [
                service.move_cloud(&id, "user_1", "syd").await,
                service.restore_cloud_backup(&id, "user_1", "b1").await,
                service.rebuild_cloud(&id, "user_1").await,
            ] {
                assert_eq!(refused.unwrap_err().parts().1["error"], code, "{claim}");
            }
            assert_eq!(status_and_message(&pool, &id).await.1, Some(claim));
        }
        assert_eq!(deletes_and_creates(&seen()), (0, 1), "nothing deleted or created");

        // The process died before the new computer was on the row: the old one is kept.
        for claim in [moving, orgo::RESTORING.to_string()] {
            set_claim(claim, Utc::now() - Duration::hours(1)).await.unwrap();
            service.reconcile_all().await.unwrap();
            assert_eq!(status_and_message(&pool, &id).await, ("running".to_string(), None));
        }

        // A create that fails gives the row back as it was.
        refuse(true, false);
        assert!(service.move_cloud(&id, "user_1", "syd").await.is_err());
        assert_eq!(status_and_message(&pool, &id).await, ("running".to_string(), None));
        assert_eq!(service.console_cloud_row(&id, "user_1").await.unwrap().incus_name, row.incus_name);

        // It died after: the row goes on as an erase that has yet to pair.
        set_claim(format!("{}old-name", orgo::MOVED), Utc::now() - Duration::hours(1)).await.unwrap();
        service.reconcile_all().await.unwrap();
        assert_eq!(status_and_message(&pool, &id).await.1.as_deref(), Some(orgo::ERASE_STARTING));
        assert_eq!(deletes_and_creates(&seen()).0, 0);
    }

    #[tokio::test]
    async fn ssh_keys_go_to_orgo_as_one_set_and_only_public_keys_are_stored() {
        const LAPTOP: &str =
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl eoj@laptop";
        const AGENT: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";
        let pool = migrated_pool().await;
        let schema: String = sqlx::query_scalar("SELECT current_schema()").fetch_one(&pool).await.unwrap();
        apply_migration_sql(&pool, &schema, MIGRATION_SSH_KEYS).await;
        apply_migration_sql(&pool, &schema, MIGRATION_SSH_KEYS).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, seen, _) = orgo::tests::console_orgo(false).await;
        let service = console_service(&pool, orgo);
        let view = service
            .create_placed("user_1", Some("sub_1"), &CloudPlacement { location: Some("nyc".to_string()), ..Default::default() })
            .await
            .unwrap();
        let id = view.id.clone();
        for _ in 0..200 {
            if seen().iter().any(|(_, _, _, body)| {
                body["command"].as_str().is_some_and(|c| c.contains("allternit-orgo-ensure"))
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        set_status(&pool, &id, "running").await;
        let input = |key: &str, label: &str, agent: Option<i64>| SshKeyInput {
            label: Some(label.to_string()),
            public_key: Some(key.to_string()),
            kind: agent.map(|_| "agent".to_string()),
            expires_in_minutes: agent,
        };
        let key_sets = || -> Vec<serde_json::Value> {
            seen()
                .into_iter()
                .filter(|(m, p, _, _)| m == "POST" && p.ends_with("/ssh"))
                .map(|(_, _, _, body)| body["public_key"].clone())
                .collect()
        };
        let stored = || async {
            sqlx::query_scalar::<_, String>("SELECT public_key FROM computer_ssh_keys ORDER BY created_at")
                .fetch_all(&pool)
                .await
                .unwrap()
        };

        // Paired/desktop ids and other users' computers: 404 not_a_cloud_computer.
        for (computer, user) in [("pc_box", "user_1"), (id.as_str(), "user_2")] {
            for error in [
                service.ssh_keys(computer, user).await.unwrap_err(),
                service.add_ssh_key(computer, user, input(LAPTOP, "Laptop", None)).await.unwrap_err(),
                service.remove_ssh_key(computer, user, "sshk_x").await.unwrap_err(),
            ] {
                assert_eq!(error.parts().0, 404);
                assert_eq!(error.parts().1["error"], "not_a_cloud_computer");
            }
        }

        // A private key is refused before anything is sent or stored.
        let private = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----";
        let refused = service.add_ssh_key(&id, "user_1", input(private, "Oops", None)).await.unwrap_err();
        assert_eq!(refused.parts().0, 400);
        assert_eq!(refused.parts().1["error"], "private_key");
        assert!(refused.parts().1["message"].as_str().unwrap().contains("public key"));
        assert!(key_sets().is_empty());
        assert!(stored().await.is_empty());

        // A person's key, then an agent key: Orgo gets the whole set each time.
        let (laptop, restart) = service.add_ssh_key(&id, "user_1", input(LAPTOP, "Laptop", None)).await.unwrap();
        assert!(!restart);
        assert_eq!((laptop.kind.as_str(), laptop.label.as_str(), laptop.expires_at.as_deref()), ("computer", "Laptop", None));
        assert_eq!(laptop.fingerprint, "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU");
        let again = service.add_ssh_key(&id, "user_1", input(LAPTOP, "Twice", None)).await.unwrap_err();
        assert_eq!(again.parts().1["error"], "key_exists");
        let (agent, _) = service.add_ssh_key(&id, "user_1", input(AGENT, "Deploy bot", Some(30))).await.unwrap();
        assert_eq!(agent.kind, "agent");
        assert!(agent.expires_at.is_some());
        assert_eq!(key_sets(), vec![serde_json::json!(LAPTOP), serde_json::json!(format!("{LAPTOP}\n{AGENT}"))]);
        let too_long = service.add_ssh_key(&id, "user_1", input(AGENT, "x", Some(2 * 24 * 60))).await.unwrap_err();
        assert_eq!(too_long.parts().1["error"], "invalid_expiry");

        // The list has both keys (no key material) and where to connect.
        let list = service.ssh_keys(&id, "user_1").await.unwrap();
        assert_eq!(list.keys.iter().map(|k| k.id.clone()).collect::<Vec<_>>(), vec![laptop.id.clone(), agent.id.clone()]);
        let connect = list.connect.unwrap();
        assert_eq!((connect.host.as_str(), connect.port, connect.user.as_str()), ("203.0.113.7", 40022, "root"));

        // Removing a key sends the set without it.
        service.remove_ssh_key(&id, "user_1", &laptop.id).await.unwrap();
        assert_eq!(key_sets().last().unwrap(), &serde_json::json!(AGENT));
        assert_eq!(stored().await, vec![AGENT.to_string()]);
        let missing = service.remove_ssh_key(&id, "user_1", &laptop.id).await.unwrap_err();
        assert_eq!(missing.parts().1["error"], "key_not_found");

        // An expired agent key: the sweep turns SSH off (it was the last key), then forgets it.
        sqlx::query("UPDATE computer_ssh_keys SET expires_at = NOW() - INTERVAL '1 minute'")
            .execute(&pool)
            .await
            .unwrap();
        service.sweep_expired_ssh_keys(Utc::now()).await;
        assert!(seen().iter().any(|(m, p, _, _)| m == "DELETE" && p.ends_with("/ssh")));
        assert!(stored().await.is_empty());

        // Mid-change computers refuse; nothing is sent.
        set_status(&pool, &id, "provisioning").await;
        let sent = key_sets().len();
        let busy = service.add_ssh_key(&id, "user_1", input(LAPTOP, "Laptop", None)).await.unwrap_err();
        assert_eq!(busy.parts().1["error"], "busy");
        assert_eq!(key_sets().len(), sent);
    }

    #[tokio::test]
    async fn backups_list_finished_ones_and_restore_needs_a_listed_id_on_the_owners_computer() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, seen, set_backups) = orgo::tests::console_orgo(false).await;
        let service = console_service(&pool, orgo);
        let view = service
            .create_placed("user_1", Some("sub_1"), &CloudPlacement { location: Some("nyc".to_string()), ..Default::default() })
            .await
            .unwrap();
        let id = view.id.clone();
        for _ in 0..200 {
            if seen().iter().any(|(_, _, _, body)| {
                body["command"].as_str().is_some_and(|c| c.contains("allternit-orgo-ensure"))
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        set_status(&pool, &id, "running").await;

        // Paired/desktop ids and other users' computers: 404 not_a_cloud_computer.
        for (computer, user) in [("pc_box", "user_1"), (id.as_str(), "user_2")] {
            for error in [
                service.cloud_backups(computer, user).await.unwrap_err(),
                service.restore_cloud_backup(computer, user, "b1").await.unwrap_err(),
            ] {
                assert_eq!((error.parts().0, error.parts().1["error"].clone()), (404, serde_json::json!("not_a_cloud_computer")));
            }
        }

        // Only finished backups are listed, newest first.
        let day = |hours: i64| (Utc::now() - Duration::hours(hours)).to_rfc3339();
        set_backups(serde_json::json!({ "backups": [
            { "id": "b_old", "created_at": day(50), "size_bytes": 5_000_000_000u64 },
            { "id": "b_new", "created_at": day(2) },
            { "id": "b_bad", "created_at": day(1), "status": "failed" }
        ]}));
        let list = service.cloud_backups(&id, "user_1").await.unwrap();
        assert_eq!(list.backups.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["b_new", "b_old"]);
        assert_eq!(serde_json::to_value(&list.backups[1]).unwrap()["sizeBytes"], 5_000_000_000u64);

        // A failed or unknown backup id is 404 backup_not_found; nothing sent.
        for missing in ["b_bad", "nope"] {
            let error = service.restore_cloud_backup(&id, "user_1", missing).await.unwrap_err();
            assert_eq!(error.parts().0, 404);
            assert_eq!(error.parts().1["error"], "backup_not_found");
        }
        assert!(!seen().iter().any(|(_, p, _, _)| p.ends_with("/backup/restore")));

        // Orgo says "not now": 409 restore_unavailable; nothing sent.
        set_backups(serde_json::json!({ "can_restore": false, "backups": [{ "id": "b_new", "created_at": day(2) }] }));
        let error = service.restore_cloud_backup(&id, "user_1", "b_new").await.unwrap_err();
        assert_eq!((error.parts().0, error.parts().1["error"].clone()), (409, serde_json::json!("restore_unavailable")));
        assert!(!seen().iter().any(|(_, p, _, _)| p.ends_with("/backup/restore")));

        // A listed backup restores in place: same row, one restore call, no delete or create.
        set_backups(serde_json::json!({ "backups": [{ "id": "b_new", "created_at": day(2) }] }));
        let creates_before = seen().iter().filter(|(m, p, _, _)| m == "POST" && p == "/computers").count();
        let restored = service.restore_cloud_backup(&id, "user_1", "b_new").await.unwrap();
        assert_eq!(restored.id, id);
        let log = seen();
        let restores: Vec<_> = log.iter().filter(|(m, p, _, _)| m == "POST" && p.ends_with("/backup/restore")).collect();
        assert_eq!(restores.len(), 1);
        assert_eq!(restores[0].3["backup_id"], "b_new");
        assert!(!log.iter().any(|(m, _, _, _)| m == "DELETE"));
        assert_eq!(log.iter().filter(|(m, p, _, _)| m == "POST" && p == "/computers").count(), creates_before);

        // An answer we can't read holds the restore (503), never guesses.
        set_backups(serde_json::json!({ "unexpected": true }));
        let error = service.restore_cloud_backup(&id, "user_1", "b_new").await.unwrap_err();
        assert_eq!((error.parts().0, error.parts().1["error"].clone()), (503, serde_json::json!("backup_check_failed")));
        assert!(service.cloud_backups(&id, "user_1").await.is_err());
    }

    #[tokio::test]
    async fn move_creates_in_the_new_city_first_and_a_full_city_keeps_the_old_computer() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, seen, _) = orgo::tests::console_orgo_full_city("lon").await;
        let service = console_service(&pool, orgo);
        let placement = CloudPlacement { location: Some("chi".to_string()), ..Default::default() };
        let view = service.create_placed("user_1", Some("sub_1"), &placement).await.unwrap();
        let id = view.id.clone();
        for _ in 0..200 {
            if seen().iter().any(|(_, _, _, body)| {
                body["command"].as_str().is_some_and(|c| c.contains("allternit-orgo-ensure"))
            }) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        set_status(&pool, &id, "running").await;
        sqlx::query("UPDATE provisioned_instances SET device_id = 'rt_old' WHERE id = $1")
            .bind(&id)
            .execute(&pool)
            .await
            .unwrap();
        let old_name: String = sqlx::query_scalar("SELECT incus_name FROM provisioned_instances WHERE id = $1")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap();

        // Paired/desktop ids and other users' computers: 404.
        for (computer, user) in [("pc_box", "user_1"), (id.as_str(), "user_2")] {
            let error = service.move_cloud(computer, user, "syd").await.unwrap_err();
            assert_eq!((error.parts().0, error.parts().1["error"].clone()), (404, serde_json::json!("not_a_cloud_computer")));
        }
        // Not a city, or the city it is already in.
        assert_eq!(service.move_cloud(&id, "user_1", "dfw").await.unwrap_err().parts().1["error"], "invalid_location");
        let same = service.move_cloud(&id, "user_1", "chi").await.unwrap_err();
        assert_eq!((same.parts().0, same.parts().1["error"].clone()), (409, serde_json::json!("same_location")));
        assert_eq!(same.parts().1["message"], "This computer is already in Chicago.");

        // London is full: 503 and the old computer is exactly as it was.
        let full = service.move_cloud(&id, "user_1", "lon").await.unwrap_err();
        let (code, body) = full.parts();
        assert_eq!((code, body["error"].as_str(), body["location"].as_str()), (503, Some("region_unavailable"), Some("lon")));
        assert!(body["message"].as_str().unwrap().starts_with("London has no room"));
        assert!(!seen().iter().any(|(m, _, _, _)| m == "DELETE"), "nothing deleted");
        let (status, device, name, location): (String, Option<String>, String, Option<String>) = sqlx::query_as(
            "SELECT status, device_id, incus_name, location FROM provisioned_instances WHERE id = $1",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((status.as_str(), device.as_deref()), ("running", Some("rt_old")));
        assert_eq!((name.as_str(), location.as_deref()), (old_name.as_str(), Some("chi")));

        // Sydney has room: the new computer is created, then the old one deleted.
        let moved = service.move_cloud(&id, "user_1", "syd").await.unwrap();
        assert_eq!(moved.id, id, "the console row id is kept");
        assert_eq!(moved.status, "provisioning");
        let log = seen();
        let syd_create = log
            .iter()
            .position(|(m, p, _, b)| m == "POST" && p == "/computers" && b["region"] == "syd")
            .expect("a create in Sydney");
        let delete = log.iter().position(|(m, _, _, _)| m == "DELETE").expect("the old computer is deleted");
        assert!(syd_create < delete, "create before delete");
        assert_eq!(log[syd_create].3["name"], format!("{old_name}-syd"));
        let (device, name, location, live): (Option<String>, String, Option<String>, i64) = sqlx::query_as(
            "SELECT device_id, incus_name, location, (SELECT COUNT(*) FROM provisioned_instances WHERE user_id = 'user_1' AND status <> 'deleted') FROM provisioned_instances WHERE id = $1",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(device, None, "the new computer pairs again");
        assert_eq!(name, format!("{old_name}-syd"));
        assert_eq!(location.as_deref(), Some("syd"));
        assert_eq!(live, 1, "still one computer");
    }

    #[tokio::test]
    async fn orgo_capacity_refusal_on_create_falls_back_to_standby() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let (orgo, orgo_creates) = orgo::tests::capacity_refusing_orgo().await;
        let standby = Arc::new(MockBackend::default());
        let service = Arc::new(
            ProvisioningService::with_registry(pool.clone(), Arc::new(SplitRegistry { orgo, standby: standby.clone() }))
                .with_defaults(test_defaults())
                .with_free_defaults(test_free_defaults())
                .with_routing(orgo_routing(false, true)),
        );

        // Orgo answers insufficient_memory: the plan computer lands on standby.
        let paid = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(orgo_creates(), 1, "Orgo was asked first");
        assert_eq!(paid.host_id.as_deref(), Some("host_a"));
        assert_eq!(paid.provider, "incus");
        assert_eq!(standby.created.lock().unwrap().len(), 1);
        let orgo_allocated: i32 = sqlx::query_scalar("SELECT cpu_cores_allocated FROM provisioned_hosts WHERE id = 'host_o'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(orgo_allocated, 0, "the refused Orgo slot is released");
        let live: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instances WHERE user_id = 'user_1' AND status NOT IN ('error', 'deleted')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(live, 1, "one live computer, on standby");

        // Credits computers fall back the same way.
        let credit = service.create_tier("user_2", None, TIER_CREDIT).await.unwrap();
        assert_eq!(credit.host_id.as_deref(), Some("host_a"));

        // Standby with no room either: computer_capacity.
        sqlx::query("UPDATE provisioned_hosts SET enabled = FALSE WHERE id = 'host_a'")
            .execute(&pool)
            .await
            .unwrap();
        let error = service.create("user_2", Some("sub_9")).await.unwrap_err();
        assert!(
            matches!(&error, ApiError::ServiceUnavailable(m) if m.starts_with(orgo::CLOUD_POOL_FULL)),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn waking_an_orgo_computer_at_capacity_stays_on_orgo() {
        let pool = migrated_pool().await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend { orgo: true, ..MockBackend::default() });
        let routing = ComputeRouting { orgo_max_running: 1, ..orgo_routing(false, true) };
        let service = orgo_service(&pool, &backend, routing);

        let asleep = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(asleep.host_id.as_deref(), Some("host_o"));
        set_status(&pool, &asleep.id, "sleeping").await;
        let awake = service.create("user_2", Some("sub_2")).await.unwrap();
        assert_eq!(awake.host_id.as_deref(), Some("host_o"));
        set_status(&pool, &awake.id, "running").await;

        // The running cap is full: the wake is refused and nothing moves.
        let error = service.wake(&asleep.id, Some("user_1"), WakeReason::Relay).await.unwrap_err();
        assert!(matches!(&error, ApiError::ServiceUnavailable(m) if is_capacity_message(m)), "{error:?}");
        let (status, host): (String, Option<String>) =
            sqlx::query_as("SELECT status, host_id FROM provisioned_instances WHERE id = $1")
                .bind(&asleep.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "sleeping");
        assert_eq!(host.as_deref(), Some("host_o"), "its disk is on Orgo: it stays there");
    }

    #[tokio::test]
    async fn a_paid_orgo_computer_sleeps_when_idle_wakes_on_relay_and_reconcile_reads_stops_as_sleep() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend { orgo: true, ..MockBackend::default() });
        let service = orgo_service(&pool, &backend, orgo_routing(false, true));
        let paid = service.create("user_1", Some("sub_1")).await.unwrap();
        assert_eq!(paid.provider, "orgo");
        assert!(paid.sleeps_when_idle, "paid computers on Orgo sleep");

        set_status(&pool, &paid.id, "running").await;
        sqlx::query("UPDATE provisioned_instances SET last_activity_at = $2 WHERE id = $1")
            .bind(&paid.id)
            .bind(Utc::now() - Duration::minutes(31))
            .execute(&pool)
            .await
            .unwrap();
        service.sweep_free(Utc::now()).await.unwrap();
        assert_eq!(status_of(&pool, &paid.id).await, "sleeping");
        assert!(backend.calls.lock().unwrap().iter().any(|c| c == &format!("stop:{}", paid.incus_name)));

        // A relay request wakes it like a free computer.
        let woke = service.wake(&paid.id, None, WakeReason::Relay).await.unwrap();
        assert!(woke.woke);
        woke.task.unwrap().await.unwrap();
        assert_eq!(status_of(&pool, &paid.id).await, "running");
        assert!(backend.calls.lock().unwrap().iter().any(|c| c == &format!("start:{}", paid.incus_name)));
        // Just woken: the next sweep leaves it up.
        service.sweep_free(Utc::now()).await.unwrap();
        assert_eq!(status_of(&pool, &paid.id).await, "running");

        // Orgo stopping it on its own (its auto-stop) reads as asleep, so the
        // next relay request wakes it; not "stopped", which nothing wakes.
        backend.statuses.lock().unwrap().push_back(Ok(BackendStatus::Stopped));
        service.reconcile_all().await.unwrap();
        assert_eq!(status_of(&pool, &paid.id).await, "sleeping");
    }

    #[tokio::test]
    async fn a_failed_background_first_boot_marks_error_frees_the_slot_and_backs_off() {
        let pool = migrated_pool().await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend { orgo: true, background: true, fail_start: true, ..MockBackend::default() });
        let service = orgo_service(&pool, &backend, orgo_routing(false, true));
        let view = service.create("user_1", Some("sub_1")).await.unwrap();

        let mut status = String::new();
        for _ in 0..100 {
            status = status_of(&pool, &view.id).await;
            if status == "error" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(status, "error");
        let (cpu, memory): (i32, i64) = sqlx::query_as(
            "SELECT cpu_cores_allocated, memory_mb_allocated FROM provisioned_hosts WHERE id = 'host_o'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((cpu, memory), (0, 0), "the failed computer's reservation is released");
        assert!(
            backend.calls.lock().unwrap().iter().any(|c| c == &format!("stop:{}", view.incus_name)),
            "a broken computer is stopped so it stops billing"
        );

        // Within the backoff the next create buys nothing.
        let error = service.create("user_1", Some("sub_1")).await.unwrap_err();
        assert!(error.to_string().contains("setup failed"), "{error}");
        assert_eq!(backend.created.lock().unwrap().len(), 1);
    }

    // ---- plan computer hours (provisioning_plan_hours.rs) -------------------

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().with_timezone(&Utc)
    }

    /// A pool with the wallet, ledger, email record and migration 134
    /// (applied twice: idempotent).
    async fn plan_hours_pool() -> PgPool {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        let schema: String = sqlx::query_scalar("SELECT current_schema()").fetch_one(&pool).await.unwrap();
        apply_migration_sql(&pool, &schema, MIGRATION_PLAN_HOURS).await;
        apply_migration_sql(&pool, &schema, MIGRATION_PLAN_HOURS).await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        pool
    }

    fn plan_hours_service(pool: &PgPool, backend: &Arc<MockBackend>, included: i64, charging: bool) -> ProvisioningService {
        service(pool.clone(), backend.clone())
            .with_credit_defaults(CreditDefaults::default())
            .with_plan_hours_defaults(PlanHoursDefaults { plus_included_hours: included, charging })
    }

    /// user_1's Plus computer (subscription sub_1), `running`, no sessions.
    async fn plus_computer(pool: &PgPool, service: &ProvisioningService) -> String {
        let view = service.create("user_1", Some("sub_1")).await.unwrap();
        sqlx::query("DELETE FROM provisioned_instance_usage_sessions WHERE instance_id = $1")
            .bind(&view.id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("UPDATE provisioned_instances SET status = 'running', plan_id = 'plus' WHERE id = $1")
            .bind(&view.id)
            .execute(pool)
            .await
            .unwrap();
        view.id
    }

    async fn overage_ledger(pool: &PgPool) -> Vec<(f64, String)> {
        sqlx::query_as(
            "SELECT amount_usd, transaction_id FROM credit_transactions WHERE source = 'plan_computer_overage' ORDER BY created_at, transaction_id",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn plan_hours_past_200_bill_each_minute_once_across_repeats_and_restarts() {
        let pool = plan_hours_pool().await;
        let backend = Arc::new(MockBackend::default());
        let service = plan_hours_service(&pool, &backend, 200, true);
        let id = plus_computer(&pool, &service).await;
        set_balance(&pool, "user_1", 10.0).await;
        let start = at("2026-11-01T00:00:00Z");
        add_session(&pool, &id, start, None).await;

        // Under 200 h: metered, nothing charged.
        let under = service.meter_plan_hours(&id, start + Duration::hours(150)).await.unwrap().unwrap();
        assert_eq!((under.running_seconds, under.overage_seconds(), under.charged_minutes), (150 * 3600, 0, 0));
        assert!(overage_ledger(&pool).await.is_empty());

        // Crossing 200 h mid-month: 30 minutes past at $0.10/h.
        let now = start + Duration::hours(200) + Duration::minutes(30) + Duration::seconds(20);
        let ticks = service.bill_plan_computer_hours(now).await.unwrap();
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks[0].charged_minutes, 30);
        assert!((ticks[0].charged_usd - 0.05).abs() < 1e-9, "{}", ticks[0].charged_usd);
        assert!((balance_of(&pool, "user_1").await - 9.95).abs() < 1e-9);

        // Repeated ticks and a restarted service (new instance, same rows): no second charge.
        let restarted = plan_hours_service(&pool, &backend, 200, true);
        for (svc, when) in [(&service, now), (&restarted, now + Duration::seconds(30)), (&restarted, now)] {
            let repeat = svc.meter_plan_hours(&id, when).await.unwrap().unwrap();
            assert_eq!((repeat.charged_minutes, repeat.charged_usd), (0, 0.0));
        }
        assert!((balance_of(&pool, "user_1").await - 9.95).abs() < 1e-9);
        let ledger = overage_ledger(&pool).await;
        assert_eq!(ledger.len(), 1);
        assert!((ledger[0].0 + 0.05).abs() < 1e-9);
        assert_eq!(ledger[0].1, format!("plan_computer_overage:{id}:2026-11:30"));

        // The next minute bills one more minute.
        let next = restarted.meter_plan_hours(&id, now + Duration::minutes(1)).await.unwrap().unwrap();
        assert_eq!(next.charged_minutes, 1);
        assert!((next.charged_usd - 0.10 / 60.0).abs() < 1e-12);
        let meter: (i64, i64, f64) = sqlx::query_as(
            "SELECT charged_minutes, waived_minutes, charged_usd FROM plan_computer_hours WHERE instance_id = $1",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((meter.0, meter.1), (31, 0));
        assert!((meter.2 - 31.0 * 0.10 / 60.0).abs() < 1e-9);

        // Low balance past the hours: the 2 h warning once (also covers 24 h),
        // armed again after a top-up.
        let low_kinds = |pool: PgPool| async move {
            sqlx::query_scalar::<_, String>("SELECT kind FROM customer_emails WHERE user_id = 'user_1' ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap()
        };
        assert!(low_kinds(pool.clone()).await.is_empty(), "$9.95 is ~99 h of runway");
        set_balance(&pool, "user_1", 0.15).await;
        restarted.bill_plan_computer_hours(now + Duration::minutes(2)).await.unwrap();
        restarted.bill_plan_computer_hours(now + Duration::minutes(3)).await.unwrap();
        assert_eq!(low_kinds(pool.clone()).await, vec!["credit_low_2h".to_string()]);
        set_balance(&pool, "user_1", 10.0).await;
        restarted.bill_plan_computer_hours(now + Duration::minutes(4)).await.unwrap();
        let warned: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) =
            sqlx::query_as("SELECT warned_24h_at, warned_2h_at FROM plan_computer_hours WHERE instance_id = $1")
                .bind(&id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(warned, (None, None));
        assert_eq!(status_of(&pool, &id).await, "running");
    }

    #[tokio::test]
    async fn plan_hours_with_the_flag_off_meter_and_waive_so_turning_it_on_never_back_charges() {
        let pool = plan_hours_pool().await;
        let backend = Arc::new(MockBackend::default());
        let off = plan_hours_service(&pool, &backend, 200, false);
        let id = plus_computer(&pool, &off).await;
        set_balance(&pool, "user_1", 0.0).await;
        let start = at("2026-11-01T00:00:00Z");
        add_session(&pool, &id, start, None).await;
        let now = start + Duration::hours(210);
        let tick = off.bill_plan_computer_hours(now).await.unwrap().remove(0);
        assert_eq!((tick.overage_seconds(), tick.charged_minutes), (10 * 3600, 0));
        // Past the hours at $0, but charging is off: still running, no ledger.
        assert_eq!(status_of(&pool, &id).await, "running");
        assert!(overage_ledger(&pool).await.is_empty());

        // Flag on: only minutes after this point are charged.
        let on = plan_hours_service(&pool, &backend, 200, true);
        set_balance(&pool, "user_1", 10.0).await;
        let later = on.meter_plan_hours(&id, now + Duration::minutes(2)).await.unwrap().unwrap();
        assert_eq!(later.charged_minutes, 2);
        assert_eq!(overage_ledger(&pool).await.len(), 1);
    }

    #[tokio::test]
    async fn plan_hours_close_the_old_month_then_start_the_new_one_at_zero() {
        let pool = plan_hours_pool().await;
        let backend = Arc::new(MockBackend::default());
        // 1 included hour keeps the numbers small; the rule is the same at 200.
        let service = plan_hours_service(&pool, &backend, 1, true);
        let id = plus_computer(&pool, &service).await;
        set_balance(&pool, "user_1", 10.0).await;
        add_session(&pool, &id, at("2026-11-30T22:00:00Z"), None).await;

        // 23:59:10 → metered to 23:59: 1 h 59 min run, 59 min over.
        let late = service.meter_plan_hours(&id, at("2026-11-30T23:59:10Z")).await.unwrap().unwrap();
        assert_eq!(late.charged_minutes, 59);

        // The first tick in December settles November's last minute, and
        // December starts with its own included hour.
        let december = service.meter_plan_hours(&id, at("2026-12-01T00:30:05Z")).await.unwrap().unwrap();
        assert_eq!(december.period_start, at("2026-12-01T00:00:00Z"));
        assert_eq!(december.running_seconds, 30 * 60);
        assert_eq!(december.overage_seconds(), 0);
        assert_eq!(december.charged_minutes, 1, "November's last minute");
        let months: Vec<(DateTime<Utc>, i64, i64, DateTime<Utc>)> = sqlx::query_as(
            "SELECT period_start, running_seconds, charged_minutes, metered_through FROM plan_computer_hours WHERE instance_id = $1 ORDER BY period_start",
        )
        .bind(&id)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(months.len(), 2);
        assert_eq!((months[0].1, months[0].2, months[0].3), (2 * 3600, 60, at("2026-12-01T00:00:00Z")));
        assert_eq!((months[1].1, months[1].2), (30 * 60, 0));
        let keys: Vec<String> = overage_ledger(&pool).await.into_iter().map(|(_, key)| key).collect();
        assert_eq!(keys, vec![format!("plan_computer_overage:{id}:2026-11:59"), format!("plan_computer_overage:{id}:2026-11:60")]);
        assert!((balance_of(&pool, "user_1").await - (10.0 - 60.0 * 0.10 / 60.0)).abs() < 1e-9);
    }

    #[tokio::test]
    async fn plan_computer_past_its_hours_stops_at_zero_is_kept_and_runs_again_with_credits_or_next_month() {
        let pool = plan_hours_pool().await;
        let backend = Arc::new(MockBackend::default());
        let service = plan_hours_service(&pool, &backend, 200, true);
        let id = plus_computer(&pool, &service).await;
        let start = at("2026-11-01T00:00:00Z");
        add_session(&pool, &id, start, None).await;
        // 10 overage minutes cost ~$0.0167; the wallet holds $0.01.
        set_balance(&pool, "user_1", 0.01).await;

        let stop_at = start + Duration::hours(200) + Duration::minutes(10);
        service.bill_plan_computer_hours(stop_at).await.unwrap();
        assert_eq!(balance_of(&pool, "user_1").await, 0.0, "clamped at zero");
        let row = service.fetch_row(&id, None).await.unwrap();
        assert_eq!(row.status, "suspended");
        assert!(row.cancelled_at.is_none() && row.delete_after.is_none(), "kept: no deletion scheduled");
        assert!(backend.calls.lock().unwrap().contains(&format!("stop:{}", row.incus_name)));
        let stopped: (Option<DateTime<Utc>>, i64) = sqlx::query_as(
            "SELECT plan_overage_stopped_at, (SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL) FROM provisioned_instances WHERE id = $1",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(stopped, (Some(stop_at), 0), "marked, metering closed");
        let queued: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, status FROM customer_emails WHERE user_id = 'user_1'").fetch_all(&pool).await.unwrap();
        assert_eq!(queued, vec![("plan_hours_stopped".to_string(), "queued".to_string())]);

        // Not metered while stopped; not released the same month at $0.
        assert!(service.bill_plan_computer_hours(stop_at + Duration::minutes(5)).await.unwrap().is_empty());
        assert!(service.release_plan_hours_stops(stop_at + Duration::hours(1)).await.unwrap().is_empty());

        // Credits added: released (incus computers come back stopped, for /start).
        set_balance(&pool, "user_1", 5.0).await;
        assert_eq!(service.release_plan_hours_stops(stop_at + Duration::hours(2)).await.unwrap(), vec![id.clone()]);
        assert_eq!(status_of(&pool, &id).await, "stopped");

        // Stopped again at $0; the next month releases it without credits.
        set_balance(&pool, "user_1", 0.0).await;
        let row = service.fetch_row(&id, None).await.unwrap();
        service.stop_plan_for_hours(&row, stop_at + Duration::hours(3)).await.unwrap();
        assert_eq!(status_of(&pool, &id).await, "suspended");
        assert!(service.release_plan_hours_stops(at("2026-11-30T23:59:00Z")).await.unwrap().is_empty());
        assert_eq!(service.release_plan_hours_stops(at("2026-12-01T00:00:30Z")).await.unwrap(), vec![id.clone()]);
        assert_eq!(status_of(&pool, &id).await, "stopped");

        // A plan that lapsed while stopped for hours is not released here:
        // resuming a lapsed plan is the billing webhook's job.
        let row = service.fetch_row(&id, None).await.unwrap();
        service.stop_plan_for_hours(&row, at("2026-12-20T00:00:00Z")).await.unwrap();
        sqlx::query("UPDATE billing_subscriptions SET status = 'past_due' WHERE stripe_subscription_id = 'sub_1'")
            .execute(&pool)
            .await
            .unwrap();
        set_balance(&pool, "user_1", 5.0).await;
        assert!(service.release_plan_hours_stops(at("2027-01-01T00:01:00Z")).await.unwrap().is_empty());
        assert_eq!(status_of(&pool, &id).await, "suspended");
    }

    // ---- credit computers (provisioning_credit.rs) -------------------------

    /// The wallet, its ledger and the email record the credit lane writes.
    async fn credit_tables(pool: &PgPool) {
        for statement in [
            "CREATE TABLE user_credits (user_id TEXT PRIMARY KEY, balance_usd DOUBLE PRECISION NOT NULL DEFAULT 0 CHECK (balance_usd >= 0))",
            "CREATE TABLE credit_transactions (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, amount_usd DOUBLE PRECISION NOT NULL, transaction_id TEXT NOT NULL UNIQUE, source TEXT NOT NULL, created_at TIMESTAMPTZ NOT NULL DEFAULT NOW())",
            "CREATE TABLE customer_emails (id BIGSERIAL PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, ref TEXT NOT NULL DEFAULT '', email TEXT, status TEXT NOT NULL CHECK (status IN ('sent', 'failed', 'skipped', 'queued')), error TEXT, created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(), UNIQUE (user_id, kind, ref))",
        ] {
            sqlx::query(statement).execute(pool).await.unwrap();
        }
    }

    async fn set_balance(pool: &PgPool, user_id: &str, balance: f64) {
        sqlx::query(
            "INSERT INTO user_credits (user_id, balance_usd) VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET balance_usd = $2",
        )
        .bind(user_id)
        .bind(balance)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn balance_of(pool: &PgPool, user_id: &str) -> f64 {
        sqlx::query_scalar("SELECT balance_usd FROM user_credits WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    fn credit_service(pool: &PgPool, backend: &Arc<MockBackend>) -> Arc<ProvisioningService> {
        Arc::new(
            service(pool.clone(), backend.clone())
                .with_routing(orgo_routing(false, false))
                .with_credit_defaults(CreditDefaults::default()),
        )
    }

    /// A credit computer for `user_id` (bought with a $10 wallet), with its
    /// billing cursor at `billed_through`, no metering sessions, `status`.
    async fn credit_computer(
        pool: &PgPool,
        service: &ProvisioningService,
        user_id: &str,
        status: &str,
        billed_through: DateTime<Utc>,
    ) -> InstanceView {
        set_balance(pool, user_id, 10.0).await;
        let CreditStart::Started(view) = service.start_credit(user_id).await.unwrap() else {
            panic!("a $10 wallet starts a credit computer");
        };
        sqlx::query("DELETE FROM provisioned_instance_usage_sessions WHERE instance_id = $1")
            .bind(&view.id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("UPDATE provisioned_instances SET status = $2, credit_billed_through = $3 WHERE id = $1")
            .bind(&view.id)
            .bind(status)
            .bind(billed_through)
            .execute(pool)
            .await
            .unwrap();
        view
    }

    async fn add_session(pool: &PgPool, instance_id: &str, started: DateTime<Utc>, ended: Option<DateTime<Utc>>) {
        sqlx::query(
            "INSERT INTO provisioned_instance_usage_sessions (id, instance_id, user_id, started_at, ended_at) \
             SELECT $1, id, user_id, $3, $4 FROM provisioned_instances WHERE id = $2",
        )
        .bind(format!("pus_{}", Uuid::new_v4().simple()))
        .bind(instance_id)
        .bind(started)
        .bind(ended)
        .execute(pool)
        .await
        .unwrap();
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-11-01T10:00:00Z").unwrap().with_timezone(&Utc)
    }

    #[tokio::test]
    async fn credit_computers_land_on_orgo_at_the_credit_size() {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        insert_host(&pool, "host_a", 16, 32768, 200).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = credit_service(&pool, &backend);
        set_balance(&pool, "user_1", 10.0).await;
        let CreditStart::Started(view) = service.start_credit("user_1").await.unwrap() else {
            panic!("started");
        };
        assert_eq!(view.tier, TIER_CREDIT);
        assert_eq!(view.host_id.as_deref(), Some("host_o"));
        assert_eq!(view.provider, "orgo");
        assert!(view.sleeps_when_idle);
        assert_eq!((view.cpu_cores, view.memory_mb, view.disk_gb), (2, 8192, 50));
        let spec = backend.created.lock().unwrap().last().cloned().unwrap();
        assert_eq!(spec.class, ComputeClass::Credit);
        assert_eq!(spec.name, credit_incus_name_for("user_1"));
        // Asking again returns the same computer (one per account).
        let CreditStart::Started(again) = service.start_credit("user_1").await.unwrap() else {
            panic!("started");
        };
        assert_eq!(again.id, view.id);
        assert_eq!(backend.created.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn credit_billing_debits_each_minute_once_at_the_running_and_stopped_rates() {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = credit_service(&pool, &backend);
        let view = credit_computer(&pool, &service, "user_1", "stopped", t0()).await;
        // Ran 6 of the 10 minutes, stopped for the other 4.
        add_session(&pool, &view.id, t0(), Some(t0() + Duration::minutes(6))).await;

        let now = t0() + Duration::minutes(10) + Duration::seconds(30);
        let tick = service.bill_credit_minutes(&view.id, now).await.unwrap().unwrap();
        let expected = 6.0 * 0.10 / 60.0 + 4.0 * 0.005 / 60.0;
        assert_eq!(tick.minutes, 10);
        assert!((tick.charged_usd - expected).abs() < 1e-9, "{}", tick.charged_usd);
        assert!((balance_of(&pool, "user_1").await - (10.0 - expected)).abs() < 1e-9);

        // The same minute again (a repeated tick, a restart): no charge.
        for again in [now, now + Duration::seconds(20)] {
            let repeat = service.bill_credit_minutes(&view.id, again).await.unwrap().unwrap();
            assert_eq!((repeat.minutes, repeat.charged_usd), (0, 0.0));
        }
        assert!((balance_of(&pool, "user_1").await - (10.0 - expected)).abs() < 1e-9);
        let ledger: Vec<(f64, String)> = sqlx::query_as(
            "SELECT amount_usd, transaction_id FROM credit_transactions WHERE source = 'credit_computer'",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ledger.len(), 1);
        assert!((ledger[0].0 + expected).abs() < 1e-9);
        assert_eq!(ledger[0].1, format!("credit_computer:{}:{}", view.id, (t0() + Duration::minutes(10)).timestamp() / 60));

        // The next minute: stopped the whole minute.
        let next = service.bill_credit_minutes(&view.id, now + Duration::minutes(1)).await.unwrap().unwrap();
        assert_eq!(next.minutes, 1);
        assert!((next.charged_usd - 0.005 / 60.0).abs() < 1e-12);
    }

    #[tokio::test]
    async fn credit_computer_stops_at_zero_keeps_its_disk_and_needs_the_minimum_to_restart() {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = credit_service(&pool, &backend);
        let view = credit_computer(&pool, &service, "user_1", "running", t0()).await;
        add_session(&pool, &view.id, t0(), None).await;
        // 10 running minutes cost ~$0.0167; the wallet holds $0.01.
        set_balance(&pool, "user_1", 0.01).await;

        let now = t0() + Duration::minutes(10);
        let ticks = service.bill_credit_computers(now).await.unwrap();
        assert_eq!(ticks.len(), 1);
        assert_eq!(balance_of(&pool, "user_1").await, 0.0, "clamped at zero");
        let row = service.fetch_row(&view.id, None).await.unwrap();
        assert_eq!(row.status, "suspended");
        assert_eq!(row.delete_after, Some(now + Duration::days(14)));
        assert!(backend.calls.lock().unwrap().contains(&format!("stop:{}", row.incus_name)));
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM provisioned_instance_usage_sessions WHERE instance_id = $1 AND ended_at IS NULL",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(open, 0, "metering closed");
        let queued: Vec<(String, String)> =
            sqlx::query_as("SELECT kind, status FROM customer_emails WHERE user_id = 'user_1'")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(queued, vec![("credit_stopped".to_string(), "queued".to_string())]);

        // Suspended computers are not billed.
        assert!(service.bill_credit_computers(now + Duration::minutes(5)).await.unwrap().is_empty());

        // Restart needs the minimum, then resumes the same computer.
        set_balance(&pool, "user_1", 4.99).await;
        assert!(matches!(
            service.start_credit("user_1").await.unwrap(),
            CreditStart::InsufficientCredits { balance_usd } if (balance_usd - 4.99).abs() < 1e-9
        ));
        set_balance(&pool, "user_1", 5.0).await;
        let CreditStart::Started(resumed) = service.start_credit("user_1").await.unwrap() else {
            panic!("$5 restarts it");
        };
        assert_eq!(resumed.id, view.id);
        assert_ne!(resumed.status, "suspended");
        assert!(resumed.delete_after.is_none());
        let cursor: Option<DateTime<Utc>> =
            sqlx::query_scalar("SELECT credit_billed_through FROM provisioned_instances WHERE id = $1")
                .bind(&view.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(cursor.unwrap() > now, "the suspended days are not billed");
    }

    #[tokio::test]
    async fn credit_runway_warnings_fire_once_and_rearm_after_a_top_up() {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = credit_service(&pool, &backend);
        let view = credit_computer(&pool, &service, "user_1", "sleeping", t0()).await;
        let kinds = || async {
            sqlx::query_scalar::<_, String>("SELECT kind FROM customer_emails WHERE user_id = 'user_1' ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap()
        };

        // $1 = 10 hours of running time: the 24 h warning, once.
        set_balance(&pool, "user_1", 1.0).await;
        service.bill_credit_computers(t0()).await.unwrap();
        service.bill_credit_computers(t0() + Duration::seconds(5)).await.unwrap();
        assert_eq!(kinds().await, vec!["credit_low_24h"]);

        // $0.15 = 1.5 hours: the 2 h warning.
        set_balance(&pool, "user_1", 0.15).await;
        service.bill_credit_computers(t0() + Duration::seconds(10)).await.unwrap();
        assert_eq!(kinds().await, vec!["credit_low_24h", "credit_low_2h"]);

        // A top-up past 24 h clears both; dropping again warns again.
        set_balance(&pool, "user_1", 5.0).await;
        service.bill_credit_computers(t0() + Duration::seconds(20)).await.unwrap();
        let warned: (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = sqlx::query_as(
            "SELECT credit_warned_24h_at, credit_warned_2h_at FROM provisioned_instances WHERE id = $1",
        )
        .bind(&view.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(warned, (None, None));
        set_balance(&pool, "user_1", 1.0).await;
        service.bill_credit_computers(t0() + Duration::seconds(30)).await.unwrap();
        assert_eq!(kinds().await, vec!["credit_low_24h", "credit_low_2h", "credit_low_24h"]);
    }

    #[tokio::test]
    async fn suspended_credit_computers_get_retention_warnings_then_are_deleted() {
        let pool = migrated_pool().await;
        credit_tables(&pool).await;
        insert_orgo_host(&pool, "host_o", 64, 262_144, 2000).await;
        let backend = Arc::new(MockBackend::default());
        let service = credit_service(&pool, &backend);
        let view = credit_computer(&pool, &service, "user_1", "suspended", t0()).await;
        let stopped_at = t0();
        sqlx::query("UPDATE provisioned_instances SET cancelled_at = $2, delete_after = $3 WHERE id = $1")
            .bind(&view.id)
            .bind(stopped_at)
            .bind(stopped_at + Duration::days(14))
            .execute(&pool)
            .await
            .unwrap();
        let warnings = || async {
            sqlx::query_scalar::<_, String>("SELECT ref FROM customer_emails WHERE kind = 'credit_delete_warning' ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap()
        };

        service.sweep_credit_retention(stopped_at + Duration::days(3)).await.unwrap();
        assert!(warnings().await.is_empty(), "nothing before day 7");
        service.sweep_credit_retention(stopped_at + Duration::days(8)).await.unwrap();
        service.sweep_credit_retention(stopped_at + Duration::days(9)).await.unwrap();
        assert_eq!(warnings().await.len(), 1, "day 7 warning once");
        service.sweep_credit_retention(stopped_at + Duration::days(13) + Duration::hours(1)).await.unwrap();
        assert_eq!(warnings().await.len(), 2, "day 13 warning");

        service.sweep_credit_retention(stopped_at + Duration::days(14) + Duration::minutes(1)).await.unwrap();
        let row = service.fetch_row(&view.id, None).await.unwrap();
        assert_eq!(row.status, "deleted");
        assert!(backend.calls.lock().unwrap().contains(&format!("delete:{}", row.incus_name)));
        let allocated: i64 = sqlx::query_scalar("SELECT memory_mb_allocated FROM provisioned_hosts WHERE id = 'host_o'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(allocated, 0, "its host capacity is released");
    }
}
