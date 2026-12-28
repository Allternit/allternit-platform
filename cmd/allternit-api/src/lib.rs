//! Allternit API Library
//!
//! Shared state and route handlers for the Allternit API.

pub mod aci_approvals;
pub mod aci_batch;
pub mod net_client;
#[cfg(test)]
mod aci_batch_adversarial;
pub mod aci_code;
pub mod aci_credentials;
pub mod aci_routes;
pub mod aci_safety;
pub mod admin_audit_routes;
pub mod admin_mcp_tunnel_routes;
pub mod admin_access_token_routes;
pub mod admin_service_account_routes;
pub mod fabric;
pub mod federation_routes;
pub mod outcome_rubric_routes;
pub mod page_agent_routes;
pub mod quickstart_routes;
pub mod admin_rate_limit_routes;
pub mod admin_spend_limit_routes;
pub mod admin_workspace_routes;
pub mod agent_execution;
pub mod agent_release;
pub mod agent_operations_routes;
pub mod agent_email_reply;
pub mod agent_email_routes;
pub mod email_otp;
pub mod phone_seen_routes;
pub mod agent_preferences_routes;
pub mod behavior_style;
pub mod answer_shapes;
pub mod answer_pages;
pub mod agent_cloud_routes;
pub mod agent_routes;
pub mod new_bot_character;
pub mod bot_brain;
pub mod agent_runtime_routes;
pub mod agent_session_routes;
pub mod agent_eval_routes;
pub mod code_session_status;
pub mod agent_workspace_paths;
pub mod agent_workspace_routes;
pub mod agent_package_routes;
pub mod bot_hub_routes;
pub mod memory_map_routes;
pub mod skill_use;
pub mod agents_v1_routes;
pub mod allternit_vault;
pub mod analytics_routes;
pub mod artifact_routes;
pub mod audit_log_routes;
pub mod byte_range;
pub mod auth;
pub mod auth_dp_jwt;
pub mod benchmark_routes;
pub mod automation_routes;
pub mod backend_install_routes;
pub mod bb;
pub mod beta_deployment_routes;
pub mod beta_memory_store_routes;
pub mod beta_session_routes;
pub mod beta_work_routes;
pub mod bot_assets;
pub mod bot_desktop_audit;
pub mod bot_desktop_billing;
pub mod bot_desktop_capacity;
pub mod bot_desktop_input;
pub mod bot_desktop_mesh;
pub mod bot_desktop_mux;
pub mod bot_desktop_quotas;
pub mod bot_desktop_queue;
pub mod bot_desktop_routes;
pub mod bot_desktop_snapshots;
pub mod bot_desktop_admin;
pub mod bot_desktop_stream;
pub mod bot_event_routes;
pub mod bot_triggers_routes;
pub mod pr_ledger;
pub mod events_feed;
pub mod flow;
pub mod live_run;
pub mod ledger_signal;
pub mod event_notify_prefs;
pub mod floor_routes;
pub mod floor_autopilot;
pub mod floor_autopilot_eval;
pub mod netops;
pub mod routine_local_scheduler;
pub mod agent_gateway_routes;
pub mod thread_routes;
pub mod project_session_routes;
pub mod thread_closeout;
pub mod thread_bot_tools;
pub mod thread_read_tools;
pub mod agent_connector_tools;
pub mod agent_settings_tools;
pub mod agent_user_tools;
pub mod agent_automation_tools;
pub mod project_send_tools;
pub mod worker_bot_tools;
pub mod bot_routing;
// Agent rooms: batches from the cloud, and the signed proxy to its room routes.
pub mod agent_rooms_proxy;
pub mod room_delivery;
pub mod bot_suggestions;
pub mod gateway_routing;
pub mod gateway_connect;
pub mod gateway_runner;
pub mod gateway_vendor_host;
#[cfg(test)]
mod gateway_acceptance;
pub mod aai_facade;
pub mod a2a_routes;
pub mod agency_api;
pub mod kernel_ui;
pub mod os_host;
// AllternitOS authority kernel: approval request/resolve/redeem (Stage 1, step 7).
pub mod authority;
pub mod teams_auth;
pub mod discord_gateway;
pub mod channel_discord_app;
pub mod channel_gateway;
pub mod channel_actions;
pub mod channel_cards;
pub mod channel_card_prefs_routes;
pub mod openui_text;
pub mod answer_contract;
pub mod answer_policy;
pub mod card_meta;
pub mod card_write;
pub mod card_repair;
pub mod client_location;
pub mod channel_phone;
pub mod phone_outbound;
pub mod phone_sync;
/// Account projects (cloud-api migration 149) adopted onto this computer.
pub mod account_sync;
pub mod cloud_files;
pub mod relay_auth;
/// Computers console node routes (`/v1/host/*`, served by host-probe).
pub mod host_routes;
pub mod runtime_events;
/// `status.snapshot` producer for the iPhone system surfaces.
pub mod status_snapshot;
pub mod bots_pause;
pub mod messages_mac;
/// Holds for Mac device writes (native Mac host contract §8).
pub mod device_mac_holds;
pub mod runtime_viewer;
pub mod voice_calls;
pub mod platform_agents;
pub mod platform_tools;
pub mod platform_twin;
pub mod voice_turn_stream;
// Allternit Meetings: the in-call agent turn and its tools (plan step 2.6).
pub mod meeting_tools;
pub mod meetings_mcp;
pub mod meeting_turn_stream;
// The Meetings bot on this runtime (relayed start/stop/status from cloud-api).
pub mod meeting_bot_host;
pub mod channel_relay;
pub mod channel_discord_dm;
pub mod channel_attachments;
mod channel_speech;
#[path = "../../../contracts/speech/whatsapp.rs"]
mod whatsapp_speech;
pub mod channel_auth;
pub mod channel_charts;
pub mod channel_files;
pub mod channel_start;
pub mod people;
pub mod channel_teams_app;
pub mod channel_slack_app;
pub mod channel_transports;
pub mod channel_whatsapp_personal;
pub mod channel_whatsapp_app;
pub mod spend_limits;
pub mod autonomy;
pub mod seat_caps;
pub(crate) mod seat_money;
pub(crate) mod new_bot_limits;
pub mod task_chain;
pub mod task_grants;
pub mod team_rules;
pub mod team_store;
pub mod bar_blanks;
pub mod bar_routes;
pub mod team_routes;
pub mod channel_tools;
pub mod templates_routes;
pub mod trash;
pub mod memory_curation;
pub mod memory_consolidation;
pub mod placement;
pub mod teleport_routes;
pub mod coordinator_routes;
pub mod coordinator_queue;
pub mod thread_prs;
pub mod thread_environment;
pub mod project_share;
pub mod project_space;
pub mod project_actions;
pub mod project_activity;
pub mod delegate_routes;
pub mod morning_brief;
pub mod main_bot_reach_out;
// One source with cloud-api's eval (`evals/triage` measures this exact code).
#[path = "../../allternit-cloud-api/src/routes/mail_triage.rs"]
pub mod mail_triage;
pub mod gateway_placement;
pub mod browser_history_service;
pub mod procedural_memory_service;
pub mod bot_desktop_templates;
pub mod bot_desktop_windows;
pub mod user_profile_routes;
pub mod billing;
pub mod board_routes;
pub mod board_stream_routes;
pub mod brain_routes;
pub mod canvas_routes;
pub mod chat_routes;
pub mod checkpoints_routes;
pub mod git_routes;
pub mod cli_provider_detector;
pub mod cloud_credentials_routes;
pub mod cloud_agents_routes;
pub mod guidance_routes;
pub mod compliance_routes;
pub mod computer_control;
pub mod this_device_input;
pub mod computer_control_lease;
pub mod computer_toolset;
/// The Agents wall: one stored row per computer-use run, list, frame, steps, owner-wide events.
pub mod computer_agents;
/// The computer-use circuit breaker: stored pause state, trips, stop epoch, run-start limit.
pub mod computer_breaker;
pub mod mesh_bridge;
pub mod computer_routes;
pub mod factory_peer_proxy;
pub mod cloud_computer_peer;
pub mod computer_groups;
/// Control rights: resolve(user, item, kind, action) -> Allow | Ask | Deny (Control A2).
pub mod control_rights;
/// Control places, role and people rights, saved views, standing permissions, pairing codes (Control A2).
pub mod control_routes;
pub mod computer_idle;
pub mod computer_screens;
pub mod computer_audit;
pub mod computer_ws;
pub mod phone_app;
/// Native Bridge: Messages on the person's phone (CONTRACT-native-bridge-2026-12-04).
pub mod phone_messages;
pub mod phone_app_envelope;
pub mod phone_ws;
pub mod computer_replay;
pub mod computer_history;
pub mod phone_runs;
pub mod phone_replay;
pub mod phone_task;
pub mod phone_task_notify;
pub mod phone_guard;
pub mod phone_map;
pub mod phone_map_explore;
pub mod computer_transfer;
pub mod computer_parallel;
pub mod computer_subtask;
pub mod computer_safety;
pub mod computer_access;
pub mod computer_agent_display;
pub(crate) mod computer_login_page;
pub mod computer_ocr;
pub mod computer_v2;
pub mod computer_block;
pub mod computer_safari_window;
pub mod guest_driver;
pub mod vnc_auth;
pub mod vnc_readonly;
pub mod wallet;
pub mod computer_embed;
pub mod desktop_template_build;
pub mod template_catalog;
pub mod bot_group_routes;
pub mod data_residency_routes;
pub mod device_attestation_routes;
pub mod config;
pub mod connector_routes;
pub mod github_ci;
pub mod control_plane;
pub mod content_artifact_file_routes;
pub mod content_artifact_publish;
pub mod content_artifact_relay;
pub mod content_artifact_routes;
pub mod console_announcement_routes;
pub mod conversation_routes;
pub mod al_persona_routes;
pub mod deliverable_routes;
pub mod routine_routes;
pub mod continuation;
pub mod cloud_worker;
pub mod cors;
pub mod credits;
pub mod cowork;
pub mod cowork_preferences_routes;
pub mod cowork_devices_routes;
pub mod cowork_nodes;
pub mod cowork_routes;
pub mod cowork_team_routes;
pub mod cron_lite;
pub mod db;
pub mod deployment_scheduler;
pub mod desktop_host_registry;
pub mod desktop_host_provisioner;
pub mod desktop_host_admin;
pub mod fabric_admin_routes;
pub mod fabric_credits_routes;
pub mod fabric_model_routes;
pub mod fabric_node_routes;
pub mod fabric_resources_routes;
pub mod fabric_usage_routes;
pub mod connections_routes;
pub mod design_connector_routes;
pub mod env_allowlist;
pub mod error;
pub mod enterprise_auth;
pub mod eval_metric_routes;
pub mod eval_metrics;
pub mod eval_routes;
pub mod external_keys_routes;
pub mod fabric_routes;
pub mod fallback_credit_routes;
pub mod fallback_retry_policy_routes;
pub mod fallback_routes;
pub mod groundedness_check_routes;
pub mod latency_budget_routes;
pub mod prompt_leak_routes;
pub mod file_routes;
pub mod files_scope;
pub mod files_v2;
pub mod drive_mounts;
pub mod gizzi_chat_stream;
pub mod gizzi_completion;
pub mod completion_cache;
pub mod semantic_cache;
pub mod send_review;
pub mod internal_batch;
pub mod structured_output;
pub mod gizzi_provider_auth;
pub mod h5i_routes;
pub mod har_api_routes;
pub mod teach_routes;
pub mod subagent_type_routes;
pub mod har_api_service;
pub mod inference_router_routes;
pub mod inference_router_executor;
pub mod health;
pub mod hud_routes;
pub mod idempotency;
pub mod factory_approvals;
pub mod factory_bots;
pub mod factory_tasks;
pub mod factory_approvals_channels;
pub mod factory_approvals_push;
pub mod session_blocked_push;
/// `/api/factory/*` → the Factory engine (everything except approvals).
pub mod factory_proxy;
pub mod job_facts;
pub mod order_source;
pub mod inbox_needs;
pub mod project_status;
pub mod inbox_routes;
pub mod internal_auth;
pub mod internal_routes;
pub mod library_routes;
pub mod llm_gateway;
pub mod local_brain_routes;
pub mod local_engine_routes;
pub mod long_running_task_routes;
pub mod local_studio_routes;
pub mod managed_auth;
pub mod mcp_apps;
pub mod mcp_breaker;
pub mod mcp_user_proxy;
pub mod mcp_dispatcher;
pub mod mcp_directory_guard;
pub mod mcp_directory_held;
pub mod mcp_directory_routes;
pub mod studio_apps_routes;
pub mod mcp_routes;
pub mod mcp_skills;
pub mod oauth_result_page;
pub mod oauth_return;
pub mod official_mcp;
pub mod mcp_agents;
pub mod mcp_board;
pub mod mcp_board_tools;
pub mod mcp_vendor_bots;
pub mod mcp_vendor_cards;
pub mod mcp_runtimes;
pub mod vendor_local_connector;
pub mod twin_persona;
pub mod vendor_tickets;
pub mod mcp_edge_relay;
pub mod mcp_server_routes;
pub mod mcp_tunnel_auth;
pub mod commerce;
pub mod commerce_routes;
pub mod marketplace_routes;
pub mod me_routes;
pub mod setup_routes;
/// Live-link share gate (loopback listener per share) and its `/shares` routes.
pub mod share_gate;
pub mod share_routes;
/// Self-hosted Agents Server (the `allternit-agents-server` binary). Never
/// mounted by the main `allternit-api` router.
pub mod selfhost;
pub mod mail_connector_bridge;
pub mod mailflare_client;
pub mod media;
pub mod photon_routes;
/// Freeweights Studio host: `/api/v1/studio` (training jobs on this computer).
pub mod studio;
pub mod memory_notes_routes;
pub mod memory_reconstruction_routes;
pub mod memory_routes;
pub mod memory_summary;
/// Allternit Sleep: `/api/v1/memory/sleep` and `/api/v1/memory/disputes` (contract, all stages off).
pub mod sleep;
pub mod memory_kernel_service;
pub mod memory_drive;
pub mod memory_drive_service;
pub mod memory_drive_routes;
pub mod memory_drive_writer;
pub mod memory_drive_transport;
pub mod memory_drive_scopes;
pub mod memory_dream;
pub mod memory_drive_twin;
pub mod memory_drive_cowork;
pub mod memory_drive_text_import;
pub mod memory_drive_agent_import;
pub mod memory_drive_chat_import;
pub mod memory_capture;
/// Knowledge factory: flags and proposals (`/api/v1/knowledge`, V298).
pub mod knowledge_store;
pub mod knowledge_routes;
pub mod knowledge_curator;
pub mod memory_activity;
pub mod vendor_memory;
pub mod ledger;
pub mod ledger_repo;
pub mod ledger_restore;
pub mod ledger_edit;
pub mod memory_copies;
#[cfg(test)]
mod memory_drive_tests;
pub mod memory_chunks;
pub mod memory_entity_pages;
pub mod memory_index;
pub mod memory_extraction;
pub mod memory_relations;
pub mod memory_retrieve;
pub mod metrics;
pub mod monitor_routes;
pub mod oauth_routes;
pub mod passkey_routes;
pub mod office_cli_mcp;
pub mod office_cli_routes;
pub mod office_engine_routes;
pub mod office_session_guard;
pub mod office_routes;
pub mod onboarding_routes;
pub mod open_connector_proxy;
pub mod otel;
pub mod permission_policy;
pub mod policy_audit;
pub mod policy_config;
pub mod allternit_bus_routes;
pub mod photon_outbound;
pub mod platform_static;
pub mod playground_routes;
pub mod pricing;
pub mod provider_routes;
pub mod cli_accounts;
pub mod cli_catalog;
pub mod picker_catalog;
pub mod runtime_live;
pub mod runtime_session_gateway;
pub mod runtime_session_gateway_items;
pub mod runtime_session_items;
pub mod runtime_sessions;
pub mod model_thinking;
pub mod cli_tools;
/// The `allternit-brain-runner` program (runs in a person's runner box).
pub mod brain_runner;
pub mod queue_routes;
pub mod rails;
pub mod remote_control_routes;
pub mod rate_limit;
pub mod ready_scan;
pub mod rails_client_impl;
pub mod research_task_service;
pub mod research_task_routes;
pub mod rbac;
pub mod rbac_routes;
pub mod runtime_backend_routes;
pub mod runtime_discover_routes;
pub mod runtime_settings_routes;
pub mod sandbox_routes;
pub mod sandbox_template_routes;
pub mod scim_routes;
pub mod skills_routes;
pub mod skill_catalog_install;
// Plugin Catalog (`GET /api/v1/catalog`), embedded from the repo's catalog/ folder.
pub mod catalog_routes;
// Catalog plugins on/off for Gizzi (local `allternit` marketplace + enabledPlugins).
pub mod plugin_catalog_install;
pub mod agent_capability_import;
pub mod server_tool_routes;
pub mod session_memory_service;
pub mod session_worker;
pub mod slack_webhook_routes;
pub mod ssh_discovery_routes;
pub mod ssh_key_routes;
pub mod ssh_routes;
pub mod status_routes;
pub mod stream;
pub mod swarm_routes;
pub mod tag_routes;
pub mod task_routes;
pub mod team_skill_routes;
// Code Mode terminals on the Factory pane engine (Unix socket, or a named
// pipe on Windows).
pub mod terminal_routes;
// Start anywhere: GET/POST /api/v1/session-start (mounted with netops presence).
pub mod session_start_routes;
pub mod token_crypto;
pub mod tool_policy_routes;
pub mod tool_routes;
pub mod udemy_routes;
pub mod upload_routes;
pub mod reflect_routes;
pub mod usage_ledger;
pub mod usage_routes;
pub mod v1_routes;
pub mod viz_routes;
pub mod vm_pool;
pub mod vm_session_routes;
pub mod web_proxy_routes;
pub mod webhook_routes;
pub mod subscription_mcp;
pub mod subscription_routes;
pub mod subscription_sync;
pub mod webhook_subscription_routes;
pub mod webhook_trigger_routes;
pub mod mcp_events_client;
pub mod mcp_watch_store;
pub mod mcp_feedback;
pub mod mcp_event_automations;
pub mod mcp_event_push;
pub mod mcp_event_templates;
pub mod mcp_events_overview;
pub mod mcp_wake;
pub mod workflow_routes;
pub mod workspace_routes;
pub mod remote_peers;
pub mod group_rooms;

use allternit_cowork_runtime::RunManager;
use allternit_cowork_scheduler::Scheduler;
use auth::{AuthConfig, JwksManager};
use config::AppConfig;
use cowork::background_service::BackgroundServiceHandle;
use db::DbHandle;
use design_connector_routes::DesignSkillCache;
use rails::RailsState;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use terminal_routes::TerminalSessionStore;
use tokio::sync::RwLock;
use vm_session_routes::VmSessionStore;

// Unit tests (`cfg(test)`) and integration tests in `tests/` (which build the
// crate without `cfg(test)`: with debug assertions in dev, or with the
// `test-helpers` feature in release test runs) both use this factory.
#[cfg(any(test, debug_assertions, feature = "test-helpers"))]
pub mod test_helpers {
    //! Minimal `AppState` factory for unit tests that need the full struct.
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;

    pub async fn app_state(temp: &Path) -> Arc<AppState> {
        app_state_with_driver(temp, None).await
    }

    pub async fn app_state_with_driver(
        temp: &Path,
        vm_driver: Option<Arc<dyn allternit_driver_interface::ExecutionDriver>>,
    ) -> Arc<AppState> {
        app_state_with_driver_and_os(temp, vm_driver, None).await
    }

    pub async fn app_state_with_driver_and_os(
        temp: &Path,
        vm_driver: Option<Arc<dyn allternit_driver_interface::ExecutionDriver>>,
        os_control_plane: Option<crate::fabric::os_client::OsControlPlaneClient>,
    ) -> Arc<AppState> {
        let config = AppConfig {
            company: config::CompanyConfig::default(),
            user: config::UserConfig::default(),
        };
        app_state_with_config_and_os(temp, config, vm_driver, os_control_plane, None).await
    }

    /// Like [`app_state`], with a stubbed phone directory — for phone relay
    /// route tests that must not touch the network.
    pub async fn app_state_with_phone_directory(
        temp: &Path,
        directory: Arc<dyn crate::phone_ws::PhoneDirectory>,
    ) -> Arc<AppState> {
        let config = AppConfig {
            company: config::CompanyConfig::default(),
            user: config::UserConfig::default(),
        };
        app_state_with_config_and_os(
            temp,
            config,
            None,
            None,
            Some(crate::phone_ws::PhoneLinkRegistry::new(directory)),
        )
        .await
    }

    /// Like `app_state`, with an explicit config — for tests that exercise
    /// config-gated behavior (e.g. the credits-purchase honesty gate).
    pub async fn app_state_with_config(
        temp: &Path,
        config: AppConfig,
    ) -> Arc<AppState> {
        app_state_with_config_and_os(temp, config, None, None, None).await
    }

    /// Serialize tests that mutate the process-wide
    /// `ALLTERNIT_COMPUTER_USE_DIR` env var. The audit/grant/run-buffer paths
    /// read that var at call time, so a concurrent `set_var` from another
    /// test redirects rows/files between temp dirs — the root cause of the
    /// `audit_api_returns_rows_with_bot_filter` flake (1-in-N under default
    /// test threading). Same mutex as `policy_config::POLICY_TEST_LOCK`
    /// (policy-seat and policy-audit tests already serialize on it); tests
    /// holding that lock must NOT take this guard again — std `Mutex` is not
    /// reentrant and the same-thread second lock deadlocks.
    #[cfg(test)]
    pub fn computer_use_dir_test_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::policy_config::POLICY_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    static CLOUD_URL_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    static TERMINAL_URL_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Serialize tests that point the process-wide `TERMINAL_SERVER_URL` at
    /// their own fake gizzi. `agent_session_routes::gizzi_base` reads it at
    /// call time, so a concurrent `set_var` from another test sends one test's
    /// session calls to another test's server (the
    /// `a_webhook_watch_wakes_its_chat_once_a_minute_and_stop_unsubscribes`
    /// failure: its wake asked a fake gizzi with no session route, saw the chat
    /// as closed and sent no turn). Every test that sets the var takes this
    /// guard before setting it. Not reentrant: take it once per test.
    pub fn terminal_url_env_lock() -> std::sync::MutexGuard<'static, ()> {
        TERMINAL_URL_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Holds `ALLTERNIT_CLOUD_API_URL` at a known value for one test, then
    /// restores whatever was there before. `AppConfig::cloud_api_url()` and the
    /// channel transports read that var at call time, so a test that sets it
    /// without restoring leaks a cloud URL into every later test in the
    /// process (the `purchase_mode_self_hosted_by_default` failure on the
    /// deploy gate). Every test that sets the var, or depends on it being
    /// absent, takes this guard; the lock serializes them. Not reentrant:
    /// take it once per test.
    pub struct CloudUrlEnvGuard {
        previous: Option<std::ffi::OsString>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    pub fn cloud_url_env(value: Option<&str>) -> CloudUrlEnvGuard {
        const VAR: &str = "ALLTERNIT_CLOUD_API_URL";
        let lock = CLOUD_URL_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous = std::env::var_os(VAR);
        match value {
            Some(v) => std::env::set_var(VAR, v),
            None => std::env::remove_var(VAR),
        }
        CloudUrlEnvGuard { previous, _lock: lock }
    }

    impl Drop for CloudUrlEnvGuard {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(v) => std::env::set_var("ALLTERNIT_CLOUD_API_URL", v),
                None => std::env::remove_var("ALLTERNIT_CLOUD_API_URL"),
            }
        }
    }

    async fn app_state_with_config_and_os(
        temp: &Path,
        config: AppConfig,
        vm_driver: Option<Arc<dyn allternit_driver_interface::ExecutionDriver>>,
        os_control_plane: Option<crate::fabric::os_client::OsControlPlaneClient>,
        phone_link: Option<Arc<crate::phone_ws::PhoneLinkRegistry>>,
    ) -> Arc<AppState> {
        let db = db::DbHandle::new(temp.join("test.db")).expect("test db");
        let auth_config = auth::AuthConfig::from_app_config(&config);
        let jwks = auth::JwksManager::new(&auth_config);
        let rails = RailsState::new(temp.join("rails"))
            .await
            .expect("test rails");
        let desktop_host_registry = crate::desktop_host_registry::DesktopHostRegistry::new(db.clone());
        let resource_class_catalog = crate::fabric::sku::ResourceClassCatalog::from_db(&db)
            .expect("initialize resource class catalog");
        let fabric_node_pool = std::sync::Arc::new(
            allternit_computer_cloud::providers::fabric_node::FabricNodePool::new(),
        );
        let fabric_node_provider =
            allternit_computer_cloud::providers::fabric_node::FabricNodeProvider::new(
                fabric_node_pool,
                "__system".to_string(),
            );
        let fabric_provider_registry = crate::fabric::build_provider_registry(fabric_node_provider.clone());
        let fabric_price_cache = crate::fabric::PriceCache::new(db.clone());
        let fabric_scheduler = crate::fabric::Scheduler::new(crate::fabric::CostEngine::default_engine())
            .with_price_cache(fabric_price_cache.clone());
        let approval_store = Arc::new(permission_policy::ApprovalStore::linked(db.clone()));
        Arc::new(AppState {
            config,
            db,
            data_dir: temp.to_path_buf(),
            jwks,
            auth_config,
            vm_driver,
            incus_driver: None,
            desktop_host_registry,
            desktop_host_provisioner: None,
            bot_desktop_sessions: Arc::new(RwLock::new(HashMap::new())),
            computer_guest_tokens: Arc::new(RwLock::new(HashMap::new())),
            phone_link: phone_link
                .unwrap_or_else(crate::phone_ws::PhoneLinkRegistry::new_http),
            rails,
            vm_sessions: vm_session_routes::new_vm_session_store(),
            cowork_scheduler: None,
            cowork_background: None,
            cowork_run_manager: None,
            webhook_secret: None,
            office_runtime: Arc::new(RwLock::new(office_routes::OfficeRuntimeFile::default())),
            office_cli_docs: Arc::new(RwLock::new(HashMap::new())),
            office_cli_watches: Arc::new(RwLock::new(HashMap::new())),
            office_cli_mcp_sessions: Arc::new(RwLock::new(HashMap::new())),
            design_skill_cache: DesignSkillCache::new(),
            terminal_sessions: TerminalSessionStore::new(),
            mcp_dispatcher: crate::mcp_dispatcher::McpDispatcher::new(),
            approval_store,
            passkey_state: None,
            resource_class_catalog,
            fabric_node_provider,
            fabric_provider_registry,
            fabric_scheduler,
            fabric_price_cache,
            os_control_plane,
            dp_jwks: crate::auth_dp_jwt::DataPlaneJwks::disabled(),
            deployment_scheduler: Arc::new(
                crate::deployment_scheduler::DeploymentSchedulerState::new(),
            ),
        })
    }
}

/// Globally accessible application configuration, initialized once at startup.
/// Routes and helpers that do not receive `AppState` can read from here so the
/// entire crate uses the same layered config.
pub static APP_CONFIG: once_cell::sync::OnceCell<AppConfig> = once_cell::sync::OnceCell::new();

/// Initialize the global configuration. Must be called exactly once, from
/// `main`, before any route handler runs.
pub fn init_app_config() -> &'static AppConfig {
    APP_CONFIG.get_or_init(AppConfig::load)
}

/// Office runtime state (bindings + sessions) — kept in memory for concurrency safety
pub type OfficeRuntimeState = Arc<RwLock<crate::office_routes::OfficeRuntimeFile>>;

/// OfficeCLI document registry — in-memory mirror of `<office_cli_dir>/docs.json`.
pub type OfficeCliDocsState =
    Arc<RwLock<std::collections::HashMap<uuid::Uuid, crate::office_cli_routes::OfficeCliDoc>>>;

/// Live `officecli watch` child processes keyed by doc_id (not serialized).
pub type OfficeCliWatchState =
    Arc<RwLock<std::collections::HashMap<uuid::Uuid, tokio::process::Child>>>;

/// OfficeCLI MCP stdio sessions, one per user_id.
pub type OfficeCliMcpState =
    Arc<RwLock<std::collections::HashMap<String, crate::office_cli_mcp::McpSession>>>;

/// Runtime state for a bot's virtual-computer desktop session.
#[derive(Debug, Clone)]
pub struct BotDesktopSession {
    pub bot_id: String,
    pub sandbox_id: String,
    pub control_state: BotDesktopControlState,
    pub taken_over_by_user_id: Option<String>,
    pub taken_over_at: Option<chrono::DateTime<chrono::Utc>>,
    pub handed_back_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotDesktopControlState {
    BotControls,
    HumanControls,
    HumanObserving,
}

/// Application state shared across all route handlers
pub struct AppState {
    /// Unified app configuration (company + user + env overrides)
    pub config: AppConfig,
    /// SQLite database handle
    pub db: DbHandle,
    /// Local data directory for on-disk file storage.
    pub data_dir: PathBuf,
    /// Clerk JWKS manager for JWT verification
    pub jwks: JwksManager,
    /// Unified auth configuration
    pub auth_config: AuthConfig,
    /// Data-plane (cloud-api → node) JWT verifier: JWKS cache + EdDSA
    /// verification of tokens minted by allternit-cloud-api.
    pub dp_jwks: crate::auth_dp_jwt::DataPlaneJwks,
    /// VM execution driver (Incus/Tart Computer Cloud; Firecracker on Linux hosts)
    pub vm_driver: Option<Arc<dyn allternit_driver_interface::ExecutionDriver>>,
    /// Concrete Incus driver when one is configured; used to add/remove cloud
    /// provisioned hosts at runtime.
    pub incus_driver: Option<Arc<allternit_computer_cloud::IncusDriver>>,
    /// Registry for cloud-provisioned Desktop Cloud Incus hosts.
    pub desktop_host_registry: crate::desktop_host_registry::DesktopHostRegistry,
    /// Provisioner / autoscaler for desktop hosts.
    pub desktop_host_provisioner: Option<crate::desktop_host_provisioner::DesktopHostProvisioner>,
    /// Bot desktop take-over state: bot_id -> session metadata + control state.
    pub bot_desktop_sessions: Arc<RwLock<HashMap<String, BotDesktopSession>>>,
    /// Phase 3 guest bridge tokens: "{computer_id}:{pty|events}" -> token.
    /// In-memory only; a stale bridge is re-bootstrapped on connection
    /// refusal.
    pub computer_guest_tokens: Arc<RwLock<HashMap<String, String>>>,

    /// Phones 2.0 phone-link relay: in-memory registry of the desktop-attached
    /// phone sessions for THIS instance plus the cloud `registered_phones`
    /// directory client. Persistence lives only in cloud PG (identity +
    /// last_seen); no stream data is ever persisted or logged.
    pub phone_link: Arc<crate::phone_ws::PhoneLinkRegistry>,

    /// Rails service state (Ledger, Gate, Leases, etc.)
    pub rails: RailsState,
    /// Persistent VM sessions — each gizzi-code session gets one VM that stays
    /// alive for the entire session lifetime (not torn down between exec calls).
    pub vm_sessions: VmSessionStore,
    /// Cowork cron scheduler — runs enabled tasks on their configured intervals.
    pub cowork_scheduler: Option<Arc<RwLock<Scheduler>>>,
    /// Cowork background service — periodic autonomous loop for proactive suggestions.
    pub cowork_background: Option<BackgroundServiceHandle>,
    /// Cowork runtime run manager — persistent, detachable run lifecycle.
    pub cowork_run_manager: Option<Arc<RunManager>>,
    /// Webhook secret for verifying incoming webhooks
    pub webhook_secret: Option<String>,
    /// Office add-in runtime bindings and sessions
    pub office_runtime: OfficeRuntimeState,
    /// OfficeCLI document registry (snapshot docs uploaded by the add-in)
    pub office_cli_docs: OfficeCliDocsState,
    /// Live `officecli watch` preview processes keyed by doc_id
    pub office_cli_watches: OfficeCliWatchState,
    /// OfficeCLI MCP stdio sessions, one per user
    pub office_cli_mcp_sessions: OfficeCliMcpState,
    /// Daemon-side Open Design skill cache with hot-reload semantics.
    pub design_skill_cache: DesignSkillCache,
    /// Code Mode terminals on the Factory pane engine.
    pub terminal_sessions: TerminalSessionStore,
    /// Attached MCP servers reachable through the server-side MCP dispatcher.
    pub mcp_dispatcher: crate::mcp_dispatcher::McpDispatcher,
    /// Pending/resolved tool-execution approval requests from `ask` policy decisions.
    pub approval_store: Arc<crate::permission_policy::ApprovalStore>,
    /// Passkey / WebAuthn state for the vault.
    pub passkey_state: Option<crate::passkey_routes::PasskeyState>,
    /// Fabric SKU / capability-class catalog, loaded from DB at startup.
    pub resource_class_catalog: crate::fabric::sku::ResourceClassCatalog,
    /// Private Fabric node provider pool; refreshed from `FabricNodeRegistry`.
    pub fabric_node_provider: allternit_computer_cloud::providers::fabric_node::FabricNodeProvider,
    /// Fabric provider registry exposed to the scheduler. Includes live
    /// providers (Runpod, Vast.ai) when configured and the Private Fabric node
    /// provider.
    pub fabric_provider_registry: allternit_computer_cloud::fabric::FabricProviderRegistry,
    /// Fabric scheduler with cache-first offer selection and credit holds.
    pub fabric_scheduler: crate::fabric::Scheduler,
    /// Fabric provider price cache; refreshed by a background worker.
    pub fabric_price_cache: crate::fabric::PriceCache,
    /// Optional canonical AllternitOS control-plane client. When set, Fabric
    /// resource creation is routed through the OS `POST /v1/leases/issue`
    /// endpoint instead of the internal Cloud scheduler.
    pub os_control_plane: Option<crate::fabric::os_client::OsControlPlaneClient>,
    /// Deployment scheduler counters (last tick, total runs fired) surfaced
    /// in `GET /monitor/system`.
    pub deployment_scheduler: Arc<crate::deployment_scheduler::DeploymentSchedulerState>,
}

/// Return the default LLM provider/model pair used when a request does not
/// specify one. Reads from the unified app config (file + env overrides).
/// Returns empty strings when no brain was chosen; callers then answer with
/// `config::no_brain_error` (or skip background work) — never a fallback model.
pub fn default_model() -> (String, String) {
    APP_CONFIG
        .get()
        .map(|c| c.default_model())
        .unwrap_or_else(|| (String::new(), String::new()))
}
