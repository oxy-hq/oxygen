//! Guard: an audit tag reaches a warehouse the way that warehouse reads it,
//! never as text appended to its SQL.
//!
//! ClickHouse reads everything after `VALUES` / `FORMAT` in an INSERT as row
//! data, so a trailing `/*oxy.app=…*/` comment fails the INSERT with
//! `Code: 27` (product-context.md). That failed every `ctx.warehouse.insert`
//! once. The fix put the choice in the connector:
//! `DatabaseConnector::execute_statement_tagged` defaults to the trailing
//! comment, which Postgres-family engines parse, and `ClickHouseConnector`
//! overrides it to send the tag as `log_comment` beside the SQL.
//!
//! That holds only while two things stay true, and nothing compiled checks
//! either:
//!
//! 1. **No connector inherits the default by accident.** A wrapper (a write
//!    hold, a preview overlay, a read-only fence) that forwards
//!    `execute_statement` or `execute_query` but not `execute_statement_tagged`
//!    gets the default, which decorates the SQL and then calls its own
//!    `execute_statement`: the inner ClickHouse override never runs. So every
//!    production `impl DatabaseConnector` either overrides
//!    `execute_statement_tagged` or is a leaf engine in [`LEAF_ENGINES`], where
//!    the trailing comment is valid SQL.
//! 2. **Nobody decorates warehouse SQL by hand.** `with_trailing_comment` and
//!    `data_audit::commented` are called only where the SQL goes to a
//!    Postgres-family engine, the sites in [`DECORATES`].
//!
//! Both lists are held to the tree, so an entry that no longer matches fails.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::source::{production_code, relative, strip_comments, visit};

/// Engines that implement `DatabaseConnector` directly and read a trailing
/// SQL comment as a comment, so the default tag placement is right for them.
const LEAF_ENGINES: &[(&str, &str)] = &[
    ("agentic/connector/src/postgres.rs", "Postgres"),
    ("agentic/connector/src/duckdb/mod.rs", "DuckDB"),
    (
        "agentic/connector/src/airhouse/mod.rs",
        "Airhouse over pgwire: DuckDB, which ignores the comment",
    ),
    ("agentic/connector/src/mysql.rs", "MySQL"),
    ("agentic/connector/src/bigquery.rs", "BigQuery"),
    ("agentic/connector/src/snowflake/mod.rs", "Snowflake"),
    ("agentic/connector/src/domo.rs", "Domo"),
];

/// Where SQL may be decorated with a trailing comment, and why that SQL is
/// safe to decorate.
const DECORATES: &[(&str, &str)] = &[
    (
        "agentic/core/src/connector.rs",
        "the trait default and the function itself",
    ),
    (
        "agentic/connector/src/write_hold/connector.rs",
        "its Postgres branch only (`is_postgres()`)",
    ),
    (
        "api-custom-apps/src/functions/custom_apps_functions/data_audit.rs",
        "`commented`, the helper the three below call",
    ),
    (
        "api-custom-apps/src/functions/custom_apps_functions/host/tx_ops.rs",
        "`ctx.tx`: the org OLTP store, Postgres",
    ),
    (
        "api-custom-apps/src/functions/custom_apps_functions/host/oltp_ops.rs",
        "`ctx.oltp`: Postgres",
    ),
    (
        "api-custom-apps/src/functions/custom_apps_functions/host/events_op.rs",
        "the event store in org OLTP: Postgres",
    ),
];

static IMPLS_CONNECTOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"impl(<[^>]*>)?\s+[\w:]*DatabaseConnector\s+for\b").unwrap());
static OVERRIDES_TAGGED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bfn\s+execute_statement_tagged\b").unwrap());
/// The two functions' own definitions, which are not calls.
static DEFINES_DECORATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bfn\s+(with_trailing_comment|commented)\b").unwrap());
static DECORATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(with_trailing_comment|commented)\s*\(").unwrap());

#[test]
fn audit_tags_reach_each_warehouse_undecorated() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/guards has a parent")
        .to_path_buf();
    let mut scanned = 0usize;
    let mut impls = 0usize;
    let mut inherits = Vec::new();
    let mut decorates = Vec::new();
    let mut leaf_hits = vec![0usize; LEAF_ENGINES.len()];
    let mut decorate_hits = vec![0usize; DECORATES.len()];

    visit(&crates, &mut |path, text| {
        let rel = relative(&crates, path);
        scanned += 1;
        let code = strip_comments(&production_code(text));

        if IMPLS_CONNECTOR.is_match(&code) {
            impls += 1;
            if let Some(i) = LEAF_ENGINES.iter().position(|(f, _)| *f == rel) {
                leaf_hits[i] += 1;
            } else if !OVERRIDES_TAGGED.is_match(&code) {
                inherits.push(rel.clone());
            }
        }

        let calls: Vec<usize> = code
            .lines()
            .enumerate()
            .filter(|(_, l)| DECORATION.is_match(l) && !DEFINES_DECORATION.is_match(l))
            .map(|(n, _)| n + 1)
            .collect();
        if !calls.is_empty() {
            match DECORATES.iter().position(|(f, _)| *f == rel) {
                Some(i) => decorate_hits[i] += 1,
                None => decorates.extend(calls.iter().map(|n| format!("{rel}:{n}"))),
            }
        }
    });

    assert!(
        scanned > 500,
        "scanned only {scanned} files: the walk is broken, and a guard that scans \
         nothing passes"
    );
    // Seven leaf engines, ClickHouse and four wrappers today. A floor, so a walk
    // that stops finding them fails rather than passing on an empty set.
    assert!(
        impls >= 10,
        "found only {impls} `impl DatabaseConnector for` in production code: the \
         match is broken"
    );
    let stale: Vec<&str> = LEAF_ENGINES
        .iter()
        .zip(&leaf_hits)
        .chain(DECORATES.iter().zip(&decorate_hits))
        .filter(|(_, n)| **n == 0)
        .map(|((f, _), _)| *f)
        .collect();
    assert!(
        stale.is_empty(),
        "these entries no longer match (moved, renamed or gone). Repoint or delete \
         them:\n  {}",
        stale.join("\n  ")
    );
    assert!(
        inherits.is_empty(),
        "these implement DatabaseConnector without overriding `execute_statement_tagged`, \
         so a tagged statement through them gets the default trailing comment and \
         reaches the inner connector as `execute_statement`: a ClickHouse INSERT then \
         fails with Code: 27. Forward it to the inner connector, or, for an engine that \
         reads a trailing comment as SQL, add the file to LEAF_ENGINES:\n  {}",
        inherits.join("\n  ")
    );
    assert!(
        decorates.is_empty(),
        "these append a comment to SQL by hand. A warehouse can read it as data \
         (ClickHouse: everything after VALUES is a row). Call \
         `execute_statement_tagged` and let the connector place the tag, or, for SQL \
         that only ever reaches Postgres, add the file to DECORATES with why:\n  {}",
        decorates.join("\n  ")
    );
}

#[test]
fn the_patterns_match_what_they_must_and_nothing_else() {
    for yes in [
        "impl DatabaseConnector for HeldWrites {",
        "impl agentic_core::connector::DatabaseConnector for Fenced {",
        "impl<C: Send> DatabaseConnector for Wrap<C> {",
    ] {
        assert!(IMPLS_CONNECTOR.is_match(yes), "{yes}");
    }
    assert!(!IMPLS_CONNECTOR.is_match("impl DatabaseConnectorExt for X {"));
    assert!(
        OVERRIDES_TAGGED
            .is_match("    async fn execute_statement_tagged(&self, sql: &str, tag: &str)")
    );
    assert!(
        !OVERRIDES_TAGGED.is_match("        self.inner.execute_statement_tagged(sql, tag).await")
    );
    assert!(DECORATION.is_match("let s = with_trailing_comment(normalize_sql(sql), tag);"));
    assert!(DECORATION.is_match("let s = data_audit::commented(sql, &id, None);"));
    assert!(!DECORATION.is_match("let uncommented = 1;"));
}

#[test]
fn a_comment_opener_inside_a_string_hides_no_code() {
    let code = "let t = \"/*oxy.app=x\";\nfn execute_statement_tagged() {}\n// fn hidden() {}\n";
    let out = super::source::strip_comments(code);
    assert!(OVERRIDES_TAGGED.is_match(&out), "{out}");
    assert!(out.contains("\"/*oxy.app=x\""));
    assert!(!out.contains("hidden"));
}
