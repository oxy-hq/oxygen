//! The custom-apps domain's vocabulary, in the kernel: what other domains name
//! when they talk to custom apps, with no database, no I/O and no internal
//! crate under it.
//!
//! - [`call_trace`]: a function invocation's call trace as stored and served:
//!   the records, their status and the versioned document.
//! - [`caches`]: the custom-app serve caches on this replica, which a
//!   mutation in another domain clears once it commits.
//! - [`live_builds`]: which build production runs, per app, which another
//!   domain asks before it reads what an app's live build declares
//!   (`LiveBuilds`).
//! - [`project_secrets`]: what a workspace's project-secrets routes owe custom
//!   apps when they write a secret (`ProjectSecretHooks`): the audit of a
//!   production app secret, and its grants revoked on delete.
//! - [`storage_metering`]: what a GB-month of `ctx.storage` is: the
//!   time-weighted average over a sample series, and how far back the opening
//!   reading is looked for.
//! - [`usage_report`]: the rows the weekly usage report reads from an app's
//!   usage store, the apps and weeks it asks about, and the port it reads
//!   them through (`AppUsageReports`).
//!
//! One module per port or topic, so PRs adding the next ones only meet on this
//! file's `pub mod` lines. The reads, the sweeper and the ports'
//! implementations stay in `oxy-custom-apps` (the domain core), which re-exports
//! these at their old paths. Rules: `internal-docs/backend-architecture.md`
//! ("Crate tiers and depth", the ports table) and `internal-docs/crate-tiers.md`
//! ("Kernel purity").

pub mod caches;
pub mod call_trace;
pub mod live_builds;
pub mod project_secrets;
pub mod storage_metering;
pub mod usage_report;
