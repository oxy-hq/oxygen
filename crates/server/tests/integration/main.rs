//! `oxy-server`'s integration tests — one binary, per the workspace rule (a new
//! top-level `tests/*.rs` is another full link). Add a case as a `mod`.
//!
//! They live in the composition root because they drive the API **as served**:
//! `oxy-app`'s routes together with the extracted surface crates (`/orgs` and the
//! rest of tenancy is `oxy-api-tenancy`'s), behind the one `/api` auth stack.
//! Only this crate depends on both — which is also why the notification tests
//! that span the custom-app and notifications surfaces live here. So are the
//! surfaces' route-role tests (`route_roles`), which install the real router's
//! declarations beside each surface's own.
//!
//! `decision_radish_isolate` runs a decision's JS module on `oxy-api-custom-apps`'
//! isolate through `oxy-api-decision`'s executor — two surfaces, which only this
//! crate may hold together.
//!
//! `token_auth` owns a database cloned from the per-run template, using
//! `oxy-app`'s harness included by path rather than copied (it owns the
//! template database and the stray-database sweep), so `.config/nextest.toml`
//! puts this binary in `db-per-test`.

#[path = "../../../tooling/test-utils/harness/mod.rs"]
mod common;
#[path = "../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;
#[path = "../../../notifications/api/tests/integration/notification_categories/fixture.rs"]
mod notification_fixture;
#[path = "../../../tooling/test-utils/harness/oltp_fx.rs"]
mod oltp_fx;
#[path = "../../../tenancy/api-operating-graph/tests/integration/operating_graph_fixture.rs"]
mod operating_graph_fixture;

// The decision engine in V8: the isolate is one surface's, the executor another's.
mod decision_radish_isolate;
// The Postgres session guards against a real server: the pool `main` installs
// them on, and the migration pool `run_database_migrations` opens.
mod db_session_names;
// Notifications driven through a custom app: the console's "Test notifications"
// (`oxy-api-custom-apps`, reading the catalogue through the port the
// notifications surface implements) and a notification's function action (the
// notifications surface running an app's function). Each needs both surfaces,
// and a surface may not depend on another, so they are the composition root's.
mod console_test_notification;
// The model-call gate over Postgres: where each caller's record lives.
mod llm_call_gate;
// The isolated agent's run tokens over Postgres: one token, any worker.
mod isolation_run_tokens;
// The operating graph's `ctx.org` directory and `ctx.user.reach` cases: they
// read two surfaces (depth D5).
mod operating_graph_surfaces;
// Builds on the demo seed (`oxy_server::dev::seed`), compiled only with
// `dev-tools` (on by default) since decompose SD.
#[cfg(feature = "dev-tools")]
mod notification_function_action;
// An app pipeline's source function run through the isolate by `pull_page`
// (pipelines design §5.2 step 3), on the demo seed like the case above.
#[cfg(feature = "dev-tools")]
mod pipeline_source_isolate;
// `oxy compile`'s two `#[ignore]`d CLI smoke tests, from `oxy-app`'s `platform`
// group (decompose T-small, 2026-11-24): this crate builds the binary.
mod compile;
// `oxy-route-catalog`'s tests that build the real router (decompose RT): no
// database, carved out of `db-per-test` in `.config/nextest.toml`.
mod route_catalog;
// The surfaces' route-role tests (decompose TR): the real router's declarations
// beside each surface's, which only a crate depending on both can install.
mod route_roles;
// `oxy-app`'s routing tests that build the real router, up with it (decompose
// LIFT): no database, carved out of `db-per-test` like the two above.
mod routing;
// The staff-console handlers with no extractor of their own, pinned behind the
// guard their section relies on. It builds `api_router(..)`, the unscoped
// `cleanup_stale_runs` writer, so it is pinned into `serial-db` and out of
// `db-per-test`.
mod admin_guard_pins;
mod token_auth;

// Recovery through the resolver production uses whole: the custom-app ask's
// `CallerRunResolver` (`oxy-api-custom-apps`) over `PreviewRunResolver`
// (`oxy-api-previews`), and a queued chat claimed by `ChatRunExecutor`
// (`oxy-api-threads`) and driven through that resolver. Each case needs two
// surfaces, and a surface may not depend on another (depth E6, 5/5). The
// custom-app cases build on the demo seed, so they need `dev-tools` too.
#[cfg(feature = "dev-tools")]
mod custom_app_ask_recovery;
mod queued_chat_recovery;

// The custom-app agent piece's cases (domain CA3, 2026-12-02): the one-shot ask
// (its wait, cancel, queue and caller), the run stream, the automation run and
// its queue, and the staging and preview holds of both, from
// `oxy-api-custom-apps`' group. They drive `oxy-api-custom-apps-agent`'s
// handlers and executors over `oxy-api-custom-apps`' fixtures and its
// `app.staging.held` writer, so they need both surfaces, and a surface may not
// depend on another, not even for tests (S3). They build on the demo seed, so
// they need `dev-tools` too.
#[cfg(feature = "dev-tools")]
mod ask_wait;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_caller;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_cancel;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_queue;
// The skew fallback's candidate query: only builds the environment served.
#[cfg(feature = "dev-tools")]
mod custom_app_boot;
#[cfg(feature = "dev-tools")]
mod custom_app_procedure_run_attempts;
#[cfg(feature = "dev-tools")]
mod custom_app_procedure_run_queue;
#[cfg(feature = "dev-tools")]
mod custom_app_run_stream_scope;
mod custom_app_skew_candidates;
#[cfg(feature = "dev-tools")]
mod custom_app_stream_wake;
#[cfg(feature = "dev-tools")]
mod preview_automation_run_handlers;
#[cfg(feature = "dev-tools")]
mod recovery_requester_record;
#[cfg(feature = "dev-tools")]
mod staging_agent_ask;
#[cfg(feature = "dev-tools")]
mod staging_agent_ask_handlers;
#[cfg(feature = "dev-tools")]
mod staging_automation_run_handlers;

// The promote checks' cases (domain CA3, the second cut, 2026-12-02), from
// `oxy-api-custom-apps`' group: they drive `oxy-api-custom-apps-build-checks`'
// handlers and executors over `oxy-api-custom-apps`' publish, promote and
// fixtures (and the ports it implements for the piece), so they need both
// surfaces. They build on the demo seed, so they need `dev-tools` too.
//
//   | `app_checker` | the platform checker (an `app_checker` service token in `x-api-key`): a staging page opens to it and production's does not; a `/fn` call, a form post or a `PUT` on the serve tree is refused before it runs; the app's own staging data read passes the read gate, while the ordinary gate, a production read and another workspace refuse it; through the served `/api` tree it claims, settles, reads the stylesheets of and reports a build's checks, each answer in the contract's shape, and is refused the console (the checks' own `show` and `rerun` included); it checks staging and no other environment; a sandbox agent token is refused the runner routes by the allow-list, by the handler's extractor and by the model |
//   | `build_checks` | promote checks, phase 1: a staging publish queues one checks task with its four `queued` rows before it answers, once per build; a staging rollback queues them through the promote path; the registered executor only starts the runner (one workflow dispatch to a fake GitHub, no verdict written), leaves the checks queued where no runner is configured, and closes the attempt as `error` when GitHub refuses; a person with non-production reach drives the four runner routes, a caller without it and a publish token get the bare not-found; a claim starts the build's check functions once and a settle writes their verdict; a claim after staging moved skips what needs staging; a verdict already written is never overwritten; an attempt nobody answers reads `failed` (`no_runner`, `runner_stopped`) and a rerun closes it and starts the next at once; the task kind is a platform daemon in every list and handed to the fleet |
//   | `promote_checks_production` | promote checks, phases 2 and 3: a production attempt (one kind, `production_smoke`) is claimed, reported and read back with the baseline of the build's own `changes` run; a staging claim answers the screens the manifest declares, what production serves and the limits; an attempt settles once and is handed on once, only with the flag on; the checker opens production's page, assets and beacon and makes the app's two reads, is refused everything else there, and its visits write no usage on any environment; an attempt's files round-trip on the filesystem build store, each refusal says why, the console reads them and the checker cannot, and they go with the build's row and with the app; a person marks changed screens seen once, audited; every move of production to another build queues a production attempt whose task dispatches `environment: production`, and the flag or the setting off queues nothing; a failed `production_smoke` tells the mover and the org's owners and admins and, with `auto_rollback`, rolls production back once, never again for the attempt and never after a rollback |
#[cfg(feature = "dev-tools")]
mod app_checker;
#[cfg(feature = "dev-tools")]
mod build_checks;
#[cfg(feature = "dev-tools")]
mod promote_checks_production;

// What those cases' fixtures, `#[path]`-included from the groups they came
// from, name under `crate::`.
/// `oxy-server`'s compile dispatcher, under the name the fixtures use.
mod compile_dispatcher {
    pub(crate) use oxy_server::compile_dispatcher::*;
}
/// The publisher `oxy-server`'s seam builds (domain CA3), for the tests that
/// drive a publish, a promote, a secret write or a teardown directly.
#[allow(dead_code)]
pub(crate) fn publisher() -> oxy_custom_apps::publisher::Publisher {
    oxy_server::custom_apps_publisher()
}
/// The publish entry points over the seam's publisher (domain CA3).
#[path = "../../../custom-apps/api/tests/integration/publishing.rs"]
#[allow(dead_code)]
mod publishing;
/// `oxy-server`'s workspace ports (depth G5b), under the name the fixtures use.
mod workspace_ports {
    pub(crate) use oxy_server::workspace_ports::*;
}
/// `oxy-server`'s threads requester-context adapter (domain S3-3), under the
/// name the threads fixtures use.
mod requester_contexts {
    pub(crate) use oxy_server::surface_contexts::threads::*;
}
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/custom_apps/custom_app_functions_fixture.rs"]
#[allow(dead_code)]
mod custom_app_functions_fixture;
#[path = "../../../tooling/test-utils/harness/no_compiles.rs"]
#[allow(dead_code)]
mod no_compiles;
#[path = "../../../tooling/test-utils/harness/no_monitoring.rs"]
#[allow(dead_code)]
mod no_monitoring;
#[path = "../../../tooling/test-utils/harness/open_llm_gate.rs"]
#[allow(dead_code)]
mod open_llm_gate;
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/unconfigured_preview_airhouse.rs"]
#[allow(dead_code)]
mod unconfigured_preview_airhouse;
// The fixture's serve router mounts `crate::serve_state()`, as in its own group.
#[cfg(feature = "dev-tools")]
#[allow(unused_imports)]
pub(crate) use custom_app_functions_fixture::{
    function_invoker, function_relay, serve_state, token_audit, usage_sink,
};
// This group's own since domain CA3: it starts the agent piece's ask.
#[cfg(feature = "dev-tools")]
#[allow(dead_code)]
mod custom_app_agent_ask_caller_fixture;
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/custom_apps/custom_app_procedure_run_fixture.rs"]
#[allow(dead_code)]
mod custom_app_procedure_run_fixture;
// Its halves that name the agent piece's handlers and executor (domain CA3).
#[cfg(feature = "dev-tools")]
#[allow(dead_code)]
mod custom_app_procedure_run_replica;
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/custom_apps/staging_agent_ask_fixture.rs"]
#[allow(dead_code)]
mod staging_agent_ask_fixture;
// The promote checks' cases' fixtures (domain CA3), and the names they and
// `sandbox_agent_token`'s fixture reach them by in their own group.
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/custom_apps/promote_checks_fixture.rs"]
#[allow(dead_code)]
mod promote_checks_fixture;
#[cfg(feature = "dev-tools")]
#[path = "../../../tooling/test-utils/harness/custom_apps/sandbox_agent_token_fixture.rs"]
#[allow(dead_code)]
mod sandbox_agent_token_fixture;
#[cfg(feature = "dev-tools")]
mod sandbox_agent_token {
    pub(crate) use crate::sandbox_agent_token_fixture as fixture;
}
#[cfg(feature = "dev-tools")]
mod sandbox_publish {
    #[allow(unused_imports)]
    pub(crate) use crate::promote_checks_fixture::{app_row, build_pk, bundle, input, sandbox};
}
#[cfg(feature = "dev-tools")]
mod promote_rollback {
    #[allow(unused_imports)]
    pub(crate) use crate::promote_checks_fixture::{
        audit_rows, fixture_builds, person, pointers, promote, rollback,
    };
}
#[cfg(feature = "dev-tools")]
mod promote_checks_gate {
    pub(crate) use crate::promote_checks_fixture::enable_gate;
}
#[cfg(feature = "dev-tools")]
mod app_environments_phase_1b {
    pub(crate) use crate::promote_checks_fixture::{APP, two_environments};
}
#[cfg(feature = "dev-tools")]
mod custom_apps_publish_function_artifacts {
    pub(crate) use crate::custom_app_functions_fixture::tar_gz;
}
