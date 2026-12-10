//! What a `readOnly` function's run read: the [`ReadSet`] its result would be
//! cached under (hook H2 of the function read plane,
//! `internal-docs/custom-app-function-read-plane.md`).
//!
//! Only a `readOnly` function's host has a [`ReadRecorder`]. Every other
//! host holds `None`, and each hook below returns before it parses anything.
//!
//! - SQL a read op sent (`ctx.query`, `ctx.queryStream`, `ctx.warehouse.query`,
//!   the SQL a semantic query compiled to, `ctx.oltp.query`,
//!   `ctx.airhouse.query`) goes through `read_tables`. Each table it names
//!   becomes a [`RelationKey`] of its plane and home. An `Unsure` answer is
//!   never read as "no tables": it makes the run uncacheable. So do a random
//!   call, a system catalog, more than [`MAX_RELATIONS`] relations, and,
//!   where there is a catalog (rules 8 and 9, `relation_catalog`), any
//!   statement that is not provably plain: a relation the map does not call a
//!   base table or does not describe, a call to a function the database
//!   defines, any read of a database that runs code of its own no call names
//!   (`RelationCatalog::implicit_code`), and any read with no map of its site.
//! - Every other op has a [`ReadClass`], which the broker notes as it admits
//!   the op (`runtime::read_only`).
//! - The isolate's own clock and random use (`bootstrap.js`) is noted when the
//!   run returns (`run_outcome`).
//!
//! A clock read caps the result's age at [`CLOCK_TTL_SECS`], and a rollup
//! answer at [`ROLLUP_TTL_SECS`]. A warehouse has no catalog here, so its
//! hidden reads are bounded by the function's `maxAgeSeconds` (rule 10).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use agentic_connector::sql_dialect::parse_dialect;
use oxy_shared::read_plane::{Plane, ReadSet, RelationKey, Uncacheable};
use oxy_sql_rules::read_tables::{ReadTables, TableName, read_tables};
use oxy_sql_rules::sql_kind::ParseDialect;

use super::super::read_plane::ReadClass;
use super::super::runtime::{ReadFlags, ReadPlaneHost};
use super::airhouse_overlay::OverlayMode;
use super::destinations::DestinationKind;
use super::read_invalidate::Committed;
use super::relation_catalog::{self, RelationCatalog};
use super::{DatabaseConnector, ProjectFunctionHost, destination_kind};
use oxy_custom_apps_runtime::env_policy::OltpHome;

/// The home of every lake relation: the workspace's Airhouse, whichever
/// surface reached it.
pub const LAKE_HOME: &str = "lake";

/// The longest a result that read the clock is kept (decision E2).
pub const CLOCK_TTL_SECS: u32 = 60;

/// The longest a result a rollup answered is kept: a rollup is refreshed on
/// its own schedule, never by a write.
pub const ROLLUP_TTL_SECS: u32 = 60;

/// The most relations one result may depend on.
pub const MAX_RELATIONS: usize = 128;

/// The most OLTP schemas one statement may name before its catalog is not
/// read: each is one catalog query on a miss.
const MAX_OLTP_SCHEMAS: usize = 8;

/// How a refusal by the read-only gate starts (`runtime::read_only`).
pub const READ_ONLY_FUNCTION: &str = "ReadOnlyFunction";

/// One read statement's tables, whether it reads the clock, and the
/// functions it calls and custom operators it uses, as `read_tables` listed
/// them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqlRead {
    pub tables: Vec<TableName>,
    pub clock: bool,
    pub calls: Vec<String>,
    pub operators: Vec<String>,
}

/// What `sql` reads, or why that cannot be said.
pub fn sql_read(dialect: ParseDialect, sql: &str) -> Result<SqlRead, Uncacheable> {
    match read_tables(dialect, sql) {
        ReadTables::Sure {
            tables,
            clock,
            calls,
            operators,
        } => Ok(SqlRead {
            tables,
            clock,
            calls,
            operators,
        }),
        ReadTables::Unsure(why) => Err(unsure_reason(why)),
    }
}

/// The reason an `Unsure` answer makes a result uncacheable. Matched on
/// `read_tables`' own words: one reworded there reads as `SqlUnsure`, which
/// still refuses.
pub fn unsure_reason(why: &str) -> Uncacheable {
    match why {
        "it calls a random or per-call function"
        | "it reads a sequence (seq.NEXTVAL), which changes per call" => Uncacheable::Random,
        "it calls a system catalog function" | "it reads a system catalog" => {
            Uncacheable::SystemCatalog
        }
        _ => Uncacheable::SqlUnsure,
    }
}

/// Where a statement read: the plane and home its relations are keyed under,
/// and the schema an unqualified table is in (`None`: it cannot be said, so
/// any schema).
#[derive(Clone, Copy, Debug)]
pub struct ReadSite<'a> {
    pub plane: Plane,
    pub home: &'a str,
    pub schema: Option<&'a str>,
}

/// The catalog map that holds a schema (`None`: the site's default), or
/// `None` when there is none.
pub type CatalogFor<'a> = &'a dyn Fn(Option<&str>) -> Option<Arc<RelationCatalog>>;

/// The read set of one statement `read` at `site`. With a catalog, every
/// relation must be one of its base tables, no call one of the database's own
/// functions, and the database must run no code of its own that no call names
/// (which covers an operator of its own); with none (a warehouse) the
/// relations are taken as named, and a custom operator, which nothing
/// vouches for, is refused.
pub fn vet(site: ReadSite<'_>, read: &SqlRead, catalog: Option<CatalogFor<'_>>) -> ReadSet {
    let mut set = ReadSet {
        ttl_cap_secs: read.clock.then_some(CLOCK_TTL_SECS),
        ..ReadSet::default()
    };
    let mut reasons = Vec::new();
    for table in &read.tables {
        let schema = table.schema.as_deref().or(site.schema);
        set.relations.insert(RelationKey::new(
            site.plane,
            site.home,
            schema,
            Some(&table.table),
        ));
        if let Some(catalog) = catalog {
            reasons.extend(table_reason(
                catalog(schema).as_deref(),
                schema,
                &table.table,
            ));
        }
    }
    match catalog {
        Some(catalog) => reasons.extend(code_reason(catalog(site.schema).as_deref(), &read.calls)),
        None if !read.operators.is_empty() => reasons.push(Uncacheable::UserFunction),
        None => {}
    }
    set.uncacheable = reasons.into_iter().min();
    set
}

/// Why a read of `schema.table` cannot be cached, by the map that holds it.
/// Each map, read when it was, also says whether the database runs code of
/// its own that no call names.
fn table_reason(
    map: Option<&RelationCatalog>,
    schema: Option<&str>,
    table: &str,
) -> Option<Uncacheable> {
    let Some(map) = map else {
        return Some(Uncacheable::NoCatalog);
    };
    match map.facts(schema, table) {
        None => Some(Uncacheable::NoCatalog),
        Some(facts) if !facts.base => Some(Uncacheable::NonTableRelation),
        Some(_) => map.implicit_code().then_some(Uncacheable::UserFunction),
    }
}

/// Why a read that makes `calls` cannot be cached, by the site's map: it may
/// run the database's own code, named or not. With no map nothing proves it
/// does not, so every OLTP answer kept was vetted by a map that saw no such
/// code (`read_invalidate` relies on it).
fn code_reason(map: Option<&RelationCatalog>, calls: &[String]) -> Option<Uncacheable> {
    let Some(map) = map else {
        return Some(Uncacheable::NoCatalog);
    };
    let user = map.implicit_code() || calls.iter().any(|call| map.is_user_function(call));
    user.then_some(Uncacheable::UserFunction)
}

/// The read set of a semantic query a rollup answered: what the warehouse
/// SQL it stands for names at `site`, kept at most [`ROLLUP_TTL_SECS`]. No
/// catalog is read for it: the cap already bounds what a hidden read could
/// leave stale.
pub fn rollup_read(site: ReadSite<'_>, dialect: ParseDialect, warehouse_sql: &str) -> ReadSet {
    let mut set = match sql_read(dialect, warehouse_sql) {
        Ok(read) => vet(site, &read, None),
        Err(reason) => ReadSet {
            uncacheable: Some(reason),
            ..ReadSet::default()
        },
    };
    cap(&mut set, ROLLUP_TTL_SECS);
    set
}

/// The read set one run builds. Shared by every host call of the run, which
/// arrive concurrently; each holds the lock for one assignment and never
/// across an await. When several reasons apply, the first in
/// [`Uncacheable`]'s order is kept, so the reason does not depend on which
/// call finished first.
#[derive(Debug, Default)]
pub struct ReadRecorder {
    set: Mutex<ReadSet>,
}

impl ReadRecorder {
    fn with<R>(&self, f: impl FnOnce(&mut ReadSet) -> R) -> R {
        let mut set = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut *set)
    }

    /// The result may not be cached, for `reason`.
    pub fn mark(&self, reason: Uncacheable) {
        self.with(|set| mark(set, reason));
    }

    /// The result may be kept for at most `secs`.
    pub fn cap(&self, secs: u32) {
        self.with(|set| cap(set, secs));
    }

    /// An op of class `class` ran: a bounded read caps the age, an
    /// uncacheable one marks the result. A tracked read is recorded by its
    /// hook; a side effect never reaches here (the broker refused it).
    pub fn note_class(&self, class: ReadClass) {
        match class {
            ReadClass::Bounded(secs) => self.cap(secs),
            ReadClass::Uncacheable(reason) => self.mark(reason),
            ReadClass::Read | ReadClass::SideEffect => {}
        }
    }

    /// What the isolate's own code read (rule 7): the clock caps the age at
    /// [`CLOCK_TTL_SECS`], a random number makes the result uncacheable.
    pub fn note_isolate(&self, flags: ReadFlags) {
        if flags.clock {
            self.cap(CLOCK_TTL_SECS);
        }
        if flags.random {
            self.mark(Uncacheable::Random);
        }
    }

    /// Add one statement's read set. Past [`MAX_RELATIONS`] relations the
    /// result is `too_many_deps` and no more are kept.
    pub fn merge(&self, read: ReadSet) {
        self.with(|set| {
            if let Some(secs) = read.ttl_cap_secs {
                cap(set, secs);
            }
            if let Some(reason) = read.uncacheable {
                mark(set, reason);
            }
            for key in read.relations {
                if set.relations.len() >= MAX_RELATIONS && !set.relations.contains(&key) {
                    mark(set, Uncacheable::TooManyDeps);
                    break;
                }
                set.relations.insert(key);
            }
        });
    }

    /// The finished read set. A run that did not end in a 2xx success is
    /// `non_success`.
    pub fn finish(&self, succeeded: bool) -> ReadSet {
        let mut set = self.with(|set| set.clone());
        if !succeeded {
            mark(&mut set, Uncacheable::NonSuccess);
        }
        set
    }
}

fn mark(set: &mut ReadSet, reason: Uncacheable) {
    set.uncacheable = Some(set.uncacheable.map_or(reason, |r| r.min(reason)));
}

fn cap(set: &mut ReadSet, secs: u32) {
    set.ttl_cap_secs = Some(set.ttl_cap_secs.map_or(secs, |c| c.min(secs)));
}

/// A host's read-plane state: the recorder, which only a `readOnly` function
/// has, and the writes this invocation committed (`read_invalidate`), which
/// every function has.
pub(super) struct ReadPlane {
    recorder: Option<ReadRecorder>,
    pub(super) writes: Mutex<Committed>,
}

impl ReadPlane {
    pub(super) fn new(read_only: bool) -> Self {
        Self {
            recorder: read_only.then(ReadRecorder::default),
            writes: Mutex::default(),
        }
    }

    pub(super) fn recorder(&self) -> Option<&ReadRecorder> {
        self.recorder.as_ref()
    }
}

/// An OLTP relation's home: the physical database the policy's home names.
/// A sandbox's schema is on the staging branch; a sandbox's own branch is
/// named by its provider id.
pub fn oltp_home_name(home: &OltpHome) -> String {
    match home {
        OltpHome::Production => "production".to_string(),
        OltpHome::StagingBranch(_) | OltpHome::SandboxSchema(_) => "staging".to_string(),
        OltpHome::EnvironmentBranch(branch) => {
            format!("branch:{}", branch.cut.provider_branch_id)
        }
        OltpHome::SandboxUnready(_) | OltpHome::EnvironmentBranchUnready(_) => {
            "unready".to_string()
        }
    }
}

/// How a configured database's SQL parses, from its config type.
fn config_parse_dialect(dialect: &str) -> ParseDialect {
    match dialect {
        "bigquery" => ParseDialect::BigQuery,
        "duckdb" => ParseDialect::DuckDb,
        "postgres" => ParseDialect::Postgres,
        "snowflake" => ParseDialect::Snowflake,
        "clickhouse" => ParseDialect::ClickHouse,
        _ => ParseDialect::Generic,
    }
}

impl ReadPlaneHost for ProjectFunctionHost {
    fn read_recorder(&self) -> Option<&ReadRecorder> {
        self.read_plane.recorder()
    }
}

impl ProjectFunctionHost {
    /// This invocation's OLTP home, as a relation's home.
    pub(super) fn oltp_home_name(&self) -> String {
        oltp_home_name(self.policy.oltp_home())
    }

    /// The plane a configured `database`'s relations are on (the workspace's
    /// Airhouse is the lake, any other a warehouse) and how its SQL parses.
    /// A database the config does not name is a warehouse in the generic
    /// dialect.
    pub(super) fn database_plane(&self, database: &str) -> (Plane, ParseDialect) {
        let databases = self.proj_ctx.workspace().list_databases();
        let Some(db) = databases.iter().find(|db| db.name == database) else {
            return (Plane::Warehouse, ParseDialect::Generic);
        };
        let plane = match destination_kind(&db.database_type) {
            DestinationKind::Airhouse => Plane::Lake,
            DestinationKind::ManagedOltp | DestinationKind::CustomerWarehouse => Plane::Warehouse,
        };
        (plane, config_parse_dialect(&db.dialect()))
    }

    /// H2 for SQL sent through `connector` to the configured `database`:
    /// `ctx.query`, `ctx.queryStream`, `ctx.warehouse.query` and the SQL a
    /// semantic query compiled to. On the workspace's Airhouse it is a lake
    /// read, checked against the lake's catalog (rule 9).
    pub(super) async fn record_database_read(
        &self,
        database: &str,
        connector: &Arc<dyn DatabaseConnector>,
        sql: &str,
    ) {
        let Some(recorder) = self.read_plane.recorder() else {
            return;
        };
        let read = match sql_read(parse_dialect(connector.dialect()), sql) {
            Ok(read) => read,
            Err(reason) => return recorder.mark(reason),
        };
        if self.database_plane(database).0 == Plane::Lake {
            let scope = relation_catalog::database_lake_scope(database);
            return self.record_lake(recorder, &scope, connector, &read).await;
        }
        let site = ReadSite {
            plane: Plane::Warehouse,
            home: database,
            schema: None,
        };
        recorder.merge(vet(site, &read, None));
    }

    /// H2 for `ctx.airhouse.query`: `sql`, as sent, through the app's
    /// connection scoped to `schema`. Reads may name any schema, so an
    /// unqualified table is in any.
    pub(super) async fn record_airhouse_read(
        &self,
        schema: &str,
        connector: &Arc<dyn DatabaseConnector>,
        sql: &str,
    ) {
        let Some(recorder) = self.read_plane.recorder() else {
            return;
        };
        match sql_read(ParseDialect::DuckDb, sql) {
            Ok(read) => {
                let scope = relation_catalog::app_lake_scope(schema);
                self.record_lake(recorder, &scope, connector, &read).await;
            }
            Err(reason) => recorder.mark(reason),
        }
    }

    async fn record_lake(
        &self,
        recorder: &ReadRecorder,
        scope: &str,
        connector: &Arc<dyn DatabaseConnector>,
        read: &SqlRead,
    ) {
        let catalog = self.lake_catalog(scope, Some(connector)).await;
        let lookup: CatalogFor<'_> = &|_: Option<&str>| catalog.clone();
        let site = ReadSite {
            plane: Plane::Lake,
            home: LAKE_HOME,
            schema: None,
        };
        recorder.merge(vet(site, read, Some(lookup)));
    }

    /// The overlay mode a `ctx.airhouse.query` reads through
    /// (`overlay_mode`). Such a read goes through an environment's sibling,
    /// whose relations are not tracked: it makes the result uncacheable.
    pub(super) fn overlay_read_mode(&self) -> Option<OverlayMode> {
        let mode = self.overlay_mode();
        if let (Some(_), Some(recorder)) = (mode, self.read_plane.recorder()) {
            recorder.mark(Uncacheable::UnclassifiedOp);
        }
        mode
    }

    /// H2 for a semantic query a rollup answered (`rollup_read`).
    pub(super) fn record_rollup_read(&self, database: &str, warehouse_sql: &str) {
        let Some(recorder) = self.read_plane.recorder() else {
            return;
        };
        let (plane, dialect) = self.database_plane(database);
        let home = if plane == Plane::Lake {
            LAKE_HOME
        } else {
            database
        };
        let site = ReadSite {
            plane,
            home,
            schema: None,
        };
        recorder.merge(rollup_read(site, dialect, warehouse_sql));
    }

    /// H2 for `ctx.oltp.query`: `sql` read on `conn`, each table checked
    /// against the catalog of its schema (rule 8). An unqualified table is in
    /// the writer's schema, the session's only `search_path` entry; a name
    /// resolved elsewhere is missing from that map, which refuses.
    pub(super) async fn record_oltp_read(
        &self,
        conn: &oxy_oltp::resolver::WriterConnection,
        sql: &str,
    ) {
        let Some(recorder) = self.read_plane.recorder() else {
            return;
        };
        let read = match sql_read(ParseDialect::Postgres, sql) {
            Ok(read) => read,
            Err(reason) => return recorder.mark(reason),
        };
        let schemas: BTreeSet<&str> = read
            .tables
            .iter()
            .filter_map(|t| t.schema.as_deref())
            .chain([conn.schema.as_str()])
            .collect();
        if schemas.len() > MAX_OLTP_SCHEMAS {
            return recorder.mark(Uncacheable::NoCatalog);
        }
        let home = self.oltp_home_name();
        let mut maps = BTreeMap::new();
        for schema in schemas {
            maps.insert(schema, self.oltp_catalog(&home, schema, conn).await);
        }
        let lookup: CatalogFor<'_> = &|schema: Option<&str>| {
            maps.get(schema.unwrap_or(conn.schema.as_str()))
                .cloned()
                .flatten()
        };
        let site = ReadSite {
            plane: Plane::Oltp,
            home: &home,
            schema: Some(&conn.schema),
        };
        recorder.merge(vet(site, &read, Some(lookup)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsure_reasons_map_to_their_codes_and_anything_else_is_sql_unsure() {
        let cases = [
            (
                "it calls a random or per-call function",
                Uncacheable::Random,
            ),
            (
                "it reads a sequence (seq.NEXTVAL), which changes per call",
                Uncacheable::Random,
            ),
            (
                "it calls a system catalog function",
                Uncacheable::SystemCatalog,
            ),
            ("it reads a system catalog", Uncacheable::SystemCatalog),
            ("the SQL does not parse", Uncacheable::SqlUnsure),
            ("a table function", Uncacheable::SqlUnsure),
        ];
        for (why, reason) in cases {
            assert_eq!(unsure_reason(why), reason, "{why}");
        }
    }

    #[test]
    fn the_first_reason_in_order_wins_and_the_lowest_cap_holds() {
        let recorder = ReadRecorder::default();
        recorder.mark(Uncacheable::NoCatalog);
        recorder.mark(Uncacheable::SqlUnsure);
        recorder.cap(300);
        recorder.cap(60);
        recorder.cap(120);
        let set = recorder.finish(true);
        assert_eq!(set.uncacheable, Some(Uncacheable::SqlUnsure));
        assert_eq!(set.ttl_cap_secs, Some(60));
    }

    #[test]
    fn a_relation_past_the_limit_is_too_many_deps() {
        let recorder = ReadRecorder::default();
        let set = |n: usize| ReadSet {
            relations: (0..n)
                .map(|i| RelationKey::new(Plane::Warehouse, "dw", None, Some(&format!("t{i}"))))
                .collect(),
            ..ReadSet::default()
        };
        recorder.merge(set(MAX_RELATIONS));
        assert_eq!(recorder.finish(true).uncacheable, None);
        recorder.merge(set(MAX_RELATIONS + 1));
        let finished = recorder.finish(true);
        assert_eq!(finished.uncacheable, Some(Uncacheable::TooManyDeps));
        assert_eq!(finished.relations.len(), MAX_RELATIONS);
    }

    #[test]
    fn a_host_that_is_not_read_only_has_no_recorder() {
        assert!(ReadPlane::new(false).recorder().is_none());
        assert!(ReadPlane::new(true).recorder().is_some());
    }
}
