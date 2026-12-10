//! The notifications domain: the input a custom app's `ctx.notify` sends, who
//! it resolves to, the catalogue of kinds, the content and the write path
//! (inbox row, send, signals, queued delivery task), plus the two things built
//! on its catalogue: who an app can reach ([`audience`]) and the home widgets
//! an app declares beside its kinds ([`widgets`]).
//!
//! Its own crate since domain phase S2 (it was `oxy-surface-core`'s `notifications`,
//! `widgets` and `audience` modules), at the domain tier: it names only the
//! kernel (`entity`, `oxy-shared`, `agentic-core`). What it needs of
//! infrastructure goes out through [`ports`] — the org's inbox store, the
//! durable task queue, the deployment's hosts, the operating graph's role reads
//! — and each sending surface hands in the adapters as required parameters.
//!
//! The axum handlers, the delivery transport (push, email, Slack: secrets and
//! HTTP clients from `AppState`) and the user-facing settings are the
//! notifications surface's (`oxy-api-notifications`), which re-exports these at
//! their old paths. Also here, because their callers sit in contexts that may
//! not reach that surface: the platform notices' write half ([`platform`]), the
//! seam that hands the write path its inline transport ([`inline`]), and the
//! port the staff console reads an app's kinds through
//! ([`catalog::live_kinds`]).

pub mod audience;
pub mod catalog;
pub mod compose;
pub mod default_email;
pub mod inline;
// Vocabulary, in `oxy-notifications-contracts` (the kernel) since PR1 of the
// notifications contracts; kept at its old path.
pub use oxy_notifications_contracts::input;
pub mod links;
pub mod platform;
pub mod ports;
pub mod recipients;
pub mod send;
pub mod service;
pub mod task;
pub use oxy_notifications_contracts::widgets;
