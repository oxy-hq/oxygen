//! The V8 isolates Oxy Functions run in (custom-apps functions split F4, out of
//! `oxy-api-custom-apps-functions`' `custom_apps_functions`): the function
//! runtime and its warm pool, the decision isolate, the admission limits, how a
//! run settles, and what a host call says about itself on the trace.
//!
//! An adapter (T2), with no routes: it implements the `IsolateEngine` port
//! (`oxy_custom_apps_runtime::isolate_engine`) as [`runtime::WarmPoolIsolateEngine`],
//! and runs every `ctx.*` call through the `FunctionHost` it is handed. It names
//! neither the functions surface nor the host; `oxy-server` names it and wires
//! the engine, the decision host and the boot-time limits.

/// The decision isolate: one warm V8 isolate per decision run, calling the
/// decision module's batched named exports.
pub mod decision;
/// What a host op may say about itself on the platform trace (shape, never
/// payload) — the helpers behind `runtime`'s per-op spans. Its classifier
/// (`classify_host_error_for`, `counts_toward_paging`) is public: the function
/// host's refusal tests check their words against it (custom-apps functions
/// split F5, a dev-dependency).
pub mod host_call_attrs;
/// The kind-first `error.type` of a failed host call, over `host_call_attrs`'s
/// text classification.
mod host_error_class;
/// How many invocations may run at once, globally and per org. Bounds the
/// thread and heap count the per-isolate ceiling cannot.
pub mod limits;
/// How one run ended (`RunOutcome`), settled from the isolate's result.
mod run_outcome;
pub mod runtime;
/// The Airdynamic world-module host: opens a world's `world.js` on the decision isolate.
pub mod world;
