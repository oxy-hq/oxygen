//! The OLTP change stream, on the platform side (design
//! `2026-11-22-oltp-change-stream-design.md`, §5.2): every committed change to
//! a table an app declares under `oltpChanges` lands in its store's
//! `oxy_changes.log`, in the same transaction, with who made it.
//!
//! - [`install`]: capture, installed at a production promote after the app's
//!   OLTP migrations and before its pointer moves, on the tables the build
//!   declares, and removed from those it no longer does. Behind the per-org
//!   flag `oltp_changes`
//!   ([`enabled_for`](oxy_custom_apps_data::oltp_changes::enabled_for)).
//! - [`provenance`](oxy_custom_apps_data::oltp_changes::provenance): who made each
//!   change, signed. The host signs every production `ctx.oltp` transaction
//!   of an app that declares a table, and each migration file such an app
//!   applies to production; the relay verifies the MAC each log row carries.
//! - [`relay`]: the log, shipped to typed change tables in the app's
//!   workspace Airhouse (§5.3, §5.4).
//! - [`resync`]: an operator re-baselines an app's captured tables.
//! - [`status`]: what staff see of an app's stream: its mark, its holds and,
//!   when asked, the rows waiting in its store.

pub mod install;
mod owner;
pub mod relay;
pub mod resync;
pub mod status;
