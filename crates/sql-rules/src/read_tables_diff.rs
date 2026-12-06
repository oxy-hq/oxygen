//! A differential against sqlparser's own relation visitor: over `sql_kind`'s
//! read corpus and the shapes a missed relation would hide in, every relation
//! the parser sees is listed, or the answer is `Unsure`.

use std::ops::ControlFlow;

use sqlparser::ast::{Ident, ObjectName, ObjectNamePart, Query, Visit, Visitor, visit_relations};
use sqlparser::parser::Parser;

use super::*;
use crate::sql_kind::tests::READ_CORPUS;

const PG: ParseDialect = ParseDialect::Postgres;

/// The corpus the differential runs over: `sql_kind`'s reads, plus the shapes
/// a missed relation would hide in.
fn corpus() -> Vec<(ParseDialect, &'static str)> {
    let mut corpus = READ_CORPUS.to_vec();
    for sql in [
        "SELECT * FROM orders",
        "SELECT o.id FROM orders o JOIN customers c ON c.id = o.customer_id LEFT JOIN public.regions r USING (region_id)",
        "SELECT * FROM (SELECT * FROM (SELECT * FROM a) x JOIN b ON true) y WHERE y.id IN (SELECT id FROM c WHERE EXISTS (SELECT 1 FROM d))",
        "WITH x AS (SELECT * FROM a), y AS (SELECT * FROM x JOIN b ON true) SELECT * FROM y",
        "WITH orders AS (SELECT * FROM orders WHERE paid) SELECT * FROM orders",
        "SELECT * FROM (WITH t AS (SELECT 1) SELECT * FROM t) s JOIN t ON true",
        "WITH RECURSIVE r AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM r JOIN steps ON true) SELECT * FROM r",
        "SELECT a FROM t1 UNION SELECT a FROM t2 EXCEPT SELECT a FROM t3 INTERSECT SELECT a FROM t4",
        "SELECT * FROM a, LATERAL (SELECT * FROM b WHERE b.x = a.x) l",
        "SELECT * FROM \"Sales\".\"Orders\" JOIN db.sch.t ON true",
        "SELECT (SELECT max(x) FROM m) FROM t GROUP BY 1 HAVING count(*) > (SELECT count(*) FROM h) ORDER BY (SELECT 1 FROM o LIMIT 1)",
        "SELECT coalesce((SELECT 1 FROM z), 0), ARRAY(SELECT x FROM arr_src)",
        "SELECT * FROM ((a JOIN b ON true) JOIN c ON c.id IN (SELECT id FROM d))",
        "SELECT * FROM (VALUES (1), (2)) AS v(x) JOIN w ON true",
        "SELECT * FROM generate_series(1, 3) g JOIN a ON true",
        "SELECT * FROM pg_catalog.pg_class",
        "INSERT INTO a SELECT * FROM b",
        "SELECT * FROM a; SELECT * FROM b",
    ] {
        corpus.push((PG, sql));
    }
    corpus.extend([
        (
            ParseDialect::Snowflake,
            "SELECT * FROM DB.SCH.T t JOIN (SELECT * FROM DB.SCH.U) u ON true",
        ),
        (
            ParseDialect::BigQuery,
            "SELECT * FROM `proj.ds.a` a JOIN proj.ds.b b ON true WHERE EXISTS (SELECT 1 FROM ds.c)",
        ),
        (
            ParseDialect::ClickHouse,
            "SELECT * FROM db.a GLOBAL ANY LEFT JOIN db.b USING id",
        ),
        (ParseDialect::DuckDb, "FROM orders SELECT id"),
        (
            ParseDialect::DuckDb,
            "WITH x AS (SELECT * FROM main.a) SELECT * FROM x UNION ALL SELECT * FROM b",
        ),
        (
            ParseDialect::Generic,
            "SELECT * FROM a WHERE x = ANY (SELECT y FROM b) AND z NOT IN (SELECT z FROM c)",
        ),
    ]);
    corpus
}

/// Every CTE name declared anywhere in the statements.
#[derive(Default)]
struct CteNames(Vec<Ident>);

impl Visitor for CteNames {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        let ctes = query.with.iter().flat_map(|w| &w.cte_tables);
        self.0.extend(ctes.map(|cte| cte.alias.name.clone()));
        ControlFlow::Continue(())
    }
}

/// The oracle's own reading of a relation name: each part lowercased unless
/// quoted, at most three parts.
fn oracle_name(name: &ObjectName) -> Option<TableName> {
    let parts: Vec<String> = name
        .0
        .iter()
        .map(|part| match part {
            ObjectNamePart::Identifier(ident) if ident.quote_style.is_some() => {
                Some(ident.value.clone())
            }
            ObjectNamePart::Identifier(ident) => Some(ident.value.to_ascii_lowercase()),
            ObjectNamePart::Function(_) => None,
        })
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [table] => Some(TableName {
            catalog: None,
            schema: None,
            table: table.clone(),
        }),
        [schema, table] => Some(TableName {
            catalog: None,
            schema: Some(schema.clone()),
            table: table.clone(),
        }),
        [catalog, schema, table] => Some(TableName {
            catalog: Some(catalog.clone()),
            schema: Some(schema.clone()),
            table: table.clone(),
        }),
        _ => None,
    }
}

/// sqlparser's own relation visitor is the oracle: every relation it reports,
/// less those spelled exactly like a CTE declared anywhere in the statement,
/// is in `tables` — or the answer is `Unsure`. And `tables` holds nothing the
/// visitor did not report.
#[test]
fn every_relation_the_parser_sees_is_listed_or_unsure() {
    let mut sure_answers = 0;
    for (dialect, sql) in corpus() {
        let ReadTables::Sure { tables, .. } = read_tables(dialect, sql) else {
            continue;
        };
        sure_answers += 1;
        let statements = Parser::parse_sql(parser_dialect(dialect).as_ref(), sql)
            .unwrap_or_else(|e| panic!("`{sql}` was Sure but does not parse: {e}"));
        let mut ctes = CteNames::default();
        let _ = statements.visit(&mut ctes);
        let mut seen = Vec::new();
        let _ = visit_relations(&statements, |relation| {
            seen.extend(oracle_name(relation));
            let is_cte = matches!(relation.0.as_slice(),
                [ObjectNamePart::Identifier(ident)] if ctes.0.contains(ident));
            if !is_cte {
                let name = oracle_name(relation)
                    .unwrap_or_else(|| panic!("`{sql}` was Sure with {relation} unnamed"));
                assert!(
                    tables.contains(&name),
                    "`{sql}` was Sure without {relation}: {tables:?}"
                );
            }
            ControlFlow::<()>::Continue(())
        });
        for table in &tables {
            assert!(seen.contains(table), "`{sql}` invented {table:?}");
        }
    }
    assert!(
        sure_answers >= 20,
        "the differential must check real answers, only {sure_answers} were Sure"
    );
}
