//! Which `agentic_runs` rows are a customer's own work, as a SQL predicate.
//!
//! Workspace Health and `ctx.platform.facts()` count runs with
//! [`exclude_daemon_runs`], so the two cannot disagree on what a customer run is.
//!
//! [`exclude_daemon_runs`] composes [`customer_run_sql`], the rule the
//! coordinator run feed hides staff's runs with, so the two cannot drift. Both
//! are pure text over `agentic_runs`, so they sit in the kernel (domain R1,
//! from `agentic-runtime`, which re-exports this module and the metadata keys
//! at their old paths); `oxy-usage-report` re-exports it at its own old path
//! (depth F2).

/// The `metadata` key naming the custom-app environment a run was queued in
/// (`staging`, `dev-<handle>`). Absent on every production run: the seeder
/// stamps it only for a named non-production environment.
pub const RUN_ENVIRONMENT_KEY: &str = "environment";

/// The `metadata` key a run started on a preview-pinned request carries —
/// `{"workspace_preview": {"revision_id": …}}`, plus `"app_id"` for a custom
/// app's staging ask. Agentic-pipeline's `preview_stamp` writes it under
/// this name (its `RUN_STAMP` is this constant).
pub const PREVIEW_STAMP_KEY: &str = "workspace_preview";

/// Whether a run's `metadata` carries the [`PREVIEW_STAMP_KEY`] stamp, with a
/// non-null value. Moved down from `agentic_pipeline::platform::preview_stamp`
/// (depth E6), which re-exports it as `is_stamped`; in the kernel since domain R1.
pub fn is_preview_stamped(metadata: Option<&serde_json::Value>) -> bool {
    metadata
        .and_then(|m| m.get(PREVIEW_STAMP_KEY))
        .is_some_and(|v| !v.is_null())
}

/// What [`RUN_ENVIRONMENT_KEY`] would say for production, were it stamped —
/// so a row that names production outright is still the customer's.
const PRODUCTION_ENVIRONMENT: &str = "production";

/// SQL for "not queued in a non-production app environment", for a
/// hand-written statement over `agentic_runs`. `alias` qualifies the column
/// where the statement joins the table (`"r."`), and is empty otherwise; it
/// is the calling code's own text, never a request's.
pub fn in_production_sql_for(alias: &str) -> String {
    format!(
        "COALESCE({alias}metadata->>'{RUN_ENVIRONMENT_KEY}', '{PRODUCTION_ENVIRONMENT}') = \
         '{PRODUCTION_ENVIRONMENT}'"
    )
}

/// SQL for "this run is the customer's own work": not a preview's dry run,
/// not a preview-pinned run, and not a check run queued outside production.
/// `alias` as in [`in_production_sql_for`].
///
/// `IS DISTINCT FROM` keeps runs with no metadata (a bare `<>` would drop
/// them), and so do the `IS NULL` and the `COALESCE`: an untagged run is the
/// customer's.
pub fn customer_run_sql(alias: &str) -> String {
    format!(
        "({alias}metadata->>'trigger' IS DISTINCT FROM 'preview') AND \
         ({alias}metadata->'{PREVIEW_STAMP_KEY}' IS NULL) AND ({})",
        in_production_sql_for(alias)
    )
}

/// Run `source_type`s the health signal must ignore: platform daemon runs the
/// workspace never asked for.
///
/// `health_eval_workspace` above all — those rows are seeded by *this very
/// health check* (`start_health_eval_run` inserts one `agentic_runs` row per
/// workspace per `health_check.interval`, default 1h). Counting them makes the
/// check grade itself: an idle workspace's entire denominator is health runs, so
/// a broken eval task reads as "23/24 runs failed (96%)" on every tenant
/// simultaneously — including empty demo/test orgs that ran nothing at all.
///
/// The test is *whose failure it is*, not whether a human pressed a button.
/// A `health_eval_workspace` or `preagg_cycle` failure is a platform problem —
/// it says nothing about the tenant, and both fire on a timer, so they also
/// reach workspaces with no content at all. Other auto-generated runs are
/// deliberately **kept** counted, because their failure *is* a workspace fault
/// and they only exist where the workspace created the work:
/// - `compile` (auto/lazy compile on workspace-context load) fails when the
///   tenant's own `config.yml` / YAML is broken — exactly what an unhealthy
///   workspace looks like.
/// - `monitor_scan` only runs if the workspace defined a `.monitor.yml`, and
///   fails on that monitor's definition or warehouse.
/// - `anomaly_notify` (Insights delivery) only runs if that file has a
///   `notify:` block and a scan found something to announce, and fails on the
///   block's channel or the org's Slack connection.
///
/// Deliberately kept a separate list instead of folded into this crate's
/// `SYSTEM_SOURCE_TYPES`: that list also drives the coordinator run feed and the
/// per-job "Recent runs" history, where scheduled health fires are meant to stay
/// visible (see `start_health_eval_run`'s `schedule_id` stamping). A new daemon
/// `source_type` therefore has to be weighed against **both** lists.
///
/// `preview_analyze` is staff checking a *branch* (workspace previews),
/// `preview_schema_drop` the TTL drop of a preview's schemas, and
/// `preview_compare` a preview build's compare with live, `preview_airway_sample`
/// staff sampling a branch's pipeline: no such failure says anything about the
/// workspace production serves. Nor does `custom_app_staging_migrations`, a
/// custom app's staging homes migrated after a publish, nor a sandbox's
/// (`custom_app_sandbox_migrations`, `custom_app_sandbox_oltp`,
/// `custom_app_env_oltp_branch`) or its teardown
/// (`custom_app_sandbox_teardown`): staff trying a build, not the tenant's work.
/// Nor does `custom_app_usage_backfill`, the platform copying a workspace's usage
/// history to its Airhouse, nor `custom_app_usage_purge`, the platform deleting a
/// deleted app's usage facts from it, nor `app_events_relay`, the platform moving an org's
/// published events onto the queue, filed in whichever of the org's app
/// workspaces it picked. Nor does `custom_app_build_checks`, the platform
/// checking a build staging serves: a failed check is the build's, not the
/// workspace's. Nor `custom_app_production_check_failed`, what the platform
/// does after production's own check of a build failed (a notice, a rollback).
/// Nor `custom_app_build_checks_ai`, the advisory notes written on a build's
/// checks: staff's review of a build, and a note that could not be written
/// says so on the build.
/// Nor `react_memory_merge`, the platform shortening a user's agent notes
/// after their chat. Nor `custom_app_replay_forget`, the platform finishing an
/// app admin's delete of one person's session recordings. Nor `isolation_probe`,
/// staff measuring the platform's isolation backend through a workspace: a
/// failure is the backend's, not the workspace's. Nor `airdynamic_score`
/// (`task_kind::AIRDYNAMIC_SCORE_SOURCE_TYPE`), the platform's scheduled scoring
/// of a world: a module world with no build yet fails it, which is not a run the
/// tenant made.
/// Nor `airdynamic_gate` (`task_kind::AIRDYNAMIC_GATE_SOURCE_TYPE`), the platform's replay
/// of a published build: its verdict is on the build, and a failed gate is not a failed run.
/// Nor `metric_monitor_backfill` (`task_kind::METRIC_MONITOR_BACKFILL_SOURCE_TYPE`), staff
/// refitting a monitor at past origins to give an Airdynamic world its history: unlike
/// `monitor_scan`, no `.monitor.yml` asks for it, and it fails on an old worker during a
/// rolling deploy as readily as on the monitor; the workspace's own monitor health is its
/// scans'.
const NON_WORKSPACE_RUN_SOURCES: &[&str] = &[
    "health_eval_workspace",
    "preagg_cycle",
    "preview_analyze",
    "preview_schema_drop",
    "preview_compare",
    "preview_airway_sample",
    "custom_app_staging_migrations",
    "custom_app_sandbox_migrations",
    "custom_app_sandbox_oltp",
    "custom_app_env_oltp_branch",
    "custom_app_sandbox_teardown",
    "custom_app_usage_backfill",
    "custom_app_usage_purge",
    "custom_app_replay_forget",
    "app_events_relay",
    "app_table_watch",
    "oltp_changes_relay",
    "custom_app_build_checks",
    "custom_app_production_check_failed",
    "custom_app_build_checks_ai",
    "react_memory_merge",
    "isolation_probe",
    "airdynamic_score",
    "airdynamic_record",
    "airdynamic_gate",
    "metric_monitor_backfill",
];

/// SQL predicate excluding `NON_WORKSPACE_RUN_SOURCES`, for a table aliased
/// `alias` (empty for an unaliased `agentic_runs`).
///
/// Rows with a NULL `source_type` are explicitly kept: a bare `NOT IN` evaluates
/// to NULL for them, which the WHERE clause treats as false and would silently
/// drop legacy runs out of the denominator.
///
/// Two kinds of staff run cannot be told apart by `source_type` — a held
/// preview procedure run is an ordinary `workflow` run, and a custom-app check
/// run queued in `staging` or a sandbox an ordinary `app_function` run — so
/// they are told apart by what their seeder stamped on `metadata`. A staffer's
/// dry run of a branch, or check of an unpromoted build, failing says nothing
/// about the workspace production serves. That rule is not restated here: it
/// is [`customer_run_sql`], the predicate the coordinator
/// run feed hides the same runs with, so the two cannot drift. A production
/// `app_function` run carries no environment and is counted as before.
///
/// `agentic_runs` has no supporting index at all for the `created_at` window
/// every caller here filters on (PR #3381 review nit 3), so every one of
/// these queries is already an unbounded scan *before* this predicate — a
/// pre-existing condition, out of this predicate's scope to fix. Against
/// that baseline, the `metadata` predicate is a cheap residual: two more
/// per-row JSONB reads on a scan that was already reading every row in the
/// window. It stops being cheap the day
/// `agentic_runs` gets a `created_at` index and this predicate is the thing
/// keeping it non-sargable — see the follow-up in
/// `internal-docs/workspace-previews.md`.
pub fn exclude_daemon_runs(alias: &str) -> String {
    let col = format!("{alias}source_type");
    let list = NON_WORKSPACE_RUN_SOURCES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        " AND ({col} IS NULL OR {col} NOT IN ({list})) AND {}",
        customer_run_sql(alias)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_kind::{
        AIRDYNAMIC_GATE_SOURCE_TYPE, AIRDYNAMIC_RECORD_SOURCE_TYPE, AIRDYNAMIC_SCORE_SOURCE_TYPE,
        METRIC_MONITOR_BACKFILL_SOURCE_TYPE,
    };

    /// A background score run is the platform's, not the tenant's: its failure (a module world
    /// with no build, an Airhouse outage) must not count against Workspace Health.
    #[test]
    fn airdynamic_score_runs_are_not_customer_runs() {
        assert!(NON_WORKSPACE_RUN_SOURCES.contains(&AIRDYNAMIC_SCORE_SOURCE_TYPE));
        assert!(exclude_daemon_runs("r.").contains("'airdynamic_score'"));
    }

    /// A queued forecast record is the platform's too: an Airhouse outage fails it.
    #[test]
    fn airdynamic_record_runs_are_not_customer_runs() {
        assert!(NON_WORKSPACE_RUN_SOURCES.contains(&AIRDYNAMIC_RECORD_SOURCE_TYPE));
        assert!(exclude_daemon_runs("r.").contains("'airdynamic_record'"));
    }

    /// A build's replay gate is the platform checking a publish: its failure is the build's
    /// verdict, not a workspace run that failed.
    #[test]
    fn airdynamic_gate_runs_are_not_customer_runs() {
        assert!(NON_WORKSPACE_RUN_SOURCES.contains(&AIRDYNAMIC_GATE_SOURCE_TYPE));
        assert!(exclude_daemon_runs("r.").contains("'airdynamic_gate'"));
    }

    /// A forecast history backfill is staff filling an Airdynamic world's history, not a run
    /// the workspace asked for: its failure must not count against Workspace Health.
    #[test]
    fn monitor_backfill_runs_are_not_customer_runs() {
        assert!(NON_WORKSPACE_RUN_SOURCES.contains(&METRIC_MONITOR_BACKFILL_SOURCE_TYPE));
        assert!(exclude_daemon_runs("r.").contains("'metric_monitor_backfill'"));
    }
}
