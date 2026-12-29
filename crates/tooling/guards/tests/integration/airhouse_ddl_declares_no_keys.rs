//! Guard: DDL the platform sends to Airhouse declares no keys, unique
//! constraints, foreign keys or indexes.
//!
//! DuckLake has none of them, and one table that carries one fails and leaves
//! its writer inert: the writes stop, and nothing errors where anyone looks
//! (product-context.md, "DuckLake has no indexes"). App SQL is held to that by a
//! parser, `oxy_sql_rules::sql_rules`. The platform's own tables are not: each
//! of the files in [`AIRHOUSE_DDL`] builds its `CREATE TABLE` as a string and
//! sends it on an admin Airhouse connection, past every rule. Only one of them
//! had a test saying it declares no keys (`usage_airhouse.rs`).
//!
//! So this reads them. Two checks:
//!
//! 1. Every string literal in an [`AIRHOUSE_DDL`] file that is DDL names no
//!    `PRIMARY KEY`, `UNIQUE`, `REFERENCES`, `FOREIGN KEY` or index.
//! 2. Every other production file holding a DDL literal and mentioning Airhouse
//!    or DuckLake is placed: in [`AIRHOUSE_DDL`], so (1) checks it, or in
//!    [`NOT_AIRHOUSE`], with the store it does reach. A new Airhouse table in a
//!    new file cannot land unchecked by being somewhere the list never looked.
//!
//! Both lists are held to the tree: an entry that no longer holds DDL fails, so
//! neither rots into a list of files that used to matter.

use std::sync::LazyLock;

use regex::Regex;

use super::source::{production_code, relative, string_literals, strip_comments, visit};

/// Production files whose DDL goes to Airhouse. Checked by (1).
const AIRHOUSE_DDL: &[&str] = &[
    // `ctx.airhouse` file import: the target table from the file's columns.
    "infrastructure/airhouse/src/import.rs",
    // Decision runs' per-quantile detail.
    "decision/api/src/decision/detail_airhouse.rs",
    // Airdynamic's world-model facts: predictions, observations, scores, checks.
    "airdynamic/api/src/store/ddl.rs",
    // The app event log's Airhouse mirror.
    "custom-apps/api-data/src/events/app_events/mirror.rs",
    // The OLTP-change relay's change and baseline tables.
    "custom-apps/api-data/src/oltp/oltp_changes/relay/render.rs",
    "custom-apps/api-data/src/oltp/oltp_changes/relay/render/baselines.rs",
    // Camera events and their rollups.
    "cameras/core/src/airhouse/schema.rs",
    // Custom-app usage events.
    "custom-apps/core/src/usage/usage_airhouse.rs",
    // An app pipeline's page fence (`_aw_fence__<pipeline>`).
    "agentic/airway/src/pages/fence.rs",
    // The pipeline page smoke's write probe, against a real Airhouse.
    "server/src/drivers/pipeline_airhouse_smoke/pages.rs",
    // The fence sweep smoke's stand-in data table, against a real Airhouse.
    "server/src/drivers/pipeline_airhouse_smoke/fence_sweep.rs",
];

/// Files or directories (a trailing `/`) whose DDL reaches some other store,
/// though they mention Airhouse. Each says which.
const NOT_AIRHOUSE: &[(&str, &str)] = &[
    (
        "infrastructure/airhouse/src/migration/",
        "Oxy's Postgres: the tenant registry the airhouse crate keeps there",
    ),
    (
        "infrastructure/migration/src/",
        "Oxy's central Postgres migrations",
    ),
    (
        "kernel/sql-rules/src/",
        "the rule engine: holds the statements it refuses, on purpose",
    ),
    (
        "previews/api/src/analyze/transform_fixtures.rs",
        "synthetic procedure SQL for the transform-detection tests",
    ),
    (
        "custom-apps/core-runtime/src/env_policy/differential.rs",
        "a sample statement in the differential host-op test",
    ),
];

static DDL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)\b(create\s+(or\s+replace\s+)?(temp\w*\s+)?table|create\s+(unique\s+)?index|alter\s+table)\b",
    )
    .expect("valid regex")
});

static KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)\b(primary\s+key|unique|references|foreign\s+key|create\s+(unique\s+)?index)\b",
    )
    .expect("valid regex")
});

static MENTIONS_AIRHOUSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)airhouse|ducklake").expect("valid regex"));

#[test]
fn platform_airhouse_ddl_declares_no_keys_or_indexes() {
    let crates = crate::crates_root();

    let mut scanned = 0usize;
    let mut keyed = Vec::new();
    let mut unplaced = Vec::new();
    let mut registry_hits = vec![0usize; AIRHOUSE_DDL.len()];
    let mut exempt_hits = vec![0usize; NOT_AIRHOUSE.len()];

    visit(&crates, &mut |path, text| {
        let rel = relative(&crates, path);
        scanned += 1;
        let code = production_code(text);
        let ddl = ddl_literals(&code);
        if ddl.is_empty() {
            return;
        }
        if let Some(i) = AIRHOUSE_DDL.iter().position(|f| *f == rel) {
            registry_hits[i] += 1;
            keyed.extend(ddl.iter().filter_map(|lit| {
                key_in(lit).map(|m| format!("{rel}: `{m}` in {}", one_line(lit)))
            }));
            return;
        }
        if let Some(i) = NOT_AIRHOUSE.iter().position(|(p, _)| placed_by(p, &rel)) {
            exempt_hits[i] += 1;
            return;
        }
        if MENTIONS_AIRHOUSE.is_match(&rel) || MENTIONS_AIRHOUSE.is_match(&strip_comments(&code)) {
            unplaced.push(format!("{rel}: {}", one_line(&ddl[0])));
        }
    });

    assert!(
        scanned > 500,
        "scanned only {scanned} files: the walk is broken, and a guard that scans \
         nothing passes"
    );
    let stale: Vec<_> = AIRHOUSE_DDL
        .iter()
        .zip(&registry_hits)
        .filter(|(_, n)| **n == 0)
        .map(|(f, _)| *f)
        .chain(
            NOT_AIRHOUSE
                .iter()
                .zip(&exempt_hits)
                .filter(|(_, n)| **n == 0)
                .map(|((f, _), _)| *f),
        )
        .collect();
    assert!(
        stale.is_empty(),
        "these entries hold no DDL any more (moved, renamed or deleted). Repoint or \
         delete them, so the lists say where Airhouse DDL is today:\n  {}",
        stale.join("\n  ")
    );
    assert!(
        keyed.is_empty(),
        "DDL sent to Airhouse declares a key, unique constraint, foreign key or index. \
         DuckLake has none, and one such table leaves its writer inert. Make the column \
         plain and enforce uniqueness at write time (see usage_airhouse.rs's insert_sql):\n  {}",
        keyed.join("\n  ")
    );
    assert!(
        unplaced.is_empty(),
        "these files hold DDL and mention Airhouse or DuckLake, but neither list places \
         them. Add the file to AIRHOUSE_DDL if its DDL reaches Airhouse (it is then \
         checked for keys), or to NOT_AIRHOUSE with the store it does reach:\n  {}",
        unplaced.join("\n  ")
    );
}

fn ddl_literals(code: &str) -> Vec<String> {
    string_literals(code)
        .into_iter()
        .filter(|l| DDL.is_match(l))
        .collect()
}

/// The first key-shaped word in a DDL literal, ignoring SQL `--` comments in it.
fn key_in(lit: &str) -> Option<String> {
    let sql: String = lit
        .lines()
        .map(|l| l.split("--").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    KEY.find(&sql)
        .map(|m| m.as_str().split_whitespace().collect::<Vec<_>>().join(" "))
}

fn placed_by(entry: &str, rel: &str) -> bool {
    if entry.ends_with('/') {
        rel.starts_with(entry)
    } else {
        rel == entry
    }
}

fn one_line(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s
    }
}

/// A guard that only ever passes is no guard: the detector on the shapes the
/// platform writes DDL in, and on the ones it must not flag.
#[test]
fn the_detector_reads_each_literal_shape_and_flags_only_keys() {
    let src = r##"
        const A: &str = "CREATE TABLE IF NOT EXISTS s.t (\
            id VARCHAR PRIMARY \
            KEY, v INTEGER)";
        const B: &str = r#"
CREATE TABLE IF NOT EXISTS t (
    id VARCHAR UNIQUE,  -- no comment hides this
    v INTEGER
)"#;
        let q = format!("CREATE UNIQUE INDEX i ON {} (a)", t);
        let fine = "CREATE TABLE t (unique_id VARCHAR, ref VARCHAR) -- no UNIQUE here";
        let ch = '"'; // "CREATE TABLE in a comment (x PRIMARY KEY)"
        /* "CREATE INDEX in a block comment" */
        let after = "ALTER TABLE t ADD CONSTRAINT c FOREIGN KEY (a) REFERENCES u (b)";
    "##;
    let lits = ddl_literals(src);
    assert_eq!(lits.len(), 5, "{lits:#?}");
    let keys: Vec<_> = lits.iter().map(|l| key_in(l)).collect();
    assert_eq!(
        keys,
        [
            Some("PRIMARY KEY".to_string()),
            Some("UNIQUE".to_string()),
            Some("CREATE UNIQUE INDEX".to_string()),
            None,
            Some("FOREIGN KEY".to_string()),
        ]
    );
}

#[test]
fn test_modules_are_not_scanned_and_code_after_one_is() {
    let text = "const A: &str = \"CREATE TABLE a (x INT)\";\n\
                #[cfg(test)]\nmod tests {\n    const B: &str = \"CREATE TABLE b (x INT PRIMARY KEY)\";\n    \
                fn f() { let s = \"}\"; let c = '}'; /* } */ }\n}\n\
                const C: &str = \"CREATE TABLE c (x INT)\";\n";
    let lits = string_literals(&production_code(text));
    assert_eq!(lits, ["CREATE TABLE a (x INT)", "CREATE TABLE c (x INT)"]);
}
