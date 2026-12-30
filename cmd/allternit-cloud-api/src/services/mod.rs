//! Core services for Cowork Runtime

pub mod api_keys;
pub mod app_bundles;
pub mod account_erase;
pub mod audit;
pub mod auto_topup;
pub mod billing_disputes;
pub mod brain_runners;
pub mod cloud_phones;
pub mod contabo_runtime_service;
pub mod cost_service;
pub mod customer_emails;
pub mod event_store;
pub mod fabric_ledger;
pub mod executor_service;
pub mod files_tokens;
pub mod hosted_runtime_lifecycle;
pub mod inference_keys;
pub mod connections;
/// The connect kit's "More" list: `GET /api/v1/connections/catalog` (contract section 11).
pub mod connections_catalog;
pub mod copilot;
/// Link your Claude organization: profile, PAR, code exchange, status, revoke (oauth-linked-billing B2).
pub mod claude_link;
pub mod voice_keys;
pub mod inference_pool;
pub mod inference_settlement;
/// Allternit Meetings: calendar sync (Google + ICS) and the `meeting_join` auto-join run.
pub mod meeting_calendar;
/// Allternit Meetings: sealed Chrome profiles of the Meet bot accounts (docs/meetings/BOT-ACCOUNTS.md).
pub mod bot_profiles;
/// Allternit Meetings: one pod per meeting session (docs/meetings/CONTRACT.md).
pub mod meeting_launcher;
/// Messages kept while a computer is off, and the drain that delivers them (contracts/agent-rooms).
pub mod kept_messages;
/// Room posts on their way to each agent; drained with the kept messages.
pub mod room_outbox;
pub mod node_resolution;
/// Sign in with Allternit: OAuth apps (CONTRACT-oauth-linked-billing-2026-11, Part A).
pub mod oauth_apps;
/// Who pays for an `alt_oat_` inference call: reserve, then settle (A8).
pub mod oauth_spend;
pub mod oauth_tokens;
pub mod ops_alert;
/// Product activity allow-list, usage prefs and unsubscribe tokens (migration 176).
pub mod product_activity;
/// Nightly segments + gift email queue (contract §8).
pub mod activity_segments;
/// Approving and sending queued gift / recap / survey / newsletter emails.
pub mod product_emails;
pub mod provisioning;
pub mod quota_service;
pub mod r2;
pub mod run_service;
pub mod scheduler_service;
pub mod store_apple;
pub mod store_billing;
pub mod store_google;
pub mod task_service;
pub mod hard_line;
pub mod open_entitlement;
pub mod open_lane;
pub mod refusal;
pub mod upstream_funding;
pub mod user_files;
pub mod user_trust;
pub mod voice_billing;
pub mod voice_usage;
pub mod zero_cost;

pub use contabo_runtime_service::{
    ContaboContainerState, ContaboRuntimeService, HostedInstanceRow, ProvisionedContaboRuntime,
};
pub use cost_service::{
    finalize_run_cost_tracking, init_run_cost_tracking, start_cost_tracking_task, AlertType,
    CostAlert, CostBreakdown, CostRate, CostService, CostServiceImpl, RunCost, RunCostSummary,
    SetCostRateRequest, UpdateBudgetRequest, UserCostBudget, UserCostSummary,
};
pub use event_store::{event_utils, EventStore, EventStoreImpl};
pub use executor_service::{
    start_executor_service, AllowAllGate, ApprovalGate, ExecutorConfig, ExecutorDeps,
    ExecutorService,
};
pub use hosted_runtime_lifecycle::{
    hosted_usage_summary, hosted_wake_decision, hosted_wake_target, mark_hosted_instance_starting,
    open_session_accrued_cost, record_runtime_started, record_runtime_stopped,
    start_hosted_runtime_lifecycle_task, touch_instance_activity, touch_runtime_activity,
    wake_hosted_runtime_for_device, HostedUsageSummary, HostedWakeDecision, HostedWakeOutcome,
    HostedWakeTarget,
};
pub use inference_settlement::{
    check_inference_allowed, cloud_models_entitlement, credit_balance_row, meter_json_response,
    meter_stream_response, settle_inference, CloudModelsEntitlement, StreamSettlement,
    UsageMeteringBody,
};
pub use inference_pool::{
    check_free_tier_pool, free_tier_pool_policy, FreeTierPoolPolicy, InferencePoolService, PoolRow,
};
pub use inference_keys::{
    byok_base_url, byok_enabled, is_key_provider, mask_key, should_route_byok, InferenceKeyInfo,
    InferenceKeyService, KeyValidator,
};
pub use node_resolution::{
    resolve_continuation_node, resolve_default_node, resolve_default_node_preferring, NodeCandidate, NodeKind, NodeStore,
    PgNodeStore, ResolvedNode,
};
pub use provisioning::{
    activate_registered_device, bind_device_slot, build_user_data, can_transition,
    incus_name_for, record_instance_started, record_instance_stopped, select_host, snapshot_alias_for,
    start_provisioning_lifecycle_task, start_provisioning_reconcile_task, start_ssh_key_sweeper, start_waiting_computer_task, BootstrapContract, ComputerSize,
    usage_summary, validate_provisioned_bootstrap, BackendRegistry, BackendStatus, HostCapacity, HostReach,
    IncusBackendRegistry, IncusHttpBackend, InstanceRow, InstanceView, ProvisionBackend,
    ProvisionDefaults, ProvisionError, ProvisionSpec, ProvisioningService, SuspendReason, INIT_SCRIPT,
    free_incus_name_for, note_runtime_attached, start_free_computer_task,
    touch_provisioned_activity, FreeDefaults, ProvisionedWakeOutcome, WakeReason, WakeResult,
    TIER_FREE, TIER_PAID, TIER_CREDIT, credit_computers_enabled, start_credit_computer_task,
    CreditDefaults, CreditStart, CreditTick, CREDIT_SIZE_ID, plan_hours_usage, PlanHoursDefaults,
    PlanHoursUsage, PLAN_OVERAGE_LEDGER_SOURCE,
};
pub use quota_service::{QuotaService, SharedQuotaService, UserQuota};
pub use run_service::{RunListFilter, RunService, RunServiceImpl};
pub use scheduler_service::{
    start_scheduler_service, MisfirePolicy, SchedulerConfig, SchedulerService,
};
pub use task_service::TaskService;

pub mod drive_google;
