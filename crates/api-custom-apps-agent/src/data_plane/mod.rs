//! The custom-app data plane's query routes: what a bundle's `ctx`-less reads
//! go through from the browser, same-origin.
//!
//! - `POST /api/projects/{project_id}/query` ([`query::run_query`]) — SQL (or
//!   a semantic query, by shape) against one of the project's databases.
//! - `POST /api/projects/{project_id}/semantic-query`
//!   ([`semantic_query::run_semantic_query`]) — a semantic query compiled from
//!   the promoted revision's model.
//! - `POST /api/projects/{project_id}/boot` ([`boot::run_boot`]) — a first
//!   screen's `/query` and `/semantic-query` reads in one request, behind one
//!   gate, each answer streamed as an NDJSON line when it finishes. Each read
//!   runs through its single endpoint's own answer on the admitted request
//!   (`admitted`), so the rules and the cache entries are theirs.
//! - `/api/projects/{project_id}/semantic/metric-tree*` ([`metric_tree`],
//!   [`metric_tree_projection`]) — the metric tree's analysis ops, the twins of
//!   the IDE's workspace routes, entered through the semantic boundary
//!   (`AgentWorkspaces::open_boundary`, [`crate::ports`]). Moved in on 2026-11-14.
//!
//! Both sit behind the customer-app gate (`check_custom_app_gates`, inline: a
//! session cookie or an API key), so they ride `SurfaceSeams::public` outside
//! the auth stack, declared FleetOk. Their result cache is
//! the workspace runtime's `result_cache` (through [`crate::ports::AgentWorkspaces`]),
//! keyed `project_id` first and read after the gate, shared with the semantic boundary the metric-tree twins
//! and `oxy-api-world-model`'s customer-app twins go through. The same SQL
//! path behind `ctx.warehouse` / `ctx.semantic` in a Function is
//! `oxy-server`'s `surface_contexts::custom_apps::DataPlaneQueryExecutor`, which
//! stayed with the functions when this crate was cut out (domain CA3); the two
//! share the read-only gate (`oxy_custom_apps::read_only_sql`).
//!
//! **Sentry.** These modules' paths contain `custom_apps`, so barrier 1 and
//! `drop_log` (`oxy_telemetry::sentry_filter`) keep every line they write out
//! of every Sentry surface, Logs included. In `oxy-app` they were shaped (level
//! and location, no text) instead; the drop was chosen when they moved
//! (2026-11-13), and `sentry_filter`'s tests pin it on this path. The full
//! lines reach the platform logs; the warehouse connector's own lines
//! (`agentic_connector`) are still shaped in Sentry Logs.

mod admitted;
pub mod boot;
pub mod metric_tree;
pub mod metric_tree_projection;
pub mod query;
mod query_params;
mod rollup_source;
pub mod semantic_query;
