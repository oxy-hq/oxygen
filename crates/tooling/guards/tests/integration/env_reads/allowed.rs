//! The backlog: every `OXY_*` read outside `oxy_surface_core::config` on 2026-11-08,
//! one entry per variable and file. It shrinks and never grows: a new read goes
//! through the config module, and an entry whose site is gone is deleted
//! (`every_oxy_env_read_is_central_or_in_the_backlog` fails on a stale one).
//!
//! Regenerate the list from the scan if it drifts:
//! `python3 -I scripts/env-inventory.py --sites`.

/// `(variable, file, why it is still read there)`. A file in a custom-apps crate is
/// `@ca/<path inside the crate's src>`, whichever crate holds it
/// (`custom_apps.rs`, the one list of those crates).
pub const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "OXY_AIRHOUSE_OBS_INSECURE",
        "crates/infrastructure/airhouse/src/tenant/client.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_AIRHOUSE_POOL_CONNS_PER_IDENTITY",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_POOL_DISABLED",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_POOL_IDLE_SECS",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_POOL_MAX_APP_IDENTITIES",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_POOL_MAX_IDENTITIES",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_POOL_MAX_PREVIEW_IDENTITIES",
        "crates/composition/workspace-runtime/src/airhouse_pool.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AIRHOUSE_SNAPSHOT_WINDOW_HOURS",
        "@ca/planes/airhouse.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_APNS_TOPIC",
        "crates/notifications/api/src/simulator_push.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_APP_ADMINS",
        "@ca/core/auth.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_APP_CALL_TRACE_RETENTION_DAYS",
        "@ca/usage/call_trace_store.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_APP_EMAIL_FROM",
        "crates/infrastructure/app-core/src/emails/app_emailer.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_APP_EMAIL_LOCAL_TEST",
        "crates/infrastructure/app-core/src/emails/app_emailer.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_APP_EMAIL_REGION",
        "crates/infrastructure/app-core/src/emails/app_emailer.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_APP_ENV_OLTP_BRANCHES_MAX",
        "crates/kernel/shared/src/oltp_branch_limits.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_APP_SANDBOX_IDLE_DAYS",
        "@ca/core/sandbox_activity.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_APP_SANDBOX_MAINTENANCE_INTERVAL_SECS",
        "@ca/custom_apps_sandboxes/maintenance.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_APP_SANDBOX_OLTP_SEED_MAX_ROWS",
        "crates/infrastructure/oltp/src/sandbox_schema/seed.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_APP_SANDBOX_OLTP_SEED_MAX_TABLE_BYTES",
        "crates/infrastructure/oltp/src/sandbox_schema/seed.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_APP_SANDBOX_OLTP_SEED_MAX_TOTAL_BYTES",
        "crates/infrastructure/oltp/src/sandbox_schema/seed.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_AUDIT_ANCHOR_INTERVAL_SECS",
        "crates/infrastructure/app-core/src/audit/anchor.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AUDIT_ANCHOR_KEY_PREFIX",
        "crates/infrastructure/app-core/src/audit/anchor.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AUDIT_ANCHOR_RETENTION_DAYS",
        "crates/infrastructure/app-core/src/audit/anchor.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AUDIT_ANCHOR_S3_BUCKET",
        "crates/infrastructure/app-core/src/audit/anchor.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_AUTH_ALLOW_LOCALHOST_RETURN",
        "crates/infrastructure/app-core/src/session/ops.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_BIN",
        "crates/tooling/test-utils/src/lib.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_BUNDLE_CACHE_MAX_MB",
        "@ca/bundle_cache.rs",
        "the custom-app serve path's cache budget (in the surface since domain CA11); migrate into its config when next touched",
    ),
    (
        "OXY_CAMERAS_AIRHOUSE_CONNECT_TIMEOUT_SECS",
        "crates/infrastructure/airhouse/src/tenant/mod.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_AIRHOUSE_INGEST_TTL_SECS",
        "crates/infrastructure/airhouse/src/tenant/mod.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_AIRHOUSE_INSERT_CHUNK_ROWS",
        "crates/infrastructure/airhouse/src/tenant/mod.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_AIRHOUSE_MAX_RECONNECT_ATTEMPTS",
        "crates/infrastructure/airhouse/src/tenant/mod.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_AIRHOUSE_READ_TTL_SECS",
        "crates/infrastructure/airhouse/src/tenant/mod.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_BUFFER_MAX_ROWS",
        "crates/cameras/core/src/service/ingest_buffer.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_CLIPS_S3_BUCKET",
        "crates/cameras/core/src/service/clips.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_CLIPS_S3_KEY_PREFIX",
        "crates/cameras/core/src/service/clips.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_CLIPS_S3_PRESIGN_TTL_SECONDS",
        "crates/cameras/core/src/service/clips.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_CLIPS_S3_REGION",
        "crates/cameras/core/src/service/clips.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_EDGE_HLS_PORT",
        "crates/cameras/core/src/service/preview.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_EDGE_PLAYBACK_PORT",
        "crates/cameras/core/src/service/preview.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_EDGE_PREVIEW_PORT",
        "crates/cameras/core/src/service/preview.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_FLUSH_INTERVAL_MS",
        "crates/cameras/core/src/service/ingest_buffer.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_FLUSH_MAX_ROWS",
        "crates/cameras/core/src/service/ingest_buffer.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_INGEST_BUFFER_DISABLED",
        "crates/cameras/core/src/service/ingest_buffer.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_INGEST_MAX_FLUSH_ATTEMPTS",
        "crates/cameras/core/src/service/ingest_buffer.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_TURN_AUTH_SECRET",
        "crates/cameras/api/src/routes/mtx_auth.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERAS_TURN_AUTH_SECRET",
        "crates/cameras/api/src/routes/operator.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_HEALTH_DECODER_ERROR_LIMIT",
        "crates/cameras/core/src/service/camera_health.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_HEALTH_FPS_TARGET",
        "crates/cameras/core/src/service/camera_health.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_HEALTH_RECONNECT_LIMIT",
        "crates/cameras/core/src/service/camera_health.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_HEALTH_STALE_FRAME_SECS",
        "crates/cameras/core/src/service/camera_health.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_HEALTH_STALE_REPORT_SECS",
        "crates/cameras/core/src/service/camera_health.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_LOG_RETENTION_INFO_DAYS",
        "crates/cameras/core/src/service/log_retention.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_LOG_RETENTION_WARN_DAYS",
        "crates/cameras/core/src/service/log_retention.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CAMERA_LOG_SWEEP_INTERVAL_HOURS",
        "crates/cameras/core/src/service/log_retention.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_CLICKHOUSE_DATABASE",
        "crates/infrastructure/observability/src/backends/clickhouse/mod.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_CLICKHOUSE_PASSWORD",
        "crates/infrastructure/observability/src/backends/clickhouse/mod.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_CLICKHOUSE_URL",
        "crates/infrastructure/observability/src/backends/clickhouse/mod.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_CLICKHOUSE_USER",
        "crates/infrastructure/observability/src/backends/clickhouse/mod.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_COMPILE_BLOB_S3_BUCKET",
        "crates/infrastructure/oxy-compile/src/blob_store.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_COMPILE_MAINTENANCE_INTERVAL_SECS",
        "crates/composition/compile-runtime/src/maintenance.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_COMPILE_REFUSE_FILE_CREDENTIALS",
        "crates/infrastructure/feature-flags/src/rollout.rs",
        "deprecated env override for one release; delete with the flag's env override (feature-flags.md, section Rollout gates and their sunset)",
    ),
    (
        "OXY_COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS",
        "crates/infrastructure/feature-flags/src/rollout.rs",
        "deprecated env override for one release; delete with the flag's env override (feature-flags.md, section Rollout gates and their sunset)",
    ),
    (
        "OXY_COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS",
        "crates/infrastructure/oxy-compile/src/automation_check.rs",
        "fallback for a compile with no ConfigGate (oxy-compile cannot read flags); delete with the env override",
    ),
    (
        "OXY_COMPILE_RETENTION_DAYS",
        "crates/composition/compile-runtime/src/maintenance.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_COMPILE_STUCK_TIMEOUT_SECS",
        "crates/composition/compile-runtime/src/maintenance.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_CUSTOMER_APPS_FETCH_MAX_BYTES",
        "@ca/host/factory/capabilities.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_MAX_APPS_PER_ORG",
        "@ca/custom_apps_publish/limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_MAX_PUBLISHES_PER_HOUR",
        "@ca/custom_apps_publish/limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_REPO",
        "@ca/admin/custom_apps_scaffold.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_S3_BUCKET",
        "@ca/bundles/build_store.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_ENVIRONMENT_MAX_BYTES",
        "@ca/planes/storage/environment_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_HARD_LIMIT_BYTES",
        "@ca/planes/storage/quota.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_MAX_UPLOAD_BYTES",
        "@ca/planes/storage/mod.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET",
        "@ca/planes/storage/mod.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_SOFT_LIMIT_BYTES",
        "@ca/planes/storage/quota.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_SWEEP_BATCH",
        "@ca/planes/storage/sweeper.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOMER_APPS_STORAGE_SWEEP_INTERVAL_SECS",
        "@ca/planes/storage/sweeper.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOM_APP_UPDATES",
        "@ca/bundles/updates.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOM_DOMAIN_DOH_URL",
        "@ca/core/custom_domains/dns.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_CUSTOM_DOMAIN_SCHEME",
        "@ca/custom_domains/handoff.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_DATABASE_AUTH_MODE",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_HOST",
        "crates/composition/commands/src/worker.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DATABASE_HOST",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_MAX_CONNECTIONS",
        "crates/infrastructure/platform/src/db/client.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_MIN_CONNECTIONS",
        "crates/infrastructure/platform/src/db/client.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_NAME",
        "crates/composition/commands/src/worker.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DATABASE_NAME",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_PORT",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_REGION",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_REGION",
        "crates/infrastructure/platform/src/secrets/master_key/aws.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_SSL_MODE",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/composition/commands/src/dev/seed/seed_partners.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/composition/commands/src/serve.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/composition/commands/src/worker.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/tooling/test-utils/src/db.rs",
        "test-only helper: the shared database of in-source `#[cfg(test)]` tests",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/infrastructure/migration/src/main.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/infrastructure/oltp/src/provider/local.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/infrastructure/platform/src/db/client.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/infrastructure/platform/src/db/listener.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DATABASE_URL",
        "crates/tooling/test-utils/src/containers/mod.rs",
        "test-only helper (dev-dep crate below oxy-surface-core): CI's database for the shared test Postgres",
    ),
    (
        "OXY_DATABASE_USER",
        "crates/infrastructure/platform/src/db/auth_mode.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_DEBUG",
        "crates/server/src/logging.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_DEV_LOGIN_EMAILS",
        "crates/identity/api/src/sign_in/dev_login.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_DISABLE_INPROCESS_WORKERS",
        "crates/server/src/commands/args.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_DOCUMENT_AGENT",
        "crates/documents/api/src/ask_agent.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_EDGE_INSTALL_URL",
        "crates/cameras/api/src/routes/operator.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_ENCRYPTION_KEY",
        "crates/infrastructure/platform/src/secrets/encryption.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_FCM_SERVICE_ACCOUNT_JSON",
        "crates/notifications/api/src/fcm.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_FEATURE_FLAG_REFRESH_MS",
        "crates/infrastructure/feature-flags/src/cache.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_FLEET_CLAIM_SALT",
        "crates/cameras/api/src/routes/operator.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_FUNCTION_HEAP_LIMIT_MB",
        "@ca/isolate_heap.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_CONCURRENCY",
        "@ca/function_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_ORG_CONCURRENCY",
        "@ca/function_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_CHAIN_IN_FLIGHT",
        "@ca/custom_apps_functions/call_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_NESTED_CONCURRENCY",
        "@ca/custom_apps_functions/call_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_ORG_NESTED_CONCURRENCY",
        "@ca/custom_apps_functions/call_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_MAX_QUEUED",
        "@ca/limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_FUNCTION_QUEUE_BUDGET_SECS",
        "@ca/function_limits.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_GLOBAL_ADMINS",
        "crates/composition/commands/src/dev/seed/seed.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_GLOBAL_ADMINS",
        "crates/identity/api/src/sign_in/dev_login.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_GLOBAL_ADMINS",
        "@ca/core/auth.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_HEALTH_FAIL_RATE_DEGRADED",
        "crates/workspace-health/core/src/evaluator.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_HEALTH_FAIL_RATE_UNHEALTHY",
        "crates/workspace-health/core/src/evaluator.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_HEALTH_MIN_RUNS",
        "crates/workspace-health/core/src/evaluator.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_HEALTH_REALERT_HOURS",
        "crates/workspace-health/core/src/alert.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_HEALTH_WINDOW_HOURS",
        "crates/workspace-health/core/src/evaluator.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_IDE_DEFER_AIRWAY",
        "crates/composition/commands/src/drivers/drive_policy.rs",
        "the ide's queue-selection rollout gates; make them `Rollout` registry flags when next touched (worker-fleet.md)",
    ),
    (
        "OXY_IDE_DEFER_QUEUE_WORK",
        "crates/composition/commands/src/drivers/drive_policy.rs",
        "the ide's queue-selection rollout gates; make them `Rollout` registry flags when next touched (worker-fleet.md)",
    ),
    (
        "OXY_IDE_UPSTREAM",
        "crates/server/src/ide_proxy.rs",
        "read at the call site with its default (moved from oxy-app unchanged, decompose G3, then to oxy-server unchanged, domain S2-j); migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_IMAGE_TAG",
        "crates/infrastructure/telemetry/src/image_tag.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_INPROC_GLOBAL_WORKER",
        "crates/composition/commands/src/drivers/recovery.rs",
        "#3990 edits this file: migrate with it",
    ),
    (
        "OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS",
        "crates/composition/commands/src/drivers/recovery.rs",
        "#3990 edits this file: migrate with it",
    ),
    (
        "OXY_LATENCY_WORKER_INTERVAL_MS",
        "crates/composition/commands/src/drivers/recovery.rs",
        "#3990 edits this file: migrate with it",
    ),
    (
        "OXY_LOG_FORMAT",
        "crates/server/src/logging.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_LOG_LEVEL",
        "crates/infrastructure/observability/src/telemetry.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_LOG_LEVEL",
        "crates/server/src/logging.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_MAX_INFLIGHT_PER_WORKSPACE",
        "crates/server/src/admission.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_MAX_INFLIGHT_REQUESTS",
        "crates/server/src/admission.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_METRICS_PORT",
        "crates/server/src/metrics_server.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_MIN_EDGE_PROTOCOL_VERSION",
        "crates/cameras/core/src/service/updates.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_OAUTH_REDIRECT_ORIGIN",
        "crates/github/api/src/state.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_OAUTH_REDIRECT_ORIGIN",
        "crates/identity/api/src/sign_in/ops.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_OBSERVABILITY_BACKEND",
        "crates/server/src/commands/start.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_OBSERVABILITY_BACKEND",
        "crates/server/src/observability_boot.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_OBSERVABILITY_BACKEND",
        "crates/server/src/main.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_OBSERVABILITY_LOG_LEVEL",
        "crates/infrastructure/observability/src/telemetry.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_OLTP_ADMIN_URL",
        "crates/server/src/commands/start.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_OLTP_ADMIN_URL",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_BRANCH_HISTORY_HOURS",
        "crates/kernel/shared/src/oltp_branch_limits.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_NEON_API_KEY",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_NEON_ORG_ID",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_PG_VERSION",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_PROVIDER",
        "crates/server/src/commands/start.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_OLTP_PROVIDER",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OLTP_REGION",
        "crates/infrastructure/oltp/src/config.rs",
        "OLTP provider setting (`oltp::config` groups its own)",
    ),
    (
        "OXY_OPS_ALLQUIET_FUNCTION_FAILURES_URL",
        "@ca/custom_apps_functions/failure_incident.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_OPS_SLACK_BOT_TOKEN",
        "crates/workspace-health/core/src/eval_pass.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_OPS_SLACK_CHANNEL",
        "crates/workspace-health/core/src/eval_pass.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_OTEL_FILTER",
        "crates/infrastructure/telemetry/src/otel.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_OWNER",
        "crates/access/core/src/oxy_owner_guard.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_PREVIEW_COW_MAX_ROWS",
        "crates/infrastructure/airhouse/src/preview_sql/mod.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_PREVIEW_DIFF_MAX_ROWS",
        "crates/previews/api/src/compare/table.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_MAINTENANCE_INTERVAL_SECS",
        "crates/previews/api/src/maintenance.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_RUNS",
        "crates/previews/core/src/queue/run.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_RUN_MAX_MINUTES",
        "crates/previews/core/src/queue/ceiling.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_SAMPLE_MAX_SECS",
        "crates/previews/api/src/sample.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_SCHEMA_TTL_HOURS",
        "crates/previews/core/src/registry/mod.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_PREVIEW_SQL_CORPUS",
        "crates/kernel/sql-rules/src/sql_kind_corpus.rs",
        "test-only module (`#[cfg(test)] #[path]` in sql_kind.rs): a hand-run corpus",
    ),
    (
        "OXY_PUBLIC_URL",
        "crates/cameras/api/src/routes/operator.rs",
        "cameras domain setting; migrate into a cameras config in that crate",
    ),
    (
        "OXY_RECONCILE_PCT_UNHEALTHY",
        "crates/workspace-health/api/src/reconcile_runner.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_RECONCILE_REPORT_TIMEOUT_SECS",
        "crates/workspace-health/api/src/reconcile_runner.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_REQUEST_TIMEOUT_SECS",
        "crates/server/src/router/middlewares/timeout.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_ROLE",
        "crates/infrastructure/platform/src/db/client.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_ROLE",
        "crates/infrastructure/platform/src/secrets/encryption.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_ROLE",
        "crates/server/src/main.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_SEED_ALLOW_REMOTE",
        "crates/composition/commands/src/dev/seed/seed_partners.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_SERVICE_NAME",
        "crates/infrastructure/observability/src/telemetry.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_SESSION_COOKIE_DOMAIN",
        "crates/identity/api-frontline/src/frontline_kiosk_cookie.rs",
        "read at the call site; migrate when the module is next changed",
    ),
    (
        "OXY_SESSION_COOKIE_DOMAIN",
        "crates/infrastructure/app-core/src/session/ops.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SESSION_COOKIE_FORCE_SECURE",
        "crates/infrastructure/app-core/src/session/ops.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SKIP_MIGRATIONS",
        "crates/server/src/cli/commands/migrate.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_SMOKE_AGENT_TIMEOUT_SECS",
        "crates/workspace-health/core/src/smoke/config.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SMOKE_CONCURRENCY",
        "crates/workspace-health/core/src/smoke/config.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SMOKE_PROBE_TIMEOUT_SECS",
        "crates/workspace-health/core/src/smoke/config.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SMOKE_TOTAL_TIMEOUT_SECS",
        "crates/workspace-health/core/src/smoke/config.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_SOURCE_UPLOAD_ZONE",
        "crates/agentic/airway/src/upload_zone.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_STAGING_AIRHOUSE_MIGRATION_DEADLINE_SECS",
        "@ca/custom_apps_nonproduction/staging_task_executor.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_STATE_DIR",
        "crates/composition/config-loader/src/config/storage.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_STATE_DIR",
        "@ca/bundles/build_store.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_STATE_DIR",
        "@ca/planes/storage/local.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_STATE_DIR",
        "crates/infrastructure/platform/src/secrets/encryption.rs",
        "platform infrastructure (Postgres, secrets) below oxy-surface-core; migrate when oxy-platform grows a config",
    ),
    (
        "OXY_STATE_DIR",
        "crates/kernel/shared/src/state_dir.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_STDERR_CAPTURE",
        "crates/infrastructure/telemetry/src/stderr_capture.rs",
        "telemetry and logging bootstrap, read before the app layer exists",
    ),
    (
        "OXY_TASK_QUEUE_DEAD_RETENTION_DAYS",
        "crates/infrastructure/airconductor/queue/src/background.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_TASK_QUEUE_RETENTION_DAYS",
        "crates/infrastructure/airconductor/queue/src/background.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_TASK_QUEUE_RETENTION_INTERVAL_SECS",
        "crates/infrastructure/airconductor/queue/src/background.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_TOAST_BASE_URL",
        "crates/workspace-health/core/src/reconcile/toast/mod.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_UPDATE_GOLDEN",
        "@ca/env_policy/golden.rs",
        "custom-apps domain setting; migrate into oxy-custom-apps' own config",
    ),
    (
        "OXY_VAPID_PRIVATE_KEY",
        "crates/notifications/api/src/web_push.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_VAPID_PUBLIC_KEY",
        "crates/notifications/api/src/web_push.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_VAPID_SUBJECT",
        "crates/notifications/api/src/web_push.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_WORKER_HEALTH_PORT",
        "crates/composition/commands/src/worker.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
    (
        "OXY_WORKER_MAX_INFLIGHT",
        "crates/infrastructure/airconductor/worker/src/worker.rs",
        "below oxy-surface-core in the dependency graph; a config of its own crate when next touched",
    ),
    (
        "OXY_WORKER_MAX_INFLIGHT",
        "crates/server/src/worker_metrics.rs",
        "read at the call site with its default; migrate to BootConfig when the module is next changed",
    ),
    (
        "OXY_WORKER_RECOVERY_INTERVAL_SECS",
        "crates/composition/commands/src/worker.rs",
        "CLI command switch read at the call site; migrate with the command's next change",
    ),
];

/// Files a sibling PR is adding or rewriting, allowed whole (prefix match) and
/// allowed to be absent, so neither PR breaks the other's build when it merges.
/// Delete an entry once that PR has landed and its reads are listed above or
/// migrated.
pub const ALLOWED_PENDING_PREFIXES: &[(&str, &str)] = &[
    (
        "crates/infrastructure/app-core/src/rate_limit.rs",
        "#3989: the rate limiter; migrate with it",
    ),
    (
        "crates/server/src/drivers/periodic/",
        "#3990: the periodic driver; migrate with it",
    ),
];
