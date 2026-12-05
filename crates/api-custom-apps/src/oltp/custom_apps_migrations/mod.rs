//! Schema migrations for a custom app: declared in the bundle, applied once,
//! recorded, and refused if edited.
//!
//! # The gap this closes
//!
//! `oxy publish` shipped code. Schema did not ship at all: an app's tables
//! arrived by a developer running a hand-maintained `.integrate.sh` that
//! `psql`'d **every** `schemas/*.sql` on **every** pass, with nothing recording
//! what had run. Measured on dev in `customer-apps/dev/delightree-demo`:
//!
//!  - Renaming a launcher-plan row *from the app* made a seed's
//!    `ON CONFLICT (template_id, phase, title)` stop matching, so the next pass
//!    **re-inserted the old row beside the new one** — 17 rows became 18.
//!  - A training-body upsert **restored its own text over an author's edit**, so
//!    the app's writes expired on the next pass.
//!
//! Both were patched with triggers inside the app's own schema. Those triggers
//! were a workaround for this module not existing.
//!
//! # The guarantee
//!
//! A migration runs **exactly once per app and target, ever**, recorded in
//! `custom_app_migrations` (a target is one database of a store: production
//! today, a non-production branch or schema under the environments design —
//! [`MigrationTarget`]). Re-running is a no-op *by construction* — the
//! ledger is consulted, not the SQL's own defensiveness — so an author who
//! forgets `IF NOT EXISTS` gets the same answer as one who remembers.
//!
//! The load-bearing rule is [`plan`]: a file already in the ledger whose bytes
//! have **changed** is a hard error, not a silent re-run and not a silent skip.
//! That is what makes "edit a migration that already ran" impossible rather than
//! discouraged — an edit is invisible to a ledger keyed on filename alone, and
//! the divergence it creates (tenant A ran v1, tenant B runs v2) is exactly the
//! failure that is unrecoverable once noticed.
//!
//! # Boundaries
//!
//! - The schema is `app_<writer>` where the writer is **derived from the app's
//!   slug host-side** (`oxy_oltp::schema::app_writer_name`), never taken from
//!   the manifest — the same binding `ctx.oltp` uses. A manifest that could name
//!   its own schema is a manifest that can migrate another app's.
//! - SQL runs as the app's **own writer role**, not the tenant owner. The writer
//!   holds `CREATE` inside its one schema and nothing outside it, so containment
//!   is enforced by Postgres rather than by reviewing the file. (This differs
//!   from `oxy_oltp::migrator`, which applies a *workspace's* DDL as the owner
//!   because that DDL legitimately spans schemas.)
//! - Each file runs in its own transaction. A failure part-way leaves earlier
//!   files applied **and recorded**, which is what the ledger is for: fix the
//!   file, re-publish, and only the failed one is retried.
//!
//! # Known limitations
//!
//! The `.sql` files ride **inside the bundle**, so — like every other file in a
//! bundle — they are reachable over the app's own host
//! (`/customer-apps/<org>/<slug>/<dir>/0001.sql`). Nothing here redacts them.
//! A migration must therefore carry no credential and no data the app's own
//! viewers may not see; it is DDL and seed rows, not a secret.
//!
//! **Every move of production's pointer applies them, not only a publish.**
//! The console's *Make Live* and rollback, *promote latest*, `oxyc promote`
//! and `oxyc rollback` move production to a build already in the object store;
//! each re-reads that build's `<dir>/*.sql` from the store ([`stored`]) and
//! runs [`apply_on_promote`] unchanged before the pointer moves
//! (`custom_apps_promote`; environments design §5.5a, ruling 4). That closed
//! the hole a draft followed by a console Make Live used to leave — new code in
//! front of tables that were never created. A rollback applies its target's
//! pending files too, which for a build whose files all ran is a no-op;
//! nothing is ever reversed.
//!
//! `CREATE INDEX CONCURRENTLY` cannot run inside a transaction and is **not**
//! special-cased here (`oxy_oltp::migrator` is, via `mentions_concurrently`).
//! Such a file fails loudly with Postgres's own message rather than silently
//! losing its transaction — the safe direction. Lift it here if an app ever
//! needs one.
//!
//! # Layout
//!
//! * [`types`] — [`MigrationError`] (and which of its arms are the author's
//!   fault vs. retryable infra), [`DeclaredMigration`], [`Applied`].
//! * [`plan`] — bundle bytes → a plan. Pure: `collect` the `<dir>/*.sql` files,
//!   `plan` them against a ledger (checksum and rename rules), `declare` from
//!   the manifest. All of the unit tests live here, because all of the
//!   decisions do.
//! * [`apply`] — the plan against a real writer: advisory lock, re-plan, run,
//!   ledger row per file, one transaction per migration.
//! * [`airhouse`] — the same ledger for `airhouseMigrations`, against the app's
//!   schema in its workspace's Airhouse, where every file is also checked
//!   against the schema and DuckLake's rules (no keys, `UNIQUE`, indexes).
//! * [`airhouse_home`] — which schema an Airhouse apply writes and which
//!   target records it: production's `app_<writer>`, or a non-production
//!   environment's sibling `app_<writer>__<env>` under `schema:<sibling>`.
//! * [`airhouse_drop`] — dropping a non-production sibling and its ledger
//!   rows, when the sandbox it belonged to is torn down.
//! * [`branch`] — the same files on the org's OLTP staging branch, on every
//!   publish, recorded under `branch:<provider id>`; a failure there warns and
//!   never fails the publish (previews P4b).
//! * [`sandbox_schema`] — a sandbox's own schema on that branch: created and
//!   seeded from staging's with staging's ledger, migrated under
//!   `schema:<sandbox schema>`, and dropped with its ledger rows.
//! * [`install`] — a catalog install's store, named after its catalog app:
//!   provisioned and migrated at install and on every release of the app.
//! * [`stored`] — a build's declared files read back from the build store,
//!   and which of them production's ledger has not recorded: what a promote
//!   or a rollback plans and applies.

mod airhouse;
mod airhouse_drop;
mod airhouse_home;
mod apply;
mod branch;
mod install;
pub(crate) mod promote_nudge;
mod sandbox_schema;
mod stored;
// The vocabulary and the plan: `oxy-custom-apps`' since domain CA3, named at
// their old paths so every `super::{plan, types}` here still resolves.
use oxy_custom_apps::app_migrations::{plan, types};

pub(crate) use airhouse::connect_as_app;
pub(crate) use airhouse::{AirhouseRun, apply_airhouse_on_promote, apply_airhouse_to_environment};
pub use airhouse::{airhouse_lock_key, apply_airhouse_over, apply_airhouse_over_until};
pub(crate) use airhouse_drop::drop_environment_schema;
#[doc(hidden)]
pub use airhouse_drop::{AirhouseDrop, DropOutcome, drop_environment_schema_over};
pub use airhouse_home::AirhouseHome;
pub(crate) use airhouse_home::schema_owner;
pub use apply::read_ledger;
pub(crate) use apply::{PromoteFiles, apply_on_promote};
pub(crate) use branch::BRANCH_APPLY_TIMEOUT;
#[doc(hidden)]
pub use branch::apply_to_resolved_branch;
pub(crate) use branch::{apply_to_staging_branch, branch_warning};
pub(crate) use install::{migrate_installs, migrate_new_install};
pub(crate) use oxy_custom_apps::declared_migrations::declare;
pub use sandbox_schema::{
    SandboxOltp, SandboxOltpDrop, apply as apply_to_sandbox_schema,
    create_and_seed as create_and_seed_sandbox_schema, drop_schema as drop_sandbox_schema,
};
pub use stored::{StoredMigrations, declared_in_build, files_not_in, pending_in_production};
pub use types::{Applied, DeclaredMigration, MigrationError, MigrationTarget};

/// The bundle's `airhouseMigrations`, read from its manifest and checked now:
/// `oxy_custom_apps::declared_migrations::declare_airhouse`.
pub fn declare_airhouse(
    manifest_json: Option<&serde_json::Value>,
    files: &[(String, Vec<u8>)],
    app_slug: &str,
) -> Result<Vec<DeclaredMigration>, MigrationError> {
    oxy_custom_apps::declared_migrations::declare_airhouse(manifest_json, files, app_slug)
}
