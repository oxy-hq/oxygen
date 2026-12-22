//! The decision isolate: one warm V8 isolate per decision run, calling the
//! decision module's named exports over batched columns (design
//! `internal-docs/2026-11-04-decision-models-design.md` §4.3).
//!
//! A function invocation gets a fresh isolate from the warm pool, calls
//! `mod.default` once and is thrown away. A decision run instead calls
//! `policy` / `businessLogic` once per step per candidate batch — thousands of
//! calls — so [`DecisionIsolate`] owns one dedicated OS thread and one
//! `JsRuntime` for the life of the run, with its own heap ceiling (the run's
//! budget, not the per-function one) and no wall clock of its own: the run
//! stops it with [`DecisionIsolate::terminate`].
//!
//! - [`transport`]: the columnar wire both ways (ruling R-a3).
//! - `seed`: the per-row `batch.random(row)` seeds and the loaders' per-call
//!   `Math.random` seed.
//! - `bootstrap.js`: the purity shim and the dispatcher, installed before the
//!   module evaluates.
//! - `session`: the isolate thread; `glue`: its `deno_core` calls;
//!   `buffer_budget`: the array-buffer allocator capped at the heap budget.
//! - World mode (Airdynamic §9.2): `world_transport` checks a call whose
//!   header carries `world`, and typed columns; `world.js`, spliced into the
//!   bootstrap, builds its frames and packs the frame it answers.
//! - [`DecisionHost`]: the app-core seam's host, opening a module from its
//!   decision build; the host factory (`FunctionHostFactory::decision_loader`)
//!   builds the host its loaders' read-only `ctx` reads through, as the
//!   workspace.

mod buffer_budget;
#[cfg(test)]
mod ctx_tests;
mod glue;
mod host;
mod isolate;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod random_tests;
mod seed;
mod session;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod span_tests;
#[cfg(test)]
mod tests;
pub mod transport;
#[cfg(test)]
mod world_tests;
pub(crate) mod world_transport;

pub use host::DecisionHost;
pub(crate) use host::{IsolateSession, read_module, spawn_isolate};
pub use isolate::{DecisionIsolate, DecisionTerminate, IsolateOpts, LOADER_EXPORTS, ReadCtx};
pub(crate) use session::LoaderCallOpen;
