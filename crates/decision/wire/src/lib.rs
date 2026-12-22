//! The decision engine's wire contract, written once for both sides of it.
//!
//! * [`wire`] — the columnar batch codec (ruling R-a3): the engine packs batches and reads
//!   answers with it (`oxy-api-decision`'s `decision::codec`), and the isolate checks and
//!   unpacks them with it (`oxy-api-custom-apps`'s `decision::transport`).
//! * [`spec`], [`expr`], [`file`], [`limits`] — the `*.decision.yml` spec, its expression
//!   language and the file's resolution against a control schema: what `oxy-compile` checks
//!   a decision file with, and what the engine (`oxy-decision`, which re-exports them) runs.
//! * [`window`] — a backtest's past window, parsed the same way by the start route and by
//!   `ctx.math` (`oxy_surface_core::function_seam`).
//!
//! Lifted out of `oxy_surface_core::decision_seam`, which keeps only the traits that let the
//! engine open a module without depending on the isolate's crate.

pub mod expr;
pub mod file;
mod keys;
pub mod limits;
pub mod listing;
pub mod spec;
pub mod typed;
pub mod window;
pub mod wire;
