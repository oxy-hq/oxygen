//! The contract: `Sure` never misses a relation. Explicit shapes, each a case
//! the answer must get right; the differential against sqlparser's own
//! relation visitor is in `read_tables_diff.rs`.

use super::*;

const PG: ParseDialect = ParseDialect::Postgres;

/// `"s.t"` → `TableName { schema: s, table: t }`; parts as already normalised.
fn t(name: &str) -> TableName {
    let parts: Vec<String> = name.split('.').map(str::to_string).collect();
    match parts.as_slice() {
        [table] => TableName {
            catalog: None,
            schema: None,
            table: table.clone(),
        },
        [schema, table] => TableName {
            catalog: None,
            schema: Some(schema.clone()),
            table: table.clone(),
        },
        [catalog, schema, table] => TableName {
            catalog: Some(catalog.clone()),
            schema: Some(schema.clone()),
            table: table.clone(),
        },
        _ => panic!("bad test name {name}"),
    }
}

fn tables(names: &[&str]) -> Vec<TableName> {
    let mut tables: Vec<TableName> = names.iter().map(|n| t(n)).collect();
    tables.sort();
    tables
}

/// The tables, clock and calls of SQL that must be `Sure`.
fn sure(dialect: ParseDialect, sql: &str) -> (Vec<TableName>, bool, Vec<String>) {
    match read_tables(dialect, sql) {
        ReadTables::Sure {
            tables,
            clock,
            calls,
            ..
        } => (tables, clock, calls),
        ReadTables::Unsure(why) => panic!("`{sql}` must be Sure, got Unsure({why})"),
    }
}

fn reads(dialect: ParseDialect, sql: &str) -> Vec<TableName> {
    sure(dialect, sql).0
}

fn assert_unsure(dialect: ParseDialect, sql: &str) -> &'static str {
    match read_tables(dialect, sql) {
        ReadTables::Unsure(why) => why,
        sure => panic!("`{sql}` must be Unsure, got {sure:?}"),
    }
}

/// Unsure for what the SQL does, not because the parser refused it: the case
/// reaches the check it is there to test.
fn assert_refused(dialect: ParseDialect, sql: &str) -> &'static str {
    let why = assert_unsure(dialect, sql);
    assert_ne!(
        why, "the SQL does not parse",
        "`{sql}` must parse as {dialect:?}"
    );
    why
}

#[test]
fn reads_tables_through_joins_subqueries_and_set_operations() {
    assert_eq!(reads(PG, "SELECT * FROM orders"), tables(&["orders"]));
    assert_eq!(reads(PG, "SELECT 1"), tables(&[]));
    assert_eq!(
        reads(
            PG,
            "SELECT o.id FROM orders o JOIN customers c ON c.id = o.customer_id \
             LEFT JOIN public.regions r USING (region_id), lines"
        ),
        tables(&["customers", "lines", "orders", "public.regions"])
    );
    assert_eq!(
        reads(
            PG,
            "SELECT (SELECT max(x) FROM m) AS mx FROM a \
             WHERE a.id IN (SELECT id FROM b WHERE EXISTS (SELECT 1 FROM c)) \
             GROUP BY 1 HAVING count(*) > (SELECT count(*) FROM d) \
             ORDER BY (SELECT 1 FROM e LIMIT 1) LIMIT (SELECT 1 FROM f)"
        ),
        tables(&["a", "b", "c", "d", "e", "f", "m"])
    );
    assert_eq!(
        reads(
            PG,
            "SELECT a FROM t1 UNION SELECT a FROM t2 EXCEPT (SELECT a FROM t3 INTERSECT SELECT a FROM t4)"
        ),
        tables(&["t1", "t2", "t3", "t4"])
    );
    assert_eq!(
        reads(
            PG,
            "SELECT * FROM a, LATERAL (SELECT * FROM b WHERE b.x = a.x) l \
             JOIN LATERAL (SELECT * FROM c) k ON true"
        ),
        tables(&["a", "b", "c"])
    );
    assert_eq!(
        reads(
            PG,
            "SELECT coalesce((SELECT 1 FROM z), 0), ARRAY(SELECT x FROM arr_src) \
             FROM ((a JOIN b ON b.id IN (SELECT id FROM c)) JOIN (VALUES (1)) v(x) ON true)"
        ),
        tables(&["a", "arr_src", "b", "c", "z"])
    );
}

#[test]
fn names_are_lowercased_unless_quoted() {
    assert_eq!(
        reads(PG, "SELECT * FROM Public.\"Orders\" JOIN DB.Sch.T ON true"),
        tables(&["db.sch.t", "public.Orders"])
    );
    assert_eq!(
        reads(ParseDialect::BigQuery, "SELECT * FROM `Proj.ds.T`"),
        tables(&["Proj.ds.T"])
    );
}

#[test]
fn cte_names_are_not_tables() {
    assert_eq!(
        reads(
            PG,
            "WITH x AS (SELECT * FROM a), y AS (SELECT * FROM x JOIN b ON true) \
             SELECT * FROM y WHERE EXISTS (SELECT 1 FROM x)"
        ),
        tables(&["a", "b"])
    );
    // A nested query sees the CTEs around it.
    assert_eq!(
        reads(
            PG,
            "WITH x AS (SELECT * FROM a) SELECT * FROM (SELECT * FROM x) s, LATERAL (SELECT * FROM x) l"
        ),
        tables(&["a"])
    );
    assert_eq!(
        reads(
            PG,
            "WITH a AS (SELECT 1) (SELECT * FROM a) UNION (SELECT * FROM a)"
        ),
        tables(&[])
    );
}

/// The case a cache must not get wrong: a CTE spelled like a real table only
/// hides that table where the CTE is in scope.
#[test]
fn a_cte_hides_a_table_only_in_its_scope() {
    // A (non-recursive) CTE body cannot see itself: it reads the table.
    assert_eq!(
        reads(
            PG,
            "WITH orders AS (SELECT * FROM orders WHERE paid) SELECT * FROM orders"
        ),
        tables(&["orders"])
    );
    // A CTE inside a subquery does not hide the table outside it.
    assert_eq!(
        reads(
            PG,
            "SELECT * FROM (WITH t AS (SELECT 1) SELECT * FROM t) s JOIN t ON true"
        ),
        tables(&["t"])
    );
    assert_eq!(
        reads(
            PG,
            "(WITH a AS (SELECT 1) SELECT * FROM a) UNION SELECT * FROM a"
        ),
        tables(&["a"])
    );
    assert_eq!(
        reads(
            PG,
            "SELECT * FROM x WHERE EXISTS (WITH x AS (SELECT 1) SELECT * FROM x)"
        ),
        tables(&["x"])
    );
    // An earlier CTE cannot see a later one.
    assert_eq!(
        reads(
            PG,
            "WITH a AS (SELECT * FROM b), b AS (SELECT 1) SELECT * FROM a, b"
        ),
        tables(&["b"])
    );
    // A qualified name is never a CTE, and different quoting is listed.
    assert_eq!(
        reads(
            PG,
            "WITH orders AS (SELECT 1) SELECT * FROM public.orders, orders"
        ),
        tables(&["public.orders"])
    );
    assert_eq!(
        reads(PG, "WITH \"x\" AS (SELECT 1) SELECT * FROM x"),
        tables(&["x"])
    );
}

#[test]
fn recursive_ctes_see_themselves() {
    assert_eq!(
        reads(
            PG,
            "WITH RECURSIVE r AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM r WHERE n < 5) \
             SELECT * FROM r"
        ),
        tables(&[])
    );
    assert_eq!(
        reads(
            PG,
            "WITH RECURSIVE walk AS (SELECT id FROM nodes WHERE root \
             UNION ALL SELECT e.dst FROM walk w JOIN edges e ON e.src = w.id) \
             SELECT * FROM walk"
        ),
        tables(&["edges", "nodes"])
    );
}

#[test]
fn more_than_one_statement_is_unsure() {
    assert_unsure(PG, "SELECT * FROM a; SELECT * FROM b");
    assert_unsure(ParseDialect::Generic, "SELECT 1; SELECT 2");
}

#[test]
fn writes_and_non_queries_are_unsure() {
    for sql in [
        "INSERT INTO a SELECT * FROM b",
        "DELETE FROM a",
        "UPDATE a SET x = 1",
        "WITH gone AS (DELETE FROM a RETURNING *) SELECT * FROM gone",
        "SELECT * INTO copy FROM a",
        "SELECT set_config('a', 'b', false)",
        "EXPLAIN SELECT * FROM a",
        "SHOW search_path",
        "CREATE TABLE a (x int)",
        "SELECT * FROM a FOR UPDATE",
    ] {
        assert_unsure(PG, sql);
    }
    assert_unsure(ParseDialect::ClickHouse, "DESCRIBE TABLE toast.orders");
}

#[test]
fn table_functions_are_unsure() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM generate_series(1, 10)"),
        (PG, "SELECT * FROM a, LATERAL generate_series(1, a.n) g"),
        (PG, "SELECT * FROM unnest(ARRAY[1, 2])"),
        (ParseDialect::BigQuery, "SELECT * FROM UNNEST([1, 2])"),
        (
            ParseDialect::DuckDb,
            "SELECT * FROM read_parquet('s3://b/x.parquet')",
        ),
        (
            ParseDialect::Snowflake,
            "SELECT * FROM t, LATERAL FLATTEN(input => t.v)",
        ),
        (ParseDialect::Snowflake, "SELECT * FROM TABLE(my_udtf(1))"),
        (ParseDialect::ClickHouse, "SELECT * FROM numbers(10)"),
        (ParseDialect::ClickHouse, "SELECT * FROM t ARRAY JOIN arr"),
    ] {
        assert_unsure(dialect, sql);
    }
}

#[test]
fn sampling_and_other_from_shapes_are_unsure() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM a TABLESAMPLE SYSTEM (10)"),
        (ParseDialect::DuckDb, "SELECT * FROM a USING SAMPLE 10%"),
        (ParseDialect::ClickHouse, "SELECT * FROM a SAMPLE 0.1"),
        (PG, "TABLE orders"),
        (PG, "SELECT * FROM (TABLE orders) o"),
        (
            ParseDialect::Snowflake,
            "SELECT * FROM a PIVOT (sum(x) FOR m IN ('a', 'b'))",
        ),
        (
            ParseDialect::BigQuery,
            "SELECT * FROM ds.t FOR SYSTEM_TIME AS OF '2026-01-01'",
        ),
        (ParseDialect::Generic, "SELECT * FROM srv.db.sch.t"),
        (ParseDialect::DuckDb, "SELECT * FROM 'data/x.parquet'"),
        (ParseDialect::DuckDb, "SELECT * FROM x.csv"),
    ] {
        assert_unsure(dialect, sql);
    }
}

/// sqlparser takes a keyword as a name, so a modifier before a table reads as
/// a table named after the keyword with the real table as its alias.
#[test]
fn a_keyword_where_a_table_name_should_be_is_unsure() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM ONLY orders"),
        (PG, "SELECT * FROM a JOIN ONLY orders o ON true"),
        (ParseDialect::DuckDb, "SELECT * FROM (DESCRIBE orders)"),
        (ParseDialect::Snowflake, "SELECT * FROM (SHOW orders)"),
        (ParseDialect::Generic, "SELECT * FROM (SUMMARIZE orders)"),
    ] {
        assert_unsure(dialect, sql);
    }
    // Other keywords (`items`) name tables, and so does a quoted `"only"`.
    assert_eq!(
        reads(PG, "SELECT * FROM items i JOIN \"only\" AS o ON true"),
        tables(&["items", "only"])
    );
}

#[test]
fn system_catalogs_are_unsure() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM pg_catalog.pg_class"),
        (PG, "SELECT * FROM pg_class"),
        (PG, "SELECT * FROM information_schema.tables"),
        (
            PG,
            "SELECT * FROM a WHERE EXISTS (SELECT 1 FROM INFORMATION_SCHEMA.COLUMNS)",
        ),
        (PG, "SELECT pg_table_size('a') FROM a"),
        (ParseDialect::ClickHouse, "SELECT * FROM system.parts"),
        (ParseDialect::Sqlite, "SELECT * FROM sqlite_master"),
        (
            ParseDialect::Snowflake,
            "SELECT * FROM SNOWFLAKE.ACCOUNT_USAGE.QUERY_HISTORY",
        ),
        (
            ParseDialect::BigQuery,
            "SELECT * FROM `region-us`.INFORMATION_SCHEMA.JOBS",
        ),
    ] {
        assert_unsure(dialect, sql);
    }
}

#[test]
fn random_calls_are_unsure() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM a ORDER BY random() LIMIT 1"),
        (PG, "SELECT gen_random_uuid(), * FROM a"),
        (PG, "SELECT nextval('s')"),
        (PG, "SELECT txid_current()"),
        (ParseDialect::Generic, "SELECT RAND() FROM a"),
        (ParseDialect::DuckDb, "SELECT uuid() FROM a"),
        (ParseDialect::Snowflake, "SELECT UUID_STRING() FROM a"),
        (ParseDialect::ClickHouse, "SELECT generateUUIDv4() FROM a"),
        (PG, "SELECT * FROM a WHERE a.x > (SELECT random() FROM b)"),
    ] {
        assert_unsure(dialect, sql);
    }
    // A sequence read written as a column, and session state read as a value.
    for (dialect, sql) in [
        (ParseDialect::Snowflake, "SELECT my_seq.NEXTVAL"),
        (ParseDialect::Snowflake, "SELECT id, my_seq.currval FROM t"),
        (PG, "SELECT id, s.nextval FROM t"),
        (
            PG,
            "SELECT * FROM a WHERE tenant = current_setting('app.tenant')",
        ),
        (ParseDialect::DuckDb, "SELECT getvariable('x') FROM a"),
        (ParseDialect::ClickHouse, "SELECT getSetting('max_threads')"),
        (ParseDialect::Generic, "SELECT LAST_INSERT_ID()"),
    ] {
        assert_refused(dialect, sql);
    }
    assert_eq!(
        reads(PG, "SELECT \"nextval\", s.\"currval\" FROM s"),
        tables(&["s"]),
        "a quoted column is a column"
    );
}

/// Reads that no FROM names: a dictionary, a large object, a custom
/// operator's function, ClickHouse's `IN table`.
#[test]
fn reads_no_from_names_are_unsure() {
    assert_unsure(
        ParseDialect::ClickHouse,
        "SELECT dictGet('d', 'v', id) FROM a",
    );
    assert_unsure(PG, "SELECT lo_get(42)");
    // ClickHouse reads a bare name on the right of IN as a table.
    assert_unsure(
        ParseDialect::ClickHouse,
        "SELECT * FROM a WHERE id IN (db.allowed)",
    );
    assert_unsure(
        ParseDialect::ClickHouse,
        "SELECT * FROM a WHERE id IN allowed",
    );
    assert_eq!(
        reads(
            ParseDialect::ClickHouse,
            "SELECT * FROM a WHERE id IN (1, 2)"
        ),
        tables(&["a"])
    );
    for (dialect, sql) in BY_NAME_SHAPES {
        assert_refused(*dialect, sql);
    }
}

/// Built-ins that run SQL, or read a table, file or catalog object handed to
/// them by name, one per family and dialect: as a value and in `FROM`.
const BY_NAME_SHAPES: &[(ParseDialect, &str)] = &[
    (
        PG,
        "SELECT query_to_xml('SELECT * FROM orders', true, false, '')",
    ),
    (
        PG,
        "SELECT query_to_xmlschema('SELECT * FROM orders', true, false, '')",
    ),
    (
        PG,
        "SELECT query_to_xml_and_xmlschema('SELECT 1', true, false, '')",
    ),
    (PG, "SELECT table_to_xml('orders', true, false, '')"),
    (PG, "SELECT table_to_xmlschema('orders', true, false, '')"),
    (PG, "SELECT cursor_to_xml('c', 10, true, false, '')"),
    (PG, "SELECT schema_to_xml('public', true, false, '')"),
    (PG, "SELECT database_to_xml(true, false, '')"),
    (PG, "SELECT ts_stat('SELECT tsv FROM docs')"),
    (
        PG,
        "SELECT ts_rewrite('a & b'::tsquery, 'SELECT t, s FROM aliases')",
    ),
    (PG, "SELECT * FROM crosstab('SELECT r, c, v FROM t')"),
    (PG, "SELECT has_table_privilege('orders', 'SELECT')"),
    (PG, "SELECT to_regclass('orders')"),
    (PG, "SELECT obj_description(16384, 'pg_class')"),
    (PG, "SELECT dblink('conn', 'SELECT 1')"),
    (
        ParseDialect::DuckDb,
        "SELECT * FROM query('SELECT * FROM orders')",
    ),
    (ParseDialect::DuckDb, "SELECT * FROM query_table('orders')"),
    (ParseDialect::DuckDb, "SELECT * FROM read_csv('orders.csv')"),
    (
        ParseDialect::DuckDb,
        "SELECT * FROM parquet_scan('orders.parquet')",
    ),
    (
        ParseDialect::DuckDb,
        "SELECT * FROM postgres_scan('dbname=x', 'public', 'orders')",
    ),
    (
        ParseDialect::ClickHouse,
        "SELECT * FROM remote('replica:9000', db.orders)",
    ),
    (
        ParseDialect::ClickHouse,
        "SELECT * FROM url('https://x.test/o.csv', CSV)",
    ),
    (ParseDialect::ClickHouse, "SELECT * FROM file('orders.csv')"),
    (
        ParseDialect::ClickHouse,
        "SELECT * FROM s3('https://b.test/o.csv')",
    ),
    (
        ParseDialect::ClickHouse,
        "SELECT * FROM merge(currentDatabase(), '^orders')",
    ),
    (
        ParseDialect::ClickHouse,
        "SELECT * FROM cluster('main', db.orders)",
    ),
    (ParseDialect::ClickHouse, "SELECT file('notes.txt')"),
    (
        ParseDialect::ClickHouse,
        "SELECT hasColumnInTable('db', 'orders', 'id')",
    ),
    (
        ParseDialect::Snowflake,
        "SELECT * FROM TABLE(RESULT_SCAN(LAST_QUERY_ID()))",
    ),
    (
        ParseDialect::Snowflake,
        "SELECT * FROM IDENTIFIER('orders')",
    ),
    (
        ParseDialect::Snowflake,
        "SELECT * FROM TABLE(TO_QUERY('SELECT * FROM orders'))",
    ),
    (ParseDialect::Snowflake, "SELECT GET_DDL('table', 'orders')"),
    (
        ParseDialect::BigQuery,
        "SELECT * FROM EXTERNAL_QUERY('conn', 'SELECT 1')",
    ),
    (ParseDialect::Generic, "SELECT LOAD_FILE('/etc/hosts')"),
    (
        ParseDialect::Generic,
        "SELECT * FROM OPENQUERY(srv, 'SELECT 1')",
    ),
    (ParseDialect::Generic, "SELECT IDENT_CURRENT('orders')"),
];

/// The name check holds on its own, whatever else (`sql_kind`'s classifier, a
/// `FROM` table function) refuses the same SQL first.
#[test]
fn the_by_name_list_names_each_family() {
    for name in [
        "query_to_xml",
        "query_to_xmlschema",
        "query_to_xml_and_xmlschema",
        "table_to_xml",
        "table_to_xml_and_xmlschema",
        "cursor_to_xmlschema",
        "schema_to_xml",
        "database_to_xmlschema",
        "ts_stat",
        "ts_rewrite",
        "crosstab2",
        "has_any_column_privilege",
        "to_regclass",
        "query",
        "query_table",
        "read_json_auto",
        "sqlite_scan",
        "iceberg_scan",
        "remotesecure",
        "s3cluster",
        "result_scan",
        "identifier",
        "external_query",
        "openrowset",
        "dictgetordefault",
        "joingetornull",
    ] {
        assert!(reads_by_name(name), "{name}");
    }
    for name in ["coalesce", "count", "lower", "format", "xmlelement", "has"] {
        assert!(!reads_by_name(name), "{name}");
    }
}

#[test]
fn reading_the_clock_sets_clock() {
    for (dialect, sql) in [
        (PG, "SELECT * FROM a WHERE ts > now() - interval '1 day'"),
        (PG, "SELECT * FROM a WHERE d = current_date"),
        (PG, "SELECT CURRENT_TIMESTAMP"),
        (PG, "SELECT localtimestamp"),
        (PG, "SELECT * FROM a WHERE ts > 'now'::timestamp"),
        (PG, "SELECT * FROM a WHERE d = DATE 'today'"),
        (ParseDialect::Generic, "SELECT GETDATE()"),
        (
            ParseDialect::ClickHouse,
            "SELECT * FROM a WHERE d = today()",
        ),
        (
            PG,
            "SELECT * FROM a WHERE EXISTS (SELECT 1 FROM b WHERE b.t < now())",
        ),
    ] {
        assert!(sure(dialect, sql).1, "`{sql}` reads the clock");
    }
    assert!(!sure(PG, "SELECT count(*) FROM a WHERE d = '2026-01-01'").1);
    // Columns that share a name with a clock function do not read the clock.
    assert!(!sure(PG, "SELECT age, today, now FROM a").1);
}

#[test]
fn calls_lists_every_function_once() {
    let (_, _, calls) = sure(
        PG,
        "SELECT count(*), my_schema.My_Fn(a), \"MyFn\"(b), COUNT(c), \
         coalesce((SELECT lower(x) FROM b), '') FROM a",
    );
    assert_eq!(
        calls,
        vec!["MyFn", "coalesce", "count", "lower", "my_schema.my_fn"]
    );
}

#[test]
fn sql_that_does_not_parse_is_unsure() {
    for sql in [
        "SELEC * FROM t",
        "SELECT * FROM",
        "",
        "   ",
        "-- only a comment",
    ] {
        assert_unsure(PG, sql);
    }
}

#[test]
fn sql_too_deep_to_check_is_unsure() {
    let terms: Vec<String> = (0..50_000).map(|i| format!("id = {i}")).collect();
    let sql = format!("SELECT * FROM orders WHERE {}", terms.join(" OR "));
    assert_eq!(assert_unsure(PG, &sql), "the SQL nests too deep to check");
}

/// A custom operator runs a function no call names, so the read lists it
/// for the caller to vouch for, in either spelling, and still names its
/// tables.
#[test]
fn custom_operators_are_listed() {
    for (sql, operator) in [
        (
            "SELECT * FROM a WHERE a.x OPERATOR(app.+) 1",
            "OPERATOR(app.+)",
        ),
        // A bare one, which sqlparser reads as `BinaryOperator::Custom`.
        ("SELECT * FROM a WHERE a.x <% 'y'", "<%"),
    ] {
        let ReadTables::Sure {
            tables, operators, ..
        } = read_tables(PG, sql)
        else {
            panic!("`{sql}` must be Sure");
        };
        assert_eq!(tables, self::tables(&["a"]), "{sql}");
        assert_eq!(operators, [operator], "{sql}");
    }
    let ReadTables::Sure { operators, .. } = read_tables(PG, "SELECT a.x || 'y' FROM a") else {
        panic!("a plain read");
    };
    assert!(operators.is_empty());
}
