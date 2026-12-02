//! Integration tests for `oxy-decision`.
//!
//! One target, modules inside — a new top-level `tests/*.rs` would add another
//! multi-hundred-MB link to every full run.

mod action_edges;
mod determinism;
mod fixtures;
mod radish;
mod restock;
mod run;
mod schedule;
mod walkthrough;
