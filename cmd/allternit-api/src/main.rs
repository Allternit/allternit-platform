//! Allternit API Server
//!
//! Provides endpoints for:
//! - Chat & Agents (agent chat, conversation, artifacts)
//! - Workspaces, Memory, Files, Inbox
//! - Visualization rendering (charts to SVG/PNG/PDF)
//! - Sandbox code execution (VM-based)
//! - Allternit Factory core in-process (Ledger, Gate, Leases, Work, mail, peers)
//! - Cowork Runtime (persistent remote execution)
//! - Event streaming (WebSocket)
//! - SSH, Swarm, Workflows, Boards

use axum::Router;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::info;
use tracing::warn;

// Import from library
use allternit_api::aci_routes::aci_router;
use allternit_api::admin_mcp_tunnel_routes::router as admin_mcp_tunnel_router;
use allternit_api::agent_cloud_routes::router as agent_cloud_router;
use allternit_api::agent_operations_routes;
use allternit_api::federation_routes::router as federation_router;
use allternit_api::outcome_rubric_routes::router as outcome_rubric_router;
use allternit_api::page_agent_routes::page_agent_router;
use allternit_api::allternit_bus_routes::{allternit_bus_router, allternit_bus_webhook_router};
use allternit_api::quickstart_routes::router as quickstart_router;
use allternit_api::agent_preferences_routes::agent_preferences_router;
use allternit_api::agent_routes::agent_router;
use allternit_api::agent_runtime_routes::agent_runtime_router;
use allternit_api::agent_session_routes::agent_session_router;
use allternit_api::beta_deployment_routes::beta_deployment_router;
use allternit_api::beta_memory_store_routes::beta_memory_store_router;
use allternit_api::beta_session_routes::beta_session_router;
use allternit_api::beta_work_routes::beta_work_router;
use allternit_api::cloud_agents_routes::cloud_agents_router;
use allternit_api::user_profile_routes::{enrollment_router, user_profile_router};
use allternit_api::agent_workspace_routes::agent_workspace_router;
use allternit_api::agents_v1_routes::agents_v1_router;
use allternit_api::analytics_routes::analytics_router;
use allternit_api::artifact_routes::artifact_router;
use allternit_api::audit_log_routes::audit_log_router;
use allternit_api::auth::auth_middleware;
use allternit_api::automation_routes::automation_router;
use allternit_api::backend_install_routes::backend_install_router;
use allternit_api::bb::bb_router;
use allternit_api::board_routes::board_router;
use allternit_api::board_stream_routes::board_stream_router;
use allternit_api::bot_desktop_capacity;
use allternit_api::bot_desktop_queue;
use allternit_api::bot_desktop_routes::bot_desktop_router;
use allternit_api::bot_desktop_stream::bot_desktop_stream_router;
use allternit_api::brain_routes::{brain_git_router, brain_router};
use allternit_api::canvas_routes::canvas_router;
use allternit_api::checkpoints_routes::checkpoints_router;
use allternit_api::conversation_routes::conversation_router;
use allternit_api::cowork::background_service::CoworkBackgroundService;
use allternit_api::cowork::routes::{background_router, CoworkBgState};
use allternit_api::cowork_preferences_routes::cowork_preferences_router;
use allternit_api::cowork_devices_routes::{cowork_devices_router, trusted_device_middleware};
use allternit_api::cowork_routes::cowork_router;
use allternit_api::cowork_team_routes::cowork_team_router;
use allternit_api::db::DbHandle;
use allternit_api::design_connector_routes::{design_connector_router, DesignSkillCache};
use allternit_api::fallback_routes::fallback_router;
use allternit_api::file_routes::file_router;
use allternit_api::h5i_routes::h5i_router;
use allternit_api::har_api_routes::har_api_router;
use allternit_api::bot_event_routes::bot_event_router;
use allternit_api::photon_routes::photon_router;
use allternit_api::health::health_router;
use allternit_api::inference_router_routes::inference_router_router;
use allternit_api::hud_routes::hud_router;
use allternit_api::idempotency::idempotency_middleware;
use allternit_api::inbox_routes::inbox_router;
use allternit_api::library_routes::library_router;
use allternit_api::local_brain_routes::local_brain_router;
use allternit_api::local_engine_routes::local_engine_router;
use allternit_api::local_studio_routes::local_studio_router;
use allternit_api::mcp_routes::mcp_router;
use allternit_api::me_routes::me_router;
use allternit_api::setup_routes::setup_router;
use allternit_api::memory_reconstruction_routes::memory_reconstruction_router;
use allternit_api::memory_routes::memory_router;
use allternit_api::memory_drive_routes::memory_drive_router;
use allternit_api::metrics::metrics_router;
use allternit_api::oauth_routes::oauth_router;
use allternit_api::office_cli_routes::office_cli_router;
use allternit_api::office_engine_routes::{office_engine_router, office_engine_v1_router};
use allternit_api::office_routes::office_router;
use allternit_api::onboarding_routes::onboarding_router;
use allternit_api::platform_static::platform_service;
use allternit_api::playground_routes::playground_router;
use allternit_api::provider_routes::provider_router;
use allternit_api::rate_limit::rate_limit_middleware;
use allternit_api::rails::{factory_core_router, legacy_alias_router, RailsState};
use allternit_api::fabric_routes::fabric_router;
use allternit_api::remote_control_routes::remote_control_router;
use allternit_api::research_task_routes::research_task_router;
use allternit_api::rails_client_impl::create_local_rails_client;
use allternit_api::runtime_backend_routes::runtime_backend_router;
use allternit_api::runtime_discover_routes::runtime_discover_router;
use allternit_api::sandbox_routes::sandbox_router;
use allternit_api::ssh_key_routes::ssh_key_router;
use allternit_api::ssh_routes::ssh_router;
use allternit_api::status_routes::status_router;
use allternit_api::stream::stream_router;
use allternit_api::swarm_routes::swarm_router;
use allternit_api::task_routes;
use allternit_api::team_skill_routes::team_skill_router;
use allternit_api::terminal_routes::{terminal_router, TerminalSessionStore};
use allternit_api::permission_policy::ApprovalStore;
use allternit_api::tool_routes;
use allternit_api::udemy_routes::udemy_router;
use allternit_api::v1_routes::{agent_chat_router, v1_router};
use allternit_api::viz_routes::viz_router;
use allternit_api::vm_session_routes::{new_vm_session_store, vm_session_router};
use allternit_api::web_proxy_routes::{web_proxy_access, web_proxy_router};
use allternit_api::webhook_routes::webhook_router;
use allternit_api::webhook_subscription_routes::webhook_subscription_router;
use allternit_api::webhook_trigger_routes::{
    webhook_trigger_protected_router, webhook_trigger_public_router,
};
use allternit_api::workflow_routes::workflow_router;
use allternit_api::workspace_routes::workspace_router;
use allternit_api::AppState;
use allternit_cowork_runtime::{
    Job as CoworkJob, JobId, JobState, Run as CoworkRun, RunId, RunManager, RunManagerConfig,
    RunMode, RunState,
};
use allternit_cowork_scheduler::{api::ApiState as SchedulerApiState, Scheduler};
use tokio::sync::RwLock;

fn main() {
    // Before the runtime starts its threads.
    allternit_api::computer_ws::stream::take_key_from_env();
    run();
}

#[tokio::main]
async fn run() {
    // CLI brains installed by the Factory harness (one-click Install) live in
    // its managed bin; put it first on PATH so they, and the private Node they
    // may need, resolve here and in every child process.
    allternit_factory_engine::registry::prepend_harness_bin_to_path();
    // Git pre-receive hook mode for Memory Drive pushes: validate and exit
    // before any config, database or secret is loaded.
    if std::env::args().nth(1).as_deref() == Some(allternit_api::memory_drive_transport::HOOK_ARG) {
        std::process::exit(allternit_api::memory_drive_transport::run_pre_receive());
    }
    // P5 commerce is Stripe test-mode only. A live key configured for it
    // disables commerce (every commerce route answers 503 via service()); it
    // must not take the rest of the API down with it.
    if let Err(e) = allternit_api::commerce_routes::check_startup_config() {
        eprintln!("commerce disabled: {e}");
    }
    // Structured logging + local spans (`#[tracing::instrument]` on the LLM
    // gateway, DLP, MCP-server, Slack-webhook, and eval-run handlers), plus —
    // only when OTEL_EXPORTER_OTLP_ENDPOINT is set — distributed trace export:
    // the workspace-pinned opentelemetry/opentelemetry_sdk/tracing-opentelemetry/
    // opentelemetry-http crates are wired in `allternit_api::otel`, bridging
    // tracing spans into an OTLP/HTTP batch exporter (GenAI conventions on the
    // chat-completions path). Unset endpoint → no exporter, no overhead, logs
    // identical to before.
    // Desktop's per-launch human-proof secret arrives on stdin (D16).
    allternit_api::subscription_routes::read_desktop_human_proof_from_stdin();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,tokio_cron_scheduler=off"));
    let json_logs = std::env::var("ALLTERNIT_LOG_FORMAT").as_deref() == Ok("json");
    use tracing_subscriber::prelude::*;
    match allternit_api::otel::layer_from_env() {
        Some(otel_layer) => {
            let registry = tracing_subscriber::registry()
                .with(filter)
                .with(otel_layer);
            if json_logs {
                registry
                    .with(tracing_subscriber::fmt::layer().json())
                    .init();
            } else {
                registry.with(tracing_subscriber::fmt::layer()).init();
            }
            info!("OTel trace export enabled (OTLP/HTTP, batch)");
        }
        None => {
            if json_logs {
                tracing_subscriber::fmt()
                    .json()
                    .with_env_filter(filter)
                    .init();
            } else {
                tracing_subscriber::fmt().with_env_filter(filter).init();
            }
        }
    }

    info!("Allternit API Server starting...");
    info!("Version: 0.1.0");

    // Load unified configuration once and make it globally available.
    let app_config = allternit_api::init_app_config();
    info!("Configuration loaded");

    // Declarative ACI policy engine. Env unset → engine off (legacy
    // behavior); env set → the document must load cleanly or the gateway
    // refuses to start (fail-closed — a missing or malformed policy must
    // never mean an unguarded gateway).
    match allternit_api::policy_config::load_from_env() {
        Ok(policy) => {
            let enabled = policy.is_some();
            let rule_count = policy.as_ref().map(|p| p.rules.len()).unwrap_or(0);
            allternit_api::policy_config::install(policy);
            info!(enabled, rule_count, "ACI policy engine initialized");
        }
        Err(e) => {
            tracing::error!("refusing to start: failed to load ACI policy document: {e}");
            std::process::exit(1);
        }
    }

    // Control-plane / data-plane split (P2.12): role + optional second
    // admin-plane listener. Misconfiguration (unknown ALLTERNIT_ROLE,
    // unparsable ALLTERNIT_ADMIN_LISTEN_ADDR) fails loudly at boot — see
    // allternit_api::control_plane for the full env contract.
    let admin_plane = match allternit_api::control_plane::AdminPlane::from_env() {
        Ok(plane) => plane,
        Err(e) => {
            tracing::error!("refusing to start: {e}");
            std::process::exit(1);
        }
    };
    info!(
        role = ?admin_plane.role,
        admin_listen_addr = ?admin_plane.admin_listen_addr,
        "Plane configuration resolved"
    );
    if admin_plane.admin_addr_defaulted {
        warn!(
            addr = %allternit_api::control_plane::DEFAULT_ADMIN_LISTEN_ADDR,
            "ALLTERNIT_ROLE=control without ALLTERNIT_ADMIN_LISTEN_ADDR: defaulting admin listener (loopback only)"
        );
    }
    if admin_plane.admin_addr_ignored {
        warn!("ALLTERNIT_ADMIN_LISTEN_ADDR is set but ALLTERNIT_ROLE=data never serves the control plane — ignoring it");
    }

    // Data directory for local state
    let data_dir = std::env::var("ALLTERNIT_DATA_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|d| d.join("allternit")))
        .unwrap_or_else(|| PathBuf::from("/var/lib/allternit"));
    std::fs::create_dir_all(&data_dir).ok();

    // Encryption-key status. Desktop injects the key from Electron's signed
    // credential broker; VPS/headless installs use a private local runtime key.
    // allternit-api never accesses OS Keychain.
    if std::env::var("ALLTERNIT_ENCRYPTION_KEY")
        .ok()
        .filter(|s| !s.is_empty())
        .is_some()
        || std::env::var("ENCRYPTION_KEY")
            .ok()
            .filter(|s| !s.is_empty())
            .is_some()
    {
        info!("Connector token encryption: key configured via env");
    } else {
        info!("Connector token encryption: headless runtime key will be created on first use");
    }

    // Initialize SQLite database
    let db_path = data_dir.join("allternit.db");
    let db = DbHandle::new(db_path.clone()).expect("Failed to initialize SQLite database");
    info!("Database ready at {}", db_path.display());
    // O15: internal completion helpers write the one usage ledger.
    allternit_api::usage_ledger::install(db.clone());

    // MCP connector tokens/secrets stored before sealing existed: seal them
    // once a key is configured (idempotent; no-op without a key).
    match db.connect().map(|c| allternit_api::mcp_routes::seal_legacy_mcp_secrets(&c)) {
        Ok(Ok(0)) => {}
        Ok(Ok(n)) => info!("Sealed {n} legacy MCP connector secret(s)"),
        Ok(Err(e)) => warn!("Sealing legacy MCP connector secrets failed: {e}"),
        Err(e) => warn!("Sealing legacy MCP connector secrets: no DB connection: {e}"),
    }

    // Facts the old extractor copied from raw chat turns are not memories.
    match allternit_api::memory_kernel_service::prune_turn_derived_facts(&db) {
        Ok(0) => {}
        Ok(n) => info!("Memory: removed {n} facts copied from raw chat turns"),
        Err(e) => warn!("Memory: prune of turn-derived facts failed: {e}"),
    }

    // Memory Drive: personal memory is a git repo per user under brains_dir;
    // memory rows are rebuilt from it. Recording the root here switches every
    // memory writer for this database to the drive.
    if let Err(e) = allternit_api::memory_drive_writer::configure_root(&db, &std::path::absolute(app_config.brains_dir()).unwrap_or_else(|_| app_config.brains_dir())) {
        warn!("Memory Drive: storage root not configured, memory stays row-based: {e}");
    }

    // Memory-plane index: background embedding backfill / re-embed (WP-M1a).
    allternit_api::memory_index::spawn_indexer(db.clone());

    allternit_api::llm_gateway::failover::install_alert_sink(db.clone());

    // Shared gateway state (P2.9): with GATEWAY_SHARED_STATE=sqlite, failover
    // cooldowns and gateway rate-limit counters live in SQLite so multiple
    // replicas steer/throttle identically. Default off: in-memory behavior.
    if allternit_api::llm_gateway::shared_state::init(db.clone()) {
        if let Some(shared) = allternit_api::llm_gateway::shared_state::get() {
            allternit_api::llm_gateway::failover::cooldowns()
                .install_shared_store(shared.cooldowns.clone());
        }
        info!("GATEWAY_SHARED_STATE=sqlite: shared cooldown + rate-limit state enabled");
    }

    // Initialize passkey / WebAuthn state when configured.
    let passkey_state = match initialize_passkey_state(db.clone()) {
        Ok(Some(state)) => {
            info!("Passkey support enabled");
            Some(state)
        }
        Ok(None) => {
            info!("Passkey support disabled: ALLTERNIT_PASSKEY_RP_ID and ALLTERNIT_PASSKEY_RP_ORIGIN not both set");
            None
        }
        Err(e) => {
            tracing::warn!("Passkey support disabled: {e}");
            None
        }
    };

    // B5: seed published benchmark scores for LLM routing (idempotent).
    allternit_api::llm_gateway::benchmarks::sync_at_startup(&db);

    // Fold legacy organization_credits (V102) balances into the fabric
    // credits ledger. Idempotent — safe to run on every boot.
    allternit_api::credits::migrate_v102_balances(&db);

    // Seed and load the Fabric SKU / capability-class catalog.
    if let Err(e) = allternit_api::fabric::sku::ResourceClassCatalog::seed_builtin(&db) {
        tracing::warn!("Failed to seed Fabric resource classes: {e}");
    }
    let resource_class_catalog =
        allternit_api::fabric::sku::ResourceClassCatalog::from_db(&db)
            .expect("Failed to load Fabric resource class catalog");

    // Seed the Fabric model catalog (OpenAI/Together/Fireworks prices).
    if let Err(e) = allternit_api::fabric::model_catalog::ModelCatalog::new(db.clone()).seed_builtin()
    {
        tracing::warn!("Failed to seed Fabric model catalog: {e}");
    }

    // Sync the curated `system/...` desktop-template catalog (templates/system/*.yaml)
    // into the desktop_templates table. Idempotent; a changed catalog doc
    // resets that entry's build state so a new golden gets built on demand.
    match allternit_api::template_catalog::sync_catalog_to_db(&db).await {
        Ok((inserted, updated)) => {
            if inserted > 0 || updated > 0 {
                info!("Template catalog synced: {inserted} inserted, {updated} updated");
            }
        }
        Err(e) => tracing::warn!("Failed to sync template catalog: {e}"),
    }

    // Initialize the Private Fabric node provider pool.
    let fabric_node_pool = Arc::new(
        allternit_computer_cloud::providers::fabric_node::FabricNodePool::new(),
    );
    let fabric_node_provider =
        allternit_computer_cloud::providers::fabric_node::FabricNodeProvider::new(
            fabric_node_pool,
            "__system".to_string(),
        );

    // Build the Fabric provider registry (live providers from env + Private Fabric nodes).
    let fabric_provider_registry =
        allternit_api::fabric::build_provider_registry(fabric_node_provider.clone());
    info!(
        "Fabric provider registry initialized with {} provider(s)",
        fabric_provider_registry.providers().len()
    );

    // Build the Fabric price cache and scheduler.
    let fabric_price_cache = allternit_api::fabric::PriceCache::new(db.clone());
    let fabric_scheduler = allternit_api::fabric::Scheduler::new(
        allternit_api::fabric::CostEngine::default_engine(),
    )
    .with_price_cache(fabric_price_cache.clone());
    info!("Fabric scheduler initialized with price cache");

    // Optional canonical AllternitOS control-plane URL. When set, Fabric
    // resource creation goes through the OS lease API instead of the internal
    // Cloud scheduler.
    let os_control_plane = std::env::var("ALLTERNITOS_CONTROL_PLANE_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|url| {
            info!(url = %url, "routing Fabric resource creation to canonical OS control plane");
            allternit_api::fabric::os_client::OsControlPlaneClient::new(url)
        });

    // Initialize unified auth configuration and JWKS manager for Clerk JWT verification
    let auth_config = allternit_api::auth::AuthConfig::from_app_config(app_config);
    let jwks = allternit_api::auth::JwksManager::new(&auth_config);
    jwks.warmup().await;
    info!(jwks_ready = jwks.is_ready().await, "JWKS manager initialized");

    // Webhook secret for Clerk webhook verification
    let webhook_secret = app_config.clerk_webhook_secret();

    // Initialize VM driver (platform-specific)
    let vm_driver_set = initialize_vm_driver(&app_config).await;
    let vm_driver = vm_driver_set.dynamic;
    let incus_driver = vm_driver_set.incus;

    // Warm VM pool in front of the sandbox routes: restores pool state from
    // disk (VMs left checked-out by a previous process are reclaimed) and
    // starts the idle-TTL / min-idle maintenance task.
    allternit_api::vm_pool::init_global(vm_driver.clone());
    let desktop_host_registry =
        allternit_api::desktop_host_registry::DesktopHostRegistry::new(db.clone());
    let desktop_host_provisioner =
        allternit_computer_cloud::CloudProviderRegistry::from_env()
            .ok()
            .map(|providers| {
                allternit_api::desktop_host_provisioner::DesktopHostProvisioner::new(
                    desktop_host_registry.clone(),
                    providers,
                    incus_driver.clone(),
                )
            });

    // Initialize the Factory core state (in-process ledger, Gate, mail, peers)
    let rails = RailsState::new(data_dir.clone())
        .await
        .expect("Failed to initialize the Factory core state");

    // Initialize cowork scheduler (optional — no-op if DB path is unset)
    let cowork_scheduler = initialize_cowork_scheduler(&data_dir, app_config.api_port()).await;
    let scheduler_state = cowork_scheduler
        .clone()
        .map(|s| Arc::new(SchedulerApiState { scheduler: s }));

    // Initialize cowork background service
    let (cowork_background, bg_state) = initialize_cowork_background(&data_dir).await;

    // Initialize cowork runtime run manager (Factory-backed DAG/WIH lifecycle)
    let cowork_run_manager =
        initialize_cowork_run_manager(
            &data_dir,
            rails.clone(),
            &app_config,
            Some(db.path().to_path_buf()),
        )
        .await;
    if let Some(ref manager) = cowork_run_manager {
        // §8.20 recovery on restart: expire leases that died during downtime
        // (server clock decides), then rehydrate runs and jobs so no queued
        // or leased work is silently lost.
        expire_downtime_leases(&db).await;
        load_persisted_cowork_runs(&db, manager).await;
        load_persisted_cowork_jobs(&db, manager).await;
    }
    // §3: every workspace in the store gets the default Al and Gizzi
    // principals (idempotent; credentials are provisioned separately, once).
    seed_default_principals(&db).await;
    // Catalog plugins: write the embedded catalog as Gizzi's `allternit`
    // marketplace and turn on every defaultOn plugin the user hasn't turned
    // off (plugin_catalog_install.rs). Off the startup path; files only.
    let _ = tokio::task::spawn_blocking(allternit_api::plugin_catalog_install::seed_at_startup);
    // Bot-thread kickoff turns ran in the previous process; nothing is
    // running them now, so don't leave their threads showing "working".
    let stranded = allternit_api::coordinator_routes::interrupt_orphaned_turns(&db);
    if stranded > 0 {
        tracing::warn!(stranded, "bot threads were mid-turn at restart; moved to waiting on you");
    }
    // Queued thread messages and pending project actions left over from the previous process.
    let stranded_pending = allternit_api::coordinator_queue::note_stranded_pending(&db);
    if stranded_pending > 0 {
        tracing::warn!(stranded_pending, "queued thread messages were pending at restart; noted");
    }
    let expired_actions = allternit_api::project_actions::expire_pending(&db);
    if expired_actions > 0 {
        tracing::info!(expired_actions, "expired pending project actions at boot");
    }
    // Channel posts cut off mid-send: mark them unconfirmed (never re-posted blindly).
    let interrupted = allternit_api::channel_gateway::recover_interrupted_sends(&db);
    if interrupted > 0 {
        tracing::warn!(interrupted, "channel posts were mid-send at restart; marked unconfirmed");
    }
    // On an Allternit cloud computer: pair it as a Factory peer computer and
    // keep its engine's peer port on the mesh (no-op anywhere else).
    allternit_api::cloud_computer_peer::spawn_if_cloud_computer();
    if allternit_api::cloud_worker::should_run_cloud_worker(&app_config) {
        allternit_api::cloud_worker::spawn_cloud_fabric_worker(
            db.clone(),
            Arc::new(app_config.clone()),
            app_config.api_port(),
        );
    }
    // A-T3: deterministic Al orchestration loop — processes intents targeted
    // at principal/al (delegation rules → child intent → monitor → record).
    // The manager mirror is passed so store-direct child runs become visible
    // to the REST run surface within one tick (same contract as the route
    // mirror in fabric_transport_routes::submit_intent).
    spawn_al_orchestrator(db.clone(), cowork_run_manager.clone());
    // Phone calm 9a: Code session status flags (needsInput, readyForReview)
    // from gizzi's global event stream, whether or not a client is on
    // `/agent-sessions/sync`.
    allternit_api::code_session_status::spawn(db.clone());
    // Projects redesign §1: Recently deleted keeps items 30 days; an hourly
    // in-process sweep hard-deletes older ones (rows, blobs, engine sessions).
    allternit_api::trash::spawn_purge_task(db.clone());
    // Consumer-packaged Cowork P4.2: routines tick — due routines fire one
    // canonical intent each onto Fabric Transport (claimed/leased like any
    // other run).
    {
        let db = db.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let db = db.clone();
                let fired = tokio::task::spawn_blocking(move || {
                    allternit_api::routine_routes::run_due_routines(&db)
                })
                .await;
                if let Ok(fired) = fired {
                    if fired > 0 {
                        info!(fired, "Routines tick fired on Fabric Transport");
                    }
                }
            }
        });
    }

    // Initialize office runtime state (load from disk or start empty)
    let office_runtime = Arc::new(tokio::sync::RwLock::new(
        allternit_api::office_routes::load_runtime_file(),
    ));

    // Initialize OfficeCLI document registry (load docs.json or start empty)
    let office_cli_dir = app_config.office_cli_dir();
    if let Err(e) = std::fs::create_dir_all(&office_cli_dir) {
        warn!("Failed to create office-cli directory: {e}");
    }
    let office_cli_docs = Arc::new(tokio::sync::RwLock::new(
        allternit_api::office_cli_routes::load_docs(&app_config),
    ));

    // Process-wide shutdown signal. SIGTERM/SIGINT flips this broadcast; the
    // background loops below select on a subscribed receiver and exit, and the
    // HTTP server drains in-flight requests before the runtime aborts whatever
    // is still running (library-spawned loops without a shutdown handle).
    let (shutdown_tx, _) = tokio::sync::broadcast::channel::<()>(1);

    // Open Design skill cache — daemon-side discovery with hot-reload.
    let design_skill_cache = DesignSkillCache::new();
    {
        let cache = design_skill_cache.clone();
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => {
                        cache.refresh(None).await;
                    }
                }
            }
        });
    }

    let capacity_threshold = std::env::var("DESKTOP_AUTOSCALE_CPU_THRESHOLD")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.75)
        .clamp(0.0, 1.0);
    let memory_threshold = std::env::var("DESKTOP_AUTOSCALE_MEMORY_THRESHOLD")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.8)
        .clamp(0.0, 1.0);
    let _capacity_monitor = bot_desktop_capacity::init_capacity_monitor(capacity_threshold, memory_threshold);

    // Data-plane JWT verifier (cloud-api → node, decision A1): fetches and
    // caches cloud-api's JWKS; authenticates relayed calls as the JWT's sub.
    let dp_jwks = allternit_api::auth_dp_jwt::DataPlaneJwks::from_env();

    // Create application state
    // Plan step 11a: every ApprovalStore record writes through the authority kernel.
    let approval_store = Arc::new(ApprovalStore::linked(db.clone()));
    let state = Arc::new(AppState {
        config: app_config.clone(),
        db,
        data_dir: data_dir.clone(),
        jwks,
        auth_config,
        dp_jwks,
        vm_driver,
        incus_driver,
        desktop_host_registry,
        desktop_host_provisioner,
        bot_desktop_sessions: Arc::new(RwLock::new(HashMap::new())),
        computer_guest_tokens: Arc::new(RwLock::new(HashMap::new())),
        phone_link: allternit_api::phone_ws::PhoneLinkRegistry::new_http(),
        rails,
        vm_sessions: new_vm_session_store(),
        cowork_scheduler,
        cowork_background,
        cowork_run_manager,
        webhook_secret,
        office_runtime,
        office_cli_docs,
        office_cli_watches: Arc::new(RwLock::new(HashMap::new())),
        office_cli_mcp_sessions: Arc::new(RwLock::new(HashMap::new())),
        design_skill_cache,
        terminal_sessions: TerminalSessionStore::new(),
        mcp_dispatcher: allternit_api::mcp_dispatcher::McpDispatcher::new(),
        approval_store,
        passkey_state,
        resource_class_catalog,
        fabric_node_provider,
        fabric_provider_registry,
        fabric_scheduler,
        fabric_price_cache,
        os_control_plane,
        deployment_scheduler: Arc::new(
            allternit_api::deployment_scheduler::DeploymentSchedulerState::new(),
        ),
    });

    // `allternit-api cowork-fold [--dry-run]`: the one-time fold of cowork
    // tasks and queue rows into Factory nodes. Prints the report as JSON and
    // exits (0 ok, 70 failed). `--dry-run` writes nothing.
    if std::env::args().nth(1).as_deref() == Some("cowork-fold") {
        let dry_run = std::env::args().any(|a| a == "--dry-run");
        let code = match state.db.connect() {
            Ok(_) => match allternit_api::cowork_nodes::fold_legacy(&state.db, &state.rails, dry_run).await {
                Ok(report) => {
                    if let (false, Ok(conn)) = (dry_run, state.db.connect()) {
                        let _ = conn.execute(
                            "INSERT INTO factory_cowork_fold_runs (id, dry_run, skipped, report) VALUES (?1, 0, ?2, ?3)",
                            rusqlite::params![uuid::Uuid::new_v4().to_string(), report.skipped.len() as i64, serde_json::to_string(&report).unwrap_or_default()],
                        );
                    }
                    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                    0
                }
                Err(e) => {
                    println!("{}", serde_json::json!({ "error": { "code": "internal", "fact": format!("cowork fold failed: {e:#}"), "action": "Nothing was half-written: re-run it, it is idempotent." } }));
                    70
                }
            },
            Err(e) => {
                println!("{}", serde_json::json!({ "error": { "code": "internal", "fact": format!("database: {e}"), "action": "Check ALLTERNIT_DB_PATH." } }));
                70
            }
        };
        std::process::exit(code);
    }
    allternit_api::gateway_runner::install(
        state.db.clone(),
        Arc::new(allternit_api::gateway_vendor_host::HostRoutedTransport::new(
            state.db.clone(),
            Arc::new(allternit_api::channel_transports::ChannelLaneTransport::new(state.clone(), Arc::new(allternit_api::gateway_runner::SubsTransport(state.clone())))),
        )),
    );
    // Phone approval holds: loops without an AppState reach the DB through this.
    allternit_api::phone_guard::install(state.db.clone(), state.data_dir.clone());
    allternit_api::channel_discord_app::init(state.db.clone());
    // Vendor bots' `post_message` start conversations through the same path as the app.
    allternit_api::channel_start::register_vendor_starter(&state);
    // Chats from before People existed become people (idempotent; a no-op once done).
    let adopted = allternit_api::people::backfill(&state.db, None);
    if adopted > 0 {
        tracing::info!(adopted, "people: adopted existing chats");
    }
    allternit_api::discord_gateway::spawn_bound(state.clone());
    // Channel turns accepted before the restart: queued ones run now, ones cut off mid-turn
    // are marked interrupted (never run twice); unconfirmed posts are checked against history.
    {
        let st = state.clone();
        tokio::spawn(async move {
            let (requeued, interrupted) = allternit_api::channel_transports::recover_channel_turns(&st).await;
            if requeued + interrupted > 0 {
                tracing::warn!(requeued, interrupted, "channel turns recovered after restart");
            }
            let confirmed = allternit_api::channel_transports::reconcile_unconfirmed(&st).await;
            if confirmed > 0 {
                tracing::info!(confirmed, "unconfirmed channel posts confirmed from platform history");
            }
        });
    }
    // Delegated project tasks whose bot was freed by the restart (its turn was
    // interrupted above): start each bot's next one.
    for (user, project, _bot, start) in allternit_api::delegate_routes::pump_all(&state.db) {
        let st = state.clone();
        tokio::spawn(async move {
            let rt = allternit_api::coordinator_routes::GizziCoordinator { state: st.clone() };
            allternit_api::coordinator_routes::start_threads(&st.db, &rt, &user, &project, start).await;
        });
    }
    // Keep this runtime's phone numbers in step with the cloud (inert until the runtime is paired).
    allternit_api::phone_sync::spawn(state.clone());
    // Adopt projects and bots made with no computer (inert until paired).
    allternit_api::account_sync::spawn(state.db.clone());
    allternit_api::computer_idle::spawn_idle_sweeper(state.clone(), shutdown_tx.subscribe());
    // Agents wall: a run with no call for 120 s (the lease TTL) ends as done.
    allternit_api::computer_agents::spawn_idle_sweeper(state.clone(), shutdown_tx.subscribe());
    // Allternit Live: one live_run.v1 envelope per run, joined from the Agents
    // wall, approvals and bar jobs (`live.run.changed` on the events feed).
    allternit_api::live_run::spawn(state.clone(), shutdown_tx.subscribe());

    // BYOK credential revalidation sweep (P1.7): re-probe every active
    // user/org route credential against its provider on an interval and mark
    // 401/403-rejected keys `revoked`. Never runs on the request hot path.
    // ROUTE_CREDENTIAL_SWEEP_INTERVAL_SECS: default 6h, 0 disables.
    // Owned by the control plane: a role=data process never starts it (run a
    // role=control process against the same ALLTERNIT_DATA_DIR instead).
    if admin_plane.role.owns_gateway_background_tasks() {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let period_secs: u64 = std::env::var("ROUTE_CREDENTIAL_SWEEP_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(6 * 60 * 60);
        if period_secs > 0 {
            tokio::spawn(async move {
                let mut interval =
                    tokio::time::interval(std::time::Duration::from_secs(period_secs));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = shutdown_rx.recv() => break,
                        _ = interval.tick() => {
                            let db = state.db.clone();
                            match allternit_api::llm_gateway::route_credentials::sweep_once(&db)
                                .await
                            {
                                Ok((checked, revoked)) if revoked > 0 => tracing::warn!(
                                    checked,
                                    revoked,
                                    "route credential sweep revoked credentials"
                                ),
                                Ok((checked, _)) => {
                                    tracing::debug!(checked, "route credential sweep complete")
                                }
                                Err(e) => {
                                    tracing::warn!(error = %e, "route credential sweep failed")
                                }
                            }
                        }
                    }
                }
            });
        }
    }

    // Refresh the Private Fabric node provider pool from the DB registry.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let period = std::time::Duration::from_secs(
            std::env::var("FABRIC_NODE_REFRESH_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(30),
        );
        tokio::spawn(async move {
            let registry = allternit_api::fabric::node_registry::FabricNodeRegistry::new(state.db.clone());
            let mut interval = tokio::time::interval(period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => {
                        match registry.active_provider_nodes() {
                            Ok(nodes) => state.fabric_node_provider.sync_nodes(nodes),
                            Err(e) => tracing::warn!("Failed to refresh fabric node pool: {e}"),
                        }
                    }
                }
            }
        });
    }

    // Periodic Fabric provider health checks.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let period = std::time::Duration::from_secs(
            std::env::var("FABRIC_PROVIDER_HEALTH_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(60),
        );
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => {
                        for (kind, snapshot) in state.fabric_provider_registry.health_check_all().await {
                            if snapshot.healthy {
                                tracing::info!(provider = %kind, "Fabric provider healthy");
                            } else {
                                let message = snapshot.message.as_deref().unwrap_or("unhealthy");
                                tracing::warn!(provider = %kind, %message, "Fabric provider unhealthy");
                            }
                        }
                    }
                }
            }
        });
    }

    // Background usage-to-cost worker: convert unprocessed fabric_usage_events
    // into fabric_cost_events and ledger charges.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let period = std::time::Duration::from_secs(
            std::env::var("FABRIC_USAGE_PROCESS_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(60),
        );
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => {
                        let db = state.db.clone();
                        match tokio::task::spawn_blocking(move || {
                            let ingestor = allternit_api::fabric::usage::UsageIngestor::new(db.clone());
                            let ledger = allternit_api::fabric::credits::CreditsLedger::new(db);
                            ingestor.run_batch(&ledger, 100)
                        })
                        .await
                        {
                            Ok(Ok(processed)) => {
                                if processed > 0 {
                                    tracing::info!(processed, "converted usage events to cost events");
                                }
                            }
                            Ok(Err(e)) => tracing::warn!(error = %e, "usage-to-cost batch failed"),
                            Err(e) => tracing::warn!(error = %e, "usage-to-cost task panicked"),
                        }
                    }
                }
            }
        });
    }

    // Background Fabric provider price-cache refresh.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        let period = std::time::Duration::from_secs(
            std::env::var("FABRIC_PROVIDER_PRICE_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(300),
        );
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(period);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = interval.tick() => {
                        let db = state.db.clone();
                        let registry = state.fabric_provider_registry.clone();
                        let catalog = state.resource_class_catalog.clone();
                        match allternit_api::fabric::price_cache::refresh_cache(
                            db,
                            &registry,
                            &catalog,
                            period * 2,
                        )
                        .await
                        {
                            Ok(written) => {
                                if written > 0 {
                                    tracing::info!(written, "refreshed Fabric provider price cache");
                                }
                            }
                            Err(e) => tracing::warn!(error = %e, "price cache refresh failed"),
                        }
                    }
                }
            }
        });
    }

    // Phase 5: start the in-process batch execution/polling worker.
    // Owned by the control plane, same as the credential sweep above.
    if admin_plane.role.owns_gateway_background_tasks() {
        allternit_api::llm_gateway::batches::spawn_batch_worker(Arc::clone(&state));
    }

    // Deployment scheduler daemon: fires due /beta/deployments cron bindings.
    allternit_api::deployment_scheduler::spawn_deployment_scheduler(
        Arc::clone(&state),
        shutdown_tx.subscribe(),
    );

    allternit_api::webhook_subscription_routes::spawn_delivery_worker(Arc::clone(&state)); // /beta/webhooks outbox (V319): resume pending rows after a restart
    // Managed session worker: executes queued /beta/work session and
    // deployment runs through Gizzi (ALLTERNIT_SESSION_WORKER=0 disables).
    allternit_api::session_worker::spawn_session_worker(
        Arc::clone(&state),
        shutdown_tx.subscribe(),
    );

    // Desktop capacity monitor and autoscale signaler.
    {
        let period = std::time::Duration::from_secs(
            std::env::var("DESKTOP_CAPACITY_MONITOR_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(30),
        );
        bot_desktop_capacity::spawn_capacity_monitor(Arc::clone(&state), period);
    }

    // Desktop cloud host provisioner / autoscaler.
    {
        let period = std::time::Duration::from_secs(
            std::env::var("DESKTOP_HOST_PROVISIONER_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(60),
        );
        allternit_api::desktop_host_provisioner::spawn_provisioner(Arc::clone(&state), period);
    }

    // Desktop provision queue worker: drains queued requests when capacity frees up.
    {
        let period = std::time::Duration::from_secs(
            std::env::var("DESKTOP_QUEUE_WORKER_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(10),
        );
        bot_desktop_queue::spawn_provision_queue_worker(Arc::clone(&state), period);
    }

    // Agent Gateway accounts that sign in through Settings → Subscriptions
    // follow that login's health (bots move to Needs auth when it lapses).
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::subscription_sync::run_sync_loop(state) => {}
            }
        });
    }

    // Runtime → cloud event forwarder: user-facing ledger events (bot_events +
    // runtime_user_events) go up to the cloud event backbone (inert until paired).
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::runtime_events::run(state) => {}
            }
        });
    }

    // Status snapshot for the phone's Live Activity, widget and badge (inert until paired).
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::status_snapshot::run(state) => {}
            }
        });
    }
    // Island bar jobs: ledger every state change as `bar_job.changed` (Live Activity push).
    {
        let db = state.db.clone();
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::bar_routes::run_job_ledger(db) => {}
            }
        });
    }

    // Office view: pushes the public floor projection to the cloud every 60 s while the live link is on.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::floor_routes::run(state) => {}
            }
        });
    }

    // Control (A3): sample computer health for Overview every 5 minutes and
    // write `expired` to history when a control grant's time runs out.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::control_routes::run_sampler(state) => {}
            }
        });
    }

    // MCP Events client lifecycle: refresh subscriptions before they lapse, resume after
    // re-auth, unsubscribe when a connector is removed or its OAuth grant revoked.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::mcp_events_client::run(state) => {}
            }
        });
    }

    // OfficeCLI idle reaper: evicts stale docs, closes idle resident sessions,
    // kills idle watch processes and MCP sessions.
    {
        let state = Arc::clone(&state);
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_rx.recv() => {}
                _ = allternit_api::office_cli_routes::reap_idle_sessions(state) => {}
            }
        });
    }

    // Probe the officecli binary once at startup (non-fatal).
    {
        let config = app_config.clone();
        tokio::spawn(async move {
            let probe = tokio::time::timeout(
                Duration::from_secs(5),
                tokio::process::Command::new(config.officecli_bin())
                    .arg("--version")
                    .output(),
            )
            .await;
            match probe {
                Ok(Ok(out)) if out.status.success() => {
                    info!(
                        "officecli available: {}",
                        String::from_utf8_lossy(&out.stdout).trim()
                    );
                }
                _ => warn!("officecli binary not available — Office CLI routes will report unavailable"),
            }
        });
    }

    // Freeweights Studio: training jobs on this computer (`/api/v1/studio`).
    // Jobs left running by an earlier process are reattached or marked failed.
    let studio_host = allternit_api::studio::StudioHost::new(
        allternit_api::studio::StudioConfig::from_data_dir(&data_dir),
    );
    {
        let studio_host = studio_host.clone();
        tokio::spawn(async move { studio_host.recover().await });
    }

    // ── Build V1 API routes (all merged, then nested under /api/v1) ───────────
    // Automation tasks: the routes and the scheduler below share this one engine.
    let flow_engine = allternit_api::flow::engine::Engine::new(
        state.db.clone(),
        Arc::new(allternit_api::flow::driver::RealDriver::new(state.clone())),
    );

    let v1_routes = provider_router()
        .merge(allternit_api::connections_routes::connections_router())
        // Don't send, in Needs you, stops an automation run through its engine.
        .merge(inbox_router().layer(axum::Extension(flow_engine.clone())))
        .merge(allternit_api::bots_pause::router())
        .merge(allternit_api::messages_mac::router())
        // Mac device write holds (`/api/v1/device-mac/holds*`, CONTRACT-device-mac §8).
        .merge(allternit_api::device_mac_holds::router())
        // Native Bridge (`/api/v1/phone-messages/*`): 404 `not_enabled` unless
        // ALLTERNIT_NATIVE_BRIDGE_ENABLED / _USER_IDS lets the owner in.
        .merge(allternit_api::phone_messages::router())
        .merge(file_router())
        // Files drive v2 (`/api/v1/files/v2`, contracts/files-drive). Off unless
        // ALLTERNIT_FILES_DRIVE=1; nothing is created on disk until first use.
        .merge(allternit_api::files_v2::router(&state.data_dir, state.db.clone()))
        .merge(allternit_api::drive_mounts::router())
        .merge(memory_router())
        // Allternit Sleep (`/memory/sleep/*`, `/memory/disputes*`); every stage off by default.
        .merge(allternit_api::sleep::routes::sleep_router())
        // Knowledge factory (`/knowledge/flags`, `/knowledge/proposals`); proposals wait for the person's approve.
        .merge(allternit_api::knowledge_routes::knowledge_router())
        .merge(me_router())
        .merge(setup_router())
        .merge(local_brain_router())
        .merge(library_router())
        .merge(workflow_router())
        .merge(ssh_router())
        // Shell IA B2: `~/.ssh/config` hosts and mDNS discover; local Desktop runtime only.
        .merge(allternit_api::ssh_discovery_routes::ssh_discovery_router())
        .merge(swarm_router())
        .merge(board_router())
        .merge(cowork_router())
        .merge(cowork_preferences_router())
        .merge(cowork_devices_router())
        .merge(allternit_api::al_persona_routes::al_persona_router())
        .merge(allternit_api::deliverable_routes::deliverable_router())
        .merge(allternit_api::routine_routes::routine_router())
        .merge(allternit_api::trash::trash_router())
        .merge(allternit_api::rails::routes_cowork::cowork_routes())
        .merge(allternit_api::rails::fabric_transport_routes::fabric_transport_routes())
        .merge(agent_router())
        .merge(allternit_api::subagent_type_routes::subagent_type_router())
        .merge(allternit_api::agent_email_routes::agent_email_router())
        .merge(allternit_api::phone_seen_routes::phone_seen_router())
        .merge(agent_preferences_router())
        // Per-user tool permissions (Ask / Allow / Block per connection tool).
        .merge(allternit_api::tool_policy_routes::tool_policy_router())
        .merge(agent_workspace_router())
        .merge(allternit_api::agent_package_routes::agent_package_router())
        .merge(allternit_api::bot_hub_routes::bot_hub_router())
        .merge(allternit_api::memory_map_routes::memory_map_router())
        // A thread placed on another Allternit (P4.2): its session's calls
        // pass through to where it lives.
        .merge(agent_session_router().route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            allternit_api::placement::passthrough,
        )))
        .merge(allternit_api::agent_eval_routes::agent_eval_router())
        .merge(allternit_api::card_meta::card_meta_router())
        .merge(allternit_api::placement::placement_router())
        .merge(allternit_api::teleport_routes::teleport_router())
        .merge(beta_session_router())
        .merge(cloud_agents_router())
        .merge(beta_deployment_router())
        .merge(beta_work_router())
        .merge(webhook_subscription_router())
        // Protected surface only: `webhook_trigger_router()` is the test
        // helper and already nests `/api/v1`, which doubled the live path.
        .merge(webhook_trigger_protected_router())
        .merge(beta_memory_store_router())
        .merge(memory_reconstruction_router())
        .merge(allternit_api::memory_notes_routes::memory_notes_router())
        .merge(allternit_api::memory_consolidation::memory_consolidation_router())
        .merge(allternit_api::memory_chunks::memory_chunks_router())
        .merge(allternit_api::memory_entity_pages::memory_entity_pages_router())
        .merge(research_task_router())
        .merge(user_profile_router())
        .merge(canvas_router())
        .merge(v1_router())
        .merge(allternit_bus_router())
        .merge(task_routes::task_router())
        .merge(agent_operations_routes::agent_operations_router())
        .merge(allternit_api::queue_routes::queue_router())
        .merge(audit_log_router())
        .merge(ssh_key_router())
        .merge(team_skill_router())
        .merge(udemy_router())
        .merge(agent_runtime_router())
        .merge(backend_install_router())
        .merge(runtime_discover_router())
        .merge(cowork_team_router())
        .merge(board_stream_router())
        .merge(runtime_backend_router())
        .merge(allternit_api::runtime_settings_routes::runtime_settings_router())
        // Runtime cards: one live card per runtime session in a chat (`/runtime-sessions`).
        .merge(allternit_api::runtime_sessions::runtime_sessions_router())
        .merge(allternit_api::monitor_routes::monitor_router())
        // Settings → Cowork "Require trusted devices" gates remote control.
        .merge(remote_control_router().layer(axum::middleware::from_fn_with_state(
            state.clone(),
            trusted_device_middleware,
        )))
        .merge(fabric_router())
        .merge(agents_v1_router())
        .merge(
            bot_desktop_router().layer(axum::middleware::from_fn_with_state(
                state.clone(),
                allternit_api::bot_desktop_audit::desktop_audit_middleware,
            )),
        )
        .merge(allternit_api::bot_desktop_audit::bot_desktop_audit_router())
        .merge(allternit_api::connector_routes::connector_router())
        .merge(allternit_api::cloud_credentials_routes::cloud_credentials_router())
        .merge(allternit_api::usage_routes::usage_router())
        .merge(allternit_api::reflect_routes::reflect_router())
        .merge(allternit_api::upload_routes::upload_router())
        .merge(allternit_api::tag_routes::tag_router())
        .merge(inference_router_router())
        .merge(bot_event_router())
        .merge(allternit_api::bot_triggers_routes::bot_triggers_router())
        .merge(allternit_api::floor_routes::floor_router())
        .merge(allternit_api::thread_routes::thread_router())
        .merge(allternit_api::bot_routing::bot_routing_router())
        .merge(allternit_api::room_delivery::room_delivery_router())
        .merge(allternit_api::agent_rooms_proxy::agent_rooms_router())
        .merge(allternit_api::bot_suggestions::bot_suggestions_router())
        .merge(allternit_api::thread_bot_tools::thread_bot_tools_router())
        .merge(allternit_api::thread_read_tools::thread_read_tools_router())
        .merge(allternit_api::agent_connector_tools::agent_connector_tools_router())
        .merge(allternit_api::agent_settings_tools::agent_settings_tools_router())
        .merge(allternit_api::agent_user_tools::agent_user_tools_router())
        .merge(allternit_api::agent_automation_tools::agent_automation_tools_router())
        .merge(allternit_api::worker_bot_tools::worker_bot_tools_router())
        .merge(allternit_api::project_send_tools::project_send_tools_router())
        .merge(allternit_api::events_feed::events_feed_router())
        .merge(allternit_api::event_notify_prefs::event_notify_prefs_router())
        .merge(allternit_api::agent_gateway_routes::agent_gateway_router())
        .merge(allternit_api::gateway_runner::gateway_runner_router())
        .merge(allternit_api::a2a_routes::a2a_router())
        .merge(allternit_api::channel_gateway::channel_gateway_router())
        .merge(allternit_api::channel_phone::phone_router())
        .merge(allternit_api::phone_outbound::phone_outbound_router())
        .merge(allternit_api::phone_sync::phone_sync_user_router())
        .merge(allternit_api::channel_start::channel_start_router())
        .merge(allternit_api::channel_card_prefs_routes::channel_card_prefs_router())
        .merge(allternit_api::people::people_router())
        .merge(allternit_api::channel_slack_app::slack_app_connect_router())
        .merge(allternit_api::channel_discord_app::discord_app_connect_router())
        .merge(allternit_api::channel_teams_app::teams_app_connect_router())
        .merge(allternit_api::channel_whatsapp_app::whatsapp_business_connect_router())
        .merge(allternit_api::spend_limits::spend_limit_router())
        .merge(allternit_api::channel_tools::channel_tools_router())
        .merge(allternit_api::autonomy::autonomy_router())
        .merge(allternit_api::seat_caps::seat_caps_router())
        .merge(allternit_api::task_grants::task_grants_router())
        .merge(allternit_api::templates_routes::templates_router())
        .merge(allternit_api::memory_curation::memory_curation_router())
        .merge(allternit_api::coordinator_routes::coordinator_router())
        .merge(allternit_api::thread_environment::thread_environment_router())
        .merge(allternit_api::project_share::project_share_router())
        .merge(allternit_api::project_space::project_space_router())
        .merge(allternit_api::project_actions::project_actions_router())
        .merge(allternit_api::project_activity::project_activity_router())
        .merge(allternit_api::delegate_routes::delegate_router())
        .merge(allternit_api::morning_brief::brief_router())
        .merge(allternit_api::main_bot_reach_out::reach_out_router())
        .merge(allternit_api::slack_webhook_routes::slack_binding_router())
        .merge(allternit_api::studio::router(studio_host.clone()))
        .merge(photon_router())
        .merge(allternit_api::enterprise_auth::router())
        .merge(allternit_api::eval_routes::router())
        .merge(allternit_api::eval_metric_routes::router())
        .merge(allternit_api::fallback_credit_routes::router())
        .merge(allternit_api::fallback_retry_policy_routes::router())
        .merge(allternit_api::groundedness_check_routes::router())
        .merge(allternit_api::latency_budget_routes::router())
        .merge(allternit_api::prompt_leak_routes::router())
        .merge(allternit_api::server_tool_routes::router())
        .merge(allternit_api::sandbox_template_routes::router())
        .merge(allternit_api::skills_routes::skills_router())
        .merge(allternit_api::skill_catalog_install::skill_catalog_router())
        .merge(allternit_api::catalog_routes::catalog_router())
        .merge(allternit_api::plugin_catalog_install::plugin_catalog_router())
        // Pages the answer-me-with-html tool built on this computer (Artifacts → Pages).
        .merge(allternit_api::answer_pages::router())
        .merge(allternit_api::agent_capability_import::agent_import_router())
        .merge(allternit_api::long_running_task_routes::long_running_task_router())
        .merge(allternit_api::bot_desktop_templates::router())
        .merge(allternit_api::bot_desktop_capacity::router())
        .merge(allternit_api::bot_desktop_queue::router())
        .merge(allternit_api::bot_desktop_billing::router())
        .merge(allternit_api::bot_desktop_admin::router())
        .merge(allternit_api::desktop_host_admin::router())
        .merge(allternit_api::fabric_node_routes::admin_router())
        .merge(allternit_api::fabric_admin_routes::router())
        .merge(allternit_api::fabric_credits_routes::router())
        .merge(allternit_api::fabric_resources_routes::router())
        .merge(allternit_api::fabric_usage_routes::router())
        .merge(agent_cloud_router())
        .merge(allternit_api::computer_routes::router())
        .merge(allternit_api::computer_toolset::router())
        // The Agents wall: /computer-agents list, frame, steps, end, SSE.
        .merge(allternit_api::computer_agents::router())
        // Allternit Live: /live/runs (list, start), /live/runs/:run_id, /commands.
        .merge(allternit_api::live_run::router())
        .merge(allternit_api::factory_peer_proxy::router())
        .merge(allternit_api::computer_groups::router())
        // Control (A2): places, rights, saved views, standing permissions, pairing codes.
        .merge(allternit_api::control_routes::router())
        .merge(allternit_api::computer_ws::computer_api_router())
        // Phones 2.0 phone stream relay: list registered phones + mint the
        // phone-stream ws token (Clerk/desktop-auth'd, like the computers).
        .merge(allternit_api::phone_ws::phone_api_router())
        // iPhone via the App Store app: relayed pair/ingest/control sockets
        // for `app:<phoneId>` plus the Desktop's loopback rpc + pair decision.
        .merge(allternit_api::phone_app::phone_app_router())
        // Phone run history, saved phone skills (record once, replay with no
        // model) and phone.task on the bot's brain.
        .merge(allternit_api::phone_runs::router())
        .merge(allternit_api::phone_replay::router())
        .merge(allternit_api::phone_task::router())
        // Phone approval holds: guard check, hold read, hold crop.
        .merge(allternit_api::phone_guard::router())
        // App Maps: per-app screen graphs (list, read, forget).
        .merge(allternit_api::phone_map::router())
        // App Map Explore: a bounded Android walk that grows a map (never taps sensitive).
        .merge(allternit_api::phone_map_explore::router())
        .merge(allternit_api::subscription_routes::router())
        .merge(allternit_api::computer_embed::api_router())
        .merge(allternit_api::bot_group_routes::router())
        .merge(allternit_api::allternit_vault::router())
        .merge(passkey_router(&state))
        .merge(allternit_api::admin_workspace_routes::router())
        .merge(allternit_api::admin_service_account_routes::router())
        .merge(allternit_api::admin_access_token_routes::router())
        .merge(allternit_api::admin_spend_limit_routes::router())
        .merge(allternit_api::admin_rate_limit_routes::router())
        .merge(allternit_api::marketplace_routes::router())
        .merge(allternit_api::commerce_routes::router())
        .merge(admin_mcp_tunnel_router())
        // Live-link share gates: GET|POST /shares, /shares/:id{,/stop,/pause,/rotate}.
        .merge(allternit_api::share_routes::router(state.db.clone()))
        .merge(outcome_rubric_router())
        .merge(federation_router())
        .merge(quickstart_router())
        .merge(allternit_api::rbac_routes::router())
        .merge(allternit_api::external_keys_routes::router())
        .merge(allternit_api::scim_routes::router())
        .merge(allternit_api::admin_audit_routes::router())
        .merge(allternit_api::compliance_routes::router())
        .merge(allternit_api::data_residency_routes::router())
        .merge(allternit_api::device_attestation_routes::router())
        .merge(workspace_router())
        .merge(artifact_router())
        .merge(allternit_api::content_artifact_routes::content_artifact_router())
        .merge(allternit_api::content_artifact_file_routes::content_artifact_file_router())
        .merge(allternit_api::content_artifact_publish::content_artifact_publish_router())
        .merge(allternit_api::content_artifact_relay::content_artifact_relay_router())
        .merge(allternit_api::console_announcement_routes::console_announcement_router())
        // Analytics on the /api/v1 surface too — the gizzi-code telemetry
        // client and admin console call /api/v1/analytics/* (the historical
        // /api mount below stays for backward compatibility).
        .merge(analytics_router())
        .merge(conversation_router())
        .merge(office_router())
        .merge(office_cli_router())
        .merge(office_engine_v1_router())
        .merge(automation_router())
        .merge(allternit_api::flow::routes::router(flow_engine.clone()))
        .merge(brain_router())
        .merge(memory_drive_router())
        .merge(hud_router())
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(), allternit_api::trash::hide_trashed,
        ));

    // Gateway control plane (virtual-key management + admin observability,
    // `/api/v1/gateway/*`): merged for roles that serve the control plane,
    // absent (404) on a role=data plane. Disjoint paths, so for the default
    // role=all this is routing-identical to merging them in the chain above.
    let v1_routes =
        allternit_api::control_plane::with_gateway_control_routes(v1_routes, admin_plane.role);

    // ── Protected routes (require authentication) ─────────────────────────────
    let protected = Router::new()
        .merge(allternit_api::guidance_routes::router())
        // Agency API alpha (WP11): public /v1 developer surface, behind the
        // same auth_middleware as everything else on this router.
        .merge(allternit_api::agency_api::agency_router())
        // Kernel UI backend: agent rules, routing policy, decision types, templates, activity.
        .merge(allternit_api::kernel_ui::router())
        .merge(allternit_api::kernel_ui::api_router())
        // AllternitOS authority kernel: /api/v1/kernel/approvals/{request,resolve,redeem}.
        .merge(allternit_api::authority::routes::router())
        // AllternitOS host routes (`/api/v1/os/*`): empty unless ALLTERNIT_OS_HOST=1.
        .merge(allternit_api::os_host::router())
        // Computers console node routes (`/v1/host/*`, host-probe). Relayed
        // calls also need the cloud's relay signature (host_routes docs).
        .merge(allternit_api::host_routes::router())
        .nest("/api/v1", v1_routes)
        .nest("/api/v1", bb_router())
        // The tool registry is also served under /api/v1 because the
        // web/desktop surface (`native-agent-api.ts`, `recording.store.ts`,
        // `tool-registry.store.ts`) calls `/api/v1/tools[/execute]`.
        .nest("/api/v1", tool_routes::tool_router())
        // API routes (not under /v1)
        .nest("/api", agent_chat_router())
        .nest("/api", tool_routes::tool_router())
        .nest("/api", local_brain_router())
        .nest("/api", local_engine_router())
        .nest("/api", local_studio_router())
        .nest("/api", har_api_router())
        // Feature routes
        .nest("/viz", viz_router())
        .nest("/sandbox", sandbox_router())
        .nest("/vm-session", vm_session_router())
        // The Factory's in-process routes (mail, peers, steer, ledger, plans …).
        // Static under /api/factory, so they win over the engine proxy below.
        .nest("/api/factory", factory_core_router())
        // Old prefixes, kept only for callers already in users' hands:
        // ai.allternit.com / Desktop (allternit-ai `rails.service`,
        // `use-rails-dags`) and gizzi-code <= v2.1.9 (mail client, DAG mirror).
        // Remove both once allternit-ai main and the current gizzi-code
        // release call /api/factory only.
        .nest("/api/rails", legacy_alias_router()) // old-names: keep (alias for deployed callers; remove after allternit-ai + gizzi-code move to /api/factory)
        .nest("/api/commrails", legacy_alias_router()) // old-names: keep (alias for deployed callers; remove after allternit-ai + gizzi-code move to /api/factory)
        .nest("/stream", stream_router())
        .nest("/ws/bots", bot_desktop_stream_router())
        .nest(
            "/ws/computers",
            allternit_api::computer_ws::computer_ws_router(),
        )
        // The Agents wall's owner-wide event socket (purpose "agents" token).
        .nest(
            "/ws/computer-agents",
            allternit_api::computer_agents::ws_router(),
        )
        // Phones 2.0: the desktop-attached phone-link session socket. Behind
        // the auth middleware like /ws/computers/* — the Desktop's
        // `x-allternit-desktop-access-token` credential resolves to the
        // account the phones register under.
        .nest(
            "/ws/phone-link",
            allternit_api::phone_ws::phone_link_router(),
        )
        .nest(
            "/mcp",
            mcp_router()
                .merge(allternit_api::mcp_server_routes::mcp_server_router())
                // Vendor-bot connector: /mcp/bots/:vendorBotId (scope bots:act).
                .merge(allternit_api::mcp_vendor_bots::mcp_bots_router())
                // Runtimes connector: /mcp/runtimes (scope runtimes:act).
                .merge(allternit_api::mcp_runtimes::mcp_runtimes_router())
                // Team board connector: /mcp/board (scope board:act).
                .merge(allternit_api::mcp_board::mcp_board_router()),
        )
        // The web client calls the connector routes as /api/v1/mcp/*.
        .nest("/api/v1/mcp", mcp_router())
        // MCP App directory + installs. Its routes already start with /v1/, so
        // they mount at the root and under /api, never inside v1_routes (which
        // is nested at /api/v1 and made them /api/v1/v1/...).
        .merge(allternit_api::mcp_directory_routes::directory_router())
        .nest("/api", allternit_api::mcp_directory_routes::directory_router())
        // Studio apps: same /v1/ convention as the directory routes.
        .merge(allternit_api::studio_apps_routes::studio_router())
        .nest("/api", allternit_api::studio_apps_routes::studio_router())
        .nest("/metrics", metrics_router())
        .nest("/api", h5i_router())
        .nest("/api", oauth_router())
        .nest("/api", onboarding_router())
        .nest("/api", aci_router())
        .nest("/api", allternit_api::bot_assets::bot_assets_router())
        .nest("/api", page_agent_router())
        .nest("/api", analytics_router())
        .nest("/api", allternit_api::group_rooms::router())
        .nest("/api", playground_router())
        .nest("/api", checkpoints_router())
        // Code mode's Changes pane: POST /api/v1/git/diff.
        .nest("/api", allternit_api::git_routes::git_router())
        .nest("/api", design_connector_router())
        .nest("/api", allternit_api::mcp_apps::mcp_apps_router())
        // Keys page for the vendor-bot connector: /api/v1/vendor-bots/:id/connector*.
        .nest("/api", allternit_api::mcp_vendor_bots::connector_router())
        // Vendor tickets, lane ranking, thread attribution and the one-click local connector.
        .nest("/api", allternit_api::vendor_tickets::router())
        // The twin: one persona and shared memory across every bot.
        .nest("/api", allternit_api::twin_persona::router())
        // Factory approvals: owned here (not proxied to the engine) because
        // push and channels live in this process.
        .nest("/api", allternit_api::factory_approvals::router())
        // The cowork Tasks board (cowork tasks are nodes kept with the
        // account): /api/factory/tasks/board, /api/factory/tasks/nodes/:node.
        .nest("/api", allternit_api::factory_tasks::router())
        .nest("/api", allternit_api::job_facts::router())
        // Factory bots (create + bind in one call) and vendor tickets as node
        // deliveries: /api/v1/factory/bots, /api/v1/factory/node-tickets.
        .nest("/api", allternit_api::factory_bots::router())
        // Everything else under /api/factory goes to the Factory engine. A
        // wildcard route, not a nest: the static approvals routes above win.
        .nest("/api", allternit_api::factory_proxy::router())
        .nest("/api", allternit_api::vendor_local_connector::router())
        .nest("/api", office_engine_router())
        .nest("/api", provider_router())
        // Idempotency replay for POST/PUT/PATCH on the protected surface.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            idempotency_middleware,
        ))
        // Per-organization rate-limit enforcement.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        // Auth middleware applied to everything above (runs first).
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        // Outermost: adds the RFC 9728 `WWW-Authenticate` challenge to 401s
        // from `/mcp/server` so OAuth clients can discover Clerk.
        .layer(axum::middleware::from_fn(
            allternit_api::mcp_agents::mcp_challenge_layer,
        ));

    // ── Web proxy (SSRF surface) ──────────────────────────────────────────────
    // Direct loopback callers (the Desktop UI) are served as-is; everyone else
    // must pass auth_middleware (401 otherwise), so a LAN host cannot use this
    // machine as an open proxy. Rate limiter runs after the gate so
    // authenticated remote callers are counted against their org.
    let web_proxy = Router::new()
        .nest("/api", web_proxy_router())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            rate_limit_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            web_proxy_access,
        ));

    // ── Public routes (no authentication required) ────────────────────────────
    let mut public = Router::new()
        .nest("/health", health_router())
        // Receipt verification keys (public JWKS; public keys only).
        .merge(allternit_api::agency_api::jwks_public_router())
        .merge(web_proxy)
        .merge(enrollment_router()) // router already declares /beta/enroll
        // Client ID Metadata Document for connector OAuth (must be public).
        .merge(allternit_api::mcp_directory_routes::oauth_client_router())
        .merge(status_router())
        // OAuth protected-resource metadata (RFC 9728) for /mcp/server.
        .merge(allternit_api::mcp_agents::well_known_router())
        .merge(webhook_router())
        // Stripe signs MCP App commerce webhooks (verified per handler with
        // ALLTERNIT_COMMERCE_STRIPE_WEBHOOK_SECRET; no unsigned fallback).
        .merge(allternit_api::commerce_routes::webhook_router())
        .merge(webhook_trigger_public_router())
        .merge(allternit_api::benchmark_routes::benchmark_router())
        // Slack signs every request itself (`verify_slack_signature`), so
        // this is public the same way `webhook_router()` above is — no
        // Clerk session exists for a server-to-server call from Slack.
        .merge(allternit_api::slack_webhook_routes::slack_webhook_router())
        // Slack shared app: events arrive over the authenticated cloud→runtime
        // relay (the cloud verified Slack's signature and acked within 3s), so
        // this is mounted on the internal surface, not the public one.
        .merge(allternit_api::channel_slack_app::slack_app_webhook_router())
        .merge(allternit_api::channel_transports::channel_webhook_router())
        // Telegram Managed Bots token delivery: reached only through the
        // runtime relay, authenticated in the handler by cloud-api's
        // data-plane JWT (no Clerk session exists on this hop).
        .merge(allternit_api::channel_gateway::telegram_managed_public_router())
        // Teams shared app deliveries arrive only from cloud-api's relay
        // (signed with the device token; RelayedAuth names the owner); never from the public internet.
        .merge(allternit_api::channel_teams_app::teams_app_router())
        // Discord shared-app envelopes: cloud-api checks Discord's signature,
        // then signs the relay with the device token (RelayedAuth verifies).
        .merge(allternit_api::channel_discord_app::discord_app_router())
        // Inbound texts: cloud-api checks the carrier's signature, STOP/HELP and
        // consent, then relays its envelope signed with the device token.
        .merge(allternit_api::channel_phone::sms_relay_router())
        // MCP Events from a user's connected apps: cloud-api verified the Standard Webhooks
        // signature, queued the event and relays it here signed with the device token.
        .merge(allternit_api::mcp_events_client::delivery_router(allternit_api::relay_auth::process_secret()))
        // Public MCP edge: cloud-api verifies the OAuth token, then relays the
        // JSON-RPC call here signed with the device token (RelayedAuth verifies).
        .merge(allternit_api::mcp_edge_relay::mcp_edge_router())
        .merge(allternit_api::a2a_routes::a2a_edge_router())
        // Relayed phone calls: cloud-api signs each request with the runtime's
        // device token; `RelayedVoiceAuth` verifies it per handler (no Clerk session).
        .merge(allternit_api::voice_calls::voice_calls_router())
        // Platform API hosted agents: cloud-api relays agent upserts, sessions and turns for a
        // project's hosted runtime, signed with the device token (RelayedAuth verifies).
        .merge(allternit_api::platform_agents::platform_agents_router())
        .merge(allternit_api::platform_twin::platform_twin_router())
        // Live desktop for a cloud computer: the browser's ws is tunnelled here
        // by cloud-api's relay; the viewer token (signed with the per-runtime
        // relay key) is the credential, no Clerk session on this hop.
        .merge(allternit_api::runtime_viewer::runtime_viewer_router())
        // Cloud pushes `phone.numbers.changed` here (signed with the device token); triggers a number pull.
        .merge(allternit_api::phone_sync::phone_sync_router())
        // Photon.codes inbound-message webhook is also server-to-server and
        // carries no Clerk session; route it to the recipient bot's inbox.
        .merge(allternit_bus_webhook_router())
        // mailflare inbound-email webhook is likewise server-to-server; it is
        // HMAC-verified per handler (ALLTERNIT_MAILFLARE_WEBHOOK_SECRET).
        .merge(allternit_api::agent_email_routes::agent_email_webhook_router())
        // OAuth provider redirect targets — the browser arrives from the
        // provider's consent screen with no Clerk JWT, so these must be
        // public: the curated-3 loopback callback (moved out of the protected
        // router) and the open-connector sidecar's `/oauth/callback` proxy.
        .merge(allternit_api::connector_routes::connector_public_router())
        // Per-user MCP proxy for gizzi's chat turns: authenticated by its own
        // short-lived HMAC token in the handler, not by Clerk.
        .merge(allternit_api::mcp_user_proxy::mcp_user_proxy_router())
        // MCP connector OAuth redirect target: no Clerk JWT on the browser
        // redirect; the single-use OAuth `state` identifies the session.
        .merge(allternit_api::mcp_routes::mcp_oauth_public_router())
        // Internal-only: the ACU (computer-use) Python gateway has no Clerk
        // session, so these are gated by internal_auth::require_internal_token
        // per-handler instead of the Clerk auth_middleware layer above.
        .merge(allternit_api::internal_routes::internal_router())
        // Org relay tier (artifacts-api.md §6): inbound artifact bundles from
        // peer gateways carry the internal service token, not a Clerk JWT —
        // the inbox handler gates itself per-handler, same as internal_routes.
        .merge(allternit_api::content_artifact_relay::content_artifact_relay_inbox_router())
        // Allternit Meetings in-call turns (/api/v1/meeting-turns/*): the pod's runner
        // has no Clerk session; each handler checks the internal service token.
        .merge(allternit_api::meeting_turn_stream::meeting_turns_router())
        // Allternit Meetings bot on this runtime: cloud-api relays status/start/stop
        // (/webhooks/meeting-bot/*) signed with the device token (RelayedAuth verifies).
        .merge(allternit_api::meeting_bot_host::meeting_bot_host_router(data_dir.clone(), app_config.api_port()))
        // Desktop Cloud host self-registration from bootstrap cloud-init.
        .merge(allternit_api::desktop_host_admin::public_router())
        // Runtime registry (GET /api/v1/runtimes): public; owner auth, checked
        // in the handler, adds `installed`.
        .merge(allternit_api::cli_catalog::runtimes_public_router())
        // Picker catalog (GET /api/v1/picker-catalog): public; owner auth,
        // checked in the handler, adds `installed` / `signedIn`.
        .merge(allternit_api::picker_catalog::public_router())
        // Private Fabric node daemon enrollment and heartbeat.
        .merge(allternit_api::fabric_node_routes::public_router())
        // Brain git smart-HTTP: git clients carry no Clerk JWT — they use
        // `allternit_git_` tokens (Basic password or Bearer), verified
        // per-handler by brain_routes and scoped to these routes only. The
        // management/read brain API stays on the protected router above.
        // Nested under /api/v1 so clone URLs issued by POST /api/v1/brains
        // resolve here.
        .nest("/api/v1", brain_git_router())
        // Public embeddable computer viewer (Phase 5): the embed token IS the
        // credential (HMAC, computer-bound, expiring, read-only) — no Clerk
        // session exists for an iframe visitor. Mounted before the platform
        // `/` fallback below. frame-ancestors allowlist via
        // ALLTERNIT_EMBED_FRAME_ANCESTORS (default "*", v1 self-host).
        .merge(allternit_api::computer_embed::public_router())
        // Public VNC desktop stream (Phase 5): like the embed viewer page,
        // the HMAC computer token IS the credential — purpose "embed" tokens
        // are minted for anonymous iframe viewers with no Clerk session, and
        // purpose "vnc" tokens verify the same way (session, when present,
        // must match the token's user — see `validate_vnc_ws_request`).
        // Mounted here, OUTSIDE the auth middleware; only `/:id/vnc` and
        // `/:id/stream` (same token, embed refused) are exposed.
        .nest(
            "/ws/computers",
            allternit_api::computer_ws::computer_vnc_public_router(),
        )
        // Phones 2.0: public phone-stream route (like the computer VNC
        // route) — the HMAC phone-stream token IS the credential; the route
        // is mounted OUTSIDE the auth middleware.
        .nest(
            "/ws/phones",
            allternit_api::phone_ws::phone_stream_public_router(),
        )
        // Cross-machine bot peer fabric (BOT_TEAMMATES_SPEC Phase 3): mounts
        // on the public router because inbound peer traffic carries a peer
        // key, not a Clerk JWT — every handler self-gates (desktop token /
        // Clerk JWT / registered peer key; fabric endpoints peer-key only).
        .nest("/api", allternit_api::remote_peers::remote_peers_router());

    // Fabric Model Gateway: OpenAI-shaped /v1 model catalog and the unified
    // /v1/responses endpoint. It is authenticated with the standard Clerk/
    // access-token middleware, then merged before the Gizzi LLM gateway so
    // the Fabric catalog owns /v1/models while /v1/chat/completions falls
    // through to the existing gateway.
    public = public.merge(
        allternit_api::fabric_model_routes::router().layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        )),
    );

    // LLM gateway: the OpenAI-compatible /v1 surface (chat completions,
    // models). It carries its own virtual-key middleware chain (llm_key auth
    // → rate limit → budget pre-check), so it mounts on the public router —
    // do NOT put it behind the Clerk auth middleware.
    public = public.nest(
        "/v1",
        allternit_api::llm_gateway::llm_gateway_router(state.clone()),
    );

    // Mount the offline platform UI at `/` when a static export is available.
    // This is intentionally last among the explicit public routes so that
    // `/health`, `/api`, `/status` and webhooks are served by their own routers.
    // Unknown paths fall back to `index.html` for SPA client-side routing.
    // When no static export is present, keep the 501 "not implemented" fallback.
    if let Some(service) = platform_service() {
        public = public.nest_service("/", service);
    } else {
        public = public.merge(fallback_router());
    }

    // Combine protected + public; terminal routes (501 on Windows, no pane
    // engine socket there) must be nested before `with_state`. They carry
    // their own auth_middleware layer (terminal_routes::terminal_router):
    // nested here, outside `protected`, they would otherwise be open to
    // anyone who can reach the listener.
    let combined = protected.merge(public);
    let combined = combined.nest("/terminal", terminal_router(state.clone()));
    let mut app = combined.with_state(state.clone());
    // Automation Tasks routines with execution_domain = 'local' run here.
    allternit_api::drive_mounts::spawn(state.clone());
    allternit_api::routine_local_scheduler::spawn(state.clone());
    allternit_api::netops::spawn(state.clone());
    allternit_api::room_delivery::spawn(state.clone());
    // gizzi enforces bots' spend limits; bring its copy up to date (P8.1).
    allternit_api::spend_limits::spawn_sync(state.clone());
    // Bots' saved memory is tidied weekly on their own model (P7.4).
    allternit_api::memory_curation::spawn_weekly(state.clone());
    allternit_api::factory_approvals::spawn_sync(state.clone());
    // The cowork queue folds into Factory nodes once per database (F9).
    // ALLTERNIT_FACTORY_COWORK_FOLD=off defers it (then edits fold rows one
    // at a time); `allternit-api cowork-fold --dry-run` previews it.
    if std::env::var("ALLTERNIT_FACTORY_COWORK_FOLD").as_deref() == Ok("off") {
        info!("cowork fold: deferred (ALLTERNIT_FACTORY_COWORK_FOLD=off)");
    } else {
        let fold_state = state.clone();
        tokio::spawn(async move {
            match allternit_api::cowork_nodes::fold_once(&fold_state).await {
                Ok(Some(r)) if r.skipped.is_empty() => info!(
                    "cowork fold: {} tasks and {} queue items became nodes ({} already nodes, {} tasks and {} queue rows kept as history)",
                    r.tasks_folded, r.queue_folded, r.tasks_already_nodes, r.tasks_kept_as_history, r.queue_kept_as_history
                ),
                Ok(Some(r)) => tracing::warn!(
                    "cowork fold: {} tasks and {} queue items became nodes; {} rows couldn't be folded: {:?}",
                    r.tasks_folded, r.queue_folded, r.skipped.len(), r.skipped
                ),
                Ok(None) => {}
                Err(e) => tracing::error!("cowork fold failed (rows stay readable and fold when edited): {e:#}"),
            }
        });
    }
    // Canonical memory: merge duplicates (S1 RELATION shadow) + soft decay (WP-M1d).
    allternit_api::memory_consolidation::spawn(state.clone());
    // Memory Drive nightly Dream (one commit + report per drive per night).
    allternit_api::memory_dream::spawn(state.clone());
    // Allternit Sleep (step 5.1): runs queued sleep units as cycles. For users
    // with the `orchestrator` stage on, the three clocks above only queue naps.
    allternit_api::sleep::cycle::spawn(state.clone());
    allternit_api::memory_capture::spawn(state.db.clone());
    // Memory Drive: read saved memories and new chats from the person's own
    // assistant logins on their Sessions computer (read-only, every 6 h).
    allternit_api::vendor_memory::spawn(state.clone());
    allternit_api::ledger::spawn(state.db.clone());
    // Ready for you: "Prepare things for me" scans the owner's connected apps (G1 caps).
    allternit_api::ready_scan::spawn(state.clone());

    // Mount cowork scheduler routes if scheduler is active. These routes
    // create/update/delete schedules and self-gate nothing, so they must be
    // authenticated like the background router below. The scheduler router
    // carries its own state (ApiState), which auth_middleware does not use,
    // so the layer is a from_fn closure invoking auth_middleware rather than
    // from_fn_with_state (which would force a state-type match).
    if let Some(sstate) = scheduler_state {
        let scheduler_auth_state = state.clone();
        app = app.nest(
            "/cowork/scheduler",
            allternit_cowork_scheduler::api::api_router(sstate).layer(
                axum::middleware::from_fn(
                    move |request: axum::extract::Request, next: axum::middleware::Next| {
                        let state = scheduler_auth_state.clone();
                        async move {
                            auth_middleware(axum::extract::State(state), request, next).await
                        }
                    },
                ),
            ),
        );
    }

    // Mount cowork background service routes if service is active. These
    // routes (including the settings-mutating PUT) must be authenticated:
    // wrap them with the same Clerk auth_middleware used elsewhere (e.g. the
    // fabric model router below) instead of merging them unprotected.
    if let Some(bstate) = bg_state {
        app = app.merge(
            background_router(Arc::new(bstate)).layer(axum::middleware::from_fn_with_state(
                state.clone(),
                auth_middleware,
            )),
        );
    }

    // Apply the CORS policy (see allternit_api::cors for the matrix). The
    // gate rejects cross-origin requests from origins outside the allowlist
    // with 403 and runs OUTSIDE the CORS layer — the layer would otherwise
    // answer OPTIONS preflights itself before the gate sees them. Allowed
    // requests pass through to the layer, which decorates responses with the
    // correct preflight and Vary headers. Credentials stay enabled because
    // the local UIs use `credentials: 'include'`.
    let app = if app_config.local_dev_bypass() {
        // Dev-bypass mode keeps the legacy permissive mirror-any-origin
        // behavior; no gate is installed.
        info!("CORS: local dev bypass — mirroring any request Origin (no origin gate)");
        app.layer(allternit_api::cors::cors_layer_from_config(&app_config))
    } else {
        // Resolve the allowlist once so the layer and the gate agree and any
        // malformed ALLTERNIT_ALLOWED_ORIGINS entries are warned about once.
        let origins = app_config.cors_origins();
        info!(
            "CORS: effective origin allowlist ({}): {}",
            origins.len(),
            origins
                .iter()
                .map(|o| o.to_str().unwrap_or("<non-ascii>"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        app.layer(allternit_api::cors::cors_layer(false, origins.clone()))
            .layer(axum::middleware::from_fn_with_state(
                allternit_api::cors::CorsGateState::new(origins),
                allternit_api::cors::origin_gate,
            ))
    };

    // Record request metrics for all non-preflight requests
    let app = app.layer(axum::middleware::from_fn(
        allternit_api::metrics::metrics_middleware,
    ));

    // Start server — port from env; production owners pin 8013 explicitly,
    // unset defaults to the dev port (18013) so ad-hoc builds never squat :8013.
    let port = app_config.api_port();
    allternit_api::factory_proxy::set_self_base(format!("http://127.0.0.1:{port}"));
    let port_source = match std::env::var("ALLTERNIT_API_PORT") {
        Ok(value) if value.parse::<u16>().is_ok() => format!("env ALLTERNIT_API_PORT={value}"),
        _ => "default (dev 18013 — production owners must pin ALLTERNIT_API_PORT=8013)".to_string(),
    };
    let webhook_receiver_port = app_config.webhook_receiver_port();
    // Data-plane listener: skipped entirely for ALLTERNIT_ROLE=control — a
    // control-only process never binds the main port.
    let listener = if admin_plane.role.serves_data_plane() {
        let bind_addr = std::net::SocketAddr::new(app_config.api_host(), port);
        let listener = tokio::net::TcpListener::bind(bind_addr)
            .await
            .unwrap_or_else(|e| panic!("failed to bind data-plane listener at {bind_addr}: {e}"));
        info!("Server listening on {} ({})", listener.local_addr().unwrap(), port_source);
        info!("Webhook receiver port configured to {}", webhook_receiver_port);
        info!("API Documentation:");
        info!("  - Health:         GET /health");
        info!("  - Status:         GET /status");
        info!("  - Chat:           POST /api/agent-chat");
        info!("  - Agents:         GET|POST /api/v1/agents");
        info!("  - Workspaces:     GET|POST /api/workspaces");
        info!("  - Memory:         GET|POST /api/v1/memory");
        info!("  - Files:          GET|POST /api/v1/files");
        info!("  - Inbox:          GET|POST /api/v1/inbox");
        info!("  - Visualization:  GET /viz/*");
        info!("  - Sandbox:        POST /sandbox/*");
        info!("  - VM Sessions:    POST|GET|DELETE /vm-session/*");
        info!("  - Factory core:   GET|POST /api/factory/{{mail,peers,steer,ledger,plan,…}}");
        info!("  - Event Stream:   WS /stream/ws/*");
        #[cfg(unix)]
        info!("  - Terminal:       POST /terminal/*");
        info!("  - Webhooks:       POST /webhooks/clerk/*");
        info!("  - LLM Gateway:    POST /v1/chat/completions, GET /v1/models (Bearer ak-...)");
        info!("  - Shares:         GET|POST /shares (live-link gates on loopback)");
        Some(listener)
    } else {
        info!("ALLTERNIT_ROLE=control: data-plane listener disabled (no /v1 proxy, main port not bound)");
        None
    };

    // This Mac's screen for the person's own mesh, if Desktop asked for it.
    if listener.is_some() {
        allternit_api::computer_ws::direct::start(state.clone(), shutdown_tx.subscribe()).await;
    }

    // Admin-plane listener (P2.12): the gateway control plane
    // (/api/v1/gateway/* + /health) on its own socket. Served when
    // ALLTERNIT_ADMIN_LISTEN_ADDR is set (for a control-serving role) or
    // role=control (which defaults the addr). Runs as a background task; the
    // broadcast shutdown drains it alongside the other loops.
    if let Some(addr) = admin_plane.admin_listen_addr {
        let admin_app = allternit_api::control_plane::gateway_admin_plane_app(state.clone());
        let admin_listener = tokio::net::TcpListener::bind(addr)
            .await
            .unwrap_or_else(|e| panic!("failed to bind admin-plane listener at {addr}: {e}"));
        info!(
            "Admin-plane listener on {} (Clerk-protected /api/v1/gateway/* + /health)",
            admin_listener.local_addr().unwrap()
        );
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            // Connect info: auth_middleware decides "local" from the TCP peer.
            axum::serve(
                admin_listener,
                admin_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.recv().await;
                })
                .await
                .expect("Admin-plane server failed");
            info!("Admin-plane server stopped");
        });
    }

    // Re-index Open Design skills on SIGHUP in production without restarting.
    // (Unix-only; Windows has no SIGHUP.)
    #[cfg(unix)]
    {
        let cache = Arc::clone(&state).design_skill_cache.clone();
        let mut shutdown_rx = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut sig = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())
                .expect("SIGHUP handler");
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    _ = sig.recv() => {
                        info!("SIGHUP received, re-indexing Open Design skills");
                        cache.refresh(None).await;
                    }
                }
            }
        });
    }

    // Graceful shutdown: SIGTERM/SIGINT notifies the background loops above via
    // the broadcast immediately, then gives in-flight HTTP requests a bounded
    // drain window before the server stops. Same pattern as
    // allternit-cloud-api's `start_server` (oneshot + `with_graceful_shutdown`).
    // Windows has no SIGTERM/SIGINT delivery to services, so it listens for
    // Ctrl+C / CTRL_CLOSE_EVENT instead (console ctrl handler).
    const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
    const FORCE_EXIT_AFTER_DRAIN: Duration = Duration::from_secs(5);
    let (server_shutdown_tx, server_shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("Failed to create SIGTERM handler");
            let mut sigint =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                    .expect("Failed to create SIGINT handler");

            tokio::select! {
                _ = sigterm.recv() => info!("Received SIGTERM, shutting down gracefully..."),
                _ = sigint.recv() => info!("Received SIGINT, shutting down gracefully..."),
            }
        }

        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            info!("Received Ctrl+C, shutting down gracefully...");
        }

        // Stop the background loops first, then let in-flight requests finish.
        let _ = shutdown_tx.send(());
        // Meetings bot runners live in their own process groups; stop them
        // (and the PulseAudio the host started) before the process exits.
        allternit_api::meeting_bot_host::shutdown().await;
        // Runtime web apps (POST /api/v1/runtimes/:id/live) run in their own
        // process groups too: SIGTERM, SIGKILL after 3 s.
        allternit_api::runtime_live::shutdown().await;
        // Files drive: SIGTERM is the sleep notice (a cloud computer being
        // stopped, Desktop quitting). Leave the asleep snapshot current so the
        // computer still lists while it sleeps. Bounded to a few seconds.
        allternit_api::files_v2::before_sleep().await;
        tokio::time::sleep(DRAIN_TIMEOUT).await;
        let _ = server_shutdown_tx.send(());
        // Graceful shutdown waits for every open connection, and the UI's
        // event streams never close on their own, so the process would
        // linger with no listener and the desktop could not respawn it.
        tokio::time::sleep(FORCE_EXIT_AFTER_DRAIN).await;
        warn!("Open connections outlived the drain; exiting");
        std::process::exit(0);
    });

    match listener {
        Some(listener) => {
            // Automation runs a restart cut off are picked up here: after the
            // port is ours (a second process that can't bind must not take
            // runs from the live one) and before the first request.
            flow_engine.start();
            // Right after, so an answer given while this computer was off is used before a
            // question can run out (the engine waits a moment for it).
            allternit_api::flow::sync::spawn(flow_engine.clone());
            allternit_api::flow::starts::spawn(flow_engine.clone());
            // Peer addresses let the rate limiter tell the desktop's own
            // loopback UI apart from LAN/public callers (when bound to 0.0.0.0),
            // and auth_middleware's self-hosted/local-dev fallback requires a
            // loopback peer. Without connect info no request is local.
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
                .with_graceful_shutdown(async {
                    let _ = server_shutdown_rx.await;
                })
                .await
                .expect("Server failed");
        }
        None => {
            // Control-plane-only role: the admin-plane listener above is the
            // process's whole HTTP surface (spawned as a task); the main
            // future just waits out the shutdown drain.
            drop(app);
            let _ = server_shutdown_rx.await;
        }
    }
    info!("Server stopped");
}

/// Initialize the cowork background service (autonomous loop) backed by SQLite.
async fn initialize_cowork_background(
    data_dir: &std::path::Path,
) -> (
    Option<allternit_api::cowork::background_service::BackgroundServiceHandle>,
    Option<CoworkBgState>,
) {
    let db_path = data_dir.join("cowork-background.db");
    match CoworkBackgroundService::new(&db_path) {
        Ok(svc) => {
            let handle = svc.handle();
            let shared = Arc::new(svc);
            CoworkBackgroundService::start(shared);
            info!(
                "Cowork background service started (db: {})",
                db_path.display()
            );
            let bg_state = CoworkBgState {
                handle: handle.clone(),
            };
            (Some(handle), Some(bg_state))
        }
        Err(e) => {
            tracing::warn!("Cowork background service init failed: {e}");
            (None, None)
        }
    }
}

/// Initialize the cowork runtime run manager backed by Factory DAGs/WIHs.
///
/// `store_path` points at the canonical SQLite store; when present the
/// RunManager runs the A:// lease-expiry sweeper against it (lock 1/3).
async fn initialize_cowork_run_manager(
    data_dir: &std::path::Path,
    rails: allternit_api::rails::RailsState,
    app_config: &allternit_api::config::AppConfig,
    store_path: Option<std::path::PathBuf>,
) -> Option<Arc<RunManager>> {
    let runtime_dir = data_dir.join("cowork-runtime");
    if let Err(e) = std::fs::create_dir_all(&runtime_dir) {
        warn!("Failed to create cowork-runtime directory: {e}");
        return None;
    }
    let rails_url = app_config.rails_url();
    let workspace_id = app_config.rails_workspace_id();

    let lease_duration_secs = std::env::var("ALLTERNIT_FABRIC_TRANSPORT_LEASE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let lease_sweep_interval_secs = std::env::var("ALLTERNIT_FABRIC_TRANSPORT_SWEEP_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);

    let config = RunManagerConfig {
        data_dir: runtime_dir,
        rails_base_url: rails_url,
        attachment_timeout_secs: 300,
        lease_duration_secs,
        max_checkpoint_age_hours: 24,
        store_path,
        lease_sweep_interval_secs,
    };

    let rails_client = create_local_rails_client(rails, workspace_id);

    match RunManager::new(config, rails_client).await {
        Ok((manager, _event_tx)) => {
            info!("Cowork run manager initialized");
            Some(Arc::new(manager))
        }
        Err(e) => {
            warn!("Cowork run manager init failed: {e}");
            None
        }
    }
}

/// Load previously persisted cowork runs from SQLite into the runtime manager.
async fn load_persisted_cowork_runs(db: &allternit_api::db::DbHandle, manager: &Arc<RunManager>) {
    let conn = match db.connect() {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to connect to DB to load cowork runs: {e}");
            return;
        }
    };

    let mut stmt = match conn.prepare(
        "SELECT id, tenant_id, workspace_id, initiator, mode, state, entrypoint, dag_id,
                current_job_id, current_checkpoint_id, policy_profile, created_at, updated_at, completed_at
         FROM cowork_runs"
    ) {
        Ok(s) => s,
        Err(e) => {
            warn!("Failed to prepare cowork runs load query: {e}");
            return;
        }
    };

    let rows = match stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, Option<String>>(8)?,
            row.get::<_, Option<String>>(9)?,
            row.get::<_, String>(10)?,
            row.get::<_, String>(11)?,
            row.get::<_, String>(12)?,
            row.get::<_, Option<String>>(13)?,
        ))
    }) {
        Ok(iter) => iter.filter_map(|r| r.ok()).collect::<Vec<_>>(),
        Err(e) => {
            warn!("Failed to load persisted cowork runs: {e}");
            return;
        }
    };

    for (
        id,
        tenant_id,
        workspace_id,
        initiator,
        mode_str,
        state_str,
        entrypoint,
        dag_id,
        current_job_id,
        current_checkpoint_id,
        policy_profile,
        created_at,
        updated_at,
        completed_at,
    ) in rows
    {
        let run_id = match uuid::Uuid::parse_str(&id) {
            Ok(u) => RunId(u),
            Err(_) => continue,
        };
        let mode = mode_str.parse::<RunMode>().unwrap_or(RunMode::Cowork);
        let state = state_str.parse::<RunState>().unwrap_or(RunState::Created);
        let current_job_id = current_job_id.and_then(|s| uuid::Uuid::parse_str(&s).ok().map(JobId));
        let created_at = chrono::DateTime::parse_from_rfc3339(&created_at)
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let updated_at = chrono::DateTime::parse_from_rfc3339(&updated_at)
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let completed_at = completed_at.and_then(|s| {
            chrono::DateTime::parse_from_rfc3339(&s)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .ok()
        });

        let run = CoworkRun {
            id: run_id,
            tenant_id,
            workspace_id,
            initiator,
            mode,
            state,
            entrypoint,
            dag_id,
            current_job_id,
            current_checkpoint_id,
            policy_profile,
            created_at,
            updated_at,
            completed_at,
        };

        if let Err(e) = manager.load_run(run).await {
            warn!("Failed to load run {id} into run manager: {e}");
        }
    }

    info!("Loaded persisted cowork runs into run manager");
}

/// Expire leases that died while the server was down (§8.20). Server clock is
/// authoritative: any lease whose `lease_expires_at` is in the past gets the
/// same requeue/dead-letter recovery policy the sweeper applies at runtime.
async fn expire_downtime_leases(db: &allternit_api::db::DbHandle) {
    let path = db.path().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let mut conn = allternit_cowork_runtime::sqlite_store::open_store(&path)?;
        let actions = allternit_cowork_runtime::sqlite_store::expire_leases(
            &mut conn,
            chrono::Utc::now(),
        )?;
        let expired_approvals = allternit_cowork_runtime::sqlite_store::expire_approvals(
            &mut conn,
            chrono::Utc::now(),
        )?;
        Ok::<_, allternit_cowork_runtime::TransportError>((actions, expired_approvals))
    })
    .await;

    match result {
        Ok(Ok((actions, expired_approvals))) => {
            for approval_id in expired_approvals {
                info!(approval_id = %approval_id, "Downtime approval expiry applied at boot");
            }
            for action in actions {
                info!(
                    job_id = %action.job_id,
                    lease_generation = action.lease_generation,
                    outcome = %action.outcome,
                    "Downtime lease expiry applied at boot"
                );
            }
        }
        Ok(Err(e)) => warn!("Downtime lease expiry failed at boot: {e}"),
        Err(e) => warn!("Downtime lease expiry task failed at boot: {e}"),
    }
}

/// Load previously persisted cowork jobs (all states — queued and leased) from
/// SQLite into the runtime manager, so work present before a restart remains
/// visible to fabric transport and the in-memory mirror.
async fn load_persisted_cowork_jobs(db: &allternit_api::db::DbHandle, manager: &Arc<RunManager>) {
    let conn = match db.connect() {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to connect to DB to load cowork jobs: {e}");
            return;
        }
    };

    let mut stmt = match conn.prepare(
        "SELECT id, run_id, dag_node_id, job_type, priority, state, lease_owner,
                lease_id, lease_generation, required_capabilities,
                retry_count, max_retries, timeout_sec, payload,
                created_at, updated_at, started_at, completed_at, lease_expires_at
         FROM cowork_jobs"
    ) {
        Ok(s) => s,
        Err(e) => {
            warn!("Failed to prepare cowork jobs load query: {e}");
            return;
        }
    };

    let rows = match stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i32>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, String>(9)?,
            row.get::<_, i32>(10)?,
            row.get::<_, i32>(11)?,
            row.get::<_, i32>(12)?,
            row.get::<_, String>(13)?,
            row.get::<_, String>(14)?,
            row.get::<_, String>(15)?,
            row.get::<_, Option<String>>(16)?,
            row.get::<_, Option<String>>(17)?,
            row.get::<_, Option<String>>(18)?,
        ))
    }) {
        Ok(iter) => iter.filter_map(|r| r.ok()).collect::<Vec<_>>(),
        Err(e) => {
            warn!("Failed to load persisted cowork jobs: {e}");
            return;
        }
    };

    for (
        id,
        run_id,
        dag_node_id,
        job_type,
        priority,
        state_str,
        lease_owner,
        lease_id,
        lease_generation,
        required_capabilities,
        retry_count,
        max_retries,
        timeout_sec,
        payload,
        created_at,
        updated_at,
        started_at,
        completed_at,
        lease_expires_at,
    ) in rows
    {
        let Ok(job_uuid) = uuid::Uuid::parse_str(&id) else { continue };
        let Ok(run_uuid) = uuid::Uuid::parse_str(&run_id) else { continue };
        let parse = |s: &str| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .unwrap_or_else(|_| chrono::Utc::now())
        };
        let job = CoworkJob {
            id: JobId(job_uuid),
            run_id: RunId(run_uuid),
            dag_node_id,
            job_type,
            priority,
            state: state_str.parse().unwrap_or(JobState::Queued),
            lease_owner,
            lease_id,
            lease_generation,
            required_capabilities: serde_json::from_str(&required_capabilities)
                .unwrap_or_default(),
            lease_expires_at: lease_expires_at.as_deref().map(|s| parse(s)),
            retry_count,
            max_retries,
            timeout_sec,
            payload: serde_json::from_str(&payload).unwrap_or(serde_json::json!({})),
            created_at: parse(&created_at),
            updated_at: parse(&updated_at),
            started_at: started_at.as_deref().map(|s| parse(s)),
            completed_at: completed_at.as_deref().map(|s| parse(s)),
        };

        if let Err(e) = manager.load_job(job).await {
            warn!("Failed to load job {id} into run manager: {e}");
        }
    }

    info!("Loaded persisted cowork jobs into run manager");
}

/// Spawn the deterministic Al orchestrator tick loop (A-T3). No model
/// involvement: delegation targets come from cowork_delegation_rules.
///
/// Store-direct children created by a delegation are mirrored into the
/// in-memory RunManager (via `manager`, when available) so the REST run
/// surface lists/jobs them exactly like route-created runs — the tick is the
/// only creator of runs outside the routes, and without this mirror its
/// children were invisible there (404 on job creation).
fn spawn_al_orchestrator(
    db: allternit_api::db::DbHandle,
    manager: Option<std::sync::Arc<allternit_cowork_runtime::RunManager>>,
) {
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            interval.tick().await;
            let result = tokio::task::spawn_blocking({
                let db = db.clone();
                move || {
                    let mut conn =
                        allternit_cowork_runtime::sqlite_store::open_store(db.path())?;
                    let delegated =
                        allternit_cowork_runtime::sqlite_store::orchestrate_pending_intents(
                            &mut conn,
                        )?;
                    let recorded =
                        allternit_cowork_runtime::sqlite_store::record_orchestration_results(
                            &mut conn,
                        )?;
                    Ok::<_, allternit_cowork_runtime::TransportError>((
                        delegated,
                        recorded,
                    ))
                }
            })
            .await;
            match result {
                Ok(Ok((delegated, recorded))) => {
                    for a in delegated.iter().chain(recorded.iter()) {
                        info!(
                            intent_id = %a.intent_id,
                            outcome = %a.outcome,
                            detail = %a.detail,
                            "Al orchestration: {}",
                            if a.child_run_id.is_some() { "delegation" } else { "result recorded" }
                        );
                    }
                    // Mirror store-direct child runs (and parents being
                    // updated) into the in-memory manager so the REST run
                    // surface sees them. Best-effort: a mirror failure must
                    // never break the tick.
                    if let Some(manager) = manager.as_ref() {
                        for run_id in delegated
                            .iter()
                            .filter_map(|a| a.child_run_id.as_deref())
                            .chain(recorded.iter().map(|a| a.parent_run_id.as_str()))
                        {
                            let mirrored = tokio::task::spawn_blocking({
                                let db = db.clone();
                                let run_id = run_id.to_string();
                                move || {
                                    let conn = allternit_cowork_runtime::sqlite_store::open_store(
                                        db.path(),
                                    )?;
                                    allternit_cowork_runtime::sqlite_store::load_run_record(
                                        &conn, &run_id,
                                    )
                                }
                            })
                            .await;
                            match mirrored {
                                Ok(Ok(Some(run))) => {
                                    if let Err(e) = manager.load_run(run).await {
                                        warn!("Al orchestrator manager mirror failed: {e}");
                                    }
                                }
                                Ok(Ok(None)) => {}
                                Ok(Err(e)) => warn!("Al orchestrator mirror load failed: {e}"),
                                Err(e) => warn!("Al orchestrator mirror task failed: {e}"),
                            }
                        }
                    }
                }
                Ok(Err(e)) => warn!("Al orchestrator tick failed: {e}"),
                Err(e) => warn!("Al orchestrator task failed: {e}"),
            }
        }
    });
}

/// Mint default Al/Gizzi principals for every known workspace (idempotent;
/// never rotates existing credentials).
async fn seed_default_principals(db: &allternit_api::db::DbHandle) {
    let result = tokio::task::spawn_blocking({
        let db = db.clone();
        move || {
            let mut conn = allternit_cowork_runtime::sqlite_store::open_store(db.path())?;
            allternit_cowork_runtime::sqlite_store::seed_default_principals(&mut conn)
        }
    })
    .await;
    match result {
        Ok(Ok(ids)) => {
            if !ids.is_empty() {
                info!(count = ids.len(), "Seeded default Al/Gizzi principals");
            }
        }
        Ok(Err(e)) => warn!("Default principal seeding failed: {e}"),
        Err(e) => warn!("Default principal seeding task failed: {e}"),
    }
}

/// Initialize the cowork task scheduler backed by SQLite.
async fn initialize_cowork_scheduler(
    data_dir: &std::path::Path,
    api_port: u16,
) -> Option<Arc<RwLock<Scheduler>>> {
    let db_path = data_dir.join("cowork-schedules.db");
    let api_url = format!("http://localhost:{}", api_port);

    match Scheduler::new(&db_path, api_url).await {
        Ok(scheduler) => {
            let shared = Arc::new(RwLock::new(scheduler));
            let s = shared.clone();
            if let Err(e) = s.read().await.start().await {
                tracing::warn!("Cowork scheduler start failed: {e}");
                return None;
            }
            info!("Cowork scheduler started (db: {})", db_path.display());
            Some(shared)
        }
        Err(e) => {
            tracing::warn!("Cowork scheduler init failed: {e}");
            None
        }
    }
}

/// Build a mesh VPN config from environment variables, if any are set.
fn build_mesh_config_from_env() -> Option<allternit_computer_cloud::MeshConfig> {
    let provider = std::env::var("ALLTERNIT_MESH_PROVIDER").ok()?;
    let auth_key = std::env::var("ALLTERNIT_MESH_AUTH_KEY").ok()?;
    let tags: Vec<String> = std::env::var("ALLTERNIT_MESH_TAGS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    match provider.as_str() {
        "tailscale" => Some(allternit_computer_cloud::MeshConfig::Tailscale { auth_key, tags }),
        "headscale" => {
            let server_url = std::env::var("ALLTERNIT_MESH_SERVER_URL").ok()?;
            Some(allternit_computer_cloud::MeshConfig::Headscale {
                server_url,
                auth_key,
                tags,
            })
        }
        other => {
            warn!(provider = %other, "Unknown ALLTERNIT_MESH_PROVIDER value");
            None
        }
    }
}

/// Result of initializing VM drivers.
struct VmDriverSet {
    /// Driver exposed to the rest of the API through `ExecutionDriver`.
    dynamic: Option<Arc<dyn allternit_driver_interface::ExecutionDriver>>,
    /// Concrete Incus driver, kept separately so the control plane can add and
    /// remove cloud-provisioned hosts at runtime.
    incus: Option<Arc<allternit_computer_cloud::IncusDriver>>,
}

/// Initialize the appropriate VM driver for the platform
async fn initialize_vm_driver(
    app_config: &allternit_api::config::AppConfig,
) -> VmDriverSet {
    use allternit_driver_interface::ExecutionDriver;

    // Build every configured substrate driver. The heterogeneous router hides
    // Incus (Linux/Windows) and Tart (macOS) behind one ExecutionDriver handle.
    let mut incus_driver = None;
    let incus_urls: Vec<String> = std::env::var("INCUS_URLS")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| s.split(',').map(|u| u.trim().to_string()).collect())
        .or_else(|| std::env::var("INCUS_URL").ok().map(|u| vec![u]))
        .unwrap_or_default();
    if !incus_urls.is_empty() {
        let fallback_vnc_host =
            std::env::var("INCUS_VNC_HOST").unwrap_or_else(|_| "localhost".to_string());
        let mesh = build_mesh_config_from_env();
        let driver_result = if incus_urls.len() == 1 {
            allternit_computer_cloud::IncusDriver::from_url(
                incus_urls.into_iter().next().unwrap(),
                fallback_vnc_host,
            )
        } else {
            allternit_computer_cloud::IncusDriver::from_urls(&incus_urls, fallback_vnc_host)
        };
        match driver_result {
            Ok(driver) => {
                let driver = if let Some(mesh) = mesh {
                    driver.with_mesh(mesh)
                } else {
                    driver
                };
                match driver.health_check().await {
                    Ok(health) => {
                        if health.healthy {
                            info!("Incus driver initialized from INCUS_URL");
                        } else {
                            warn!("Incus health check returned unhealthy: {:?}", health);
                        }
                        driver.recover_ports().await;
                        incus_driver = Some(Arc::new(driver));
                    }
                    Err(e) => warn!("Incus health check failed: {}", e),
                }
            }
            Err(e) => warn!("Failed to initialize Incus driver: {}", e),
        }
    }

    let mut tart_driver = None;
    if std::env::var("TART_HOST_URL").is_ok()
        || std::env::var("TART_HOST_URLS").is_ok()
        || std::env::var("TART_BIN").map_or(false, |s| !s.is_empty())
    {
        let mesh = build_mesh_config_from_env();
        match allternit_computer_cloud::TartDriver::from_env() {
            Ok(driver) => {
                let driver = if let Some(mesh) = mesh {
                    driver.with_mesh(mesh)
                } else {
                    driver
                };
                match driver.health_check().await {
                    Ok(health) => {
                        if health.healthy {
                            info!("Tart driver initialized");
                        } else {
                            warn!("Tart health check returned unhealthy: {:?}", health);
                        }
                        tart_driver = Some(Arc::new(driver));
                    }
                    Err(e) => warn!("Tart health check failed: {}", e),
                }
            }
            Err(e) => warn!("Failed to initialize Tart driver: {}", e),
        }
    }

    if incus_driver.is_some() || tart_driver.is_some() {
        let router = allternit_computer_cloud::SubstrateRouter::new(incus_driver.clone(), tart_driver);
        if router.has_any_driver() {
            info!("Substrate router initialized");
            return VmDriverSet {
                dynamic: Some(Arc::new(router)),
                incus: incus_driver,
            };
        }
    }

    // Get packaged VM directory from desktop app (if available)
    let vm_dir = app_config.vm_dir().map(|p| p.to_string_lossy().to_string());
    if let Some(ref dir) = vm_dir {
        info!("Using packaged VM directory: {}", dir);
    }

    #[cfg(target_os = "linux")]
    {
        use allternit_firecracker_driver::{FirecrackerConfig, FirecrackerDriver};

        let mut config = FirecrackerConfig::default();

        // Use packaged VM directory if available
        if let Some(dir) = vm_dir {
            config.vm_root_dir = std::path::PathBuf::from(dir);
        }

        match FirecrackerDriver::new(config).await {
            Ok(driver) => {
                info!("Firecracker driver initialized");
                return VmDriverSet {
                    dynamic: Some(Arc::new(driver)),
                    incus: None,
                };
            }
            Err(e) => {
                warn!("Failed to initialize Firecracker driver: {}", e);
                info!("Running without VM execution (visualization only)");
                return VmDriverSet {
                    dynamic: None,
                    incus: None,
                };
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        use allternit_apple_vf_driver::{AppleVFConfig, AppleVFDriver};

        let mut config = AppleVFConfig::default();

        // Use packaged VM directory if available
        if let Some(dir) = vm_dir {
            config.vm_storage_dir = std::path::PathBuf::from(&dir).join("vms");
            config.images_dir = std::path::PathBuf::from(&dir).join("images");
        }

        // Detect lume binary next to current executable
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                let lume_path = exe_dir.join("lume");
                if lume_path.exists() {
                    info!("Found Lume binary at: {}", lume_path.display());
                    config = config.with_lume_bin(lume_path);
                }
            }
        }

        match AppleVFDriver::with_config(config) {
            Ok(driver) => {
                info!("Apple VF driver initialized (powered by Lume)");
                return VmDriverSet {
                    dynamic: Some(Arc::new(driver)),
                    incus: None,
                };
            }
            Err(e) => {
                warn!("Failed to initialize Apple VF driver: {}", e);
                info!("Running without VM execution (visualization only)");
                return VmDriverSet {
                    dynamic: None,
                    incus: None,
                };
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        info!("VM execution not supported on this platform");
        return VmDriverSet {
            dynamic: None,
            incus: None,
        };
    }
}

/// Initialize WebAuthn / passkey support when the relying-party env vars are set.
///
/// `ALLTERNIT_PASSKEY_RP_ID` is the domain suffix bound to credentials (e.g.
/// `allternit.com`). `ALLTERNIT_PASSKEY_RP_ORIGIN` is the full origin where
/// registration/authentication happens (e.g. `https://platform.allternit.com`).
/// The extension sidepanel cannot itself be an RP origin because it runs under
/// `chrome-extension://<id>`; the platform page is the primary passkey surface.
fn initialize_passkey_state(
    db: allternit_api::db::DbHandle,
) -> anyhow::Result<Option<allternit_api::passkey_routes::PasskeyState>> {
    let rp_id = match std::env::var("ALLTERNIT_PASSKEY_RP_ID") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_owned(),
        _ => return Ok(None),
    };
    let rp_origin_str = match std::env::var("ALLTERNIT_PASSKEY_RP_ORIGIN") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_owned(),
        _ => return Ok(None),
    };
    let rp_origin = rp_origin_str
        .parse::<url::Url>()
        .map_err(|e| anyhow::anyhow!("invalid ALLTERNIT_PASSKEY_RP_ORIGIN: {e}"))?;
    Ok(Some(allternit_api::passkey_routes::PasskeyState::new(
        rp_id, rp_origin, db,
    )?))
}

/// Return the passkey router when passkey support is enabled, otherwise an empty router.
fn passkey_router(state: &Arc<AppState>) -> Router<Arc<AppState>> {
    match state.passkey_state.as_ref() {
        Some(passkey_state) => {
            allternit_api::passkey_routes::passkey_router(passkey_state.clone())
        }
        None => Router::new(),
    }
}
