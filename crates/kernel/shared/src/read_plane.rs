//! The read plane's vocabulary: which relations an Oxy Function run read, why
//! a run cannot be cached, and what a write invalidates
//! (`internal-docs/custom-app-function-read-plane.md`, "Frozen contracts").
//!
//! A run of a function declared `readOnly` records the relations it read as a
//! [`ReadSet`]; a cached result is keyed by its caller and kept until a write
//! to one of those relations arrives as an [`Invalidation`]. Every process
//! learns of a write through Postgres `NOTIFY` on [`NOTIFY_CHANNEL`], whose
//! payload is [`Invalidation::notify_payload`]: identifiers only, never a
//! row or a result.
//!
//! In the kernel because three sides speak it and none owns the others: the
//! function host records reads and writes, the result cache matches them, and
//! the fan-out carries them between processes. Pure types; the tag a browser
//! sees for a relation (`dep_tag`) needs an HMAC and lives in
//! `oxy_custom_apps_data::read_plane_tag`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The Postgres channel every process listens on for [`Invalidation`]s.
pub const NOTIFY_CHANNEL: &str = "oxy_fn_read_plane";

/// The largest [`Invalidation`] payload sent as is. Postgres refuses a
/// `NOTIFY` payload of 8000 bytes or more; a larger invalidation is widened
/// to [`Scope::Project`] rather than split or dropped.
pub const MAX_NOTIFY_BYTES: usize = 7500;

/// The [`Invalidation::v`] this build writes. A reader treats an unknown
/// version as [`Scope::Project`].
pub const INVALIDATION_VERSION: u8 = 1;

/// The longest `source` a widened payload keeps (see
/// [`Invalidation::notify_payload`]).
pub const MAX_SOURCE_CHARS: usize = 64;

/// Where a relation lives. Semantic queries have no plane of their own: the
/// SQL they compile to is recorded against its database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plane {
    /// The org's OLTP store (`ctx.oltp`).
    Oltp,
    /// The workspace's Airhouse (`ctx.airhouse`, and SQL on an Airhouse database).
    Lake,
    /// A customer warehouse named in the workspace config.
    Warehouse,
}

impl Plane {
    /// Every plane, in declaration order.
    pub const ALL: [Plane; 3] = [Plane::Oltp, Plane::Lake, Plane::Warehouse];

    /// The wire spelling, as serde writes it.
    pub const fn code(self) -> &'static str {
        match self {
            Plane::Oltp => "oltp",
            Plane::Lake => "lake",
            Plane::Warehouse => "warehouse",
        }
    }
}

/// One relation a run read or a write touched.
///
/// `home` names the physical store: `production` or `staging` for OLTP,
/// `lake` for Airhouse, the config database name for a warehouse. Names are
/// lowercased by [`RelationKey::new`]. A `None` schema or table is a
/// wildcard: it overlaps every schema or table in its home.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RelationKey {
    pub plane: Plane,
    pub home: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
}

impl RelationKey {
    /// A key with every name lowercased, so two spellings of one relation are
    /// one key.
    pub fn new(plane: Plane, home: &str, schema: Option<&str>, table: Option<&str>) -> Self {
        Self {
            plane,
            home: home.to_lowercase(),
            schema: schema.map(str::to_lowercase),
            table: table.map(str::to_lowercase),
        }
    }

    /// Whether a write to one of the two could change what a read of the other
    /// returns: the same plane and home, and each of schema and table equal or
    /// a wildcard on either side. Symmetric and reflexive.
    pub fn overlaps(&self, o: &Self) -> bool {
        fn names_match(a: &Option<String>, b: &Option<String>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
        }
        self.plane == o.plane
            && self.home == o.home
            && names_match(&self.schema, &o.schema)
            && names_match(&self.table, &o.table)
    }
}

/// Why a run's result may not be cached. The code is the `reason` in
/// `x-oxy-fn-cache: uncacheable;reason=<code>` and in the
/// `oxy.custom_app.read_plane.uncacheable` metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Uncacheable {
    /// A statement whose tables could not be listed for certain.
    SqlUnsure,
    /// A view, materialized view or foreign table: its own reads are hidden.
    NonTableRelation,
    /// A call to a user-defined function, which may read anything.
    UserFunction,
    /// A read of a system catalog or schema.
    SystemCatalog,
    /// A random-family call, in SQL or in the isolate.
    Random,
    /// A `ctx.fetch`: the other side changes without telling us.
    ExternalFetch,
    /// A `ctx.storage` read.
    Storage,
    /// A host op whose reads the plane does not track.
    UnclassifiedOp,
    /// More relations than a result may depend on.
    TooManyDeps,
    /// A result over the stored-size limit.
    TooLarge,
    /// A run that did not end in a 2xx success.
    NonSuccess,
    /// No catalog map for the OLTP schema read, so hidden reads cannot be ruled out.
    NoCatalog,
}

impl Uncacheable {
    /// Every reason, in declaration order.
    pub const ALL: [Uncacheable; 12] = [
        Uncacheable::SqlUnsure,
        Uncacheable::NonTableRelation,
        Uncacheable::UserFunction,
        Uncacheable::SystemCatalog,
        Uncacheable::Random,
        Uncacheable::ExternalFetch,
        Uncacheable::Storage,
        Uncacheable::UnclassifiedOp,
        Uncacheable::TooManyDeps,
        Uncacheable::TooLarge,
        Uncacheable::NonSuccess,
        Uncacheable::NoCatalog,
    ];

    /// The wire and metric spelling, as serde writes it.
    pub const fn code(self) -> &'static str {
        match self {
            Uncacheable::SqlUnsure => "sql_unsure",
            Uncacheable::NonTableRelation => "non_table_relation",
            Uncacheable::UserFunction => "user_function",
            Uncacheable::SystemCatalog => "system_catalog",
            Uncacheable::Random => "random",
            Uncacheable::ExternalFetch => "external_fetch",
            Uncacheable::Storage => "storage",
            Uncacheable::UnclassifiedOp => "unclassified_op",
            Uncacheable::TooManyDeps => "too_many_deps",
            Uncacheable::TooLarge => "too_large",
            Uncacheable::NonSuccess => "non_success",
            Uncacheable::NoCatalog => "no_catalog",
        }
    }
}

/// What one run read. `uncacheable` set means the result is never stored,
/// whatever `relations` holds; `ttl_cap_secs` lowers the function's
/// `maxAgeSeconds` (a clock read, a rollup answer, an `org.*` read).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSet {
    pub relations: BTreeSet<RelationKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_cap_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncacheable: Option<Uncacheable>,
}

/// What a write invalidates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Every cached result that read a relation overlapping one of these.
    Relations(Vec<RelationKey>),
    /// Every cached result of the project: a pointer move, a migration, a
    /// payload too large to send, or a target that could not be named.
    Project,
    /// Lake snapshots after `since` up to and including `newest`. `changed`
    /// names the tables they touched, or `None` when the sweep could not
    /// list them (every lake relation of the project).
    Lake {
        since: i64,
        newest: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        changed: Option<Vec<RelationKey>>,
    },
}

/// One invalidation, as every process receives it. `source` says what wrote
/// (`function`, `migration`, `promote`, `lake_sweep`, …) for the
/// `oxy.custom_app.read_plane.invalidations` metric; it never decides anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invalidation {
    pub v: u8,
    pub project_id: Uuid,
    pub source: String,
    pub scope: Scope,
}

impl Invalidation {
    /// Every cached result of `project_id`: what a migration or a pointer
    /// move sends (rule 11). `source` names it for the metric (`migration`,
    /// `promote`, ...).
    pub fn project_wide(project_id: Uuid, source: &str) -> Self {
        Self {
            v: INVALIDATION_VERSION,
            project_id,
            source: source.to_string(),
            scope: Scope::Project,
        }
    }

    /// The `NOTIFY` payload: this invalidation as JSON when it fits in
    /// [`MAX_NOTIFY_BYTES`], else the same invalidation widened to
    /// [`Scope::Project`] with `source` cut to [`MAX_SOURCE_CHARS`], which
    /// always fits. Widening only ever invalidates more.
    pub fn notify_payload(&self) -> String {
        if let Ok(json) = serde_json::to_string(self)
            && json.len() <= MAX_NOTIFY_BYTES
        {
            return json;
        }
        let widened = Invalidation {
            v: self.v,
            project_id: self.project_id,
            source: self.source.chars().take(MAX_SOURCE_CHARS).collect(),
            scope: Scope::Project,
        };
        serde_json::to_string(&widened).unwrap_or_default()
    }
}

/// Receives the invalidations a process emits. Implemented by the fan-out
/// over `pg_notify`; a run calls it once per invocation, after its writes
/// committed.
#[async_trait::async_trait]
pub trait RelationInvalidator: Send + Sync {
    async fn invalidate(&self, i: Invalidation);
}

#[cfg(test)]
#[path = "read_plane_tests.rs"]
mod tests;
