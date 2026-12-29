//! The page path of an Airconductor pipeline: a pipeline built from app
//! functions, one page at a time, loaded into Airhouse with Airway's fenced
//! `load_page` (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §5).
//!
//! - [`key`]: how a pipeline and its resources are named in Oxy's Postgres
//!   and in the page ledger.
//! - [`state`]: one `airway_workspace_pipeline_state` row per resource, with
//!   its `epoch` and `cursor_version`, and the state save that joins a
//!   caller's transaction (§5.5, §5.2 step 7).
//! - [`limits`]: the page limits the host enforces on what a source returns
//!   (§5.3).
//!
//! Nothing here queues a task or reads an app's manifest: the host does
//! both, and hands this module the ids and the parsed pipeline.

pub mod key;
pub mod limits;
pub mod state;
