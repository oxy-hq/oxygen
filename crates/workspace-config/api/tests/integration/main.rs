//! The `oxy-api-workspace-config` integration group — one binary, like every
//! crate's `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a
//! `mod` here rather than a new top-level `tests/*.rs`.
//!
//! It reuses `oxy-app`'s per-test harness through the `#[path]` below — the same
//! file the `oxy-app` groups include — so every test gets its own database
//! cloned from a per-run template. That puts this binary in nextest's
//! `db-per-test` group (`.config/nextest.toml`).

// `seed_demo_with`'s future is deep enough to overflow rustc's default query
// depth in this binary, as it does in the crates whose libs carry the same line.
#![recursion_limit = "256"]

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

// The tenant halves of `oxy-api-custom-apps`' `staging_secrets_admin` and
// `secrets_audit`, rehomed with the secrets handlers they drive: a surface may
// not depend on another, not even for tests.
mod tenant_secrets;

// `POST /admin/secrets/copy`: a workspace secret copied to another workspace by
// name, staff-only, the value never leaving the server. The fixture is the
// staff-scope suites' (two tenants, bounded and all-orgs grants, the Global Owner).
#[path = "../../../../tooling/test-utils/harness/admin_staff_scope_fixture.rs"]
#[allow(dead_code)]
mod fixture;
mod secrets_copy;

// The `.databases/` render behind `POST /databases/sync`, against the CI
// fixture's real databases (domain S7, F8: was `oxy`'s `sync` group module).
mod sync_render;

// The real workspace SQL port, as `oxy-server` wires it, over its local DuckDB
// pool: what the sync render connects through.
#[path = "../../../../server/src/workspace_ports.rs"]
#[allow(dead_code)]
mod workspace_ports;
#[path = "../../../../server/src/workspace_sql.rs"]
mod workspace_sql;
