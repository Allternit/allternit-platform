//! Account erase, run when Clerk reports `user.deleted`.
//!
//! In order: stop every charge, take back what costs money (computers, cloud
//! phones, numbers, mailboxes), delete stored objects, then erase the rows in
//! one transaction. Every step can run again: Clerk retries a failed delivery,
//! so a failed step answers non-2xx and the rows stay until the retry succeeds.
//!
//! The `users` row stays as an empty tombstone. The kept finance tables have
//! `ON DELETE CASCADE` foreign keys to it, and a late Stripe webhook still
//! writes against it. Clerk never reuses an id, and the email is cleared, so
//! signing up again starts a new account.
//!
//! [`ERASE`] and [`RETAIN`] name every table that holds a user or owner column.
//! The test below reads `migrations_pg` and fails on a table in neither list.

use sqlx::{PgPool, Row};

use crate::{
    error::ApiError,
    routes::billing_checkout::{ReqwestStripeCheckout, StripeCheckout},
    services::{
        cloud_phones::CloudPhoneService,
        r2::{ObjectStore, R2Client},
    },
    ApiState,
};

const USER: &str = "user_id = $1";
const OWNER: &str = "owner_id = $1";
const OWNER_USER: &str = "owner_user_id = $1";
const PROJECT: &str = "project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)";

/// Kept after an account is erased, with the reason. Holds no contact details:
/// see [`SCRUB`]. Only finance, dispute and audit records belong here.
pub const RETAIN: &[(&str, &str)] = &[
    ("interpret_provider_jobs", "dispatch outcomes and dedupe; private content scrubbed by Interpret erasure"),
    ("interpret_reservations", "finance: prepaid holds and refunds"),
    ("interpret_usage", "finance: aggregate usage without content"),
    ("interpret_idempotency", "dedupe: hashes and status only after erasure"),
    ("interpret_agency_sessions", "finance: which agency allowance paid for a session; ids only, no content"),
    ("users", "empty tombstone: the id only, see the module comment"),
    ("audit_log", "audit trail, contact fields cleared"),
    ("audit_logs", "audit trail, address cleared"),
    ("credit_transactions", "finance: credit ledger"),
    ("billing_entitlement_events", "finance: what a payment granted"),
    ("billing_subscriptions", "finance: subscription mirror, marked canceled"),
    ("user_billing_accounts", "finance: links the id to the Stripe customer"),
    ("billing_store_accounts", "finance: links the id to App Store / Play purchases (account token)"),
    ("billing_store_transactions", "finance: App Store / Play purchase ledger, refund reference"),
    ("billing_disputes", "finance: chargebacks and disputes"),
    ("billing_auto_topup_attempts", "finance: charge attempts"),
    ("voice_billing_periods", "finance: voice invoices, unbilled ones closed"),
    ("inference_usage", "finance: token counts and cost, no content"),
    ("platform_org_policies", "organization settings, keyed by org; the spend alert address belongs to the org"),
    ("catalog_app_releases", "immutable release audit including the publishing staff ID (migration 202)"),
    ("app_bundles", "published catalog dependencies only, owner cleared after private bundles are deleted"),
    ("artifact_versions", "versions of other people's artifacts, author cleared"),
    ("drive_google_cleanup", "pending revoke/delete queue: it must outlive the account so the worker can revoke the Google grant and delete the copies, then it deletes each row"),
];

/// `(table, condition)`, run in this order with the user id as `$1`. A table
/// that another table references without a cascade comes after that table.
pub const ERASE: &[(&str, &str)] = &[
    ("interpret_uploads", OWNER_USER),
    ("interpret_connections", USER),
    ("interpret_participants", USER),
    ("interpret_objects", OWNER_USER),
    ("interpret_turns", "actor_id = $1"),
    // Material this person showed in someone else's conversation (that whole
    // conversation is already closed by interpret::erase_user).
    ("interpret_contexts", "source_owner_id = $1"),
    // Guest invites this person made (migration 188), and the guests who joined
    // through them: guests reference invites without a cascade, so they go first.
    // Invites in this person's own sessions also cascade with interpret_sessions.
    ("interpret_guests", "invite_id IN (SELECT id FROM interpret_guest_invites WHERE created_by = $1)"),
    ("interpret_guest_invites", "created_by = $1"),
    // Human reviews of this person's own sessions (they also cascade). A review
    // they asked for or were assigned in someone else's session is scrubbed below.
    ("interpret_reviews", "session_id IN (SELECT id FROM interpret_sessions WHERE owner_user_id = $1)"),
    ("interpret_sessions", OWNER_USER),
    // Languages, consent and device profile (migration 188).
    ("interpret_profiles", USER),
    // Their agency staff record; open requests assigned to them were cancelled
    // and their audio rooms closed by interpret::erase_user before this runs.
    ("interpret_agency_staff", USER),
    // An agency this person funded (staff rows cascade). Its sessions were
    // owned by this person as payer and are erased above.
    ("interpret_agencies", "sponsor_user_id = $1"),
    // Delivery: erase a sole-owner workspace; preserve a business with another owner.
    // Events have no FK and must go explicitly before the cascading workspace delete.
    ("dl_events", "workspace_id IN (SELECT m.workspace_id FROM dl_members m WHERE m.user_id = $1 AND m.role = 'owner' AND NOT EXISTS (SELECT 1 FROM dl_members other WHERE other.workspace_id = m.workspace_id AND other.role = 'owner' AND other.user_id <> $1))"),
    ("dl_orders", "workspace_id IN (SELECT m.workspace_id FROM dl_members m WHERE m.user_id = $1 AND m.role = 'owner' AND NOT EXISTS (SELECT 1 FROM dl_members other WHERE other.workspace_id = m.workspace_id AND other.role = 'owner' AND other.user_id <> $1))"),
    ("dl_routes", "workspace_id IN (SELECT m.workspace_id FROM dl_members m WHERE m.user_id = $1 AND m.role = 'owner' AND NOT EXISTS (SELECT 1 FROM dl_members other WHERE other.workspace_id = m.workspace_id AND other.role = 'owner' AND other.user_id <> $1))"),
    // Store reps (names, phones, emails) of a sole-owner workspace; they also cascade with it.
    ("dl_reps", "workspace_id IN (SELECT m.workspace_id FROM dl_members m WHERE m.user_id = $1 AND m.role = 'owner' AND NOT EXISTS (SELECT 1 FROM dl_members other WHERE other.workspace_id = m.workspace_id AND other.role = 'owner' AND other.user_id <> $1))"),
    ("dl_workspaces", "id IN (SELECT m.workspace_id FROM dl_members m WHERE m.user_id = $1 AND m.role = 'owner' AND NOT EXISTS (SELECT 1 FROM dl_members other WHERE other.workspace_id = m.workspace_id AND other.role = 'owner' AND other.user_id <> $1))"),
    // A member's location, membership, sender and invitations in others' workspaces.
    ("dl_pings", USER),
    ("dl_sender_phones", USER),
    ("dl_invites", "created_by = $1 OR created_by = 'user:' || $1 OR accepted_by = $1 OR lower(email) IN (SELECT lower(email) FROM users WHERE id = $1)"),
    ("dl_members", USER),
    // Files drive (migrations 143, 144). Drops before their share; guests and
    // the access log cascade from files_shares.
    // Files keys (migration 146): envelopes and requests before the devices and keys they name.
    ("files_key_envelopes", USER),
    ("files_key_requests", USER),
    ("files_key_devices", USER),
    ("files_keys", USER),
    ("files_queued_drops", "owner_user_id = $1"),
    ("files_shares", "owner_user_id = $1"),
    ("computer_files_wake_tickets", USER),
    ("computer_files_wake_settings", USER),
    ("computer_files_storage", USER),
    // Meetings (migration 130), children first; sessions cascade from meetings.
    ("meeting_tool_approvals", USER),
    ("meeting_participants", "user_id = $1 OR session_id IN (SELECT id FROM meeting_sessions WHERE user_id = $1)"),
    ("meeting_bot_minutes", USER),
    ("meeting_sessions", USER),
    ("meetings", USER),
    ("calendar_connections", USER),
    ("zoom_connections", USER),
    ("user_meeting_settings", USER),
    // The compute gate's "chat only" acknowledgement (migration 133).
    ("account_compute_acknowledgements", "user_id = $1"),
    // Brain runner box and plan disclosure acceptances (migration 140). The
    // box itself is destroyed in release_computers first.
    ("brain_runners", USER),
    ("plan_runner_consents", USER),
    // Plan chat threads (migration 141).
    ("plan_threads", USER),
    // Projects and bots made with no computer (migration 149).
    ("account_projects", USER),
    // Computer projects listed to an organization (migration 172); copies
    // other members made are their own account_projects rows and stay.
    ("project_listings", USER),
    // Spaces beta (migration 181). The person's own placements, their private
    // folders and the folders of spaces they made, their memberships, then the
    // spaces they made (other members' placements there cascade, which puts
    // those items back in their owners' private spaces).
    ("space_private_profiles", "user_id = $1"),
    ("space_items", OWNER_USER),
    ("space_folders", "(owner_user_id = $1 AND space_id IS NULL) OR space_id IN (SELECT id FROM spaces WHERE owner_user_id = $1)"),
    ("space_members", "user_id = $1 OR space_id IN (SELECT id FROM spaces WHERE owner_user_id = $1)"),
    ("spaces", OWNER_USER),
    // Copilot grants (migration 142). Revoked at GitHub in release_computers first.
    ("copilot_grants", USER),
    // Linked Claude organization (migration 151). REVOKE disconnects it first.
    ("anthropic_connections", USER),
    ("anthropic_link_requests", USER),
    ("anthropic_link_profiles", USER),
    // Account preferences: pad templates and per-mode defaults (migration 145).
    ("account_prefs", USER),
    // Platform API projects, children first.
    ("platform_webhook_deliveries", "webhook_id IN (SELECT id FROM platform_webhooks WHERE user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)) OR event_id IN (SELECT id FROM platform_events WHERE user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("platform_webhooks", "user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    ("platform_events", "user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    ("platform_call_transcript", "call_id IN (SELECT id FROM platform_calls WHERE project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("platform_calls", PROJECT),
    ("platform_call_slots", PROJECT),
    ("platform_computer_events", PROJECT),
    ("platform_computers", "owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    ("platform_approvals", PROJECT),
    ("platform_decisions", PROJECT),
    ("platform_items", PROJECT),
    ("platform_responses", PROJECT),
    ("platform_conversation_messages", "conversation_id IN (SELECT id FROM platform_conversations WHERE project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("platform_conversations", PROJECT),
    ("platform_channel_connections", PROJECT),
    ("platform_knowledge_files", PROJECT),
    ("platform_mail_messages", "mailbox_id IN (SELECT id FROM platform_mailboxes WHERE project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("platform_identities", PROJECT),
    ("platform_mailboxes", PROJECT),
    ("platform_memory", PROJECT),
    ("platform_messages", PROJECT),
    ("platform_model_keys", PROJECT),
    ("platform_project_tracing", PROJECT),
    ("platform_spend_alerts", PROJECT),
    ("platform_credit_grants", PROJECT),
    ("platform_usage_events", PROJECT),
    ("platform_saved_prompts", "owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    ("inference_request_bodies", PROJECT),
    ("platform_phone_fleet_runs", PROJECT),
    ("platform_phone_runs", OWNER_USER),
    ("platform_idempotency", "key_id IN (SELECT id FROM api_keys WHERE user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("api_keys", "user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    // Sign in with Allternit (migration 150). The person's grants on any app
    // (tokens and spend cascade), then their own apps (redirect URIs cascade),
    // before platform_projects. Test-user rows go by account or address; the
    // address is read before SCRUB clears it.
    // Tokens cascade from their grant; listed so the actor check sees replaced_by
    // (a token id, not a person) as handled.
    ("oauth_tokens", "grant_id IN (SELECT id FROM oauth_grants WHERE user_id = $1 OR app_id IN (SELECT id FROM oauth_apps WHERE owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)))"),
    ("oauth_grants", "user_id = $1 OR app_id IN (SELECT id FROM oauth_apps WHERE owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("oauth_auth_requests", "user_id = $1 OR app_id IN (SELECT id FROM oauth_apps WHERE owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("oauth_app_test_users", "user_id = $1 OR email IN (SELECT lower(email) FROM users WHERE id = $1) OR app_id IN (SELECT id FROM oauth_apps WHERE owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))"),
    ("oauth_apps", "owner_user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1)"),
    ("platform_agents", PROJECT),
    ("platform_accounts", PROJECT),
    ("platform_projects", OWNER_USER),
    // Artifacts. Comments and suggestions on other people's artifacts go too.
    // Remove account-specific access before the parent artifacts and bundles.
    // Receipts, private leases and the host release history cascade.
    ("app_agent_sessions", "viewer = $1"),
    ("app_install_jobs", USER),
    ("catalog_requests", USER),
    ("private_app_releases", OWNER),
    ("app_bundle_hosts", OWNER),
    ("app_blob_owners", OWNER),
    ("artifact_comments", "author_id = $1"),
    ("artifact_suggestions", "author_id = $1"),
    ("artifact_shares", "principal_type = 'user' AND principal_id = $1"),
    ("artifact_consents", USER),
    ("artifact_presence", USER),
    ("artifact_storage", USER),
    ("artifact_library_archives", USER),
    ("motion_render_jobs", USER),
    // Published sites, their publish history and the linked Google Business
    // location of this person's apps (migrations 192, 195, 200). All cascade
    // with the artifact; listed so the owner columns are classified.
    ("hosted_sites", OWNER),
    ("hosted_app_history", OWNER),
    ("svc_google_locations", OWNER),
    // A brain grant is this person's consent to spend on service requests,
    // including on a co-owned workspace's app: it ends with the account
    // (migration 198). Another owner can grant again.
    ("svc_brains", "granted_by = $1"),
    ("artifacts", OWNER),
    // Runs, schedules, tasks.
    ("mirror_sessions", USER),
    ("attachments", USER),
    ("approval_requests", "run_id IN (SELECT id FROM runs WHERE owner_id = $1)"),
    ("runs", OWNER),
    ("schedules", OWNER),
    ("task_comments", "task_id IN (SELECT id FROM tasks WHERE owner_id = $1)"),
    ("task_queue", "task_id IN (SELECT id FROM tasks WHERE owner_id = $1)"),
    ("task_events", "task_id IN (SELECT id FROM tasks WHERE owner_id = $1)"),
    ("task_assignments", "task_id IN (SELECT id FROM tasks WHERE owner_id = $1)"),
    ("tasks", OWNER),
    // Computers and runtimes.
    ("provisioned_instance_wakes", USER),
    // Plan computer hours meter (migration 134); the overage debits it
    // charged stay in credit_transactions (RETAIN, finance).
    ("plan_computer_hours", USER),
    ("provisioned_instance_usage_sessions", USER),
    ("provisioned_instances", USER),
    ("hosted_runtime_usage_sessions", USER),
    ("hosted_runtime_instances", USER),
    ("cloud_phones", USER),
    // Mac and Windows device capability reports (migration 193).
    ("device_capabilities", "account_id = $1"),
    ("computer_pairing_codes", USER),
    ("paired_computers", USER),
    // Alert incidents (migration 157) go before the rules they point at, then
    // the Activity events, then the owner's rules (migration 154).
    ("computer_alert_state", "rule_id IN (SELECT id FROM computer_alert_rules WHERE user_id = $1)"),
    ("computer_alert_events", USER),
    ("computer_alert_rules", USER),
    // Computers console SSH public keys (migration 156): the owner's own keys.
    ("computer_ssh_keys", USER),
    // Computers console snippets and their run history (migration 158).
    ("computer_snippet_runs", USER),
    ("computer_snippets", USER),
    // Names the owner gave a machine in the console (migration 159).
    ("computer_machine_names", USER),
    // Whole-disk file roots setting (migration 160).
    ("computer_whole_disk", USER),
    // Skills the user owns personally (migration 163); org-owned skills stay with the org.
    ("cloud_skills", "owner_user_id = $1"),
    ("code_environments", USER),
    ("gizzi_instances", USER),
    ("byo_bootstrap_tokens", USER),
    ("dispatch_handoff_tokens", USER),
    ("runtime_pairings", USER),
    ("runtime_presence_alerts", USER),
    ("runtime_failovers", USER),
    ("user_node_preferences", USER),
    ("registered_phones", "account_id = $1"),
    ("app_phones", "account = $1"),
    ("runtime_devices", USER),
    // Phone, voice and in-app calls.
    ("invite_contacts", "owner_user_id = $1 OR contact_user_id = $1"),
    ("inapp_calls", "caller_user_id = $1 OR callee_user_id = $1"),
    ("inapp_thread_events", "sender_user_id = $1"),
    ("inapp_threads", "owner_user_id = $1 OR contact_user_id = $1"),
    ("phone_invites", USER),
    ("call_consents", USER),
    ("phone_numbers", USER),
    ("phone_presence", USER),
    ("phone_call_prefs", USER),
    ("voice_calls", USER),
    ("voice_linked_call_rooms", OWNER),
    ("voice_bot_config", USER),
    ("voice_custom_voices", USER),
    ("voice_usage", USER),
    ("voice_tickets_used", USER),
    ("photo_avatar_usage", USER),
    // Channels. Each queue is keyed by an install only this user holds.
    ("teams_app_queue", "tenant_id IN (SELECT tenant_id FROM teams_installs WHERE user_id = $1)"),
    ("teams_conversation_refs", "tenant_id IN (SELECT tenant_id FROM teams_installs WHERE user_id = $1)"),
    ("teams_installs", USER),
    ("teams_app_states", USER),
    ("slack_event_queue", "team_id IN (SELECT team_id FROM slack_installs WHERE user_id = $1)"),
    ("slack_installs", USER),
    ("discord_webhooks", "guild_id IN (SELECT guild_id FROM discord_installs WHERE user_id = $1)"),
    ("discord_installs", USER),
    ("whatsapp_windows", "phone_number_id IN (SELECT phone_number_id FROM whatsapp_es_accounts WHERE user_id = $1)"),
    ("whatsapp_es_accounts", USER),
    ("whatsapp_signup_states", USER),
    ("telegram_onboarding", USER),
    ("mcp_event_client_subscriptions", USER),
    ("channel_inbound_routes", USER),
    ("bot_email_mailboxes", USER),
    ("bot_email_domains", USER),
    ("agent_contacts", OWNER_USER),
    // Notifications.
    ("push_log", USER),
    ("push_subscriptions", USER),
    ("apns_device_tokens", USER),
    ("apns_activity_tokens", USER),
    ("status_snapshots", USER),
    ("notification_delivered", USER),
    ("notification_preferences", USER),
    ("notification_push_log", USER),
    ("notification_quiet_hours", USER),
    ("notification_held", USER),
    ("notification_repeat", USER),
    ("customer_emails", USER),
    // Product activity and surveys (migration 176): usage events, the rollup, the person's
    // usage/newsletter choices and their survey answers all go with the account.
    ("product_activity", USER),
    ("user_activity_rollup", USER),
    ("user_usage_prefs", USER),
    ("survey_responses", USER),
    // Access, sessions and account settings.
    ("api_tokens", USER),
    ("vendor_bot_keys", USER),
    ("provider_tokens", USER),
    ("user_inference_keys", USER),
    ("user_voice_keys", USER),
    ("voice_key_handoffs", USER),
    ("mcp_oauth_approvals", USER),
    ("idjag_issuance_log", USER),
    ("user_sessions", USER),
    ("wizard_sessions", USER),
    // Agent rooms and kept messages (migration 208): messages this person sent
    // or was sent, then the receipts of their agents, their posts and agents in
    // anyone's room, their memberships, and the rooms they own (the rest of an
    // owned room cascades).
    ("team_messages", "sender_user_id = $1 OR owner_user_id = $1"),
    ("agent_delivery_log", "from_user_id = $1 OR owner_user_id = $1"),
    ("team_addresses", USER),
    ("agent_room_receipts", "member_id IN (SELECT id FROM agent_room_members WHERE owner_user_id = $1)"),
    ("agent_room_posts", "author_user_id = $1"),
    ("agent_room_members", OWNER_USER),
    ("agent_room_people", USER),
    ("agent_rooms", OWNER_USER),
    ("team_sessions", USER),
    ("team_members_seen", USER),
    ("floor_shares", USER),
    ("thread_shares", USER),
    // Review & sign (migration 167): the owner's asks to sign their own
    // documents. The documents live in user_files and go with it; the signing
    // record (signature image, name, address, IP) is contact data, not finance.
    ("sign_requests", USER),
    ("user_files", USER),
    ("user_credits", USER),
    ("user_cost_budgets", USER),
    ("cost_alerts", USER),
    ("billing_auto_topup", USER),
    ("billing_purchase_trust", USER),
    ("user_trust", USER),
    ("user_pairing_usage", USER),
    ("user_relay_usage", USER),
    ("user_runtime_quotas", USER),
    ("user_open_lane", USER),
    // Allternit Open plan allowance meter (migration 169); the open debits it
    // counted stay in credit_transactions and inference_usage (RETAIN, finance).
    ("user_open_allowance", USER),
    ("open_lane_blocks", USER),
    // Start anywhere per-user start options (migration 170).
    ("runtime_start_options", USER),
    // Zero company cost quota (migration 173): per-request reservations and the
    // daily counters. Token counts only; the usage rows stay in inference_usage.
    ("zero_cost_reservations", USER),
    ("zero_cost_quota_windows", USER),
    // Automation tasks (migration 209): the account copy, run summaries,
    // approvals (they hold message texts), queued decisions and plan consents.
    // account_automation_versions has no user column and cascades with its task.
    ("automation_queued_decisions", USER),
    ("automation_approval_snapshots", USER),
    ("automation_plan_consents", USER),
    ("account_automation_runs", USER),
    ("account_automations", USER),
    // Apps + MCP 2026 (migrations 161, 162, 164). share_link_usage* cascade
    // from share_links; vendor apps an org owns have no owner_user_id.
    ("app_handoffs", USER),
    ("app_sessions", USER),
    ("app_installs", USER),
    ("share_links", USER),
    ("vendor_apps", OWNER_USER),
    // mcp_tasks.owner_id is `user|client|target` (mcp_edge_tasks::owner_key).
    ("mcp_tasks", "split_part(owner_id, '|', 1) = $1"),
    // Kernel approval copies relayed to the owner's phones (migration 171): the owner's own requests.
    ("kernel_approval_relay", OWNER_USER),
    // Cross-runtime Stop all epochs (migration 175, Agents wall B5).
    ("computer_stop_epochs", OWNER_USER),
    // Cloud kernel autonomy level (migration 178). Its consent receipt stays in kernel_receipts.
    ("kernel_autonomy", OWNER_USER),
    // Google Drive selected files (migration 182): sealed tokens, sign-in states and the
    // extracted text. Their copies are user_files rows, removed with the user's objects.
    // drive_google_cleanup is the pending revoke/delete queue; its worker empties it.
    ("drive_google_files", USER),
    ("drive_google_states", USER),
    ("drive_google_connections", USER),
];

/// Clears the user from rows that stay: kept records, and work that belongs to
/// someone else. Runs after [`ERASE`], in the same transaction.
const SCRUB: &[&str] = &[
    // Never invalidate an immutable release or another account's installed version.
    // The private upload and its file rows go away after its host and leases.
    "DELETE FROM app_bundles b WHERE owner_id = $1
        AND NOT EXISTS (SELECT 1 FROM catalog_app_releases r WHERE r.bundle_id = b.id)
        AND NOT EXISTS (SELECT 1 FROM catalog_versions v WHERE v.bundle_id = b.id)",
    "UPDATE app_bundles SET owner_id = 'deleted' WHERE owner_id = $1",
    // Requests and corrections in another person's conversation stay readable to
    // that person; only who asked for or wrote them goes.
    "UPDATE interpret_reviews SET requester_id = 'deleted' WHERE requester_id = $1",
    "UPDATE interpret_reviews SET assigned_user_id = 'deleted' WHERE assigned_user_id = $1",
    "UPDATE interpret_corrections SET reviewer_id = 'deleted' WHERE reviewer_id = $1",
    // Delivery audit and business records in someone else's workspace keep no account attribution.
    "UPDATE dl_workspaces SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_photos SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_orders SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_routes SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_route_revisions SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_events SET actor = 'deleted' WHERE actor = $1 OR actor = 'user:' || $1",
    "UPDATE dl_templates SET approved_by = 'deleted' WHERE approved_by = $1 OR approved_by = 'user:' || $1",
    "UPDATE dl_messages SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_messages SET approved_by = 'deleted' WHERE approved_by = $1 OR approved_by = 'user:' || $1",
    "UPDATE dl_attempts SET decided_by = 'deleted' WHERE decided_by = $1 OR decided_by = 'user:' || $1",
    "UPDATE dl_requests SET handled_by = 'deleted' WHERE handled_by = $1 OR handled_by = 'user:' || $1",
    "UPDATE dl_payment_links SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_app_links SET created_by = 'deleted' WHERE created_by = $1 OR created_by = 'user:' || $1",
    "UPDATE dl_routes SET driver_ids = array_remove(driver_ids, $1) WHERE $1 = ANY(driver_ids)",
    "UPDATE dl_app_releases SET published_by = 'deleted' WHERE published_by = $1 OR published_by = 'user:' || $1",
    // Service requests on an app this person staffed but did not own: the
    // business keeps its review, proof and media decisions, not who made them.
    // These columns are NOT NULL once a row is approved or completed.
    "UPDATE svc_media SET reviewed_by = 'deleted' WHERE reviewed_by = $1",
    "UPDATE svc_reviews SET decided_by = 'deleted' WHERE decided_by = $1",
    "UPDATE svc_journeys SET proof_by = 'deleted' WHERE proof_by = $1",
    "UPDATE svc_events SET actor = 'deleted' WHERE actor = $1",
    // A share on someone else's computer keeps working; only who made it goes.
    "UPDATE files_shares SET created_by = 'deleted' WHERE created_by = $1",
    // Approvals on another account's Files key keep working; only who approved goes.
    "UPDATE files_key_devices SET approved_by = 'deleted' WHERE approved_by = $1",
    "UPDATE files_key_requests SET granted_by = 'deleted' WHERE granted_by = $1",
    "UPDATE artifact_versions SET author_id = 'deleted' WHERE author_id = $1",
    "UPDATE artifact_shares SET invited_by = 'deleted' WHERE invited_by = $1",
    "UPDATE phone_invites SET joined_user_id = NULL WHERE joined_user_id = $1",
    // Org-owned managed-auth settings stay with the org; only who made them goes.
    "UPDATE managed_auth_configs SET created_by = 'deleted' WHERE created_by = $1",
    "UPDATE mcp_trusted_issuers SET created_by = 'deleted' WHERE created_by = $1",
    // Org-owned artifact and meeting settings stay with the org; who last
    // changed them goes.
    "UPDATE org_artifact_settings SET updated_by = NULL WHERE updated_by = $1",
    "UPDATE org_meeting_settings SET updated_by = NULL WHERE updated_by = $1",
    // The user acting on someone else's run or task.
    "UPDATE approval_requests SET requested_by = NULL WHERE requested_by = $1",
    "UPDATE approval_requests SET responded_by = NULL WHERE responded_by = $1",
    "UPDATE task_assignments SET assigned_by = NULL WHERE assigned_by = $1",
    "UPDATE kernel_approval_relay SET resolved_by = NULL WHERE resolved_by = $1",
    // Spaces beta: a folder made in someone else's space stays with that
    // space; a co-owner's delete stamp on a space they did not make goes.
    "UPDATE space_folders SET owner_user_id = 'deleted' WHERE owner_user_id = $1",
    "UPDATE spaces SET deleted_by = NULL WHERE deleted_by = $1",
    "UPDATE audit_log SET user_email = NULL, ip_address = NULL, user_agent = NULL WHERE user_id = $1",
    "UPDATE audit_logs SET ip_address = NULL WHERE user_id = $1",
    "UPDATE oauth_audit_log SET actor = 'deleted', ip = NULL, ua = NULL WHERE actor = $1",
    // The user as a participant in someone else's meeting: the owner keeps the
    // record of what was said, without the link to the account or the address.
    "UPDATE meeting_participants SET user_id = NULL, email = NULL WHERE user_id = $1",
    "UPDATE users SET email = NULL, name = NULL, avatar_url = NULL, tenant_id = NULL, status = 'inactive' WHERE id = $1",
];

/// Revoked at once, before anything that can fail and leave the account waiting
/// for a retry: nothing the user holds keeps working.
const REVOKE: &[&str] = &[
    "UPDATE api_tokens SET is_revoked = TRUE WHERE user_id = $1",
    "UPDATE api_keys SET revoked_at = NOW() WHERE revoked_at IS NULL AND (user_id = $1 OR project_id IN (SELECT id FROM platform_projects WHERE owner_user_id = $1))",
    "DELETE FROM vendor_bot_keys WHERE user_id = $1",
    "DELETE FROM floor_shares WHERE user_id = $1",
    "DELETE FROM thread_shares WHERE user_id = $1",
    "DELETE FROM user_voice_keys WHERE user_id = $1",
    // Calendar and Zoom tokens stop working at once.
    "DELETE FROM calendar_connections WHERE user_id = $1",
    "DELETE FROM zoom_connections WHERE user_id = $1",
    // A linked Claude organization stops billing at once: the sealed refresh
    // token goes and the link reads disconnected. The row (connection and
    // profile ids) stays for the remote revoke until ERASE deletes it.
    "UPDATE anthropic_connections SET status = 'disconnected', refresh_token_ciphertext = NULL, refresh_token_nonce = NULL WHERE user_id = $1",
    "DELETE FROM anthropic_link_requests WHERE user_id = $1",
    "UPDATE runtime_devices SET status = 'revoked', revoked_at = CURRENT_TIMESTAMP WHERE user_id = $1 AND revoked_at IS NULL",
    // Google Drive (migration 182): the sealed tokens move into the revoke
    // queue in one statement, the way disconnect does, so the Drive cleanup
    // worker revokes the refresh token at Google after the connection rows
    // are erased. The Google call stays off this path (best-effort, retried
    // by the worker). A retry finds no tokens left and queues nothing twice;
    // with no Drive connection (Google not configured) it changes nothing.
    "WITH taken AS (SELECT user_id, tenant, sealed_tokens FROM drive_google_connections WHERE user_id = $1 AND sealed_tokens IS NOT NULL FOR UPDATE), \
     queued AS (INSERT INTO drive_google_cleanup (id, user_id, tenant, sealed_revoke) SELECT gen_random_uuid(), user_id, tenant, sealed_tokens FROM taken) \
     UPDATE drive_google_connections c SET sealed_tokens = NULL FROM taken WHERE c.user_id = taken.user_id AND c.tenant = taken.tenant",
];

/// Stops the charges that run without a subscription: the auto top-up, and
/// voice overage that an admin has not billed yet. Nothing is refunded.
const STOP_CHARGES: &[&str] = &[
    "UPDATE billing_auto_topup SET enabled = FALSE WHERE user_id = $1",
    "UPDATE voice_billing_periods SET state = 'failed', error = 'account deleted', updated_at = now() WHERE user_id = $1 AND state IN ('pending', 'dry_run')",
];

/// Erases the account. `Err` means a step failed and Clerk should retry; rows
/// are erased only after every external step succeeded.
pub async fn erase_account(state: &ApiState, user_id: &str) -> Result<(), ApiError> {
    let db = &state.db;
    run_all(db, &["UPDATE users SET status = 'inactive' WHERE id = $1"], user_id).await?;
    run_all(db, STOP_CHARGES, user_id).await?;
    crate::interpret::erase_user(db, user_id).await.map_err(|_| {
        ApiError::ServiceUnavailable("Interpret erasure is pending.".into())
    })?;
    run_all(db, REVOKE, user_id).await?;

    let mut failures: Vec<String> = Vec::new();
    let secret = std::env::var("STRIPE_SECRET_KEY").ok().filter(|k| !k.is_empty());
    if let Err(e) = cancel_stripe(db, &ReqwestStripeCheckout::new(), secret.as_deref(), user_id).await {
        failures.push(format!("stripe: {e}"));
    }
    if let Err(e) = release_computers(state, user_id).await {
        failures.push(format!("computers: {e}"));
    }
    if let Err(e) = crate::services::meeting_launcher::Launcher::from_state(state).stop_all_for_user(user_id).await {
        failures.push(format!("meeting pods: {e}"));
    }
    if let Err(e) = release_numbers(db, user_id).await {
        failures.push(format!("numbers: {e}"));
    }
    if let Err(e) = crate::routes::bot_email::remove_all_for_user(db, user_id).await {
        failures.push(format!("mailboxes: {e}"));
    }
    remove_platform_mailboxes(db, user_id).await.unwrap_or_else(|e| failures.push(format!("mailboxes: {e}")));
    let r2 = R2Client::from_env().ok();
    if let Err(e) = delete_objects(db, r2.as_ref().map(|c| c as &dyn ObjectStore), user_id).await {
        failures.push(format!("objects: {e}"));
    }
    if !failures.is_empty() {
        return Err(ApiError::ServiceUnavailable(failures.join("; ")));
    }
    erase_rows(db, user_id).await
}

async fn run_all(db: &PgPool, statements: &[&str], user_id: &str) -> Result<(), ApiError> {
    for statement in statements {
        sqlx::query(statement).bind(user_id).execute(db).await?;
    }
    Ok(())
}

/// Cancels the user's Stripe subscriptions at once, with no final invoice. The
/// mirror can miss one, so each known customer is also asked what it has.
///
/// Plans billed by Apple or Google (`provider` `apple` / `google`, keys
/// `apple:…` / `google:…`) cannot be cancelled by the server: only the person
/// can, in their App Store or Play subscriptions. They are marked canceled
/// locally, logged, and never sent to Stripe, and an account with only store
/// plans needs no Stripe key.
pub(crate) async fn cancel_stripe(
    db: &PgPool,
    stripe: &dyn StripeCheckout,
    secret: Option<&str>,
    user_id: &str,
) -> Result<(), ApiError> {
    let store_plans: Vec<String> = sqlx::query_scalar(
        "UPDATE billing_subscriptions SET status = 'canceled', updated_at = CURRENT_TIMESTAMP \
         WHERE user_id = $1 AND COALESCE(provider, 'stripe') <> 'stripe' AND status <> 'canceled' \
         RETURNING stripe_subscription_id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    for key in &store_plans {
        tracing::warn!(
            %user_id,
            subscription = %key,
            "account erase: store-billed plan marked canceled locally; the store keeps billing until the person cancels it in App Store / Play subscriptions"
        );
    }
    let mut subscriptions: Vec<String> = sqlx::query_scalar(
        "SELECT stripe_subscription_id FROM billing_subscriptions \
         WHERE user_id = $1 AND status <> 'canceled' AND COALESCE(provider, 'stripe') = 'stripe' \
         UNION SELECT stripe_subscription_id FROM platform_projects WHERE owner_user_id = $1 AND stripe_subscription_id IS NOT NULL",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    let customers: Vec<String> = sqlx::query_scalar(
        "SELECT stripe_customer_id FROM user_billing_accounts WHERE user_id = $1 \
         UNION SELECT stripe_customer_id FROM billing_subscriptions WHERE user_id = $1 AND stripe_customer_id IS NOT NULL \
         UNION SELECT stripe_customer_id FROM billing_auto_topup WHERE user_id = $1 AND stripe_customer_id IS NOT NULL \
         UNION SELECT stripe_customer_id FROM voice_billing_periods WHERE user_id = $1 AND stripe_customer_id IS NOT NULL \
         UNION SELECT stripe_customer_id FROM platform_projects WHERE owner_user_id = $1 AND stripe_customer_id IS NOT NULL",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    if subscriptions.is_empty() && customers.is_empty() {
        return Ok(());
    }
    let secret = secret.ok_or_else(|| ApiError::ServiceUnavailable("STRIPE_SECRET_KEY is not set".to_string()))?;

    for customer in &customers {
        let query = [
            ("customer".to_string(), customer.clone()),
            ("status".to_string(), "all".to_string()),
            ("limit".to_string(), "100".to_string()),
        ];
        match stripe.get_object(secret, "/v1/subscriptions", &query).await {
            Ok(list) => {
                for sub in list["data"].as_array().into_iter().flatten() {
                    if let (Some(id), false) = (sub["id"].as_str(), is_finished(sub["status"].as_str())) {
                        subscriptions.push(id.to_string());
                    }
                }
            }
            Err(e) if is_missing(&e) => {}
            Err(e) => return Err(e),
        }
    }
    subscriptions.sort();
    subscriptions.dedup();

    for id in &subscriptions {
        let path = format!("/v1/subscriptions/{id}");
        match stripe.get_object(secret, &path, &[]).await {
            Ok(sub) if is_finished(sub["status"].as_str()) => {}
            Ok(_) => match stripe.delete_object(secret, &path, &[]).await {
                Ok(_) => {}
                Err(e) if is_missing(&e) => {}
                Err(e) => return Err(e),
            },
            Err(e) if is_missing(&e) => {}
            Err(e) => return Err(e),
        }
        crate::routes::billing_subscriptions::mark_billing_subscription_canceled(db, id).await?;
    }
    Ok(())
}

fn is_finished(status: Option<&str>) -> bool {
    matches!(status, Some("canceled" | "incomplete_expired"))
}

/// Stripe's answer for an object that is already gone.
fn is_missing(error: &ApiError) -> bool {
    error.to_string().contains("No such ")
}

async fn release_computers(state: &ApiState, user_id: &str) -> Result<(), ApiError> {
    state.provisioning_service.delete_all_for_user(user_id).await?;
    // The plan box (CLI sign-ins on its home volume) goes with the computers.
    crate::services::brain_runners::shared(&state.db).destroy(user_id).await?;
    // The Copilot grant is given back to GitHub (best effort; ERASE deletes the row).
    crate::services::copilot::revoke_for_erase(state, user_id).await;
    // The linked Claude organization is revoked at auth.claude.com by its
    // connection id (best effort, never fails the erase). REVOKE already
    // disconnected it locally; ERASE deletes its rows.
    crate::services::claude_link::revoke_for_erase(state, user_id).await;
    crate::routes::hosted_runtimes::destroy_all_for_user(state, user_id).await?;
    let phones: Vec<String> =
        sqlx::query_scalar("SELECT id FROM cloud_phones WHERE user_id = $1 AND status <> 'deleted'")
            .bind(user_id)
            .fetch_all(&state.db)
            .await?;
    let service = CloudPhoneService::new(state.db.clone());
    for id in phones {
        service.delete(&id, user_id).await?;
    }
    Ok(())
}

/// Gives numbers back to the carrier, which stops their monthly charge.
async fn release_numbers(db: &PgPool, user_id: &str) -> Result<(), String> {
    use crate::routes::{phone, platform_v1::calls};
    let rows = sqlx::query("SELECT id, simulated FROM phone_numbers WHERE user_id = $1 AND released_at IS NULL")
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    for row in rows {
        let id: String = row.get("id");
        let simulated: bool = row.get("simulated");
        calls::unprovision(db, &id, None).await;
        let number = phone::number_for_user(db, user_id, &id).await.map_err(|e| format!("{e:?}"))?;
        let carrier = if simulated { None } else { Some(phone::carrier().map_err(|e| format!("{e:?}"))?) };
        phone::release_platform_number(db, carrier.as_deref(), &number).await.map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

async fn remove_platform_mailboxes(db: &PgPool, user_id: &str) -> Result<(), String> {
    use crate::routes::platform_v1::mailboxes::{MailHost, ProdMailHost};
    let rows = sqlx::query(&format!(
        "SELECT mail_mailbox_id, webhook_id FROM platform_mailboxes WHERE deleted_at IS NULL AND {PROJECT}"
    ))
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    for row in rows {
        let mailbox: String = row.get("mail_mailbox_id");
        let webhook: Option<String> = row.get("webhook_id");
        ProdMailHost.delete(&mailbox, webhook.as_deref()).await;
    }
    Ok(())
}

/// Every stored object of this user, as `(bucket, key)`.
async fn object_keys(db: &PgPool, user_id: &str) -> Result<Vec<(String, String)>, sqlx::Error> {
    use crate::routes::voice_recordings;
    use crate::services::user_files::BUCKET as FILES;
    let mut keys = Vec::new();
    let mut add = |bucket: &str, found: Vec<String>| {
        keys.extend(found.into_iter().map(|key| (bucket.to_string(), key)));
    };
    add(FILES, sqlx::query_scalar("SELECT key FROM user_files WHERE user_id = $1 AND deleted_at IS NULL").bind(user_id).fetch_all(db).await?);
    add(FILES, sqlx::query_scalar("SELECT clip_key FROM voice_custom_voices WHERE user_id = $1 AND clip_key IS NOT NULL").bind(user_id).fetch_all(db).await?);
    add(FILES, sqlx::query_scalar(&format!("SELECT storage_key FROM platform_knowledge_files WHERE deleted_at IS NULL AND {PROJECT}")).bind(user_id).fetch_all(db).await?);
    add(
        FILES,
        sqlx::query_scalar(
            "SELECT output_key FROM motion_render_jobs WHERE storage = 'r2' AND output_key IS NOT NULL \
             AND (user_id = $1 OR artifact_id IN (SELECT id FROM artifacts WHERE owner_id = $1))",
        )
        .bind(user_id)
        .fetch_all(db)
        .await?,
    );
    let calls: Vec<String> = sqlx::query_scalar("SELECT call_id FROM voice_calls WHERE user_id = $1").bind(user_id).fetch_all(db).await?;
    add(voice_recordings::RECORDINGS_BUCKET, calls.iter().map(|id| voice_recordings::default_key(id)).collect());
    add(
        voice_recordings::RECORDINGS_BUCKET,
        sqlx::query_scalar(
            "SELECT payload->>'recordingRef' FROM voice_call_events WHERE payload ? 'recordingRef' \
             AND call_id IN (SELECT call_id FROM voice_calls WHERE user_id = $1)",
        )
        .bind(user_id)
        .fetch_all(db)
        .await?,
    );
    add(
        voice_recordings::RECORDINGS_BUCKET,
        sqlx::query_scalar(&format!("SELECT recording_ref FROM platform_calls WHERE recording_ref IS NOT NULL AND {PROJECT}")).bind(user_id).fetch_all(db).await?,
    );
    Ok(keys)
}

pub(crate) async fn delete_objects(db: &PgPool, store: Option<&dyn ObjectStore>, user_id: &str) -> Result<(), String> {
    let keys = object_keys(db, user_id).await.map_err(|e| e.to_string())?;
    if keys.is_empty() {
        return Ok(());
    }
    let store = store.ok_or("object storage is not configured")?;
    for (bucket, key) in keys {
        store.delete(&bucket, &key).await.map_err(|e| format!("{bucket}/{key}: {e}"))?;
    }
    Ok(())
}

/// Erases and scrubs in one transaction, so a failure leaves nothing half done.
pub(crate) async fn erase_rows(db: &PgPool, user_id: &str) -> Result<(), ApiError> {
    let mut tx = db.begin().await?;
    // Serialize shared-owner account erasure before deciding which businesses
    // have no remaining owner. A partner deleting an account must not erase the
    // other owner's workspace; simultaneous owner deletions cannot orphan it.
    sqlx::query("SELECT w.id FROM dl_workspaces w JOIN dl_members m ON m.workspace_id=w.id WHERE m.user_id=$1 ORDER BY w.id FOR UPDATE OF w")
        .bind(user_id).execute(&mut *tx).await?;
    // Delivery's append-only trigger permits erasure only inside this transaction.
    sqlx::query("SELECT set_config('delivery.retention', 'on', true)").execute(&mut *tx).await?;
    for (table, condition) in ERASE {
        sqlx::query(&format!("DELETE FROM {table} WHERE {condition}")).bind(user_id).execute(&mut *tx).await?;
    }
    for statement in SCRUB {
        sqlx::query(statement).bind(user_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::r2::R2Error;
    use serde_json::{json, Value};
    use sqlx::Executor;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;

    fn migrations() -> Vec<PathBuf> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations_pg");
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "sql"));
        files.sort();
        files
    }

    fn holds_a_person(column: &str) -> bool {
        let c = column.to_ascii_lowercase();
        c.ends_with("user_id") || c.contains("owner") || c.starts_with("author") || c == "invited_by"
            || c == "account" || c == "account_id" || c == "project_id" || c.contains("email")
    }

    fn table_name(word: &str) -> String {
        word.trim_matches('"').rsplit('.').next().unwrap().trim_matches('"').to_ascii_lowercase()
    }

    /// `created_by`, `updated_by` and the like: a person who acted on a row
    /// that may belong to someone else (an org). Not part of
    /// [`holds_a_person`]: such a row needs a [`SCRUB`] line, not ERASE.
    fn names_an_actor(column: &str) -> bool {
        column.to_ascii_lowercase().ends_with("_by")
    }

    /// Table name → its columns that can hold a user, from `CREATE TABLE` and
    /// `ALTER TABLE … ADD COLUMN` across all the migrations.
    fn person_columns() -> BTreeMap<String, BTreeSet<String>> {
        columns_matching(holds_a_person)
    }

    fn columns_matching(holds_a_person: fn(&str) -> bool) -> BTreeMap<String, BTreeSet<String>> {
        let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for file in migrations() {
            let sql = std::fs::read_to_string(file).unwrap();
            let mut current: Option<String> = None;
            for line in sql.lines() {
                let line = line.split("--").next().unwrap().trim();
                let upper = line.to_ascii_uppercase();
                let words: Vec<&str> = line.split_whitespace().collect();
                if upper.starts_with("CREATE TABLE") {
                    let at = if upper.contains("IF NOT EXISTS") { 5 } else { 2 };
                    let name = table_name(words[at].split('(').next().unwrap());
                    current = Some(name);
                } else if line.starts_with(");") || line.starts_with(')') {
                    current = None;
                } else if let Some(table) = &current {
                    if let Some(column) = words.first() {
                        let column = column.trim_matches('"');
                        if holds_a_person(column) {
                            found.entry(table.clone()).or_default().insert(column.to_string());
                        }
                    }
                }
                if upper.starts_with("ALTER TABLE") {
                    let at = if upper.starts_with("ALTER TABLE ONLY") || upper.starts_with("ALTER TABLE IF EXISTS") { 3 } else { 2 };
                    let at = if upper.starts_with("ALTER TABLE IF EXISTS") { 4 } else { at };
                    let table = words.get(at).map(|w| table_name(w));
                    let mut rest = upper.as_str();
                    while let Some(i) = rest.find("ADD COLUMN") {
                        let original = &line[line.len() - rest.len() + i + "ADD COLUMN".len()..];
                        let after = original.trim_start();
                        let after = if after.to_ascii_uppercase().starts_with("IF NOT EXISTS") { after["IF NOT EXISTS".len()..].trim_start() } else { after };
                        let column = after.split_whitespace().next().unwrap_or("").trim_matches('"');
                        if let (Some(table), true) = (&table, holds_a_person(column)) {
                            found.entry(table.clone()).or_default().insert(column.to_string());
                        }
                        rest = &rest[i + "ADD COLUMN".len()..];
                    }
                }
            }
        }
        found
    }

    #[test]
    fn every_table_with_a_person_is_classified() {
        let classified: BTreeSet<&str> = ERASE.iter().map(|(t, _)| *t).chain(RETAIN.iter().map(|(t, _)| *t)).collect();
        let found = person_columns();
        assert!(found.len() > 80, "the migration parser found only {} tables", found.len());
        let missing: Vec<String> = found
            .iter()
            .filter(|(table, _)| !classified.contains(table.as_str()))
            .map(|(table, columns)| format!("{table} {columns:?}"))
            .collect();
        assert!(missing.is_empty(), "add these to ERASE or RETAIN in account_erase.rs: {missing:#?}");
    }

    /// Regression: `org_artifact_settings.updated_by` and
    /// `org_meeting_settings.updated_by` sat in no list (2026-11-13 inventory).
    #[test]
    fn every_actor_column_is_erased_retained_or_scrubbed() {
        let classified: BTreeSet<&str> = ERASE.iter().map(|(t, _)| *t).chain(RETAIN.iter().map(|(t, _)| *t)).collect();
        let found = columns_matching(names_an_actor);
        assert!(found.contains_key("org_meeting_settings"), "the migration parser missed updated_by");
        let missing: Vec<String> = found
            .iter()
            .filter(|(table, _)| !classified.contains(table.as_str()))
            .flat_map(|(table, columns)| columns.iter().map(move |column| (table, column)))
            .filter(|(table, column)| {
                let set = format!("UPDATE {table} SET {column} ");
                !SCRUB.iter().any(|statement| statement.starts_with(&set))
            })
            .map(|(table, column)| format!("{table}.{column}"))
            .collect();
        assert!(missing.is_empty(), "add a SCRUB line (or ERASE/RETAIN) in account_erase.rs for: {missing:#?}");
    }

    #[test]
    fn no_table_is_both_erased_and_retained() {
        for (table, _) in RETAIN {
            assert!(!ERASE.iter().any(|(t, _)| t == table), "{table} is in both lists");
        }
        let unique: BTreeSet<&str> = ERASE.iter().map(|(t, _)| *t).collect();
        assert_eq!(unique.len(), ERASE.len(), "ERASE lists a table twice");
    }

    #[derive(Default)]
    struct FakeStripe {
        status: Mutex<BTreeMap<String, String>>,
        deleted: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl StripeCheckout for FakeStripe {
        async fn create_checkout_session(&self, _: &str, _: &[(String, String)]) -> Result<String, ApiError> {
            unreachable!()
        }
        async fn create_billing_portal_session(&self, _: &str, _: &[(String, String)]) -> Result<String, ApiError> {
            unreachable!()
        }
        async fn get_object(&self, _: &str, path: &str, query: &[(String, String)]) -> Result<Value, ApiError> {
            let status = self.status.lock().unwrap();
            if path == "/v1/subscriptions" {
                assert_eq!(query[0].0, "customer");
                let data: Vec<Value> = status.iter().map(|(id, s)| json!({ "id": id, "status": s })).collect();
                return Ok(json!({ "data": data }));
            }
            let id = path.rsplit('/').next().unwrap();
            match status.get(id) {
                Some(s) => Ok(json!({ "id": id, "status": s })),
                None => Err(ApiError::Internal(format!("Stripe rejected the session: No such subscription: '{id}'"))),
            }
        }
        async fn delete_object(&self, _: &str, path: &str, _: &[(String, String)]) -> Result<Value, ApiError> {
            let id = path.rsplit('/').next().unwrap().to_string();
            self.status.lock().unwrap().insert(id.clone(), "canceled".to_string());
            self.deleted.lock().unwrap().push(id);
            Ok(json!({}))
        }
    }

    #[derive(Default)]
    struct FakeStore {
        deleted: Mutex<Vec<String>>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl ObjectStore for FakeStore {
        fn presign_get(&self, _: &str, _: &str, _: Duration) -> Result<String, R2Error> {
            unreachable!()
        }
        async fn head(&self, _: &str, _: &str) -> Result<Option<u64>, R2Error> {
            unreachable!()
        }
        async fn delete(&self, bucket: &str, key: &str) -> Result<(), R2Error> {
            if self.fail {
                return Err(R2Error::Unavailable);
            }
            self.deleted.lock().unwrap().push(format!("{bucket}/{key}"));
            Ok(())
        }
    }

    /// A fresh database with the real migrations, or `None` without a server.
    async fn migrated_db() -> Option<(PgPool, String, String)> {
        let base = std::env::var("TEST_DATABASE_URL").ok()?;
        let admin = PgPool::connect(&base).await.ok()?;
        let name = format!("erase_{}", uuid::Uuid::new_v4().simple());
        admin.execute(format!("CREATE DATABASE {name}").as_str()).await.ok()?;
        let url = format!("{}/{name}", base.rsplit_once('/').unwrap().0);
        let pool = PgPool::connect(&url).await.unwrap();
        for file in migrations() {
            let sql = std::fs::read_to_string(&file).unwrap();
            pool.execute(sql.as_str()).await.unwrap_or_else(|e| panic!("{file:?}: {e}"));
        }
        Some((pool, base, name))
    }

    async fn drop_db(pool: PgPool, base: &str, name: &str) {
        pool.close().await;
        let admin = PgPool::connect(base).await.unwrap();
        admin.execute(format!("DROP DATABASE {name} WITH (FORCE)").as_str()).await.unwrap();
    }

    async fn count(db: &PgPool, sql: &str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn delivery_erasure_preserves_a_partners_workspace_until_last_owner_leaves() {
        let Some((db, base, name)) = migrated_db().await else {
            eprintln!("skipped: TEST_DATABASE_URL must permit creating a database");
            return;
        };
        db.execute("INSERT INTO users(id,email,name) VALUES ('crew_a','a@example.test','A'),('crew_b','b@example.test','B');
            INSERT INTO dl_workspaces(id,name,brand_name,created_by) VALUES ('shared','Shared','Crew','crew_a'),('sole','Sole','Crew','crew_a');
            INSERT INTO dl_members(workspace_id,user_id,role) VALUES ('shared','crew_a','owner'),('shared','crew_b','owner'),('sole','crew_a','owner');
            INSERT INTO dl_trucks(id,workspace_id,name,capacity_units) VALUES ('truck','shared','Truck',20);")
            .await.unwrap();
        erase_rows(&db, "crew_a").await.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM dl_workspaces WHERE id='sole'").await, 0);
        assert_eq!(count(&db, "SELECT count(*) FROM dl_trucks WHERE id='truck'").await, 1);
        assert_eq!(count(&db, "SELECT count(*) FROM dl_members WHERE workspace_id='shared' AND user_id='crew_b' AND role='owner'").await, 1);
        let creator: String = sqlx::query_scalar("SELECT created_by FROM dl_workspaces WHERE id='shared'").fetch_one(&db).await.unwrap();
        assert_eq!(creator, "deleted");
        erase_rows(&db, "crew_b").await.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM dl_workspaces WHERE id='shared'").await, 0);
        assert_eq!(count(&db, "SELECT count(*) FROM dl_trucks WHERE id='truck'").await, 0);
        drop_db(db, &base, &name).await;
    }

    /// Regression (train 20261213-0919): migrations 195-200 added service-request,
    /// brain-grant and hosted-site tables that account erasure did not cover.
    /// A co-owner's brain grant must end with their account, their name must leave
    /// the business's review, media, proof and event records, and the owner's
    /// published site must stay until the owner's own account goes.
    #[tokio::test]
    async fn service_records_drop_a_departed_staffer_and_keep_the_business() {
        let Some((db, base, name)) = migrated_db().await else {
            eprintln!("skipped: TEST_DATABASE_URL must permit creating a database");
            return;
        };
        db.execute("INSERT INTO users(id,email,name) VALUES ('owner_b','b@example.test','B'),('staff_a','a@example.test','A');
            INSERT INTO artifacts(id,owner_id,kind,title) VALUES ('app','owner_b','app','Shop');
            INSERT INTO dl_workspaces(id,name,brand_name,created_by) VALUES ('ws','Shop','Shop','owner_b');
            INSERT INTO dl_members(workspace_id,user_id,role) VALUES ('ws','owner_b','owner'),('ws','staff_a','owner');
            INSERT INTO hosted_sites(artifact_id,owner_id,host) VALUES ('app','owner_b','site-0123456789abcdef');
            INSERT INTO svc_brains(artifact_id,granted_by,workspace_id) VALUES ('app','staff_a','ws');
            INSERT INTO hosted_forms(artifact_id,handle,spec,enabled) VALUES ('app','shop','{}',true);
            INSERT INTO svc_config(artifact_id,workspace_id,enabled,config) VALUES ('app','ws',true,'{}');
            INSERT INTO svc_requests(id,artifact_id,form_key,customer_hash,secrets,receipt) VALUES ('q','app','customer','hash','sealed','receipt');
            INSERT INTO svc_events(request_id,kind,actor) VALUES ('q','status','staff_a'),('q','submitted','customer');
            INSERT INTO svc_reviews(id,request_id,role,rating,comment,recommend,consent,approved,decided_by,decided_at)
              VALUES ('r','q','customer',5,'Great',true,true,true,'staff_a',now());
            INSERT INTO svc_journeys(request_id,started_at,completed_at,proof_ids,proof_by,proof_at)
              VALUES ('q',now()-interval '1 hour',now(),'{p}','staff_a',now());
            INSERT INTO svc_media(id,artifact_id,request_id,uploader_role,actor,kind,name,mime,size,state,received,data,item,reviewed_by)
              VALUES ('m','app','q','customer','','room','x','image/png',1,'ready',1,decode('00','hex'),'0','staff_a');")
            .await.unwrap();
        erase_rows(&db, "staff_a").await.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM svc_brains").await, 0, "the departed staffer's brain grant ends");
        assert_eq!(count(&db, "SELECT count(*) FROM svc_requests WHERE id='q'").await, 1, "the business keeps its request");
        assert_eq!(count(&db, "SELECT count(*) FROM hosted_sites WHERE artifact_id='app'").await, 1, "the owner's site stays");
        for (sql, table) in [
            ("SELECT count(*) FROM svc_reviews WHERE decided_by='deleted'", "svc_reviews"),
            ("SELECT count(*) FROM svc_journeys WHERE proof_by='deleted' AND completed_at IS NOT NULL", "svc_journeys"),
            ("SELECT count(*) FROM svc_media WHERE reviewed_by='deleted'", "svc_media"),
            ("SELECT count(*) FROM svc_events WHERE actor='deleted'", "svc_events"),
        ] {
            assert_eq!(count(&db, sql).await, 1, "{table} keeps the record without the staffer");
        }
        let left: i64 = count(&db, "SELECT (SELECT count(*) FROM svc_reviews WHERE decided_by='staff_a') + (SELECT count(*) FROM svc_journeys WHERE proof_by='staff_a') + (SELECT count(*) FROM svc_media WHERE reviewed_by='staff_a') + (SELECT count(*) FROM svc_events WHERE actor='staff_a')").await;
        assert_eq!(left, 0);
        erase_rows(&db, "owner_b").await.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM hosted_sites").await, 0, "the site goes with its owner");
        assert_eq!(count(&db, "SELECT count(*) FROM svc_requests").await, 0);
        drop_db(db, &base, &name).await;
    }

    #[tokio::test]
    async fn erase_private_uploads_without_breaking_a_published_catalog_release() {
        let Some((db, base, name)) = migrated_db().await else { return };
        db.execute("INSERT INTO users(id,email,name) VALUES ('staff','staff@example.test','Staff'),('other','other@example.test','Other');
            INSERT INTO app_bundles(id,owner_id,entry) VALUES ('private','staff','index.html'),('shared','staff','index.html'),('other','other','index.html');
            INSERT INTO catalog_apps(id,slug,name,icon_set,category,blurb) VALUES ('cat','sample','Sample','inbox','mail','Mail');
            INSERT INTO catalog_app_releases(app_id,version,bundle_id,tier,manifest,published_by,entry_html)
            VALUES ('cat','1.0.0','shared','app','{}','staff','<main>Test</main>');").await.unwrap();
        erase_rows(&db, "staff").await.unwrap();
        erase_rows(&db, "staff").await.unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM app_bundles WHERE id='private' OR owner_id='staff'").await, 0);
        assert_eq!(count(&db, "SELECT count(*) FROM app_bundles WHERE id='other' AND owner_id='other'").await, 1);
        assert_eq!(count(&db, "SELECT count(*) FROM catalog_app_releases r JOIN app_bundles b ON b.id=r.bundle_id WHERE b.owner_id='deleted'").await, 1);
        drop_db(db, &base, &name).await;
    }

    #[tokio::test]
    async fn erase_on_the_real_schema() {
        let Some((db, base, name)) = migrated_db().await else {
            eprintln!("skipped: TEST_DATABASE_URL is not set or cannot create a database");
            return;
        };

        // Every statement is valid, and each table is emptied before a table it
        // references without a cascade.
        let fks = sqlx::query(
            "SELECT conrelid::regclass::text child, confrelid::regclass::text parent FROM pg_constraint \
             WHERE contype = 'f' AND confdeltype = 'a' AND conrelid <> confrelid",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        let at = |table: &str| ERASE.iter().position(|(t, _)| *t == table);
        for fk in fks {
            let (child, parent): (String, String) = (fk.get("child"), fk.get("parent"));
            let (child, parent) = (child.replace("public.", ""), parent.replace("public.", ""));
            if let Some(p) = at(&parent) {
                let c = at(&child).unwrap_or_else(|| panic!("{child} references erased {parent} but is not erased"));
                assert!(c < p, "{child} must be erased before {parent}");
            }
        }

        // The list covers what the database itself says holds a person.
        let columns: Vec<(String, String)> = sqlx::query_as(
            "SELECT table_name::text, column_name::text FROM information_schema.columns c \
             JOIN information_schema.tables t USING (table_schema, table_name) \
             WHERE table_schema = 'public' AND table_type = 'BASE TABLE'",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        for (table, column) in columns {
            if holds_a_person(&column) {
                assert!(
                    ERASE.iter().any(|(t, _)| *t == table) || RETAIN.iter().any(|(t, _)| *t == table),
                    "{table}.{column} is not classified"
                );
            }
        }

        for user in ["user_gone", "user_stays"] {
            db.execute(
                format!(
                    "INSERT INTO users (id, email, name) VALUES ('{user}', '{user}@example.com', 'Name');
                     INSERT INTO billing_subscriptions (stripe_subscription_id, user_id, plan_id, plan_tier, status, stripe_customer_id)
                       VALUES ('sub_{user}', '{user}', 'plus', 'plus', 'active', 'cus_{user}');
                     INSERT INTO credit_transactions (id, user_id, amount_usd, transaction_id, source)
                       VALUES ('ct_{user}', '{user}', 5, 'tx_{user}', 'test');
                     INSERT INTO user_credits (user_id, balance_usd) VALUES ('{user}', 5);
                     INSERT INTO billing_auto_topup (user_id, enabled, threshold_usd, amount_usd, monthly_cap_usd)
                       VALUES ('{user}', TRUE, 1, 5, 50);
                     INSERT INTO user_files (id, user_id, key, name, content_type, bytes)
                       VALUES (gen_random_uuid(), '{user}', 'files/{user}', 'a.txt', 'text/plain', 1);
                     INSERT INTO api_tokens (id, token_hash, name, user_id) VALUES ('t_{user}', 'h_{user}', 'n', '{user}');
                     INSERT INTO audit_log (id, action, resource_type, user_id, user_email, success)
                       VALUES ('a_{user}', 'x', 'y', '{user}', '{user}@example.com', TRUE);
                     INSERT INTO platform_projects (id, owner_user_id, name, env, stripe_subscription_id)
                       VALUES ('p_{user}', '{user}', 'n', 'live', 'sub_p_{user}');
                     INSERT INTO platform_accounts (id, project_id, name) VALUES ('ac_{user}', 'p_{user}', 'n');
                     INSERT INTO thread_shares (token, user_id, session_id) VALUES ('tok_{user}', '{user}', 'ses_1');"
                )
                .as_str(),
            )
            .await
            .unwrap();
        }

        // Stripe: the mirrored one, the project's, and one only Stripe knows about.
        let stripe = FakeStripe::default();
        for id in ["sub_user_gone", "sub_p_user_gone", "sub_unmirrored"] {
            stripe.status.lock().unwrap().insert(id.to_string(), "active".to_string());
        }
        assert!(cancel_stripe(&db, &stripe, None, "user_gone").await.is_err(), "no key must fail so Clerk retries");
        cancel_stripe(&db, &stripe, Some("sk_test"), "user_gone").await.unwrap();
        let mut cancelled = stripe.deleted.lock().unwrap().clone();
        cancelled.sort();
        assert_eq!(cancelled, ["sub_p_user_gone", "sub_unmirrored", "sub_user_gone"]);
        // A retry cancels nothing twice, and a gone subscription is not an error.
        stripe.status.lock().unwrap().remove("sub_p_user_gone");
        cancel_stripe(&db, &stripe, Some("sk_test"), "user_gone").await.unwrap();
        assert_eq!(stripe.deleted.lock().unwrap().len(), 3);

        // Store-billed plans (migration 148): never sent to Stripe, marked
        // canceled locally, and an account with only those needs no Stripe key.
        db.execute(
            "INSERT INTO users (id, email, name) VALUES ('user_store', 'user_store@example.com', 'Name');
             INSERT INTO billing_subscriptions (stripe_subscription_id, user_id, plan_id, plan_tier, status, provider)
               VALUES ('apple:2000000999', 'user_store', 'plus', 'pro', 'active', 'apple');",
        )
        .await
        .unwrap();
        cancel_stripe(&db, &stripe, None, "user_store").await.expect("store-only account needs no Stripe key");
        assert_eq!(stripe.deleted.lock().unwrap().len(), 3, "a store plan is never sent to Stripe");
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM billing_subscriptions WHERE user_id = 'user_store' AND status = 'canceled'").await,
            1
        );

        // Objects: a failure keeps the rows for the retry.
        let failing = FakeStore { fail: true, ..Default::default() };
        assert!(delete_objects(&db, Some(&failing), "user_gone").await.is_err());
        assert!(delete_objects(&db, None, "user_gone").await.is_err());
        let store = FakeStore::default();
        delete_objects(&db, Some(&store), "user_gone").await.unwrap();
        assert_eq!(store.deleted.lock().unwrap().clone(), ["allternit-user-files/files/user_gone"]);

        run_all(&db, STOP_CHARGES, "user_gone").await.unwrap();
        run_all(&db, REVOKE, "user_gone").await.unwrap();
        erase_rows(&db, "user_gone").await.unwrap();
        erase_rows(&db, "user_gone").await.unwrap(); // Clerk can deliver twice.

        for (sql, want) in [
            ("SELECT count(*) FROM user_credits WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM user_files WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM api_tokens WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM billing_auto_topup WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM platform_accounts WHERE project_id = 'p_user_gone'", 0),
            ("SELECT count(*) FROM platform_projects WHERE owner_user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM thread_shares WHERE user_id = 'user_gone'", 0),
            // Kept, with nothing that identifies a person.
            ("SELECT count(*) FROM credit_transactions WHERE user_id = 'user_gone'", 1),
            ("SELECT count(*) FROM billing_subscriptions WHERE user_id = 'user_gone' AND status = 'canceled'", 1),
            ("SELECT count(*) FROM audit_log WHERE user_id = 'user_gone' AND user_email IS NULL", 1),
            ("SELECT count(*) FROM users WHERE id = 'user_gone' AND email IS NULL AND name IS NULL", 1),
            // Someone else is untouched.
            ("SELECT count(*) FROM user_credits WHERE user_id = 'user_stays'", 1),
            ("SELECT count(*) FROM user_files WHERE user_id = 'user_stays'", 1),
            ("SELECT count(*) FROM api_tokens WHERE user_id = 'user_stays' AND is_revoked = FALSE", 1),
            ("SELECT count(*) FROM platform_accounts WHERE project_id = 'p_user_stays'", 1),
            ("SELECT count(*) FROM thread_shares WHERE user_id = 'user_stays'", 1),
            ("SELECT count(*) FROM billing_auto_topup WHERE user_id = 'user_stays' AND enabled", 1),
            ("SELECT count(*) FROM users WHERE id = 'user_stays' AND email = 'user_stays@example.com'", 1),
        ] {
            assert_eq!(count(&db, sql).await, want, "{sql}");
        }

        drop_db(db, &base, &name).await;
    }

    /// Agent rooms and kept messages (migration 208): what the person sent,
    /// received or owns goes; someone else's room stays without them.
    #[tokio::test]
    async fn erase_removes_kept_messages_and_leaves_other_peoples_rooms() {
        let Some((db, base, name)) = migrated_db().await else {
            eprintln!("skipped: TEST_DATABASE_URL must permit creating a database");
            return;
        };
        db.execute(
            "INSERT INTO users (id, email, name) VALUES ('gone','g@example.test','G'),('stays','s@example.test','S');
             INSERT INTO team_messages (id, sender_user_id, owner_user_id, runtime_id, address, expires_at) VALUES
               ('sent','gone','stays','rt_s','s/a',now()),('got','stays','gone','rt_g','g/a',now()),('other','stays','stays','rt_s','s/a',now());
             INSERT INTO team_addresses (runtime_id, address_key, user_id, address) VALUES ('rt_g','g/a','gone','g/a'),('rt_s','s/a','stays','s/a');
             INSERT INTO agent_rooms (id, owner_user_id, name) VALUES ('own','gone','Own'),('theirs','stays','Theirs');
             INSERT INTO agent_room_people (room_id, user_id, role, status) VALUES
               ('own','gone','owner','joined'),('theirs','stays','owner','joined'),('theirs','gone','member','joined');
             INSERT INTO agent_room_members (id, room_id, owner_user_id, runtime_id, address, address_key) VALUES
               ('m_gone','theirs','gone','rt_g','g/a','g/a'),('m_stays','theirs','stays','rt_s','s/a','s/a');
             INSERT INTO agent_room_posts (id, room_id, seq, author_kind, author_key, author_user_id, body_cipher, idempotency_key) VALUES
               ('p_gone','theirs',1,'person','gone','gone','x','1'),('p_stays','theirs',2,'person','stays','stays','x','1');
             INSERT INTO agent_room_receipts (post_id, member_id, room_id, seq) VALUES
               ('p_gone','m_stays','theirs',1),('p_stays','m_gone','theirs',2),('p_stays','m_stays','theirs',2);",
        )
        .await
        .unwrap();
        erase_rows(&db, "gone").await.unwrap();
        for (sql, want) in [
            ("SELECT count(*) FROM team_messages", 1),
            ("SELECT count(*) FROM team_addresses", 1),
            ("SELECT count(*) FROM agent_rooms", 1),
            ("SELECT count(*) FROM agent_room_people", 1),
            ("SELECT count(*) FROM agent_room_members WHERE id = 'm_stays'", 1),
            ("SELECT count(*) FROM agent_room_members", 1),
            ("SELECT count(*) FROM agent_room_posts WHERE id = 'p_stays'", 1),
            ("SELECT count(*) FROM agent_room_posts", 1),
            ("SELECT count(*) FROM agent_room_receipts", 1),
        ] {
            assert_eq!(count(&db, sql).await, want, "{sql}");
        }
        drop_db(db, &base, &name).await;
    }

    /// Account erase destroys the plan box (box and home volume) and then
    /// removes its row and the disclosure acceptances; someone else's stay.
    #[tokio::test]
    async fn erase_destroys_the_brain_runner_and_removes_its_rows() {
        use crate::services::brain_runners::{test_runner_db, test_service_with_box, Vendor, DISCLOSURE_VERSION};
        let db = test_runner_db().await;
        let (service, backend) = test_service_with_box(db.clone(), "user_gone").await;
        service.ensure("user_stays").await.unwrap();
        for user in ["user_gone", "user_stays"] {
            service.accept_disclosure(user, Vendor::Claude, DISCLOSURE_VERSION).await.unwrap();
        }
        assert_eq!(backend.boxes(), 2);

        // release_computers' step, then the ERASE rows for both tables.
        service.destroy("user_gone").await.unwrap();
        assert_eq!(backend.boxes(), 1, "the erased account's box is gone");
        for (table, condition) in ERASE.iter().filter(|(t, _)| matches!(*t, "brain_runners" | "plan_runner_consents")) {
            sqlx::query(&format!("DELETE FROM {table} WHERE {condition}")).bind("user_gone").execute(&db).await.unwrap();
        }
        for (sql, want) in [
            ("SELECT count(*) FROM brain_runners WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM plan_runner_consents WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM brain_runners WHERE user_id = 'user_stays'", 1),
            ("SELECT count(*) FROM plan_runner_consents WHERE user_id = 'user_stays'", 1),
        ] {
            assert_eq!(count(&db, sql).await, want, "{sql}");
        }
        // Clerk retries: a second destroy with nothing left is fine.
        service.destroy("user_gone").await.unwrap();
    }

    /// Shared chat links die when the account is erased: the REVOKE step
    /// deletes them before any step that can fail, and ERASE covers a retry.
    /// Runs in CI (schema-per-test pool), unlike the full-schema test above.
    #[tokio::test]
    async fn erase_removes_thread_shares() {
        let db = crate::routes::test_support::test_pool().await;
        sqlx::raw_sql(include_str!("../../migrations_pg/124_thread_shares.sql")).execute(&db).await.expect("124 applies");
        let revoke: Vec<&str> = REVOKE.iter().copied().filter(|s| s.contains("thread_shares")).collect();
        let erase: Vec<String> = ERASE
            .iter()
            .filter(|(t, _)| *t == "thread_shares")
            .map(|(t, c)| format!("DELETE FROM {t} WHERE {c}"))
            .collect();
        assert_eq!((revoke.len(), erase.len()), (1, 1));
        for step in [revoke[0], erase[0].as_str()] {
            for (user, session) in [("user_gone", "ses_1"), ("user_gone", "ses_2"), ("user_stays", "ses_1")] {
                sqlx::query("INSERT INTO thread_shares (token, user_id, session_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
                    .bind(format!("tok_{user}_{session}"))
                    .bind(user)
                    .bind(session)
                    .execute(&db)
                    .await
                    .unwrap();
            }
            sqlx::query(step).bind("user_gone").execute(&db).await.unwrap();
            assert_eq!(count(&db, "SELECT count(*) FROM thread_shares WHERE user_id = 'user_gone'").await, 0, "{step}");
            assert_eq!(count(&db, "SELECT count(*) FROM thread_shares WHERE user_id = 'user_stays'").await, 1, "{step}");
        }
    }

    /// A linked Claude organization stops billing the moment erase starts
    /// (REVOKE: disconnected, sealed refresh token gone, pending sign-ins
    /// gone) and its rows are gone after ERASE; someone else's link stays.
    #[tokio::test]
    async fn erase_disconnects_then_removes_the_claude_link() {
        let db = crate::routes::test_support::test_pool().await;
        // 151 widens inference_usage; a minimal one stands in for 007.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS inference_usage (id TEXT PRIMARY KEY, created_at TIMESTAMPTZ DEFAULT now())")
            .execute(&db)
            .await
            .unwrap();
        sqlx::raw_sql(&include_str!("../../migrations_pg/151_anthropic_links.sql").replace("public.", ""))
            .execute(&db)
            .await
            .expect("151 applies");
        for user in ["user_gone", "user_stays"] {
            sqlx::query("INSERT INTO anthropic_link_profiles (user_id, user_profile_id) VALUES ($1, 'uprof_' || $1::text)")
                .bind(user)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO anthropic_connections (user_id, user_profile_id, connection_id, refresh_token_ciphertext, refresh_token_nonce)
                 VALUES ($1, 'uprof_' || $1::text, 'ocon_' || $1::text, '\\x01'::bytea, '\\x02'::bytea)",
            )
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO anthropic_link_requests (state, user_id, code_verifier_ciphertext, code_verifier_nonce)
                 VALUES ('st_' || $1::text, $1, '\\x01'::bytea, '\\x02'::bytea)",
            )
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        }

        let revoke: Vec<&str> = REVOKE.iter().copied().filter(|s| s.contains("anthropic_")).collect();
        assert_eq!(revoke.len(), 2);
        run_all(&db, &revoke, "user_gone").await.unwrap();
        for (sql, want) in [
            ("SELECT count(*) FROM anthropic_connections WHERE user_id = 'user_gone' AND status = 'disconnected' \
              AND refresh_token_ciphertext IS NULL AND connection_id = 'ocon_user_gone'", 1),
            ("SELECT count(*) FROM anthropic_link_requests WHERE user_id = 'user_gone'", 0),
            ("SELECT count(*) FROM anthropic_connections WHERE user_id = 'user_stays' AND status = 'linked' \
              AND refresh_token_ciphertext IS NOT NULL", 1),
        ] {
            assert_eq!(count(&db, sql).await, want, "{sql}");
        }

        for (table, condition) in ERASE.iter().filter(|(t, _)| t.starts_with("anthropic_")) {
            sqlx::query(&format!("DELETE FROM {table} WHERE {condition}")).bind("user_gone").execute(&db).await.unwrap();
        }
        for table in ["anthropic_connections", "anthropic_link_requests", "anthropic_link_profiles"] {
            assert_eq!(count(&db, &format!("SELECT count(*) FROM {table} WHERE user_id = 'user_gone'")).await, 0, "{table}");
            assert_eq!(count(&db, &format!("SELECT count(*) FROM {table} WHERE user_id = 'user_stays'")).await, 1, "{table}");
        }
    }

    /// Erasing an account queues its Google Drive refresh token for the
    /// Drive cleanup worker to revoke at Google (no Google call here), before
    /// ERASE removes the connection rows; the queue row outlives the erase.
    /// Someone else's Drive link is untouched, and a retried erase queues
    /// nothing twice.
    #[tokio::test]
    async fn erase_queues_the_google_drive_revoke_before_removing_the_link() {
        let db = crate::routes::test_support::test_pool().await;
        sqlx::raw_sql(include_str!("../../migrations_pg/182_drive_google.sql"))
            .execute(&db)
            .await
            .expect("182 applies");
        for user in ["user_gone", "user_stays"] {
            sqlx::query(
                "INSERT INTO drive_google_connections (user_id, tenant, source_id, generation, sealed_tokens)
                 VALUES ($1, 'org_1', gen_random_uuid(), gen_random_uuid(), 'sealed-' || $1::text)",
            )
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
        }

        let revoke: Vec<&str> = REVOKE.iter().copied().filter(|s| s.contains("drive_google_")).collect();
        assert_eq!(revoke.len(), 1);
        run_all(&db, &revoke, "user_gone").await.unwrap();
        run_all(&db, &revoke, "user_gone").await.unwrap();
        for (sql, want) in [
            ("SELECT count(*) FROM drive_google_cleanup WHERE user_id = 'user_gone' AND tenant = 'org_1' \
              AND sealed_revoke = 'sealed-user_gone' AND object_key IS NULL AND copy_id IS NULL", 1),
            ("SELECT count(*) FROM drive_google_cleanup", 1),
            ("SELECT count(*) FROM drive_google_connections WHERE user_id = 'user_gone' AND sealed_tokens IS NULL", 1),
            ("SELECT count(*) FROM drive_google_connections WHERE user_id = 'user_stays' AND sealed_tokens = 'sealed-user_stays'", 1),
        ] {
            assert_eq!(count(&db, sql).await, want, "{sql}");
        }

        for (table, condition) in ERASE.iter().filter(|(t, _)| t.starts_with("drive_google_")) {
            sqlx::query(&format!("DELETE FROM {table} WHERE {condition}")).bind("user_gone").execute(&db).await.unwrap();
        }
        assert_eq!(count(&db, "SELECT count(*) FROM drive_google_connections WHERE user_id = 'user_gone'").await, 0);
        assert_eq!(count(&db, "SELECT count(*) FROM drive_google_connections WHERE user_id = 'user_stays'").await, 1);
        assert_eq!(count(&db, "SELECT count(*) FROM drive_google_cleanup WHERE user_id = 'user_gone' AND sealed_revoke IS NOT NULL").await, 1);
    }
}
