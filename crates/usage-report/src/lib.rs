//! Usage reporting's domain logic (`internal-docs/domain-boundaries.md` S3,
//! S9): below `oxy-app` and every `api-*` surface. No
//! routes, no entities, no migrator.
//!
//! The weekly custom-app usage report's pure half, out of `oxy-app`'s
//! `server::api::admin::usage_report`; the weekly job, the delivery, the
//! recipients and the routes are the surface's, `oxy-api-billing` (admin split
//! PR 8b). Operator notes: `internal-docs/custom-app-usage-report.md`.
//!
//! - [`period`] names the week (`oxy_shared`'s since the domain backlog moved
//!   it to the kernel, re-exported here at its old path); [`model::Snapshot`] is what the surface's
//!   `usage_report::collect` reads it into (out of Postgres, or the workspace's
//!   Airhouse, through `oxy-custom-apps`' usage reads); [`store`] keeps it.
//! - [`highlights`] is the judgement — what counts as quiet, falling, failing,
//!   growing — and is pure, so it is where the rules are tested.
//! - [`email`] writes the mail, template included (`email::template`); how
//!   it is sent is `oxy-surface-core`'s `emails::usage_report`. [`view`] is the
//!   console's read of a report.
//!
//! And two readers' shared rules, out of `oxy-surface-core`'s charter backlog:
//!
//! - [`customer_runs`]: which `agentic_runs` rows are a customer's own work,
//!   for workspace health and `ctx.platform.facts()`. `agentic-runtime`'s since
//!   depth F2 and `agentic-core`'s since domain R1, re-exported here at its old
//!   path.
//! - [`llm_usage`]: a run's token columns and the rate table that prices them,
//!   for Admin → Metrics and `ctx.platform.facts()`. `oxy-shared`'s since
//!   the domain backlog moved it to the kernel, re-exported here at its old
//!   path.

pub use agentic_core::customer_runs;
pub mod email;
pub mod highlights;
pub use oxy_shared::llm_usage;
pub mod model;
pub use oxy_shared::usage_period as period;
pub mod store;
pub mod view;
