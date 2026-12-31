//! Fails the build when a table lands in Oxy's own Postgres without a stated
//! reason to be there.
//!
//! ## Why a test
//!
//! Oxy is the control plane and each org is its own data plane
//! (`internal-docs/data-placement.md`). Nothing about adding a table enforces
//! that. A migration in `crates/infrastructure/migration` is the shortest path for any feature,
//! which is how `world_model_events` came to hold every org's POS orders, and
//! chat, work items, notifications and documents came to live beside the user
//! table. So the objection has to be mechanical: every base table the migrators
//! create is named below, as `Control` with a reason, or as `Backlog` with the
//! store its data's shape picks.
//!
//! ## The backlog is the migration, not an exemption list
//!
//! A `Backlog` row is org data still in Oxy's database. It is supposed to exist
//! today and supposed to disappear: moving the table out and deleting its row is
//! the work. A new table is `Control` only if the rule in the doc says so;
//! anything else belongs in the org's data plane from its first day, and adding
//! it here as backlog is a reviewable admission that it does not.
//!
//! ## Checked against a migrated database, not source
//!
//! Tables come from `information_schema` after every migrator `oxy serve` runs,
//! so raw-SQL migrations, renames and drops are all accounted for without
//! parsing a builder chain. Checked both ways: an unlisted table fails, and so
//! does a row naming a table that no longer exists, so the list cannot drift
//! into describing a database nobody has.
//!
//! Run with: `cargo nextest run -p oxy-workspace-runtime --test integration -E 'test(data_placement)'`

use std::collections::BTreeSet;

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

use crate::common::{Schema, fresh_db};

mod columns;

enum Placement {
    /// Belongs in Oxy's database. The reason is what a reviewer checks.
    Control(&'static str),
    /// Org data still in Oxy's database: what it holds, and where it belongs.
    Backlog {
        holds: &'static str,
        belongs: &'static str,
    },
}

use Placement::{Backlog, Control};

const TABLES: &[(&str, Placement)] = &[
    (
        "admin_assume_sessions",
        Control("staff impersonation sessions"),
    ),
    ("agent_definitions", Control("compiled .agentic.yml")),
    (
        "agent_memory_notes",
        Backlog {
            holds: "a user's react memory notes per workspace, learned from their chats",
            belongs: "org OLTP, with the conversation content (agentic_runs, threads); \
                      an exception decided 2026-11-23: most orgs have no OLTP store",
        },
    ),
    (
        "agentic_queue_clock",
        Control("when the task queue's database last came back from an outage"),
    ),
    (
        "agentic_queue_lane_limits",
        Control("operator limits on how many runs of a task-queue lane are in flight"),
    ),
    (
        "agentic_queue_pauses",
        Control(
            "operator pauses of the task queue, apps' holds of their own queued work, and \
             the mirror of operators' app function pauses",
        ),
    ),
    (
        "agentic_run_events",
        Backlog {
            holds: "run event log with payloads: LLM output, tool and SQL results",
            belongs: "payloads → org OLTP live, Airhouse for history; sequence and type stay",
        },
    ),
    (
        "agentic_run_suspensions",
        Backlog {
            holds: "resume checkpoint with prompt and suggestions",
            belongs: "prompt → org OLTP; the checkpoint stays",
        },
    ),
    (
        "agentic_runs",
        Backlog {
            holds: "run lifecycle and lease, with question, answer and error",
            belongs: "question and answer → org OLTP; lease and status stay",
        },
    ),
    ("agentic_schedules", Control("cron schedules")),
    (
        "agentic_task_outcomes",
        Backlog {
            holds: "child task status with its answer",
            belongs: "answer → org OLTP; status stays",
        },
    ),
    ("agentic_task_queue", Control("durable task queue")),
    (
        "agentic_task_transitions",
        Backlog {
            holds: "queue state history; `detail` is a retried attempt's error text",
            belongs: "error text → org OLTP with agentic_runs' error; the history stays",
        },
    ),
    (
        "agentic_workers",
        Control("worker registry: the processes driving queue work"),
    ),
    (
        "agentic_workflow_state",
        Backlog {
            holds: "step checkpoint with results and variables",
            belongs: "results → org OLTP; the checkpoint stays",
        },
    ),
    ("airdynamic_builds", Control("airdynamic module builds")),
    (
        "airdynamic_check_summaries",
        Control("airdynamic per-run check counts, no entity key or value"),
    ),
    (
        "airdynamic_definitions",
        Control("compiled airdynamic worlds"),
    ),
    (
        "airdynamic_effect_keys",
        Control("airdynamic effect idempotency keys"),
    ),
    (
        "airdynamic_environments",
        Control("airdynamic build pointers"),
    ),
    (
        "airdynamic_models",
        Control("airdynamic model registry, identity only"),
    ),
    (
        "airdynamic_schedules",
        Control("airdynamic score schedules"),
    ),
    (
        "airdynamic_watermarks",
        Control("airdynamic run ledger and lease"),
    ),
    (
        "airhouse_tenant_deletions",
        Control("Airhouse tenants of deleted workspaces, still to be removed"),
    ),
    (
        "airhouse_tenants",
        Control("Airhouse tenant registry and sealed service account"),
    ),
    (
        "app_mail_deletions",
        Control("deleted apps whose inbound mail is still to be removed: ids and a time"),
    ),
    (
        "airway_deployment_config",
        Control("Airway global operating config"),
    ),
    ("airway_load_audit", Control("load audit rows")),
    ("airway_pipeline_leases", Control("single-flight lease")),
    (
        "airway_pipeline_state",
        Control("incremental cursor and schema"),
    ),
    ("airway_pipelines", Control("compiled .airway.yml")),
    ("airway_run_extensions", Control("per-run Airway metadata")),
    (
        "airway_source_config",
        Control("per-source admission policy"),
    ),
    (
        "airway_workspace_pipeline_state",
        Control("incremental cursor and schema, per workspace"),
    ),
    (
        "analytics_run_extensions",
        Control("agent id and spec hint per run"),
    ),
    (
        "api_keys",
        Control("legacy API keys, plaintext until hashed into api_tokens"),
    ),
    (
        "api_token_grants",
        Control("which orgs and workspaces an API token covers, and its role ceiling"),
    ),
    (
        "api_token_usage_daily",
        Control("per-token daily request counts; ids and route templates, no content"),
    ),
    (
        "api_tokens",
        Control("API credential hashes and reach flags"),
    ),
    ("app_admin_scope_orgs", Control("platform grant org scope")),
    ("app_admins", Control("platform staff grants")),
    (
        "app_build_checks",
        Control(
            "promote-check verdicts on a custom-app build: statuses, a one-line summary and \
             capped findings (a CSS line, a page error, a check's error); no answer bodies or \
             page content",
        ),
    ),
    (
        "app_builds",
        Control("custom-app build pointers; bundles live in S3"),
    ),
    (
        "app_custom_domains",
        Control("which app a customer-owned hostname routes to, and its DNS proof; no content"),
    ),
    (
        "app_email_sends",
        Control("ctx.email.send idempotency claims: the key's hash and SES message id"),
    ),
    (
        "app_environment_events",
        Control("custom-app environment pointer history; ids only"),
    ),
    (
        "app_environment_tails",
        Control("who is live-tailing a custom-app environment, as a lease; no content"),
    ),
    (
        "app_environments",
        Control("custom-app environment build pointers"),
    ),
    (
        "app_event_deliveries",
        Control("app event delivery status per listener function: ids, status, counts, run id"),
    ),
    (
        "app_event_delivery_attempts",
        Control(
            "app event delivery attempt outcome and timing, with an error message capped in \
             code, like the task queue's last_error; never the event's body",
        ),
    ),
    (
        "app_event_delivery_budgets",
        Control(
            "per redelivered app event delivery, the attempt count its budget restarts from and \
             when: two numbers and a timestamp",
        ),
    ),
    (
        "app_event_outbox_marks",
        Control(
            "per org and environment, when an event was last published and when the relay last \
             drained the org's outbox: two timestamps, so the sweep never wakes an idle store",
        ),
    ),
    (
        "app_event_schemas",
        Control("compiled event schemas from published builds, like compiled definitions"),
    ),
    (
        "app_event_table_cursors",
        Control(
            "per watched table, the last DuckLake snapshot delivered, the table's column names \
             and types, and the cursor's state: numbers and schema metadata, never a row; the \
             rows a snapshot changed are the event's body, in the org's OLTP oxy_events.outbox",
        ),
    ),
    (
        "app_event_subscriptions",
        Control("app event routing: which function listens to which event type per environment"),
    ),
    (
        "app_events",
        Control(
            "app event routing metadata only (type, key, causation, size, the writer role naming \
             the body); the body stays in the org's OLTP oxy_events.outbox",
        ),
    ),
    (
        "app_function_failure_alerts",
        Control("at-most-once failure page ledger"),
    ),
    (
        "app_function_invocation_calls",
        Control(
            "per-call timing of an invocation: registry op, offset, duration, error class and the \
             identifiers its F2 span records; never SQL, values, URL paths or bodies. The console \
             copy of the platform's own spans, kept here rather than in the product ClickHouse \
             store because product capture is opt-in and off on a dev box, where the waterfall \
             would go dark; bounded by 200 calls a row and a 3-day prune",
        ),
    ),
    (
        "app_function_invocations",
        Backlog {
            holds: "invocation bookkeeping with result_body and error text",
            belongs: "result_body → org OLTP; bookkeeping stays",
        },
    ),
    ("app_functions", Control("functions per build")),
    (
        "app_llm_usage_daily",
        Control("per-app daily model-call counts: ids, names and token counts, no content"),
    ),
    ("app_members", Control("per-app membership")),
    (
        "app_platform_grants",
        Control(
            "which platform actions an org admin approved for a custom app; ids and action names",
        ),
    ),
    (
        "app_publish_attempts",
        Control("custom-app publish outcomes and stage timings; ids and refusal text only"),
    ),
    ("app_publish_tokens", Control("CI publish token hashes")),
    ("app_publishers", Control("OIDC trusted publishers")),
    (
        "app_secret_grants",
        Control("which apps may read a workspace secret"),
    ),
    (
        "app_service_accounts",
        Control("which service account a custom app acts as; two ids"),
    ),
    (
        "app_storage_usage",
        Control("app storage size rollup, for billing"),
    ),
    (
        "app_storage_usage_samples",
        Control("periodic storage size samples, for billing"),
    ),
    ("app_team_grants", Control("app access per team")),
    ("apps", Control("custom app registry")),
    (
        "artifacts",
        Backlog {
            holds: "legacy agent artifact content per message",
            belongs: "org OLTP, or drop with the legacy thread model",
        },
    ),
    ("audit_events", Control("privileged action audit")),
    (
        "automation_definitions",
        Control("compiled .automation.yml"),
    ),
    ("backfill_checkpoints", Control("backfill chunk status")),
    ("backfill_ranges", Control("user backfill windows")),
    ("camera_audit_events", Control("camera operator audit")),
    (
        "camera_domain_packs",
        Control("camera roles, VLM prompts and schema"),
    ),
    ("camera_rollout_plans", Control("edge canary rollouts")),
    ("cameras", Control("camera fleet inventory")),
    (
        "catalog_apps",
        Control(
            "which apps their publisher offers for other orgs to install: an app id, who \
             listed it and when, read before the install is served",
        ),
    ),
    (
        "catalog_install_state",
        Control(
            "whether a catalog install's store took the catalog app's production files: \
             ids, a state, the build it keeps serving, and an operator-facing error",
        ),
    ),
    (
        "chat_channel_members",
        Backlog {
            holds: "chat channel membership",
            belongs: "org OLTP, with the rest of chat; an app-level gate, not an authz fact",
        },
    ),
    (
        "chat_channels",
        Backlog {
            holds: "chat channels",
            belongs: "org OLTP",
        },
    ),
    (
        "chat_messages",
        Backlog {
            holds: "chat message bodies",
            belongs: "org OLTP",
        },
    ),
    (
        "cli_auth_codes",
        Control("hashed single-use codes for the oxyc login exchange"),
    ),
    (
        "cli_device_requests",
        Control("pending oxyc device-code approvals, hashed and swept within the hour"),
    ),
    (
        "compiled_references",
        Control("compiled cross-entity reference graph"),
    ),
    (
        "compiled_sources",
        Control("compiled semantic file text, stored once per workspace by content hash"),
    ),
    (
        "compliance_arbitrations",
        Backlog {
            holds: "operator verdicts on camera compliance reports",
            belongs: "Airhouse, beside the reports they judge",
        },
    ),
    (
        "context_document_definitions",
        Control("compiled .md context documents an agent's context: reaches"),
    ),
    (
        "custom_app_event",
        Backlog {
            holds: "app SDK events with a free-form payload",
            belongs: "Airhouse. The usage drain and record_event already append these rows to \
                      the workspace's oxy_custom_app_usage, a backfill copies the history, and \
                      every reader (oxy_custom_apps::usage_reads, the only one) reads it for a \
                      backfilled workspace. These rows go once Airhouse has retention and no \
                      app is left without an Airhouse (the counting SQL is in \
                      data-placement.md)",
        },
    ),
    (
        "custom_app_migrations",
        Control("applied schema ledger per app"),
    ),
    (
        "custom_app_usage_purges",
        Control(
            "ledger of deleted apps' usage purges still owed to Airhouse; ids and a truncated error, no usage content",
        ),
    ),
    (
        "custom_app_usage_backfill",
        Control(
            "per workspace, how far copying its usage history into its Airhouse has got: \
             timestamps, a count, a resume position and when rows were last parked in \
             Postgres after a failed Airhouse append, no usage content; the row that says \
             finished moves the workspace's usage reads and writes to Airhouse",
        ),
    ),
    (
        "custom_app_usage_report_deliveries",
        Control("which staff address was sent each usage report"),
    ),
    (
        "custom_app_usage_reports",
        Control("weekly app usage rollup: counts with org and app names, no content"),
    ),
    (
        "custom_app_view_event",
        Backlog {
            holds: "who opened which app: viewer email, session, role snapshot",
            belongs: "Airhouse. The usage drain already appends these to the workspace's \
                      oxy_custom_app_usage (W2.3b), a backfill copies the history, and the \
                      readers (oxy_custom_apps::usage_reads, the only ones) read it for a \
                      backfilled workspace; the role snapshot is resolved from control-plane \
                      tables when the row is written and travels with the fact. These rows go \
                      once Airhouse has retention and no app is left without an Airhouse (the \
                      counting SQL is in data-placement.md)",
        },
    ),
    (
        "customer_app_automation_runs",
        Backlog {
            holds: "run status with params, result summary and outputs",
            belongs: "outputs → org OLTP; status stays",
        },
    ),
    (
        "decision_builds",
        Control("which decision module builds a workspace published, and their hashes"),
    ),
    (
        "decision_control_schemas",
        Control("compiled decision model / control schema definitions"),
    ),
    (
        "decision_definitions",
        Control("compiled decision model / control schema definitions"),
    ),
    (
        "decision_environments",
        Control("which decision build each environment serves"),
    ),
    (
        "decision_run_candidates",
        Backlog {
            holds: "candidate results: org-derived metric quantiles and paired differences",
            belongs: "the workspace's Airhouse",
        },
    ),
    (
        "decision_run_scenario_metrics",
        Backlog {
            holds: "candidate × scenario metric totals, and an open run's per-entity totals per \
                    level (deleted when it closes); the run's resume checkpoint",
            belongs: "the workspace's Airhouse",
        },
    ),
    (
        "decision_runs",
        Control("decision run lifecycle, hashes, budgets and progress"),
    ),
    (
        "document_ask_sessions",
        Backlog {
            holds: "a person's conversations with the document library",
            belongs: "org OLTP",
        },
    ),
    (
        "document_ask_turns",
        Backlog {
            holds: "questions asked of the library and the answers given",
            belongs: "org OLTP",
        },
    ),
    (
        "document_categories",
        Backlog {
            holds: "the org's document category names",
            belongs: "org OLTP",
        },
    ),
    (
        "document_favorites",
        Backlog {
            holds: "one person's bookmarks on documents",
            belongs: "org OLTP",
        },
    ),
    (
        "document_versions",
        Backlog {
            holds: "each saved version of a document and what it said",
            belongs: "org OLTP; file bytes → app storage",
        },
    ),
    (
        "documents",
        Backlog {
            holds: "the org's knowledge-base and compliance documents",
            belongs: "org OLTP; file bytes → app storage",
        },
    ),
    ("device_claims", Control("device to workspace binding")),
    ("device_registry", Control("factory device identity")),
    ("device_tokens", Control("push delivery tokens")),
    ("edge_boxes", Control("edge box inventory")),
    (
        "eval_test_definitions",
        Control("compiled .test.yml eval suites"),
    ),
    (
        "experiment_designs",
        Control("insert-only versions of an experiment's design: the pre-registration record"),
    ),
    (
        "experiment_proposals",
        Control(
            "pre-registration proposal log: the request, seed, assignment and MDE of every candidate design priced",
        ),
    ),
    (
        "experiment_flips",
        Control("experiment lever flips: one row per run, unit, state and due day"),
    ),
    (
        "experiment_interims",
        Backlog {
            holds: "a live run's latest interim effect, daily target series and report JSON",
            belongs: "org OLTP; it is replaced on every reading",
        },
    ),
    (
        "experiment_results",
        Backlog {
            holds: "per-run measured effect, daily target series, compliance and report JSON",
            belongs: "Airhouse (facts: the sealed report and its series)",
        },
    ),
    (
        "experiment_runs",
        Control("experiment run lifecycle, pinned to one design version"),
    ),
    (
        "experiments",
        Control("experiment identity: one name per workspace"),
    ),
    ("feature_flags", Control("feature flags")),
    (
        "fleet_job_claims",
        Control(
            "when each fleet-wide background job is next due: job names, timestamps, a host \
             name and a build version",
        ),
    ),
    (
        "folders",
        Backlog {
            holds: "the org's document folder tree",
            belongs: "org OLTP",
        },
    ),
    ("git_namespaces", Control("git provider installs")),
    ("github_accounts", Control("user GitHub OAuth")),
    (
        "github_webhook_deliveries",
        Control(
            "the GitHub webhook's delivery ids it acted on, so a redelivered push is a no-op: \
             a GUID, the event name and a timestamp, pruned after 7 days, no repository content",
        ),
    ),
    (
        "home_user_preferences",
        Control(
            "a person's own choices about Oxy's home: which widget copies they hid and whether Today shows; no org content",
        ),
    ),
    (
        "isolation_run_tokens",
        Control(
            "the isolated agent's run tokens: the SHA-256 of each token, its run, org and workspace, expiry, \
             end time and the run's call counts; ids, a hash and counts, pruned a day after expiry, no content",
        ),
    ),
    (
        "location_external_ids",
        Control(
            "what each integration calls a place; the semantic binding and reach read it. Judgement call — review with the operating graph",
        ),
    ),
    (
        "locations",
        Control(
            "the place axis reach is computed on. Judgement call — review with the operating graph",
        ),
    ),
    (
        "logs",
        Backlog {
            holds: "legacy LLM prompts and log text per thread",
            belongs: "org OLTP, or drop with the legacy thread model",
        },
    ),
    (
        "messages",
        Backlog {
            holds: "legacy thread message content",
            belongs: "org OLTP",
        },
    ),
    (
        "metric_anomalies",
        Backlog {
            holds: "observed and expected values, segment filters, explanations and inbox status",
            belongs: "values → Airhouse; inbox state → org OLTP",
        },
    ),
    (
        "metric_anomaly_notifications",
        Control("at-most-once insight announcement ledger"),
    ),
    (
        "metric_monitor_coverage",
        Control("scan coverage bookkeeping per segment"),
    ),
    ("monitor_configs", Control("compiled .monitor.yml")),
    (
        "notification_deliveries",
        Control("per-channel delivery claims: ids, status and a reason code"),
    ),
    (
        "notification_mutes",
        Control("which channels a person turned off, per app and kind"),
    ),
    (
        "notification_notices_told",
        Control("a swept platform notice's dedupe key: who, org, kind and the subject's id"),
    ),
    (
        "notification_node_settings",
        Control(
            "what a person set at each node of a notification source: channels on or off, a floor",
        ),
    ),
    (
        "notification_platform_mutes",
        Control("which channels a person turned off, per platform notice kind"),
    ),
    (
        "notification_scope_mutes",
        Control("which channels a person turned off for a whole source or a category subtree"),
    ),
    (
        "notification_sends",
        Control("one row per notify call: ids, kind, counts, the idempotency key's hash"),
    ),
    (
        "notification_user_settings",
        Control("a person's notification pause, quiet hours, timezone and settings version"),
    ),
    (
        "notifications",
        Backlog {
            holds: "legacy title, body and link columns, written empty since content moved",
            belongs: "dropped by the contract step; content is in org OLTP oxy_inbox.messages",
        },
    ),
    (
        "oidc_issuer_trust_policies",
        Control("which tokens of a registered OIDC issuer may act as an Oxygen service account"),
    ),
    (
        "oidc_issuer_trust_policy_grants",
        Control("what a token matching an OIDC issuer trust policy is granted"),
    ),
    (
        "oidc_issuers",
        Control("the OIDC token issuers an org trusts, and where their keys come from"),
    ),
    (
        "oidc_trust_policies",
        Control("which GitHub Actions runs may act as a service account"),
    ),
    (
        "oidc_trust_policy_grants",
        Control("what a run matching a trust policy is granted"),
    ),
    ("oidc_used_jti", Control("OIDC replay ledger")),
    (
        "oltp_branch_roles",
        Control("sealed per-branch passwords for org database roles"),
    ),
    (
        "oltp_branches",
        Control("org staging-branch registry: endpoint and sealed owner"),
    ),
    (
        "oltp_change_generations",
        Control(
            "per org, environment and store, the change stream's generation counter and the \
             bump's backoff: control-plane job bookkeeping, numbers and timestamps, never a row",
        ),
    ),
    (
        "oltp_change_holds",
        Control(
            "per org, environment, writer and table, that the change stream relay stopped \
             shipping it, with the reason: names and a reason, never a row",
        ),
    ),
    (
        "oltp_change_tenant_writers",
        Control(
            "per Airhouse tenant and writer, which org's change stream relay ships the \
             oltp_<writer> schema there, so two orgs sharing a tenant never interleave one \
             schema: ids, a name and a timestamp, never a row",
        ),
    ),
    (
        "oltp_change_relays",
        Control(
            "per org and environment, when the change stream was nudged and last drained, the \
             relay's single-writer lease and its backoff after a failed pass: timestamps, a \
             count and a holder name, so the sweep never wakes an idle store",
        ),
    ),
    (
        "oltp_env_branch_roles",
        Control("sealed role credentials on an app environment's OLTP branch"),
    ),
    (
        "oltp_env_branches",
        Control("app environment OLTP-branch registry: endpoint, fork point, sealed owner"),
    ),
    (
        "oltp_roles",
        Control("org database writer roles and sealed passwords"),
    ),
    ("oltp_tenants", Control("org database registry")),
    ("org_billing", Control("Stripe subscription state")),
    ("org_frontline_members", Control("frontline membership")),
    (
        "org_home_layouts",
        Control(
            "how Oxy's own home is laid out for an org: section order and which app widgets at what size; no org content",
        ),
    ),
    ("org_invitations", Control("org invitations")),
    (
        "org_kiosk_device_apps",
        Control("which apps a frontline device may call: device and app ids"),
    ),
    (
        "org_kiosk_device_nonces",
        Control(
            "single-use nonces a frontline device signed its token requests with, the replay \
             refusal for the device token mint: a device id, a nonce and a timestamp, pruned \
             at the device's next mint once past the replay window, no org content",
        ),
    ),
    (
        "org_kiosk_devices",
        Control("kiosk enrolment and secret hashes"),
    ),
    ("org_members", Control("org membership and role")),
    (
        "org_role_members",
        Control(
            "assignments reach is derived from. Judgement call — review with the operating graph",
        ),
    ),
    (
        "org_roles",
        Control("positions assignments point at. Judgement call — review with the operating graph"),
    ),
    ("org_secrets", Control("encrypted org secrets")),
    ("org_subdomains", Control("subdomain routing")),
    (
        "org_team_members",
        Control("team membership, an authz fact"),
    ),
    ("org_teams", Control("org teams")),
    (
        "org_token_policies",
        Control("what an org asks of the API tokens that reach it, read to authorize them"),
    ),
    ("organizations", Control("org registry")),
    (
        "partner_capabilities",
        Control("partner capability ceiling"),
    ),
    ("partner_grants", Control("partner grants")),
    ("partner_orgs", Control("partner to client mapping")),
    ("partner_publish_consent", Control("client publish consent")),
    ("partner_role_bindings", Control("partner operators")),
    (
        "pipeline_fence_debts",
        Control(
            "per deleted app, the Airhouse page fences still to be cleared: ids, the app's slug, \
             environment names, timestamps and a 300-character error line; the fence rows stay \
             in Airhouse",
        ),
    ),
    (
        "pipeline_pages",
        Control(
            "an Airconductor pipeline page's identity, load id, rows per table, timing and \
             status: ids and counts; the rows themselves are in the app's Airhouse",
        ),
    ),
    (
        "pipeline_runs",
        Control(
            "an Airconductor pipeline run's status, counts, position and backfill cursor (a \
             position, capped by the host at 16 KiB), an error code with a 300-character line, \
             and its latest failed page attempt: a code, a 300-character line with credentials \
             redacted, the resource name, the attempt count and when",
        ),
    ),
    ("quickbooks_oauth_states", Control("OAuth CSRF state")),
    (
        "rate_limit_windows",
        Control(
            "fixed-window rate-limit counters shared by every replica; keys and counts, no content",
        ),
    ),
    ("reconcile_configs", Control("compiled reconcile.yml")),
    (
        "revision_fingerprints",
        Control("per-kind content hash of a compiled revision, and its semantic verdict"),
    ),
    (
        "revision_manifest",
        Control("the compiled files of a revision, by path and content hash"),
    ),
    ("revisions", Control("compile revisions")),
    (
        "schema_migration_definitions",
        Control("compiled schemas/*.sql"),
    ),
    ("seaql_migrations", Control("migration ledger")),
    ("seaql_migrations_airdynamic", Control("migration ledger")),
    ("seaql_migrations_airhouse", Control("migration ledger")),
    ("seaql_migrations_airway", Control("migration ledger")),
    ("seaql_migrations_analytics", Control("migration ledger")),
    ("seaql_migrations_cameras", Control("migration ledger")),
    ("seaql_migrations_oltp", Control("migration ledger")),
    ("seaql_migrations_orchestrator", Control("migration ledger")),
    ("seaql_migrations_workflow", Control("migration ledger")),
    ("secrets", Control("encrypted workspace secrets")),
    ("semantic_topics", Control("compiled .topic.yml")),
    ("semantic_views", Control("compiled .view.yml")),
    (
        "server_keys",
        Control(
            "secrets the deployment generates for itself: the session-signing root, the encryption-key check value, the KMS-sealed master key",
        ),
    ),
    (
        "service_accounts",
        Control("org-owned machine principals: identity and standing for API tokens"),
    ),
    (
        "simulation_definitions",
        Control("compiled .simulation.yml"),
    ),
    (
        "simulation_run_fits",
        Backlog {
            holds: "fitted coefficients per edge and period",
            belongs: "Airhouse; a judgement call, since these are synthetic worlds",
        },
    ),
    (
        "simulation_run_periods",
        Backlog {
            holds: "per-period spend and profit",
            belongs: "Airhouse; a judgement call, since these are synthetic worlds",
        },
    ),
    (
        "simulation_runs",
        Control("simulation run lifecycle and spec snapshot"),
    ),
    ("sites", Control("camera fleet sites")),
    (
        "slack_channel_defaults",
        Control("Slack channel to workspace default"),
    ),
    ("slack_installations", Control("Slack bot installs")),
    ("slack_oauth_states", Control("OAuth state")),
    ("slack_seen_events", Control("Slack event dedupe ids")),
    (
        "slack_threads",
        Control("Slack thread to Oxy thread pointer"),
    ),
    (
        "slack_user_links",
        Control("Slack user to Oxy user identity"),
    ),
    (
        "slack_user_preferences",
        Control("default workspace and agent"),
    ),
    (
        "staff_notification_preferences",
        Control("which platform emails a staff member opted out of"),
    ),
    (
        "threads",
        Backlog {
            holds: "thread header with title, input, output and references",
            belongs: "content → org OLTP; the header stays",
        },
    ),
    (
        "unifi_credentials",
        Control("pointer to the UniFi key secret"),
    ),
    ("user_credentials", Control("login credentials")),
    (
        "user_ui_preferences",
        Control(
            "a person's own choice of how Oxy draws its interface (light/dark), across orgs; no org content",
        ),
    ),
    ("users", Control("users")),
    ("verified_queries", Control("compiled verified .sql files")),
    (
        "work_items",
        Backlog {
            holds: "tasks, visits and checklists with title, body, due date and status",
            belongs: "org OLTP",
        },
    ),
    ("workspace_compiled_configs", Control("compiled config.yml")),
    (
        "workspace_factory_grants",
        Control(
            "which members an Oxy operator let into a workspace's Factory: ids and a timestamp",
        ),
    ),
    ("workspace_health_state", Control("workspace health")),
    (
        "workspace_health_transitions",
        Control("workspace health status changes, as dimension names and statuses"),
    ),
    (
        "workspace_llm_usage_daily",
        Control(
            "per-workspace daily model-call counts of platform surfaces: ids, names and token \
             counts, no content",
        ),
    ),
    ("workspace_members", Control("workspace membership")),
    (
        "workspace_compile_checks",
        Control("when each workspace's branch head is next compared with what it serves"),
    ),
    ("workspace_oxy_lockdown", Control("staff lockout")),
    (
        "workspace_periodic_ticks",
        Control(
            "when each workspace is next driven by the periodic driver, and the revision its \
             schedules were last reconciled from",
        ),
    ),
    (
        "workspace_preview_runs",
        Control("preview runs: which revision, key and target a staff preview run reads"),
    ),
    (
        "workspace_preview_schemas",
        Control("preview schema registry: names and expiry for the TTL drop"),
    ),
    (
        "workspace_preview_sources",
        Control("preview sandbox source overrides: var names and realm ids, never secrets"),
    ),
    (
        "workspace_preview_tables",
        Control("preview shadow map: which live tables a preview holds copies of"),
    ),
    (
        "workspace_previews",
        Control("which branches Oxy staff are previewing, and at which commit"),
    ),
    ("workspaces", Control("workspace registry")),
    ("world_model_configs", Control("compiled .world-model.yml")),
    (
        "world_model_events",
        Backlog {
            holds: "every org's POS orders and camera verdicts for the live feed, kept 6 hours",
            belongs: "workspace Airhouse; left until the Toast feed's future is decided",
        },
    ),
];

async fn live_tables() -> BTreeSet<String> {
    let (db, _url) = fresh_db(Schema::All).await;
    db.query_all_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = 'public' AND table_type = 'BASE TABLE'",
    ))
    .await
    .expect("list tables")
    .into_iter()
    .map(|row| row.try_get::<String>("", "table_name").expect("table_name"))
    .collect()
}

fn listed() -> BTreeSet<&'static str> {
    TABLES.iter().map(|(name, _)| *name).collect()
}

#[tokio::test]
async fn every_table_in_oxys_database_has_a_placement() {
    let listed = listed();
    let unplaced: Vec<String> = live_tables()
        .await
        .into_iter()
        .filter(|table| !listed.contains(table.as_str()))
        .collect();
    assert!(
        unplaced.is_empty(),
        "tables with no placement in tests/integration/data_placement.rs: {unplaced:?}\n\n\
         Oxy's Postgres is the control plane. A table holding identity, access, \
         configuration, job bookkeeping, billing, audit or a signal goes in as \
         Control, with the reason. A table holding anything an org's systems or \
         people produced belongs in the org's data plane instead, picked by its \
         shape: facts and history in the workspace's Airhouse, records an app \
         edits in the org's OLTP database, files in app storage. See \
         internal-docs/data-placement.md."
    );
}

#[tokio::test]
async fn every_placement_names_a_table_that_exists() {
    let live = live_tables().await;
    let stale: Vec<&str> = listed()
        .into_iter()
        .filter(|table| !live.contains(*table))
        .collect();
    assert!(
        stale.is_empty(),
        "placements for tables no migrator creates any more: {stale:?} — delete \
         their rows. A backlog row removed this way is a table that left Oxy's \
         database."
    );
}

#[test]
fn no_table_is_placed_twice() {
    assert_eq!(
        listed().len(),
        TABLES.len(),
        "a table listed twice can be control plane and backlog at once"
    );
}

#[test]
fn every_placement_says_why() {
    for (table, placement) in TABLES {
        let reasons = match placement {
            Control(why) => vec![*why],
            Backlog { holds, belongs } => vec![*holds, *belongs],
        };
        assert!(
            reasons.iter().all(|reason| !reason.trim().is_empty()),
            "{table}: a placement with no reason is an exemption, not a decision"
        );
    }
}
