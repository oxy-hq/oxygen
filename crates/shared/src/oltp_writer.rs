//! An OLTP writer's vocabulary (domain CA4): what a writer is called, which
//! schema and roles that gives it, the name rule every one passes, the catalog
//! writer an install of a catalog app owns, the migration ledger's keys, and an
//! event outbox row. Pure, so a domain names an app's writer, keys its ledger and
//! signs an outbox row without the store client (`oxy-oltp`), which re-exports
//! all of it at its old paths.
//!
//! Since custom-apps split B2 prep it also holds what a domain needs to say
//! where an environment's OLTP lives, again without the store client: a branch
//! cut ([`BranchCut`], [`CutScope`]), a sandbox's schema name on the staging
//! branch ([`SandboxSchema`]), what its seed copied ([`SeedReport`], since
//! custom-apps split C6-prep) and which store's outbox to read
//! ([`OutboxTarget`]). These are imported from here, not through `oxy-oltp`.

use std::fmt;

use chrono::{DateTime, Utc};
use uuid::Uuid;

mod branch_cut;
pub mod sandbox_schema;
mod seed_report;

pub use self::branch_cut::{BranchCut, CutScope};
pub use self::sandbox_schema::{SandboxNameError, SandboxSchema};
pub use self::seed_report::SeedReport;

/// Postgres identifiers are capped at 63 bytes. Role names are the longest
/// derived form (`<prefix>_<name>_rw`), so the raw name is bounded well below.
pub const MAX_IDENT_LEN: usize = 63;
pub const APP_PREFIX: &str = "app_";
pub const RAW_PREFIX: &str = "raw_";
pub const RW_SUFFIX: &str = "_rw";
pub const RO_SUFFIX: &str = "_ro";

/// Longest prefix + longest suffix that can wrap a caller-supplied name.
pub const MAX_NAME_LEN: usize = MAX_IDENT_LEN - APP_PREFIX.len() - RW_SUFFIX.len();

/// What [`validate_name`] accepts, in words, for an error message.
pub const IDENT_RE_DESCRIPTION: &str =
    "lowercase letter followed by lowercase alphanumerics or underscores";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SchemaError {
    #[error(
        "invalid writer name {0:?}: must be 1-{max} chars, {desc}",
        max = MAX_NAME_LEN,
        desc = IDENT_RE_DESCRIPTION
    )]
    InvalidName(String),
    /// A baseline's copy orders and resumes by a table's primary key
    /// (`changes::chunk_read_sql`), so it cannot copy one without a usable key.
    #[error("cannot copy table {table:?} by its primary key: {reason}")]
    InvalidKey { table: String, reason: &'static str },
}

/// What a writer is allowed to do in its schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantLevel {
    /// Owns the schema: full DDL and DML inside it.
    ReadWrite,
    /// `USAGE` + `SELECT`, including on tables created later.
    ReadOnly,
}

impl GrantLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            GrantLevel::ReadWrite => "rw",
            GrantLevel::ReadOnly => "ro",
        }
    }

    fn role_suffix(&self) -> &'static str {
        match self {
            GrantLevel::ReadWrite => RW_SUFFIX,
            GrantLevel::ReadOnly => RO_SUFFIX,
        }
    }
}

/// Who is writing. Determines the schema namespace, so that an app named
/// `toast` and an Airway source named `toast` can coexist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriterRef {
    /// A custom app, by slug → `app_<slug>`.
    App(String),
    /// An Airway pipeline, by source name → `raw_<source>`.
    Pipeline(String),
}

impl WriterRef {
    pub fn app(slug: impl Into<String>) -> Result<Self, SchemaError> {
        let slug = slug.into();
        validate_name(&slug)?;
        Ok(WriterRef::App(slug))
    }

    pub fn pipeline(source: impl Into<String>) -> Result<Self, SchemaError> {
        let source = source.into();
        validate_name(&source)?;
        Ok(WriterRef::Pipeline(source))
    }

    /// Schema this writer owns. Already validated by construction.
    pub fn schema_name(&self) -> String {
        match self {
            WriterRef::App(slug) => format!("{APP_PREFIX}{slug}"),
            WriterRef::Pipeline(source) => format!("{RAW_PREFIX}{source}"),
        }
    }

    /// Role name for a given access level. Deterministic, so an orphan role
    /// from a failed provision can be found and reconciled rather than
    /// duplicated — the lesson `airhouse` learned the expensive way.
    pub fn role_name(&self, grant: GrantLevel) -> String {
        format!("{}{}", self.schema_name(), grant.role_suffix())
    }

    /// Whether analysts see this writer's schema without an explicit opt-in.
    ///
    /// A pipeline's `raw_*` schema holds ETL'd data that exists *in order to*
    /// be analysed, so it is visible by default. An app's `app_*` schema holds
    /// live application state — bookings, patient records — so it stays hidden
    /// until the app asks to be analysed. Defaulting that one the other way
    /// would make every org member with SQL-IDE access a reader of every app's
    /// production data, which is not a decision to make implicitly.
    pub fn analytics_visible_by_default(&self) -> bool {
        match self {
            WriterRef::Pipeline(_) => true,
            WriterRef::App(_) => false,
        }
    }
}

/// The bare OLTP writer name an app owns, DERIVED from its own slug — the
/// binding that stops one app naming another app's schema. `ctx.oltp` resolves
/// this and only this; an app's manifest merely gates whether `ctx.oltp` is on,
/// it never names the target.
///
/// App slugs allow hyphens; writer/schema identifiers do not
/// ([`validate_name`]), so `-` becomes `_` — `oltp-bookings` → `oltp_bookings`
/// → schema `app_oltp_bookings`. Returns `None` if the slug cannot normalise to
/// a valid identifier (fail closed — `ctx.oltp` then reads as unavailable rather
/// than resolving something unintended). Provisioning must use the same name:
/// `oxyc oltp provision --writer app:<this>`.
///
/// **`-` → `_` is injective ONLY over a hyphen-free-of-underscores slug**, which
/// is what `is_valid_slug` (lowercase alphanumerics + hyphens) guarantees. A
/// slug that ALREADY contains `_` is outside that set — only the unvalidated
/// `/publish` multipart field can produce one — and `my_app` would then alias
/// the hyphenated sibling `my-app` onto ONE schema, role and sealed password:
/// the cross-app reach this derivation exists to prevent, needing no rename or
/// delete, just two apps existing at once. So refuse an underscore here rather
/// than depend on a validation rule living in another crate.
///
/// A slug starting `cat--` is refused for the same reason: it would derive
/// a `cat__` name, which only a catalog app's installs own
/// ([`catalog_writer_name`]). Today's slugs never hold `--`; older ones may.
pub fn app_writer_name(app_slug: &str) -> Option<String> {
    if app_slug.contains('_') || app_slug.starts_with("cat--") {
        return None;
    }
    let name = app_slug.replace('-', "_");
    validate_name(&name).ok().map(|()| name)
}

impl fmt::Display for WriterRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriterRef::App(slug) => write!(f, "app:{slug}"),
            WriterRef::Pipeline(source) => write!(f, "pipeline:{source}"),
        }
    }
}

/// Reject anything that isn't a plain lowercase Postgres identifier.
///
/// Rejecting rather than escaping is deliberate: these names reach `CREATE
/// SCHEMA` and `GRANT`, where Postgres has no parameter binding. The only safe
/// input is one that needs no escaping.
pub fn validate_name(name: &str) -> Result<(), SchemaError> {
    let invalid = || SchemaError::InvalidName(name.to_string());

    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return Err(invalid());
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return Err(invalid()),
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return Err(invalid());
    }
    Ok(())
}

/// What [`catalog_writer_name`] puts before a catalog app's id.
pub const CATALOG_WRITER_PREFIX: &str = "cat__";

/// The OLTP writer every install of the catalog app `catalog_app_id` owns in
/// its org: `cat__` and the app's id, so schema `app_cat__<32 hex>`, the same
/// in every org that installs it.
///
/// Named after the catalog app's id, not a slug: unique across publishers and
/// fixed for the app's life, so neither another catalog app nor a rename can
/// point an install at someone else's tables, and renaming an install keeps its
/// data. No app's own writer takes the name: [`app_writer_name`]
/// derives nothing from a slug starting `cat--`, the only slug that could
/// derive a `cat__` name.
pub fn catalog_writer_name(catalog_app_id: Uuid) -> String {
    let name = format!("{CATALOG_WRITER_PREFIX}{}", catalog_app_id.simple());
    debug_assert!(
        validate_name(&name).is_ok(),
        "{name} is a valid writer name"
    );
    name
}

/// `custom_app_migrations.store` for a file applied to an app's OLTP schema.
/// `oxy-app`'s ledger (`custom_apps_migrations`) keys by this same constant.
pub const LEDGER_STORE_OLTP: &str = "oltp";

/// `custom_app_migrations.target` for a file applied to production's database.
pub const LEDGER_PRODUCTION: &str = "production";

/// `custom_app_migrations.target` for OLTP files applied to this branch.
///
/// Must equal `MigrationTarget::Branch(id).as_key()` in `oxy-app` — the ledger
/// already keys by target, with `branch:<provider branch id>` reserved for
/// exactly this (a test there pins the two together). A cut or a reset sets
/// these rows to a copy of production's, since the branch's data is a copy of
/// production's (`provisioner::branch_ledger`); a delete clears them.
pub fn ledger_target(provider_branch_id: &str) -> String {
    format!("branch:{provider_branch_id}")
}

/// Which store's outbox to read: each environment's events wait in that
/// environment's OLTP store.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OutboxTarget {
    /// The org's production tenant database.
    Production,
    /// The OLTP branch hosting the named non-production environment's events:
    /// the org's staging branch, for staging and for every sandbox on a
    /// schema there (`oxy_oltp::events::branch`).
    Branch(String),
    /// The OLTP branch of its own that app `app_id`'s sandbox `environment`
    /// runs `ctx.oltp` on (its planes' `oltp` is `branch` or `empty`): that
    /// sandbox's events, and no one else's (`oxy_oltp::events::env_branch`).
    EnvBranch { app_id: Uuid, environment: String },
}

/// One outbox row's key: a writer's ids are its own, so a row is named by
/// `(writer_role, id)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OutboxKey {
    pub writer_role: String,
    pub id: Uuid,
}

/// One waiting outbox row, as the relay reads it: the event's routing
/// metadata and its payload's size. The payload stays in the store.
#[derive(Debug, Clone, PartialEq)]
pub struct OutboxRow {
    pub id: Uuid,
    /// The writer role that called `oxy_events.publish` — recorded by the
    /// function, never supplied by the caller.
    pub writer_role: String,
    pub environment: String,
    pub name: String,
    pub key: String,
    /// The payload's size as Postgres writes it, `octet_length(data::text)`:
    /// computed in the store, so the relay never reads the body.
    pub data_bytes: i32,
    pub schema_revision: Option<Uuid>,
    pub actor: Option<String>,
    pub causation_id: Option<Uuid>,
    pub root_id: Uuid,
    pub depth: i32,
    pub invocation_id: Option<Uuid>,
    pub delay_seconds: i32,
    pub created_at: DateTime<Utc>,
    /// The MAC the host signed the row with (platform step 6), which the
    /// relay verifies: `None` on a row written before the step.
    pub provenance: Option<Vec<u8>>,
    /// Who a `ctx.apps.send` ran as, as the definer stored it (platform step
    /// 7): `session` or `token`, the token's id, and the host's MAC over the
    /// row and both. Unverified here: the relay checks the MAC, and delivers
    /// as a person only a row whose MAC verifies. `None` on every other row.
    pub invoker: Option<String>,
    pub invoker_token_id: Option<Uuid>,
    pub invoker_provenance: Option<Vec<u8>>,
}

impl OutboxRow {
    pub fn key(&self) -> OutboxKey {
        OutboxKey {
            writer_role: self.writer_role.clone(),
            id: self.id,
        }
    }
}
