//! The notifications domain's vocabulary, in the kernel: what other domains
//! name when they talk to notifications, with no database, no I/O and no
//! internal crate under it.
//!
//! - [`app`]: [`app::AppNotifications`], the driver port a custom app's
//!   function host sends `ctx.notify` and reads an app's audience through.
//! - [`input`]: what a custom app's `ctx.notify` sends, its parse and limits,
//!   and the reserved `oxy.` kind prefix.
//! - [`links`]: the check an app-supplied link passes.
//! - [`catalog`]: an app's catalogue of notification kinds: the model, its
//!   lenient parse and its strict publish check.
//! - [`platform`]: the platform's own notice kinds ([`platform::kinds`]).
//! - [`widgets`]: the home widgets an app declares beside its kinds, and the
//!   org's home layout.
//!
//! The write path, recipients, delivery and the driven ports stay in
//! `oxy-notifications` (the domain core), which re-exports these at their old
//! paths. Rules: `internal-docs/backend-architecture.md` ("Crate tiers and
//! depth", the ports table) and `internal-docs/crate-tiers.md` ("Kernel
//! purity").

pub mod app;
pub mod catalog;
pub mod input;
pub mod links;
pub mod platform;
pub mod widgets;
