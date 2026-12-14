//! Model-written session insights for custom apps: notes on one session, a
//! digest of a window, and answers to an admin's question.
//!
//! Every call is a queued task on the worker fleet ([`task`], [`executor`]),
//! using the app's own workspace model, privately. What the model reads is the
//! recording condensed to moments ([`inputs`]) — never the page — and what it
//! writes is stored as a note in ClickHouse (`custom_app_insight_notes`, 30
//! days) beside the recordings it describes. A digest is also queued every six
//! hours for each app environment that recorded sessions ([`digest_sweep`]).
//!
//! Design notes: `internal-docs/custom-app-insights.md`.

pub mod asking;
pub mod digest_sweep;
pub mod executor;
pub mod inputs;
pub mod ports;
pub mod prompts;
pub mod routes;
pub mod run;
pub mod task;
