//! The typed boot configuration: every deployment `OXY_*` variable the app
//! layer reads, parsed once, with its default and its validation in one place.
//!
//! Before this module each read site did its own `std::env::var("OXY_…")`, with
//! the default encoded wherever the variable happened to be read (265 distinct
//! variables across the crates, 92 of them read directly in `oxy-app` alone).
//! The inventory, `internal-docs/configuration.md`, is generated from those
//! sites by `scripts/env-inventory.py`; the guard test
//! `crates/tooling/guards/tests/integration/env_reads/` fails a new read outside this module.
//!
//! Two ways in, by design:
//!
//! * [`BootConfig::init`] — the server commands (`oxy serve`, `oxy worker`) call
//!   it first thing. It parses the environment **once**, refuses to boot on a
//!   value it cannot use (the error names the variable), and keeps the result
//!   for the process's life.
//! * [`BootConfig::current`] — what every read site calls. After `init` it is
//!   the stored config; before it (tests, `oxy run`, a CLI command that never
//!   boots a server) it is a fresh, lenient parse of the environment, so a test
//!   that sets a variable and calls the function under test still sees its
//!   value, exactly as the scattered reads behaved.
//!
//! Parsing never panics and never fails: a malformed value is kept as what it
//! is (an unrecognised role, an unparseable URL) so that [`BootConfig::validate`]
//! can name it and the lenient path can fall back to the old behaviour.

pub mod admission;
pub mod airdynamic_module;
pub mod airhouse_pool;
pub mod anomaly_retention;
pub mod app_checks;
pub mod app_invocation_retention;
pub mod camera_alerts;
pub mod database;
pub mod database_direct;
pub mod decision_retention;
pub mod decision_runs;
pub mod duckdb;
pub mod execution_limits;
pub mod function_cpu_limit;
pub mod function_sandbox;
pub mod isolation;
pub mod isolation_proxy;
pub mod metering;
pub mod migration_session;
pub mod notification_delivery_retention;
pub mod notification_retention;
pub mod ops_slack;
pub mod preagg;
pub mod retention;
pub mod role;
pub mod worker_pool;

use std::sync::{Arc, OnceLock};

pub use admission::AdmissionConfig;
pub use airdynamic_module::AirdynamicModuleConfig;
pub use airhouse_pool::AirhousePoolConfig;
pub use app_checks::AppChecksConfig;
pub use database::DatabaseSessionConfig;
pub use database_direct::DatabaseDirectConfig;
pub use decision_retention::DecisionRetentionConfig;
pub use decision_runs::DecisionRunsConfig;
pub use duckdb::DuckDbConfig;
pub use function_sandbox::FunctionSandboxConfig;
pub use isolation::IsolationConfig;
pub use isolation_proxy::IsolationProxyConfig;
pub use metering::MeteringConfig;
pub use ops_slack::OpsSlackConfig;
pub use retention::RunRetentionSetting;
pub use role::RoleSetting;
pub use worker_pool::WorkerPoolConfig;

/// A value the deployment set that the process cannot use. The message names
/// the variable, its value and what was expected, so the fix is one line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{var}={value:?}: {problem}")]
pub struct ConfigError {
    pub var: &'static str,
    pub value: String,
    pub problem: String,
}

/// Everything below `oxy-app` reads about its deployment from the environment.
/// One field per concern; each knows its own variables and defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootConfig {
    /// `OXY_ROLE`: this process's fleet role, as the deployment set it.
    pub role: RoleSetting,
    // The hosts and zones this deployment answers on are not here since
    // domain S2-c: `oxy_host_dispatch::hosts::HostsConfig` is parsed, validated
    // and installed by `oxy-server` beside `BootConfig::init`
    // (`crates/server/src/boot_config.rs`), so app-core names no host crate.
    /// `OXY_INTERNAL_ORGS`: the orgs Oxy operates for itself
    /// (`crate::internal_orgs`). Entries that are not UUIDs are skipped with a
    /// warning there, not here, so one typo never drops the list.
    pub internal_orgs: Vec<uuid::Uuid>,
    /// `OXY_SERVICE_TOKENS`: the platform services configured as code, as the
    /// deployment set it. Strict: `oxy-server` parses it
    /// (`crates/server/src/boot_config.rs`, via `oxy_authn::token::service`)
    /// beside `BootConfig::init`, and a value it cannot parse refuses the boot.
    pub service_tokens: Option<String>,
    /// `OXY_RUN_RETENTION_DAYS`: how long a finished run is kept.
    pub run_retention: RunRetentionSetting,
    /// What the staff console's resource meters may assume: the fleet's
    /// monthly cost and the isolate heap ceiling. Both permissive — an
    /// unconfigured deployment still serves the console, with less on it.
    pub metering: MeteringConfig,
    /// How a worker runs decision runs: each in its own memory-limited process.
    pub decision_runs: DecisionRunsConfig,
    /// What a finished decision run keeps, and for how long (DE-12). Lenient: a value
    /// it cannot read keeps everything of that kind, with a warning.
    pub decision_retention: DecisionRetentionConfig,
    /// The limits an Airdynamic world module's call runs under: heap and wall time.
    pub airdynamic_module: AirdynamicModuleConfig,
    /// `OXY_APP_INVOCATION_RETENTION_DAYS`: days an Oxy Function invocation row
    /// is kept before the custom-app retention sweep deletes it. Lenient: a
    /// value it cannot read is the default (`app_invocation_retention`).
    pub app_invocation_retention_days: u32,
    /// `OXY_NOTIFICATION_DELIVERY_RETENTION_DAYS`: days a delivery attempt is
    /// kept in `notification_deliveries` before the retention sweep deletes it.
    /// Lenient: a value it cannot read is the default
    /// (`notification_delivery_retention`).
    pub notification_delivery_retention_days: u32,
    /// `OXY_NOTIFICATION_RETENTION_DAYS`: days a notification stays in the
    /// inbox before the inbox retention sweep deletes it, its send and its
    /// content. Lenient: a value it cannot read is the default, 30
    /// (`notification_retention`).
    pub notification_retention_days: u32,
    /// `OXY_ANOMALY_RETENTION_DAYS`: days a closed insight (an anomaly event
    /// dismissed or acknowledged) stays readable before the anomaly retention
    /// sweep deletes it. Lenient: a value it cannot read is the default, 90
    /// (`anomaly_retention`).
    pub anomaly_retention_days: u32,
    /// `OXY_FUNCTION_CPU_LIMIT_MS`: CPU time one Oxy Function invocation may
    /// use before its isolate is terminated. `None` when turned off with `0`.
    /// Lenient: a value it cannot read is the default (`function_cpu_limit`).
    pub function_cpu_limit_ms: Option<u64>,
    /// `OXY_FUNCTION_WARM_SANDBOXES` and `OXY_FUNCTION_SANDBOX_FAIL_CLOSED`:
    /// how many sandbox children a process keeps ready, and whether one that
    /// cannot be started sheds or fails the run instead of falling back.
    /// Permissive (`function_sandbox`).
    pub function_sandbox: FunctionSandboxConfig,
    /// What the Airhouse connection pool may hold open. Permissive: an
    /// unconfigured deployment gets a conservative ceiling rather than none.
    pub airhouse_pool: AirhousePoolConfig,
    /// `OXY_CAMERA_ALERTS_SKIP_WORKSPACES`: the workspaces the camera health
    /// alerter leaves out. Lenient: an entry that is not a UUID is skipped
    /// (`camera_alerts`).
    pub camera_alerts_skip_workspaces: Vec<uuid::Uuid>,
    /// How the promote checks' runner is started: the GitHub Actions workflow
    /// dispatched for every build that reaches staging. Permissive: unset, no
    /// runner starts and the checks stay queued.
    pub app_checks: AppChecksConfig,
    /// What a server-side in-process DuckDB may use. Permissive: unset, each
    /// limit is derived from the container (`oxy_duckdb_limits`).
    pub duckdb: DuckDbConfig,
    /// `OXY_PREAGG_LEFTOVER_SWEEP`: whether the pre-aggregation cycle sweeps
    /// leftover rollup tables (`preagg`). Off unless set to `1`/`true`.
    pub preagg_leftover_sweep: bool,
    /// `AIRHOUSE_CATALOG`, default `lake`: the DuckLake catalog that sweep
    /// lists from (`preagg`).
    pub preagg_ducklake_catalog: String,
    /// `OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET`, as the document library reads it:
    /// the custom-app asset bucket, which documents sign into under their own
    /// `org-documents/` prefix (`oxy_api_documents::storage`). `None` when
    /// unset or blank. The custom-apps core reads the same variable for
    /// `ctx.storage` itself (`planes/storage`).
    pub documents_bucket: Option<String>,
    /// How much one replica takes on before it sheds: the request ceiling, the
    /// open-stream ceiling, and one workspace's share of each. Permissive.
    pub admission: AdmissionConfig,
    /// The server-side timeouts of the control-plane Postgres pool's sessions.
    /// Permissive.
    pub database: DatabaseSessionConfig,
    /// Where the control-plane sessions that must outlive one transaction
    /// (`LISTEN`, the migration lock) connect when not where the pool does.
    /// Strict: a value that would quietly fall back to the pool's endpoint
    /// refuses the boot ([`database_direct`]).
    pub database_direct: DatabaseDirectConfig,
    /// `OXY_MIGRATION_LOCK_TIMEOUT_SECS`: seconds a schema-migration statement
    /// may wait for a lock before it is cancelled and the migrate step fails
    /// (`migration_session`). `None` is no timeout, which only `0` asks for;
    /// unset or unreadable is the default, 5.
    pub migration_lock_timeout_secs: Option<u64>,
    /// `OXY_RESULT_CACHE_MAX_MB`: the resident-byte budget of the custom-app
    /// data-plane result cache, in megabytes, as the deployment set it. `None`
    /// when unset or not a positive integer, and the cache's own default (64)
    /// then applies (`oxy_workspace_runtime::result_cache`, which `oxy-server`
    /// hands this to at boot).
    pub result_cache_max_mb: Option<usize>,
    /// The ops Slack channel: the bot token, the paging channel, and where the
    /// weekly statement report goes (`ops_slack`). Permissive.
    pub ops_slack: OpsSlackConfig,
    /// `OXY_AIRWAY_AMBIENT_READ_PREFIXES`: the extra local paths and object-store
    /// prefixes an Airway source may read with the server's own credentials,
    /// beyond each workspace's upload zone, comma-separated and as written
    /// (blank entries dropped). Empty when unset: only the zone is readable.
    /// `oxy-server` hands it to `agentic_airway::ambient_read` at boot, which
    /// refuses the boot on an entry it cannot use.
    pub airway_ambient_read_prefixes: Vec<String>,
    /// `OXY_AIRWAY_EGRESS_ALLOW_HOSTS`: the hosts (`host`, `host:port`), IP
    /// addresses and CIDR ranges an Airway source may make the server connect
    /// to beyond the public internet, comma-separated and as written (blank
    /// entries dropped). Empty when unset: only public addresses. `oxy-server`
    /// hands it to `agentic_airway::egress` at boot, which refuses the boot on
    /// an entry it cannot use.
    pub airway_egress_allow_hosts: Vec<String>,
    /// `OXY_ISOLATION_*`: which isolation port `oxy-server` installs, as
    /// written; it parses them and refuses the boot on a bad one
    /// ([`isolation`]).
    pub isolation: IsolationConfig,
    /// `OXY_ISOLATION_PROXY_*`: where the model proxy listens and what a guest
    /// calls ([`isolation_proxy`]).
    pub isolation_proxy: IsolationProxyConfig,
    /// `OXY_WORKER_POOL` and `OXY_AIRWAY_POOL`: whether this process is the
    /// airway pool, and whether airway runs have one. Strict on spelling
    /// ([`worker_pool`]); what they mean per role is `oxy-commands`'
    /// `drivers::drive_policy`.
    pub worker_pools: WorkerPoolConfig,
    /// `OXY_WORKER_EXECUTION_LIMITS`: whether a worker ends a task that
    /// outlives its kind's execution limit. On unless the deployment says
    /// `off` ([`execution_limits`]).
    pub worker_execution_limits: bool,
}

static BOOT: OnceLock<Arc<BootConfig>> = OnceLock::new();

/// A comma-separated value's entries, trimmed, blank ones dropped.
/// `name`'s comma list, or empty when the variable is unset.
fn comma_list_var(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Vec<String> {
    var(name).map(|v| comma_list(&v)).unwrap_or_default()
}

fn comma_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `OXY_RESULT_CACHE_MAX_MB`: a positive whole number of megabytes; anything
/// else is unset.
fn result_cache_max_mb(var: &dyn Fn(&str) -> Option<String>) -> Option<usize> {
    var("OXY_RESULT_CACHE_MAX_MB")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|mb| *mb > 0)
}

impl BootConfig {
    /// Parse a configuration from `var`, a lookup over variable names. Lenient:
    /// never fails, see [`BootConfig::validate`] for the strict half. Tests pass
    /// a closure over a map instead of mutating the process environment.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            role: RoleSetting::parse(var("OXY_ROLE")),
            internal_orgs: crate::internal_orgs::parse_internal_orgs(
                var("OXY_INTERNAL_ORGS").as_deref(),
            ),
            service_tokens: var("OXY_SERVICE_TOKENS"),
            run_retention: RunRetentionSetting::parse(var("OXY_RUN_RETENTION_DAYS")),
            metering: MeteringConfig::parse(var),
            decision_runs: DecisionRunsConfig::parse(var),
            decision_retention: DecisionRetentionConfig::parse(var),
            airdynamic_module: AirdynamicModuleConfig::parse(var),
            app_invocation_retention_days: app_invocation_retention::parse(var),
            notification_delivery_retention_days: notification_delivery_retention::parse(var),
            notification_retention_days: notification_retention::parse(var),
            anomaly_retention_days: anomaly_retention::parse(var),
            function_cpu_limit_ms: function_cpu_limit::parse(var),
            function_sandbox: FunctionSandboxConfig::parse(var),
            airhouse_pool: airhouse_pool::parse(var),
            camera_alerts_skip_workspaces: camera_alerts::parse(var),
            app_checks: AppChecksConfig::parse(var),
            duckdb: duckdb::parse(var),
            preagg_leftover_sweep: preagg::parse_leftover_sweep(var),
            preagg_ducklake_catalog: preagg::parse_ducklake_catalog(var),
            documents_bucket: var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET")
                .filter(|b| !b.trim().is_empty()),
            admission: AdmissionConfig::parse(var),
            database: DatabaseSessionConfig::parse(var),
            database_direct: DatabaseDirectConfig::parse(var),
            migration_lock_timeout_secs: migration_session::parse_lock_timeout_secs(var),
            result_cache_max_mb: result_cache_max_mb(var),
            ops_slack: OpsSlackConfig::parse(var),
            airway_ambient_read_prefixes: comma_list_var(var, "OXY_AIRWAY_AMBIENT_READ_PREFIXES"),
            airway_egress_allow_hosts: comma_list_var(var, "OXY_AIRWAY_EGRESS_ALLOW_HOSTS"),
            isolation: IsolationConfig::parse(var),
            isolation_proxy: IsolationProxyConfig::parse(var),
            worker_pools: WorkerPoolConfig::parse(var),
            worker_execution_limits: execution_limits::parse(var),
        }
    }

    /// Parse the process environment, leniently.
    pub fn from_env() -> Self {
        Self::parse(&|name| std::env::var(name).ok())
    }

    /// The first value the deployment set that this process cannot use, if any.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.role.validate()?;
        self.run_retention.validate()?;
        self.worker_pools.validate()?;
        self.database_direct.validate()
    }

    /// Parse the environment once for this process and keep it. Called first
    /// by the server commands; a value that fails [`BootConfig::validate`]
    /// refuses the boot with an error naming the variable. A second call
    /// returns what the first stored.
    pub fn init() -> Result<Arc<Self>, ConfigError> {
        if let Some(stored) = BOOT.get() {
            return Ok(Arc::clone(stored));
        }
        let parsed = Self::from_env();
        parsed.validate()?;
        Ok(Arc::clone(BOOT.get_or_init(|| Arc::new(parsed))))
    }

    /// This process's configuration: what [`BootConfig::init`] stored, or, in a
    /// process that never called it, a fresh lenient parse of the environment.
    pub fn current() -> Arc<Self> {
        match BOOT.get() {
            Some(stored) => Arc::clone(stored),
            None => Arc::new(Self::from_env()),
        }
    }

    /// Whether [`BootConfig::init`] has run in this process.
    pub fn is_initialised() -> bool {
        BOOT.get().is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use oxy_shared::fleet_role::Role;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn parse(pairs: &[(&str, &str)]) -> BootConfig {
        let map = env(pairs);
        BootConfig::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn an_empty_environment_parses_and_validates() {
        let cfg = parse(&[]);
        assert_eq!(cfg.role, RoleSetting::Unset);
        assert!(cfg.internal_orgs.is_empty());
        assert!(cfg.camera_alerts_skip_workspaces.is_empty());
        assert_eq!(cfg.service_tokens, None);
        assert_eq!(cfg.run_retention.days(), Some(90));
        assert_eq!(cfg.app_invocation_retention_days, 200);
        assert_eq!(cfg.notification_delivery_retention_days, 90);
        assert_eq!(cfg.notification_retention_days, 30);
        assert_eq!(cfg.anomaly_retention_days, 90);
        assert!(!cfg.preagg_leftover_sweep);
        assert_eq!(cfg.documents_bucket, None);
        assert_eq!(cfg.result_cache_max_mb, None);
        assert_eq!(cfg.migration_lock_timeout_secs, Some(5));
        assert_eq!(cfg.ops_slack.db_report_target(), None);
        assert!(cfg.airway_ambient_read_prefixes.is_empty());
        assert!(cfg.airway_egress_allow_hosts.is_empty());
        assert_eq!(cfg.worker_pools, WorkerPoolConfig::default());
        assert!(cfg.worker_execution_limits);
        assert_eq!(cfg.validate(), Ok(()));
    }

    /// Entries are trimmed and blanks (a trailing comma) dropped; their meaning
    /// is `agentic_airway::ambient_read`'s to judge at boot.
    #[test]
    fn the_airway_ambient_read_prefixes_are_a_comma_list() {
        let cfg = parse(&[(
            "OXY_AIRWAY_AMBIENT_READ_PREFIXES",
            " /data/ue , s3://legacy-bucket/reports,, ",
        )]);
        assert_eq!(
            cfg.airway_ambient_read_prefixes,
            vec![
                "/data/ue".to_string(),
                "s3://legacy-bucket/reports".to_string()
            ]
        );
        assert!(
            parse(&[("OXY_AIRWAY_AMBIENT_READ_PREFIXES", " , ")])
                .airway_ambient_read_prefixes
                .is_empty()
        );
    }

    /// Same shape as the ambient-read prefixes: `agentic_airway::egress`
    /// judges each entry at boot.
    #[test]
    fn the_airway_egress_allow_hosts_are_a_comma_list() {
        let cfg = parse(&[(
            "OXY_AIRWAY_EGRESS_ALLOW_HOSTS",
            " localhost , db.example.com:5432,,10.20.0.0/16 ",
        )]);
        assert_eq!(
            cfg.airway_egress_allow_hosts,
            vec![
                "localhost".to_string(),
                "db.example.com:5432".to_string(),
                "10.20.0.0/16".to_string()
            ]
        );
    }

    /// A budget of nothing would be the unbounded cache the budget replaced,
    /// so `0` reads as unset, like any value that is not a count of megabytes.
    #[test]
    fn the_result_cache_budget_is_megabytes_or_unset() {
        let var = "OXY_RESULT_CACHE_MAX_MB";
        assert_eq!(parse(&[(var, " 16 ")]).result_cache_max_mb, Some(16));
        for unusable in ["0", "-4", "64MB", ""] {
            assert_eq!(
                parse(&[(var, unusable)]).result_cache_max_mb,
                None,
                "{unusable:?}"
            );
        }
    }

    /// The document library's bucket is the custom-app asset bucket, by the
    /// kernel's name for it; a blank value is unset, as the core reads it.
    #[test]
    fn the_documents_bucket_is_the_asset_bucket_and_blank_is_unset() {
        let var = oxy_shared::custom_apps_planes::storage::BUCKET_VAR;
        assert_eq!(
            parse(&[(var, "oxy-assets")]).documents_bucket.as_deref(),
            Some("oxy-assets")
        );
        assert_eq!(parse(&[(var, "  ")]).documents_bucket, None);
    }

    #[test]
    fn a_full_environment_lands_in_typed_fields() {
        let cfg = parse(&[
            ("OXY_ROLE", "serve"),
            ("OXY_API_URL", "https://app-dev.oxygen-hq.com/api"),
            ("OXY_INTERNAL_ORGS", "0f8e2b9c-3a51-4d6e-9c1f-2b7a4e5d6c01"),
        ]);
        assert_eq!(cfg.role, RoleSetting::Set(Role::Serve));
        assert_eq!(cfg.internal_orgs.len(), 1);
        assert_eq!(cfg.validate(), Ok(()));
    }

    #[test]
    fn validation_names_the_variable_and_the_value() {
        let err = parse(&[("OXY_ROLE", "compile")]).validate().unwrap_err();
        assert_eq!(err.var, "OXY_ROLE");
        assert_eq!(err.value, "compile");
        assert!(
            err.to_string().starts_with("OXY_ROLE=\"compile\": "),
            "{err}"
        );
    }

    /// `current()` before `init()` reads the environment afresh, which is what
    /// lets the host-dispatch tests set a variable and call the function.
    #[test]
    fn current_before_init_is_a_fresh_parse() {
        assert!(
            !BootConfig::is_initialised(),
            "no test in this binary may call init()"
        );
        let a = BootConfig::current();
        let b = BootConfig::current();
        assert_eq!(*a, *b);
        assert!(
            !Arc::ptr_eq(&a, &b),
            "a fresh parse each time, not a cached one"
        );
    }
}
