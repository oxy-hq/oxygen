//! Org teams and the app-access control plane they feed — the behavior, not
//! the routes.
//!
//! Three contexts edit or read this data: tenancy (the org's own settings and
//! the partner console), custom apps (the Oxy admin panel) and frontline
//! (enrolling a worker with app grants). Each brings its own authority gate and
//! a thin handler; the shared behavior lives here, below all of them, so none
//! has to reach into another's surface for it.
//!
//! - [`service`] — read/write access, list teams. Nothing here decides access:
//!   callers gate first, then call.
//! - [`audience`] — who can open one app, and through what, per person.
//! - [`role_map`]: every role in one org at once: org role, workspace role
//!   and the role on each app, per person.
//! - [`audit`] — what the append-only row every write leaves in the org's log
//!   records (its name, org and target); the surfaces write it.
//! - [`change`] — an access write's before and after, read in its transaction,
//!   for the audit row.
//! - [`dto`] — the wire types, notably the `kind: "user" | "team"` grant union.

pub mod audience;
pub mod audit;
pub mod change;
pub mod dto;
mod grant_rows;
pub mod role_map;
pub mod service;
