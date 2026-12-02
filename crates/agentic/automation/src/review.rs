//! What a host may say about a step's side effect before it runs.
//!
//! Both answers are defined in `agentic_core::step_review`, so a host below
//! the agentic domains (the write hold, `oxy-workspace-runtime`) answers them
//! without depending on this crate; re-exported here (and from the crate root)
//! for one release.

pub use agentic_core::step_review::{HttpReview, SqlReview};
