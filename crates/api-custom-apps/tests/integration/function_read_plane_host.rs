//! The function read plane's host hooks (H2, H5; rules 7, 8, 9, 11): what a
//! `readOnly` function's run read (its `ReadSet`), on each plane and for each
//! reason it cannot be cached, and what a committed write invalidates.
//!
//! Most cases are pure: the statement's SQL, the catalog a map would hold,
//! and the set or scope it gives. One reads the OLTP catalog query's answer
//! from a real Postgres. The last two drive a real host over a
//! DuckDB warehouse in a temporary workspace, with an executor that keeps
//! every invalidation the host announces, and a per-test database for the
//! audit rows the end of an invocation writes.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use agentic_connector::DatabaseConnector;
use oxy_custom_apps_runtime::env_policy::{EnvPolicy, HostOp};
use oxy_custom_apps_runtime::function_ctx::InvocationIdentity;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::read_plane::class::fetch_read_class;
use oxy_custom_apps_runtime::read_plane::class::read_class;
use oxy_custom_apps_runtime::read_plane::recorder::CLOCK_TTL_SECS;
use oxy_custom_apps_runtime::read_plane::recorder::MAX_RELATIONS;
use oxy_custom_apps_runtime::read_plane::recorder::ReadRecorder;
use oxy_server::custom_apps_functions_door::custom_apps_functions::host::read_invalidate::{
    FUNCTION_SOURCE, WriteSite, project_wide, written_by,
};
use oxy_server::custom_apps_functions_door::custom_apps_functions::host::read_record::{
    CatalogFor, LAKE_HOME, ROLLUP_TTL_SECS, ReadSite, rollup_read, sql_read, vet,
};
use oxy_server::custom_apps_functions_door::custom_apps_functions::host::relation_catalog::{
    OLTP_CATALOG_SQL, RelationCatalog, RelationFacts, app_lake_scope,
};
use oxy_server::custom_apps_functions_door::custom_apps_functions::host::{
    FunctionCapabilities, ProjectFunctionHost, into_arc,
};
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, ReadSet, RelationInvalidator, RelationKey, Scope,
    Uncacheable,
};
use oxy_sql_rules::sql_kind::ParseDialect;
use oxy_surface_core::function_seam::FunctionQueryExecutor;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use serde_json::json;
use uuid::Uuid;

use crate::warehouse_writes_on_engines::{function_ctx, manager, runtime_host};

const BASE: RelationFacts = RelationFacts {
    base: true,
    widens: false,
};

fn relations(keys: &[RelationKey]) -> BTreeSet<RelationKey> {
    keys.iter().cloned().collect()
}

/// The app's OLTP schema `app_shop` in production: two base tables, a view,
/// a table a trigger writes past, and one function of the database's own.
fn oltp_catalog() -> Arc<RelationCatalog> {
    Arc::new(oltp_map())
}

fn oltp_map() -> RelationCatalog {
    let facts =
        |table: &str, facts: RelationFacts| ("app_shop".to_string(), table.to_string(), facts);
    RelationCatalog::new(
        [
            facts("orders", BASE),
            facts("customers", BASE),
            facts(
                "order_totals",
                RelationFacts {
                    base: false,
                    widens: false,
                },
            ),
            facts(
                "audited",
                RelationFacts {
                    base: true,
                    widens: true,
                },
            ),
        ],
        ["shipping_cost".to_string()],
    )
}

fn oltp_key(schema: &str, table: Option<&str>) -> RelationKey {
    RelationKey::new(Plane::Oltp, "production", Some(schema), table)
}

/// `sql` read on the app's OLTP session, with the catalog of `app_shop` and
/// no other schema's.
fn oltp_read(sql: &str) -> ReadSet {
    oltp_read_with(oltp_catalog(), sql)
}

fn oltp_read_with(map: Arc<RelationCatalog>, sql: &str) -> ReadSet {
    let site = ReadSite {
        plane: Plane::Oltp,
        home: "production",
        schema: Some("app_shop"),
    };
    let lookup: CatalogFor<'_> =
        &|schema| (schema.unwrap_or("app_shop") == "app_shop").then(|| map.clone());
    match sql_read(ParseDialect::Postgres, sql) {
        Ok(read) => vet(site, &read, Some(lookup)),
        Err(reason) => ReadSet {
            uncacheable: Some(reason),
            ..ReadSet::default()
        },
    }
}

/// The lake as `information_schema` and `duckdb_functions()` describe it.
fn lake_catalog() -> Arc<RelationCatalog> {
    let row = |s: &str, n: &str, k: &str| json!({ "s": s, "n": n, "k": k });
    Arc::new(RelationCatalog::of_lake_rows(&[
        row("app_shop", "events", "BASE TABLE"),
        row("raw", "users", "BASE TABLE"),
        row("app_shop", "daily", "VIEW"),
        row("main", "fiscal_week", "FUNCTION"),
    ]))
}

fn lake_read(sql: &str) -> ReadSet {
    let site = ReadSite {
        plane: Plane::Lake,
        home: LAKE_HOME,
        schema: None,
    };
    let map = lake_catalog();
    let lookup: CatalogFor<'_> = &|_| Some(map.clone());
    match sql_read(ParseDialect::DuckDb, sql) {
        Ok(read) => vet(site, &read, Some(lookup)),
        Err(reason) => ReadSet {
            uncacheable: Some(reason),
            ..ReadSet::default()
        },
    }
}

fn warehouse_read(sql: &str) -> ReadSet {
    let site = ReadSite {
        plane: Plane::Warehouse,
        home: "dw",
        schema: None,
    };
    let read = sql_read(ParseDialect::Snowflake, sql).expect("a plain read");
    vet(site, &read, None)
}

// ── Golden read sets, per plane ─────────────────────────────────────────────

/// OLTP (rule 8): keyed on the policy's home, an unqualified table in the
/// writer's schema, each table one the catalog calls a base table; the clock
/// caps the age.
#[test]
fn an_oltp_read_names_its_tables_in_the_writers_schema() {
    let set = oltp_read(
        "SELECT o.id, c.name FROM orders o JOIN app_shop.customers c ON c.id = o.customer_id \
         WHERE o.placed_at > now() - interval '1 day'",
    );
    assert_eq!(
        set,
        ReadSet {
            relations: relations(&[
                oltp_key("app_shop", Some("orders")),
                oltp_key("app_shop", Some("customers")),
            ]),
            ttl_cap_secs: Some(CLOCK_TTL_SECS),
            uncacheable: None,
        }
    );
}

/// The lake (rule 9): one home whatever surface reached it, a catalog prefix
/// dropped, base tables only.
#[test]
fn a_lake_read_drops_the_catalog_and_keeps_base_tables() {
    let set = lake_read(
        "SELECT e.kind, count(*) FROM airhouse.app_shop.events e \
         JOIN raw.users u ON u.id = e.user_id GROUP BY 1",
    );
    assert_eq!(
        set,
        ReadSet {
            relations: relations(&[
                RelationKey::new(Plane::Lake, LAKE_HOME, Some("app_shop"), Some("events")),
                RelationKey::new(Plane::Lake, LAKE_HOME, Some("raw"), Some("users")),
            ]),
            ttl_cap_secs: None,
            uncacheable: None,
        }
    );
}

/// A warehouse has no catalog here: its relations are taken as named, an
/// unqualified one in any schema, a CTE's name never a relation.
#[test]
fn a_warehouse_read_takes_its_tables_as_named() {
    let set = warehouse_read(
        "WITH recent AS (SELECT * FROM analytics.orders WHERE amount > 0) \
         SELECT r.region, sum(r.amount) FROM recent r JOIN customers c ON c.id = r.customer_id \
         GROUP BY 1",
    );
    assert_eq!(
        set.relations,
        relations(&[
            RelationKey::new(Plane::Warehouse, "dw", Some("analytics"), Some("orders")),
            RelationKey::new(Plane::Warehouse, "dw", None, Some("customers")),
        ])
    );
    assert_eq!((set.ttl_cap_secs, set.uncacheable), (None, None));
}

/// Semantic has no plane of its own: the SQL it compiled to is read against
/// its database, and an answer a rollup gave is kept at most a minute.
#[test]
fn a_semantic_query_reads_what_its_compiled_sql_names() {
    let compiled = "SELECT \"orders\".\"region\" AS \"orders__region\", \
         SUM(\"orders\".\"amount\") AS \"orders__total\" \
         FROM \"analytics\".\"orders\" AS \"orders\" \
         LEFT JOIN \"analytics\".\"customers\" AS \"customers\" \
         ON \"orders\".\"customer_id\" = \"customers\".\"id\" \
         GROUP BY 1 ORDER BY 2 DESC LIMIT 10000";
    let expected = relations(&[
        RelationKey::new(Plane::Warehouse, "dw", Some("analytics"), Some("orders")),
        RelationKey::new(Plane::Warehouse, "dw", Some("analytics"), Some("customers")),
    ]);
    assert_eq!(warehouse_read(compiled).relations, expected);

    let site = ReadSite {
        plane: Plane::Warehouse,
        home: "dw",
        schema: None,
    };
    let rollup = rollup_read(site, ParseDialect::Snowflake, compiled);
    assert_eq!(
        rollup,
        ReadSet {
            relations: expected,
            ttl_cap_secs: Some(ROLLUP_TTL_SECS),
            uncacheable: None,
        }
    );
    let unsure = rollup_read(site, ParseDialect::Snowflake, "SELECT 1; SELECT 2");
    assert_eq!(unsure.uncacheable, Some(Uncacheable::SqlUnsure));
}

// ── Every reason a result is not cached ─────────────────────────────────────

/// Each reason W2 records, from the read that gives it. (`too_large` is the
/// result cache's own.)
#[test]
fn each_uncacheable_reason_comes_from_its_read() {
    let sql_cases = [
        ("SELECT 1; SELECT 2", Uncacheable::SqlUnsure),
        ("SELECT * FROM order_totals", Uncacheable::NonTableRelation),
        (
            "SELECT shipping_cost(id) FROM orders",
            Uncacheable::UserFunction,
        ),
        (
            "SELECT * FROM pg_catalog.pg_class",
            Uncacheable::SystemCatalog,
        ),
        ("SELECT random() FROM orders", Uncacheable::Random),
        ("SELECT * FROM somewhere_else.t", Uncacheable::NoCatalog),
        ("SELECT * FROM not_in_the_map", Uncacheable::NoCatalog),
    ];
    for (sql, reason) in sql_cases {
        assert_eq!(oltp_read(sql).uncacheable, Some(reason), "{sql}");
    }
    assert_eq!(
        lake_read("SELECT * FROM app_shop.daily").uncacheable,
        Some(Uncacheable::NonTableRelation)
    );
    assert_eq!(
        lake_read("SELECT fiscal_week(at) FROM app_shop.events").uncacheable,
        Some(Uncacheable::UserFunction)
    );
    assert_eq!(
        lake_read("SELECT * FROM read_csv('s3://bucket/x.csv')").uncacheable,
        Some(Uncacheable::SqlUnsure)
    );

    // Ops the broker admits, by class.
    let class_cases = [
        (fetch_read_class("GET"), Uncacheable::ExternalFetch),
        (read_class(HostOp::StorageGet), Uncacheable::Storage),
        (
            read_class(HostOp::PlatformFacts),
            Uncacheable::UnclassifiedOp,
        ),
    ];
    for (class, reason) in class_cases {
        let recorder = ReadRecorder::default();
        recorder.note_class(class);
        assert_eq!(recorder.finish(true).uncacheable, Some(reason), "{class:?}");
    }

    // Too many relations, and a run that did not answer a 2xx.
    let recorder = ReadRecorder::default();
    recorder.merge(ReadSet {
        relations: (0..=MAX_RELATIONS)
            .map(|i| RelationKey::new(Plane::Warehouse, "dw", None, Some(&format!("t{i}"))))
            .collect(),
        ..ReadSet::default()
    });
    assert_eq!(
        recorder.finish(true).uncacheable,
        Some(Uncacheable::TooManyDeps)
    );
    let recorder = ReadRecorder::default();
    assert_eq!(
        recorder.finish(false).uncacheable,
        Some(Uncacheable::NonSuccess)
    );
}

/// The clock and a bounded op cap the age; nothing else does.
#[test]
fn the_clock_and_a_bounded_read_cap_the_age() {
    let recorder = ReadRecorder::default();
    recorder.merge(oltp_read("SELECT * FROM orders"));
    assert_eq!(recorder.finish(true).ttl_cap_secs, None);
    recorder.note_class(read_class(HostOp::OrgPeople));
    assert_eq!(recorder.finish(true).ttl_cap_secs, Some(60));
    let recorder = ReadRecorder::default();
    recorder.merge(oltp_read(
        "SELECT * FROM orders WHERE placed_at > current_date",
    ));
    let set = recorder.finish(true);
    assert_eq!(
        (set.ttl_cap_secs, set.uncacheable),
        (Some(CLOCK_TTL_SECS), None)
    );
}

// ── What a committed write invalidates (rule 11) ────────────────────────────

/// On OLTP a write names its table only when a kept map vouches that it
/// stays there; anything else widens to the schema, never to nothing.
#[test]
fn an_oltp_write_names_its_table_or_widens_to_its_schema() {
    let map = oltp_catalog();
    let kept = |schema: &str| (schema == "app_shop").then(|| map.clone());
    let site = WriteSite::oltp("production", "app_shop");
    let schema = oltp_key("app_shop", None);
    let cases: [(&str, Vec<RelationKey>); 10] = [
        (
            "UPDATE orders SET status = 'shipped' WHERE id = $1",
            vec![oltp_key("app_shop", Some("orders"))],
        ),
        (
            "INSERT INTO app_shop.customers (id) VALUES (1)",
            vec![oltp_key("app_shop", Some("customers"))],
        ),
        // A trigger, a rule or a cascading key reaches past it.
        ("DELETE FROM audited WHERE id = 1", vec![schema.clone()]),
        // Not a base table.
        ("UPDATE order_totals SET n = 1", vec![schema.clone()]),
        // No kept map describes it.
        ("INSERT INTO unknown_table VALUES (1)", vec![schema.clone()]),
        (
            "INSERT INTO other_schema.t VALUES (1)",
            vec![oltp_key("other_schema", None)],
        ),
        // A data-modifying CTE may write more than the table it names,
        // wherever it sits in a batch.
        (
            "WITH moved AS (DELETE FROM orders RETURNING *) INSERT INTO customers SELECT * FROM moved",
            vec![schema.clone()],
        ),
        (
            "INSERT INTO orders (id) VALUES (1); \
             WITH moved AS (DELETE FROM customers RETURNING *) INSERT INTO orders SELECT * FROM moved",
            vec![oltp_key("app_shop", Some("orders")), schema.clone()],
        ),
        // A write that names no table.
        ("CALL refresh_totals()", vec![schema.clone()]),
        ("SELECT * FROM orders", vec![]),
    ];
    for (sql, expected) in cases {
        let written = written_by(&site, sql, &kept);
        assert!(!written.project, "{sql}");
        assert_eq!(written.relations, relations(&expected), "{sql}");
    }
    for ddl in [
        "CREATE TABLE app_shop.t2 (a int)",
        "ALTER TABLE orders ADD COLUMN x int",
        "DROP VIEW order_totals",
    ] {
        let written = written_by(&site, ddl, &kept);
        assert!(written.project, "{ddl}");
        assert_eq!(written.into_scope(), Some(Scope::Project), "{ddl}");
    }
}

/// A statement may write through a function it calls, a read or a write
/// alike. One of the database's own, any call when no kept map vouches for
/// it, or a custom operator widens to the schema; a write keeps its target
/// too. A call the kept map knows is the engine's own, or one on a session
/// that refuses writes, writes nothing.
#[test]
fn a_statement_that_may_write_through_a_call_widens_to_its_schema() {
    let map = oltp_catalog();
    let kept = |schema: &str| (schema == "app_shop").then(|| map.clone());
    let none = |_: &str| -> Option<Arc<RelationCatalog>> { None };
    let site = WriteSite::oltp("production", "app_shop");
    let schema = oltp_key("app_shop", None);
    let orders = oltp_key("app_shop", Some("orders"));
    let cases: [(&str, Vec<RelationKey>); 8] = [
        ("SELECT shipping_cost($1)", vec![schema.clone()]),
        (
            "SELECT app_shop.shipping_cost(id) FROM orders",
            vec![schema.clone()],
        ),
        ("SELECT random(), shipping_cost(1)", vec![schema.clone()]),
        ("SELECT * FROM shipping_cost(1)", vec![schema.clone()]),
        (
            "UPDATE orders SET status = shipping_cost(id) WHERE id = $1",
            vec![orders.clone(), schema.clone()],
        ),
        (
            "DELETE FROM orders WHERE id = $1 AND app_shop.shipping_cost(id) > 0",
            vec![orders.clone(), schema.clone()],
        ),
        ("SELECT count(*) FROM orders", vec![]),
        (
            "UPDATE orders SET status = lower(status) WHERE id = $1",
            vec![orders],
        ),
    ];
    for (sql, expected) in cases {
        let written = written_by(&site, sql, &kept);
        assert_eq!(written.relations, relations(&expected), "{sql}");
    }
    assert_eq!(
        written_by(&site, "SELECT count(*) FROM orders", &none).relations,
        relations(&[schema.clone()])
    );
    assert_eq!(
        written_by(&site, "UPDATE orders SET status = lower(status)", &none).relations,
        relations(&[schema])
    );
    let reads_only = WriteSite {
        reads_only: true,
        ..site.clone()
    };
    assert!(written_by(&reads_only, "SELECT shipping_cost($1)", &kept).is_empty());
}

/// Fail closed on a read: once the database runs code of its own that no
/// call names, no statement on it is provably plain, so none is kept. Nor is
/// one with no map of its site to say so.
#[test]
fn a_read_of_code_no_call_names_is_not_kept() {
    let implicit = Arc::new(oltp_map().with_implicit_code(true));
    for sql in [
        "SELECT * FROM orders",
        "SELECT o.id FROM orders o JOIN customers c ON c.id = o.customer_id ORDER BY 1",
        "SELECT 1",
    ] {
        let set = oltp_read_with(implicit.clone(), sql);
        assert_eq!(set.uncacheable, Some(Uncacheable::UserFunction), "{sql}");
    }
    let site = ReadSite {
        plane: Plane::Oltp,
        home: "production",
        schema: Some("app_shop"),
    };
    let no_map: CatalogFor<'_> = &|_| None;
    let read = sql_read(ParseDialect::Postgres, "SELECT 1").expect("a plain read");
    let set = vet(site, &read, Some(no_map));
    assert_eq!(set.uncacheable, Some(Uncacheable::NoCatalog));
}

/// A custom operator runs a function no call names: a read through one is
/// kept when a map saw no code of the database's own (so the operator is the
/// engine's or an extension's), and never where no map can say.
#[test]
fn a_read_through_a_custom_operator_is_kept_only_where_a_map_vouches() {
    let sql = "SELECT * FROM orders WHERE status <% 'y'";
    assert_eq!(oltp_read(sql).uncacheable, None);
    let implicit = Arc::new(oltp_map().with_implicit_code(true));
    assert_eq!(
        oltp_read_with(implicit, sql).uncacheable,
        Some(Uncacheable::UserFunction)
    );
    let site = ReadSite {
        plane: Plane::Warehouse,
        home: "dw",
        schema: None,
    };
    let read = sql_read(ParseDialect::Postgres, sql).expect("a plain read");
    assert_eq!(read.operators, ["<%"]);
    assert_eq!(
        vet(site, &read, None).uncacheable,
        Some(Uncacheable::UserFunction)
    );
}

/// Fail closed on a write: once the database runs code of its own that no
/// call names, every statement a writer commits widens to its schema and
/// keeps the table it names. A custom operator is the engine's own when a
/// kept map saw no such code, and may be anything when there is no map.
#[test]
fn a_write_where_code_no_call_names_runs_widens_to_its_schema() {
    let implicit = Arc::new(oltp_map().with_implicit_code(true));
    let plain = oltp_catalog();
    let site = WriteSite::oltp("production", "app_shop");
    let written = |map: Option<&Arc<RelationCatalog>>, sql: &str| {
        let kept = |schema: &str| map.filter(|_| schema == "app_shop").cloned();
        written_by(&site, sql, &kept).relations
    };
    let schema = oltp_key("app_shop", None);
    let orders = oltp_key("app_shop", Some("orders"));
    let both = relations(&[orders.clone(), schema.clone()]);
    let custom_read = "SELECT * FROM orders WHERE status <% 'y'";
    let custom_write = "UPDATE orders SET status = 'x' WHERE status <% 'y'";
    let cases = [
        (
            Some(&implicit),
            "SELECT * FROM orders",
            relations(&[schema.clone()]),
        ),
        (
            Some(&implicit),
            "UPDATE orders SET status = 'x' WHERE id = $1",
            both.clone(),
        ),
        (Some(&implicit), custom_write, both),
        (Some(&plain), custom_read, BTreeSet::new()),
        (Some(&plain), custom_write, relations(&[orders])),
        (None, custom_read, relations(&[schema])),
        // No map, and no call nor custom operator: no answer it could change
        // was kept, since a read is kept only when a map saw no such code.
        (None, "SELECT * FROM orders WHERE id = 1", BTreeSet::new()),
    ];
    for (map, sql, expected) in cases {
        assert_eq!(written(map, sql), expected, "{sql}");
    }
}

/// Schema `rp`: a table of each kind the catalog tells apart, beside the
/// two functions of the database's own that some of them run.
const RP_SCHEMA: &str = "CREATE SCHEMA rp;
CREATE FUNCTION rp.stamp() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$;
CREATE FUNCTION rp.next_code() RETURNS text LANGUAGE sql AS $$ SELECT 'x' $$;
CREATE TABLE rp.plain (id int PRIMARY KEY, note text CHECK (note <> ''));
CREATE TABLE rp.triggered (id int);
CREATE TRIGGER stamp BEFORE INSERT ON rp.triggered FOR EACH ROW EXECUTE FUNCTION rp.stamp();
CREATE TABLE rp.defaulted (id int, code text DEFAULT rp.next_code());
CREATE TABLE rp.checked (id int, code text CHECK (code <> rp.next_code()));
CREATE TABLE rp.secured (id int);
ALTER TABLE rp.secured ENABLE ROW LEVEL SECURITY;
CREATE TABLE rp.parent (id int PRIMARY KEY);
CREATE TABLE rp.child (parent_id int REFERENCES rp.parent ON DELETE CASCADE);
CREATE VIEW rp.recent AS SELECT id FROM rp.plain;";

/// What the map says of each table of [`RP_SCHEMA`]: `(table, base, widens)`.
const RP_FACTS: [(&str, bool, bool); 8] = [
    ("plain", true, false),
    ("triggered", true, true),
    ("defaulted", true, true),
    ("checked", true, true),
    ("secured", false, true),
    ("parent", true, true),
    ("child", true, false),
    ("recent", false, false),
];

/// Each kind of code a statement runs without naming it, made and then
/// dropped.
const IMPLICIT_CODE: [(&str, &str); 5] = [
    (
        "CREATE FUNCTION rp.near(text, text) RETURNS bool LANGUAGE sql AS $$ SELECT $1 = $2 $$;
         CREATE OPERATOR rp.<% (LEFTARG = text, RIGHTARG = text, FUNCTION = rp.near);",
        "DROP OPERATOR rp.<% (text, text); DROP FUNCTION rp.near(text, text);",
    ),
    (
        "CREATE TYPE rp.mood AS ENUM ('ok');
         CREATE FUNCTION rp.mood_int(rp.mood) RETURNS int LANGUAGE sql AS $$ SELECT 1 $$;
         CREATE CAST (rp.mood AS int) WITH FUNCTION rp.mood_int(rp.mood);",
        "DROP CAST (rp.mood AS int); DROP FUNCTION rp.mood_int(rp.mood); DROP TYPE rp.mood;",
    ),
    (
        "CREATE VIEW rp.coded AS SELECT rp.next_code() AS code;",
        "DROP VIEW rp.coded;",
    ),
    (
        "CREATE POLICY gate ON rp.secured USING (rp.next_code() = 'x');",
        "DROP POLICY gate ON rp.secured;",
    ),
    (
        "CREATE DOMAIN rp.code AS text CHECK (VALUE <> '');",
        "DROP DOMAIN rp.code;",
    ),
];

async fn run_pg(db: &sea_orm::DatabaseConnection, sql: &str) {
    sea_orm::ConnectionTrait::execute_unprepared(db, sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The map [`OLTP_CATALOG_SQL`] answers for schema `rp` of `db`.
async fn rp_catalog(db: &sea_orm::DatabaseConnection) -> RelationCatalog {
    let statement = sea_orm::Statement::from_sql_and_values(
        sea_orm::DbBackend::Postgres,
        OLTP_CATALOG_SQL,
        [sea_orm::Value::from("rp")],
    );
    let row = sea_orm::ConnectionTrait::query_one_raw(db, statement)
        .await
        .expect("the catalog query")
        .expect("one row");
    let column = |name: &str| {
        row.try_get::<serde_json::Value>("", name)
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let row = json!({
        "relations": column("relations"),
        "functions": column("functions"),
        "implicit_code": column("implicit_code"),
    });
    RelationCatalog::of_oltp_row("rp", &row).expect("a map")
}

/// The map sees no code of the database's own that no call names, then each
/// kind of [`IMPLICIT_CODE`] while it exists.
async fn assert_each_implicit_code_is_seen(db: &sea_orm::DatabaseConnection) {
    assert!(!rp_catalog(db).await.implicit_code());
    for (create, drop) in IMPLICIT_CODE {
        run_pg(db, create).await;
        assert!(rp_catalog(db).await.implicit_code(), "{create}");
        run_pg(db, drop).await;
        assert!(!rp_catalog(db).await.implicit_code(), "{drop}");
    }
}

/// [`OLTP_CATALOG_SQL`] on a real Postgres: what each relation is, which
/// writes reach past their table, the database's own functions, and each
/// kind of code a statement runs without naming it. A trigger, a default, a
/// check and a plain view are their table's own facts, not such code.
#[tokio::test]
async fn the_oltp_catalog_reads_what_postgres_records() {
    let db = crate::common::test_db().await;
    run_pg(&db, RP_SCHEMA).await;
    let map = rp_catalog(&db).await;
    for (table, base, widens) in RP_FACTS {
        let facts = Some(RelationFacts { base, widens });
        assert_eq!(map.facts(Some("rp"), table), facts, "{table}");
    }
    for (call, own) in [("rp.next_code", true), ("stamp", true), ("lower", false)] {
        assert_eq!(map.is_user_function(call), own, "{call}");
    }
    assert_each_implicit_code_is_seen(&db).await;
}

/// `citext` in a schema of its own (a type with its casts, operators,
/// operator classes and functions), and a table whose check calls one of
/// its functions.
const CITEXT_SCHEMA: &str = "CREATE SCHEMA rpx;
CREATE EXTENSION citext SCHEMA rpx;
CREATE TABLE rp.tagged (id int, tag rpx.citext CHECK (rpx.strpos(tag, 'x') >= 0));";

/// What an extension installed is the engine's own, by decision of the
/// deployment's owner: its functions are not the database's own, a check
/// that calls one does not widen a write, and its operators, casts and type
/// are not code no call names. Code of the database's own is still seen
/// beside it. Skipped on a Postgres that does not ship `citext`.
#[tokio::test]
async fn an_extensions_code_is_the_engines_own() {
    let db = crate::common::test_db().await;
    let statement = sea_orm::Statement::from_string(
        sea_orm::DbBackend::Postgres,
        "SELECT name FROM pg_catalog.pg_available_extensions WHERE name = 'citext'",
    );
    let shipped = sea_orm::ConnectionTrait::query_one_raw(&db, statement)
        .await
        .expect("the available extensions");
    if shipped.is_none() {
        eprintln!("skipped: this Postgres does not ship the citext extension");
        return;
    }
    run_pg(&db, RP_SCHEMA).await;
    run_pg(&db, CITEXT_SCHEMA).await;
    let map = rp_catalog(&db).await;
    let plain = Some(RelationFacts {
        base: true,
        widens: false,
    });
    assert_eq!(map.facts(Some("rp"), "tagged"), plain);
    for call in ["rpx.strpos", "strpos", "rpx.citext", "citext_eq"] {
        assert!(!map.is_user_function(call), "{call}");
    }
    assert!(map.is_user_function("rp.next_code"));
    assert_each_implicit_code_is_seen(&db).await;
}

/// The lake and a warehouse name the table a write targets; a warehouse
/// write that names none widens to the whole database.
#[test]
fn a_lake_or_warehouse_write_names_its_target() {
    let none = |_: &str| -> Option<Arc<RelationCatalog>> { None };
    let lake = WriteSite::lake(Some("app_shop"));
    // A lake write looks up the map its own connection's reads keep.
    assert_eq!(lake.kept_scope("app_shop"), app_lake_scope("app_shop"));
    assert_eq!(
        WriteSite::oltp("production", "app_shop").kept_scope("app_shop"),
        "app_shop"
    );
    let lake_key = |schema: &str, table: &str| {
        RelationKey::new(Plane::Lake, LAKE_HOME, Some(schema), Some(table))
    };
    assert_eq!(
        written_by(&lake, "INSERT INTO events (id) VALUES (1)", &none).relations,
        relations(&[lake_key("app_shop", "events")])
    );
    assert_eq!(
        written_by(&lake, "DELETE FROM raw.users WHERE id = 2", &none).relations,
        relations(&[lake_key("raw", "users")])
    );

    let dw = WriteSite::warehouse("dw", ParseDialect::Snowflake);
    let dw_key = |schema: Option<&str>, table: Option<&str>| {
        RelationKey::new(Plane::Warehouse, "dw", schema, table)
    };
    let cases = [
        (
            "MERGE INTO analytics.orders t USING staged s ON t.id = s.id \
             WHEN MATCHED THEN UPDATE SET amount = s.amount",
            dw_key(Some("analytics"), Some("orders")),
        ),
        (
            "INSERT INTO db.analytics.orders VALUES (1)",
            dw_key(Some("analytics"), Some("orders")),
        ),
        ("TRUNCATE TABLE orders", dw_key(None, Some("orders"))),
        ("CALL refresh_everything()", dw_key(None, None)),
    ];
    for (sql, key) in cases {
        assert_eq!(
            written_by(&dw, sql, &none).relations,
            relations(&[key]),
            "{sql}"
        );
    }
}

/// A migration or a pointer move sends the whole project.
#[test]
fn a_migration_invalidates_the_project() {
    let project = Uuid::new_v4();
    assert_eq!(
        project_wide(project, "migration"),
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id: project,
            source: "migration".into(),
            scope: Scope::Project,
        }
    );
}

// ── A real host over DuckDB ────────────────────────────────────────────────

/// Every invalidation the host announced, in order.
#[derive(Default)]
struct Announced(Mutex<Vec<Invalidation>>);

#[async_trait::async_trait]
impl RelationInvalidator for Announced {
    async fn invalidate(&self, invalidation: Invalidation) {
        self.0.lock().unwrap().push(invalidation);
    }
}

impl Announced {
    fn scopes(&self) -> Vec<Scope> {
        let sent = self.0.lock().unwrap();
        assert!(
            sent.iter()
                .all(|i| i.source == FUNCTION_SOURCE && i.v == INVALIDATION_VERSION)
        );
        sent.iter().map(|i| i.scope.clone()).collect()
    }
}

/// Reads answer no rows; invalidations go to [`Announced`].
struct Recording(Arc<Announced>);

#[async_trait::async_trait]
impl FunctionQueryExecutor for Recording {
    async fn execute(
        &self,
        _connector: Arc<dyn DatabaseConnector>,
        _sql: &str,
        _max_rows: usize,
    ) -> Result<Vec<serde_json::Value>, String> {
        Ok(Vec::new())
    }

    async fn resolve_caller_role(
        &self,
        _db: &sea_orm::DatabaseConnection,
        _workspace_id: Uuid,
        _org_id: Uuid,
        _caller: &oxy_authz::Caller,
    ) -> Option<(oxy_authz::WorkspaceRole, bool)> {
        None
    }

    fn relation_invalidator(&self) -> Arc<dyn RelationInvalidator> {
        self.0.clone()
    }
}

/// A workspace whose only database is the DuckDB warehouse `duck`, and the
/// platform database its hosts write audit rows to.
struct Duck {
    project: Arc<OxyProjectContext>,
    db: sea_orm::DatabaseConnection,
    _root: tempfile::TempDir,
}

async fn duck() -> Duck {
    let root = tempfile::tempdir().expect("workspace dir");
    std::fs::write(
        root.path().join("config.yml"),
        "databases:\n  - name: duck\n    type: duckdb\n    path: warehouse.duckdb\nmodels: []\n",
    )
    .expect("write config.yml");
    let project = Arc::new(OxyProjectContext::new(
        manager(root.path()).await,
        &runtime_host(),
    ));
    Duck {
        project,
        db: crate::common::test_db().await,
        _root: root,
    }
}

impl Duck {
    /// One invocation's host: a writer of `duck`, or a `readOnly` reader.
    fn host(&self, read_only: bool, announced: &Arc<Announced>) -> Arc<dyn FunctionHost> {
        let writes: Vec<String> = if read_only {
            vec![]
        } else {
            vec!["duck".into()]
        };
        let caps = FunctionCapabilities {
            read_only,
            customer_warehouse_writes: writes
                .iter()
                .map(|d| {
                    (
                        d.clone(),
                        "the read plane tests write this warehouse".into(),
                    )
                })
                .collect(),
            ..Default::default()
        };
        into_arc(ProjectFunctionHost::new(
            function_ctx(&self.project),
            Arc::new(Recording(announced.clone())),
            (self.db.clone(), crate::host_ports()),
            writes,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::nil(),
            "Orders".into(),
            caps,
            Default::default(),
            oxy_surface_core::operating_graph::reach::Reach::nowhere(),
            InvocationIdentity {
                invocation_id: Uuid::new_v4(),
                function_name: "orders".into(),
                mode: "route".into(),
                request_id: None,
                app_slug: "orders".into(),
                user_id: None,
                user_email: None,
                credential_token_id: None,
            },
            EnvPolicy::production(),
        ))
    }
}

async fn exec(host: &Arc<dyn FunctionHost>, sql: &str) {
    host.warehouse_write("exec".into(), json!({ "database": "duck", "sql": sql }))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

fn duck_table(table: &str) -> RelationKey {
    RelationKey::new(Plane::Warehouse, "duck", None, Some(table))
}

/// A writer's committed writes are one invalidation, sent when the
/// invocation ends: a schema change is the whole project, a data write its
/// table. A write after the end is sent on its own. A writer records no
/// read set.
#[tokio::test]
async fn committed_writes_are_announced_once_at_the_end_of_the_invocation() {
    let ws = duck().await;
    let announced = Arc::new(Announced::default());

    let ddl = ws.host(false, &announced);
    exec(&ddl, "CREATE TABLE orders (id INTEGER, status TEXT)").await;
    assert!(announced.scopes().is_empty(), "nothing before the end");
    ddl.end_of_invocation().await;
    assert_eq!(announced.scopes(), [Scope::Project]);

    let writer = ws.host(false, &announced);
    assert!(
        writer.read_recorder().is_none(),
        "not readOnly: no read set"
    );
    writer
        .warehouse_write(
            "insert".into(),
            json!({ "database": "duck", "table": "orders", "rows": [{ "id": 1, "status": "new" }] }),
        )
        .await
        .expect("insert");
    exec(&writer, "UPDATE orders SET status = 'shipped' WHERE id = 1").await;
    writer.end_of_invocation().await;
    let expected = Scope::Relations(vec![duck_table("orders")]);
    assert_eq!(announced.scopes(), [Scope::Project, expected.clone()]);

    exec(&writer, "DELETE FROM orders WHERE id = 1").await;
    assert_eq!(
        announced.scopes(),
        [Scope::Project, expected.clone(), expected],
        "a late write is sent on its own"
    );
}

/// A `readOnly` function's reads through `ctx.query` and
/// `ctx.warehouse.query` are its read set: the warehouse's tables as named,
/// the clock's cap, and a random call's refusal.
#[tokio::test]
async fn a_read_only_hosts_warehouse_reads_are_its_read_set() {
    let ws = duck().await;
    let announced = Arc::new(Announced::default());
    let writer = ws.host(false, &announced);
    exec(
        &writer,
        "CREATE TABLE orders (id INTEGER, placed_at TIMESTAMP)",
    )
    .await;
    writer.end_of_invocation().await;

    let reader = ws.host(true, &announced);
    reader
        .query("SELECT id FROM orders".into())
        .await
        .expect("ctx.query");
    reader
        .warehouse_query(json!({
            "database": "duck",
            "sql": "SELECT count(*) FROM main.orders WHERE placed_at > now()",
        }))
        .await
        .expect("ctx.warehouse.query");
    let recorder = reader.read_recorder().expect("a readOnly host records");
    assert_eq!(
        recorder.finish(true),
        ReadSet {
            relations: relations(&[
                duck_table("orders"),
                RelationKey::new(Plane::Warehouse, "duck", Some("main"), Some("orders")),
            ]),
            ttl_cap_secs: Some(CLOCK_TTL_SECS),
            uncacheable: None,
        }
    );
    reader
        .query("SELECT random()".into())
        .await
        .expect("ctx.query");
    assert_eq!(recorder.finish(true).uncacheable, Some(Uncacheable::Random));
    reader.end_of_invocation().await;
    assert_eq!(
        announced.scopes(),
        [Scope::Project],
        "a read invalidates nothing"
    );
}
