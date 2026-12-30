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
//! - [`status`]: the state rows as an operator reads them: a cursor's
//!   presence and size, never its value (§8.1).
//! - [`limits`]: the page limits the host enforces on what a source returns
//!   (§5.3).
//! - [`normalize`]: a page's records as tables, with each table's hints (step 5).
//! - [`run`]: one page, steps 1 to 8, behind the host's ports.
//! - [`loader`]: the Airhouse side of a page, as the app's pipeline loader.
//! - [`control`]: a reset or a rewind: what it touches and its Postgres side
//!   (phase 2d).
//! - [`fence`]: the Airhouse side of a reset or a rewind: raise the page
//!   fence, drop a reset's tables (phase 2d).
//! - [`fence_sweep`]: clear the fences a deleted app left in its schema.
//!
//! Nothing here queues a task or reads an app's manifest: the host does
//! both, through [`run`]'s ports, and hands this module the ids and the
//! parsed pipeline.

pub mod control;
pub mod fence;
pub mod fence_sweep;
pub mod key;
pub mod limits;
pub mod loader;
pub mod normalize;
pub mod run;
pub mod state;
pub mod status;
