//! The outbox's place in an environment's storage silo: the email and
//! notifications a function sent while its messages plane was `capture`
//! (`internal-docs/2026-11-02-custom-app-branches-design.md` §5.2). Writing
//! and reading it are `oxy_custom_apps::outbox`'s.

/// Where an environment's captured messages sit, relative to its silo.
pub const PREFIX: &str = "_outbox/";
