//! What a database's catalog says about the relations a read names and a write
//! reaches: rules 8 and 9 of the function read plane
//! (`internal-docs/custom-app-function-read-plane.md`).
//!
//! - OLTP (rule 8): one map per (project, home, schema), read from
//!   `pg_catalog` on the function's own OLTP session. It tells a base table
//!   from a view, materialized view, foreign, partitioned, inheriting or
//!   row-secured table; names the tables a write reaches past (a trigger, a
//!   rule, a foreign key that cascades from it, row security, or a default,
//!   check or index expression that calls one of the database's own
//!   functions); and lists every function outside `pg_catalog` and
//!   `information_schema` by name, so a call to one of the database's own
//!   functions is a read nobody can see into.
//! - It also says whether the database runs code of its own that no call
//!   names ([`RelationCatalog::implicit_code`]): any object that depends on
//!   one of its own functions, other than a function, a trigger, or a table's
//!   default, check or index (which the relation facts above cover). So an
//!   operator (its function or its planner estimators), a cast, a type's
//!   input or output, an operator class, a view, a row security policy, and
//!   whatever else Postgres records a dependency for; and any domain with a
//!   check. A statement may reach such code without naming it (`a = b` on a
//!   column of a type with its own `=`, an `ORDER BY`, a cast, a view), so on
//!   such a database no statement is provably plain: a read is uncacheable
//!   (`UserFunction`) and a write widens to its schema.
//! - What an extension installed (its `pg_depend` entry of kind `e` on
//!   `pg_extension`), in whatever schema, is taken as the engine's own: its
//!   functions are not the database's own, and its operators, casts, types,
//!   operator classes and domains are not code of its own that no call names.
//! - Lake (rule 9): `information_schema.tables` and DuckDB's own functions,
//!   through the read's connector. A relation that is not a `BASE TABLE` is
//!   not tracked.
//!
//! A relation no map describes makes the read uncacheable (`NoCatalog`), never
//! "no hidden reads". Maps are kept in this process for [`CATALOG_TTL`]. A
//! write only ever looks a kept map up, so the write path does no I/O, and a
//! write whose table no kept map describes widens to its schema.
//!
//! Known gaps, each code a statement can reach that no map lists:
//! - Code installed into `pg_catalog` (only a superuser can) is taken as the
//!   engine's own.
//! - Extensions are trusted, by decision of the deployment's owner, who
//!   controls which are installed: an extension function that writes or
//!   reads tables behind SQL's back is out of scope.
//! - A warehouse has no map: its reads take every call as the engine's own
//!   (`read_record::vet`, bounded by `maxAgeSeconds`); its writes widen on
//!   any call.
//! - Code created after a process read its map is seen there when that map
//!   expires ([`CATALOG_TTL`]): code made outside any function, or by a
//!   function's DDL in another process (DDL sends `Scope::Project`, but
//!   [`forget`] drops only the writing process's maps).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use agentic_connector::postgres_tx::SessionTarget;
use uuid::Uuid;

use super::read_record::LAKE_HOME;
use super::{DatabaseConnector, ProjectFunctionHost, with_db_timeout};
use oxy_custom_apps_runtime::env_policy::HostOp;

/// How long a catalog map is trusted. A schema change made through a
/// function (DDL) drops the project's maps in that process at once
/// ([`forget`]); one made elsewhere, or seen from another process, within
/// this.
pub const CATALOG_TTL: Duration = Duration::from_secs(60);

/// The most maps one process keeps; past it the expired ones go, then all.
const MAX_KEPT: usize = 4096;

/// The most rows a lake catalog may have: a longer one is not trusted, since
/// a function cut off the end would read as one of the engine's own.
const LAKE_CATALOG_MAX_ROWS: usize = 20_000;

/// One row, so no row cap can cut it short: the schema's relations as
/// `[name, base, widens]`, every function the database defines, and whether
/// it runs code of its own that no call names. `ext` is every object an
/// extension installed, none of which is the database's own.
pub const OLTP_CATALOG_SQL: &str = "\
WITH ext AS (SELECT e.classid, e.objid FROM pg_catalog.pg_depend e \
   WHERE e.refclassid = 'pg_catalog.pg_extension'::regclass AND e.deptype = 'e'), \
own AS (SELECT p.oid FROM pg_catalog.pg_proc p \
   JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
   WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') \
   AND NOT EXISTS (SELECT 1 FROM ext WHERE ext.classid = 'pg_catalog.pg_proc'::regclass \
     AND ext.objid = p.oid)) \
SELECT \
 (SELECT coalesce(json_agg(json_build_array(c.relname::text, \
   c.relkind = 'r' AND NOT c.relispartition AND NOT c.relrowsecurity \
   AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits i \
     WHERE i.inhparent = c.oid OR i.inhrelid = c.oid), \
   c.relrowsecurity \
   OR EXISTS (SELECT 1 FROM pg_catalog.pg_trigger t WHERE t.tgrelid = c.oid AND NOT t.tgisinternal) \
   OR EXISTS (SELECT 1 FROM pg_catalog.pg_rewrite r WHERE r.ev_class = c.oid AND r.ev_type <> '1') \
   OR EXISTS (SELECT 1 FROM pg_catalog.pg_constraint f WHERE f.confrelid = c.oid AND f.contype = 'f' \
     AND (f.confdeltype IN ('c', 'n', 'd') OR f.confupdtype IN ('c', 'n', 'd'))) \
   OR EXISTS (SELECT 1 FROM pg_catalog.pg_depend d WHERE d.refclassid = 'pg_catalog.pg_proc'::regclass \
     AND d.refobjid IN (SELECT oid FROM own) AND ( \
       (d.classid = 'pg_catalog.pg_attrdef'::regclass \
         AND d.objid IN (SELECT a.oid FROM pg_catalog.pg_attrdef a WHERE a.adrelid = c.oid)) \
       OR (d.classid = 'pg_catalog.pg_constraint'::regclass \
         AND d.objid IN (SELECT k.oid FROM pg_catalog.pg_constraint k WHERE k.conrelid = c.oid)) \
       OR (d.classid = 'pg_catalog.pg_class'::regclass \
         AND d.objid IN (SELECT x.indexrelid FROM pg_catalog.pg_index x WHERE x.indrelid = c.oid)))))), \
   '[]'::json) \
   FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
   WHERE n.nspname::text = $1::text) AS relations, \
 (SELECT coalesce(json_agg(DISTINCT p.proname::text), '[]'::json) \
   FROM pg_catalog.pg_proc p WHERE p.oid IN (SELECT oid FROM own)) AS functions, \
 to_json(EXISTS (SELECT 1 FROM pg_catalog.pg_depend d \
     WHERE d.refclassid = 'pg_catalog.pg_proc'::regclass AND d.refobjid IN (SELECT oid FROM own) \
     AND d.classid NOT IN ('pg_catalog.pg_proc'::regclass, 'pg_catalog.pg_trigger'::regclass, \
       'pg_catalog.pg_attrdef'::regclass) \
     AND NOT (d.classid = 'pg_catalog.pg_constraint'::regclass \
       AND d.objid IN (SELECT k.oid FROM pg_catalog.pg_constraint k WHERE k.conrelid <> 0)) \
     AND NOT (d.classid = 'pg_catalog.pg_class'::regclass \
       AND d.objid IN (SELECT x.indexrelid FROM pg_catalog.pg_index x)) \
     AND NOT EXISTS (SELECT 1 FROM ext WHERE ext.classid = d.classid AND ext.objid = d.objid)) \
   OR EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k \
     JOIN pg_catalog.pg_type t ON t.oid = k.contypid \
     JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
     WHERE k.contype = 'c' AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
     AND NOT EXISTS (SELECT 1 FROM ext WHERE ext.classid = 'pg_catalog.pg_type'::regclass \
       AND ext.objid = t.oid))) \
   AS implicit_code";

/// The lake's relations and the functions its users defined (macros).
const LAKE_CATALOG_SQL: &str = "\
SELECT table_schema AS s, table_name AS n, table_type AS k FROM information_schema.tables \
UNION ALL \
SELECT schema_name AS s, function_name AS n, 'FUNCTION' AS k FROM duckdb_functions() WHERE NOT internal";

/// What a catalog says about one relation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelationFacts {
    /// A plain table: not a view, materialized view, foreign, partitioned or
    /// inheriting table, whose rows a write to another relation can change,
    /// nor one read through row security, whose policies may read others.
    pub base: bool,
    /// A write to it reaches past it: a trigger, a rule, a foreign key that
    /// cascades from it, row security, or a default, check or index expression
    /// that calls one of the database's own functions.
    pub widens: bool,
}

/// One database's relations, by schema, its own functions, by name, and
/// whether it runs code of its own that no call names. Every name is kept
/// lowercased.
#[derive(Debug, Default)]
pub struct RelationCatalog {
    relations: BTreeMap<String, BTreeMap<String, RelationFacts>>,
    functions: BTreeSet<String>,
    implicit_code: bool,
}

impl RelationCatalog {
    /// A catalog of `(schema, table, facts)` and function names.
    pub fn new(
        relations: impl IntoIterator<Item = (String, String, RelationFacts)>,
        functions: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut catalog = Self::default();
        for (schema, table, facts) in relations {
            catalog
                .relations
                .entry(schema.to_lowercase())
                .or_default()
                .insert(table.to_lowercase(), facts);
        }
        catalog.functions = functions.into_iter().map(|f| f.to_lowercase()).collect();
        catalog
    }

    /// This catalog, saying whether the database runs code of its own that no
    /// call names.
    pub fn with_implicit_code(self, implicit_code: bool) -> Self {
        Self {
            implicit_code,
            ..self
        }
    }

    /// Whether the database has code of its own that a statement may run
    /// without naming it (an operator, a cast, a type, a view or a policy over
    /// one of its own functions, or a domain of its own with a check): then
    /// no statement is provably plain. An extension's are the engine's own.
    pub fn implicit_code(&self) -> bool {
        self.implicit_code
    }

    /// What the catalog says about `schema.table`, `None` when it does not
    /// hold it. With no schema, every table of that name counts: the relation
    /// is base only when each is, and widens when any does.
    pub fn facts(&self, schema: Option<&str>, table: &str) -> Option<RelationFacts> {
        let table = table.to_lowercase();
        let in_schema = |tables: &BTreeMap<String, RelationFacts>| tables.get(&table).copied();
        let found: Vec<RelationFacts> = match schema {
            Some(schema) => self
                .relations
                .get(&schema.to_lowercase())
                .and_then(in_schema)
                .into_iter()
                .collect(),
            None => self.relations.values().filter_map(in_schema).collect(),
        };
        found.into_iter().reduce(|a, b| RelationFacts {
            base: a.base && b.base,
            widens: a.widens || b.widens,
        })
    }

    /// Whether `call`, a name as `read_tables` lists it (maybe qualified),
    /// names one of the database's own functions.
    pub fn is_user_function(&self, call: &str) -> bool {
        let name = call.rsplit('.').next().unwrap_or(call).trim_matches('"');
        self.functions.contains(&name.to_lowercase())
    }

    /// The catalog [`OLTP_CATALOG_SQL`] answered for `schema`.
    pub fn of_oltp_row(schema: &str, row: &serde_json::Value) -> Option<Self> {
        let relations = json_field(row, "relations")?;
        let functions = json_field(row, "functions")?;
        let implicit_code = json_field(row, "implicit_code")?.as_bool()?;
        let relations = relations.as_array()?.iter().filter_map(|r| {
            let r = r.as_array()?;
            let facts = RelationFacts {
                base: r.get(1)?.as_bool()?,
                widens: r.get(2)?.as_bool()?,
            };
            Some((schema.to_string(), r.first()?.as_str()?.to_string(), facts))
        });
        let functions = functions.as_array()?.iter().filter_map(|f| f.as_str());
        let catalog = Self::new(relations, functions.map(str::to_string));
        Some(catalog.with_implicit_code(implicit_code))
    }

    /// The catalog [`LAKE_CATALOG_SQL`] answered.
    pub fn of_lake_rows(rows: &[serde_json::Value]) -> Self {
        let field = |row: &serde_json::Value, name: &str| {
            row.get(name).and_then(|v| v.as_str()).map(str::to_string)
        };
        let mut relations = Vec::new();
        let mut functions = Vec::new();
        for row in rows {
            let (Some(schema), Some(name)) = (field(row, "s"), field(row, "n")) else {
                continue;
            };
            match field(row, "k").as_deref() {
                Some("FUNCTION") => functions.push(name),
                kind => {
                    let base = kind == Some("BASE TABLE");
                    relations.push((
                        schema,
                        name,
                        RelationFacts {
                            base,
                            widens: false,
                        },
                    ));
                }
            }
        }
        Self::new(relations, functions)
    }
}

/// A JSON column, whether the driver handed it back parsed or as text.
fn json_field(row: &serde_json::Value, name: &str) -> Option<serde_json::Value> {
    match row.get(name)? {
        serde_json::Value::String(text) => serde_json::from_str(text).ok(),
        value => Some(value.clone()),
    }
}

/// Which map: the project, the relations' home, and the schema (OLTP) or the
/// connection (lake) it was read through.
type CatalogKey = (Uuid, String, String);

struct Kept {
    at: Instant,
    catalog: Arc<RelationCatalog>,
}

static KEPT: LazyLock<Mutex<HashMap<CatalogKey, Kept>>> = LazyLock::new(Default::default);

/// The map kept for `(project_id, home, scope)`, when one was read within
/// [`CATALOG_TTL`].
pub(super) fn kept(project_id: Uuid, home: &str, scope: &str) -> Option<Arc<RelationCatalog>> {
    let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.get(&(project_id, home.to_string(), scope.to_string()))
        .filter(|k| k.at.elapsed() < CATALOG_TTL)
        .map(|k| k.catalog.clone())
}

fn keep(key: CatalogKey, catalog: Arc<RelationCatalog>) {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if kept.len() >= MAX_KEPT {
        kept.retain(|_, k| k.at.elapsed() < CATALOG_TTL);
    }
    if kept.len() >= MAX_KEPT {
        kept.clear();
    }
    let at = Instant::now();
    kept.insert(key, Kept { at, catalog });
}

/// The scope a lake map read through the app's own Airhouse connection,
/// scoped to `schema`, is kept under: a write there looks it up by this.
pub fn app_lake_scope(schema: &str) -> String {
    format!("app:{schema}")
}

/// The scope a lake map read through the configured database `database` is
/// kept under.
pub(super) fn database_lake_scope(database: &str) -> String {
    format!("db:{database}")
}

/// Drop every map kept for `project_id`: its schema changed.
pub fn forget(project_id: Uuid) {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    kept.retain(|(project, _, _), _| *project != project_id);
}

impl ProjectFunctionHost {
    /// The OLTP map of `schema` in `home`: kept, or read now on this
    /// invocation's own OLTP session (`oltp_sessions`), as the reading-only
    /// session a `readOnly` function's statements use. `None` when it cannot
    /// be read; the read is then uncacheable.
    pub(super) async fn oltp_catalog(
        &self,
        home: &str,
        schema: &str,
        conn: &oxy_oltp::resolver::WriterConnection,
    ) -> Option<Arc<RelationCatalog>> {
        if let Some(catalog) = kept(self.project_id, home, schema) {
            return Some(catalog);
        }
        let catalog = match self.read_oltp_catalog(schema, conn).await {
            Ok(catalog) => Arc::new(catalog),
            Err(e) => {
                tracing::debug!(error = %e, "read plane: no OLTP catalog");
                return None;
            }
        };
        keep(
            (self.project_id, home.to_string(), schema.to_string()),
            catalog.clone(),
        );
        Some(catalog)
    }

    async fn read_oltp_catalog(
        &self,
        schema: &str,
        conn: &oxy_oltp::resolver::WriterConnection,
    ) -> Result<RelationCatalog, String> {
        let dsn = self.oltp_dsn(HostOp::OltpQuery, &conn.dsn);
        let target = SessionTarget::from_dsn(&dsn, conn.verify_tls).map_err(|e| e.to_string())?;
        let mut tx = with_db_timeout("catalog", async {
            self.oltp_sessions
                .begin(&target)
                .await
                .map_err(|e| e.to_string())
        })
        .await?;
        let params = [serde_json::Value::String(schema.to_string())];
        let rows = with_db_timeout("catalog", async {
            tx.query(OLTP_CATALOG_SQL, &params)
                .await
                .map_err(|e| e.to_string())
        })
        .await;
        let _ = tx.rollback().await;
        rows?
            .first()
            .and_then(|row| RelationCatalog::of_oltp_row(schema, row))
            .ok_or_else(|| "the catalog answered no row of the expected shape".to_string())
    }

    /// The lake map seen through `connector`, kept under `scope` (which
    /// connection it was: what a role can see differs). With no connector
    /// only a kept map answers.
    pub(super) async fn lake_catalog(
        &self,
        scope: &str,
        connector: Option<&Arc<dyn DatabaseConnector>>,
    ) -> Option<Arc<RelationCatalog>> {
        if let Some(catalog) = kept(self.project_id, LAKE_HOME, scope) {
            return Some(catalog);
        }
        let read =
            self.query_exec
                .execute(connector?.clone(), LAKE_CATALOG_SQL, LAKE_CATALOG_MAX_ROWS);
        let rows = match with_db_timeout("catalog", read).await {
            Ok(rows) if rows.len() < LAKE_CATALOG_MAX_ROWS => rows,
            Ok(_) => return None,
            Err(e) => {
                tracing::debug!(error = %e, "read plane: no lake catalog");
                return None;
            }
        };
        let catalog = Arc::new(RelationCatalog::of_lake_rows(&rows));
        keep(
            (self.project_id, LAKE_HOME.to_string(), scope.to_string()),
            catalog.clone(),
        );
        Some(catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(base: bool, widens: bool) -> RelationFacts {
        RelationFacts { base, widens }
    }

    #[test]
    fn an_oltp_row_becomes_its_schemas_map() {
        let row = serde_json::json!({
            "relations": [["Orders", true, false], ["order_totals", false, false], ["items", true, true]],
            "functions": ["Total_For"],
            "implicit_code": false,
        });
        let catalog = RelationCatalog::of_oltp_row("app_shop", &row).expect("shape");
        assert_eq!(
            catalog.facts(Some("app_shop"), "orders"),
            Some(facts(true, false))
        );
        assert_eq!(
            catalog.facts(Some("APP_SHOP"), "order_totals"),
            Some(facts(false, false))
        );
        assert_eq!(
            catalog.facts(Some("app_shop"), "items"),
            Some(facts(true, true))
        );
        assert_eq!(catalog.facts(Some("other"), "orders"), None);
        assert!(catalog.is_user_function("app_shop.total_for"));
        assert!(!catalog.is_user_function("count"));
        assert!(!catalog.implicit_code());
        // A JSON column handed back as text reads the same.
        let text = serde_json::json!({
            "relations": row["relations"].to_string(),
            "functions": row["functions"].to_string(),
            "implicit_code": "true",
        });
        let again = RelationCatalog::of_oltp_row("app_shop", &text).expect("text shape");
        assert_eq!(
            again.facts(Some("app_shop"), "items"),
            Some(facts(true, true))
        );
        assert!(again.implicit_code());
        assert!(RelationCatalog::of_oltp_row("app_shop", &serde_json::json!({})).is_none());
        // A row that does not say whether the database runs hidden code is no
        // catalog at all.
        let silent = serde_json::json!({ "relations": [], "functions": [] });
        assert!(RelationCatalog::of_oltp_row("app_shop", &silent).is_none());
    }

    #[test]
    fn a_lake_table_is_base_only_when_every_schema_holding_it_says_so() {
        let rows = [
            serde_json::json!({ "s": "app_shop", "n": "visits", "k": "BASE TABLE" }),
            serde_json::json!({ "s": "analytics", "n": "visits", "k": "VIEW" }),
            serde_json::json!({ "s": "analytics", "n": "days", "k": "BASE TABLE" }),
            serde_json::json!({ "s": "main", "n": "my_macro", "k": "FUNCTION" }),
        ];
        let catalog = RelationCatalog::of_lake_rows(&rows);
        assert_eq!(
            catalog.facts(Some("app_shop"), "visits"),
            Some(facts(true, false))
        );
        assert_eq!(catalog.facts(None, "visits"), Some(facts(false, false)));
        assert_eq!(catalog.facts(None, "days"), Some(facts(true, false)));
        assert_eq!(catalog.facts(None, "missing"), None);
        assert!(catalog.is_user_function("my_macro"));
    }

    #[test]
    fn a_kept_map_is_the_projects_until_forgotten() {
        let project = Uuid::new_v4();
        let other = Uuid::new_v4();
        let catalog = Arc::new(RelationCatalog::default());
        keep(
            (project, "production".into(), "app_a".into()),
            catalog.clone(),
        );
        keep((other, "production".into(), "app_a".into()), catalog);
        assert!(kept(project, "production", "app_a").is_some());
        assert!(kept(project, "staging", "app_a").is_none());
        forget(project);
        assert!(kept(project, "production", "app_a").is_none());
        assert!(kept(other, "production", "app_a").is_some());
    }
}
