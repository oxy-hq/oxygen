//! Guard: how a schema migration builds an index.
//!
//! Two rules, read from the migrations' source text.
//!
//! ## 1. A `CONCURRENTLY` statement goes through the session helper
//!
//! The migration session carries a `lock_timeout`
//! (`OXY_MIGRATION_LOCK_TIMEOUT_SECS`), and Postgres applies it to the waits a
//! concurrent index build makes, by design, for older transactions to end. So
//! a `CREATE INDEX CONCURRENTLY` sent the ordinary way is cancelled on any
//! database with one slow transaction, and leaves an `INVALID` index behind.
//! `oxy_migration_tolerance::concurrently::execute` runs the statement on a
//! session with the timeout off. This rule holds every migration to it, with no
//! cutoff: every string in a migration's source that says `CONCURRENTLY` is
//! written inside that call.
//!
//! ## 2. A new migration does not build an index on an older table the plain way
//!
//! A plain `CREATE INDEX` holds a lock that blocks every write to the table
//! for the length of the build. On a table that already has rows and traffic
//! that is an outage the size of the table. "Build it `CONCURRENTLY`" was a
//! convention with examples, and migrations written after the first example
//! kept building them the plain way (see [`RULE_APPLIES_FROM`]).
//!
//! So: in a migration dated on or after the cutoff, an index statement without
//! `CONCURRENTLY` (raw SQL, or the sea-query builder, which cannot say it) must
//! be on a table **the same migration creates**. A new table is empty and
//! nothing writes to it yet, so that build is free.
//!
//! ## What it reads, and where it is blind
//!
//! Every production source file under `crates/` that implements
//! `MigrationTrait`: all eight chains, found by that `impl`, so a moved chain
//! is still scanned. A file is dated by its name (`m<YYYYMMDD>_…`), or by the
//! newest migration name it holds; a file with no date is judged, never
//! exempted. `down()` is not read: nothing deployed runs it.
//!
//! It is a text scan, so it fails closed. An index whose table it cannot
//! resolve (the name arrives through `format!`, or the table is created in
//! another file of the same migration) is reported, and [`PLAIN_INDEX_ALLOWED`]
//! is where the author says why it is fine. It does not see an index a
//! constraint creates (`ADD CONSTRAINT … UNIQUE`); adding one to an existing
//! table is already refused by `migration_rollback_safety`.
//!
//! Run with:
//! `cargo nextest run -p oxy-guards --test integration -E 'test(migration_index_builds)'`

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::source::{
    call_args, production_code, relative, string_literals, strip_comments, visit, without_fn_body,
};

/// Rule 2 judges migrations dated on or after this; earlier ones are history.
///
/// The day this guard landed, and not earlier, because the convention was not
/// being followed. Set back to `2026_09_11` (the first `CONCURRENTLY`
/// migration, `m20260911_000002`), rule 2 reports 27 statements in 19 files,
/// the newest dated 2026-12-08: 21 in the central chain and 6 in the runtime
/// chain's queue and run indexes. Four of them, in one file, are on tables
/// that migration itself creates under an alias the scan cannot read; the rest
/// are real. Nobody is rebuilding those indexes, so listing them would be 19
/// exemptions nobody can act on. Do that measurement again if you doubt the
/// walk is wired up. Move the date only to *open* a window you then close,
/// never forward to let a migration through.
const RULE_APPLIES_FROM: u32 = 2026_12_13;

/// The call a `CONCURRENTLY` statement is written inside.
const HELPER: &str = "concurrently::execute";

/// Plain index builds rule 2 would report that are right as they are:
/// `(file, under crates/; a word of the reported statement; why)`.
///
/// Reasons that hold: the table is created by this same migration and the scan
/// could not tell; the table is new in this deploy and nothing writes to it
/// yet; the table is small and its writers can wait out the build (say how
/// small). "The build is fast today" does not: the table grows.
/// An entry that no longer matches a reported statement fails.
const PLAIN_INDEX_ALLOWED: &[(&str, &str, &str)] = &[
    // ("infrastructure/migration/src/m20270104_000001_org_kiosk_labels.rs",
    //  "idx_org_kiosk_labels_org",
    //  "org_kiosk_labels is created by this migration, through a helper the scan cannot read"),
    (
        "airdynamic/core/src/migration.rs",
        "ux_airdynamic_models_identity",
        "airdynamic_models is created by this migration, through a helper the scan cannot read",
    ),
];

static MIGRATION_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^m(\d{8})_\d{6}_\w+$").expect("valid regex"));
static FILE_DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|/)m(\d{8})_[^/]*\.rs$").expect("valid regex"));
static CONCURRENTLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bconcurrently\b").expect("valid regex"));
static CREATE_INDEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\bcreate\s+(?:unique\s+)?index\b(\s+concurrently\b)?").expect("valid regex")
});
static ON_TABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)\bon\s+(?:only\s+)?([^\s(]+)").expect("valid regex"));
static CREATE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)\bcreate\s+(?:unlogged\s+)?table\s+(?:if\s+not\s+exists\s+)?([^\s(]+)")
        .expect("valid regex")
});
static ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^Alias::new\("([^"]+)"\)$"#).expect("valid regex"));

/// One index statement in a migration's source.
#[derive(Debug, PartialEq, Eq)]
struct IndexBuild {
    /// The statement, on one line, for the failure message.
    what: String,
    /// The table it is on, as [`sql_table`] or [`builder_table`] spells it.
    /// `None` when the source does not say (a `format!` argument).
    table: Option<String>,
    concurrent: bool,
}

/// The source the rules read: no test modules, no comments.
fn migration_code(text: &str) -> String {
    strip_comments(&production_code(text))
}

/// The date a file's migrations carry: its name's, or the newest migration
/// name among its strings. `None` when it has neither.
fn dated(rel: &str, code: &str) -> Option<u32> {
    if let Some(m) = FILE_DATE.captures(rel) {
        return m[1].parse().ok();
    }
    string_literals(code)
        .iter()
        .filter_map(|lit| MIGRATION_NAME.captures(lit)?[1].parse::<u32>().ok())
        .max()
}

/// A table name in SQL: unquoted, lower case, without the default schema.
fn sql_table(raw: &str) -> String {
    let name = raw
        .trim_matches(|c| c == '"' || c == '\\' || c == ';')
        .to_ascii_lowercase();
    name.strip_prefix("public.").unwrap_or(&name).to_string()
}

/// A table as the builder names it, spelled as SQL would where the source
/// says enough: `Alias::new("apps")` is `apps`, and `KioskLabels::Table` is
/// `kiosk_labels` (what `DeriveIden` makes of the enum's name), so either
/// matches a raw `CREATE TABLE`. Anything else is kept as written.
fn builder_table(expr: &str) -> String {
    let expr: String = expr.split_whitespace().collect();
    if let Some(m) = ALIAS.captures(&expr) {
        return sql_table(&m[1]);
    }
    match expr.strip_suffix("::Table") {
        Some(name) if name.chars().all(char::is_alphanumeric) => snake_case(name),
        _ => expr,
    }
}

/// `KioskLabels` as `kiosk_labels`.
fn snake_case(camel: &str) -> String {
    let mut out = String::with_capacity(camel.len() + 4);
    for (i, ch) in camel.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// The table of each `<builder>::create()` statement in `code`, with where the
/// statement starts: its first `.table(…)` before the statement's `;`.
fn builder_statements<'a>(code: &'a str, builder: &str) -> Vec<(usize, &'a str, Option<String>)> {
    code.match_indices(builder)
        .map(|(at, _)| {
            let end = code[at..].find(';').map_or(code.len(), |n| at + n);
            let statement = &code[at..end];
            let table = call_args(statement, "table")
                .first()
                .map(|t| builder_table(t));
            (at, statement, table)
        })
        .collect()
}

/// Whether the builder at `at` is an index written inside a table definition
/// (`.index(Index::create()…)`, `.primary_key(…)`): part of that `CREATE
/// TABLE`, not a build of its own.
fn inline_in_a_table(code: &str, at: usize) -> bool {
    let before = code[..at].trim_end();
    before.ends_with(".index(") || before.ends_with(".primary_key(")
}

/// Every table the migration creates, raw SQL and builder.
fn created_tables(code: &str) -> BTreeSet<String> {
    let raw = string_literals(code)
        .into_iter()
        .flat_map(|lit| {
            CREATE_TABLE
                .captures_iter(&lit)
                .map(|m| sql_table(&m[1]))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let built = builder_statements(code, "Table::create()")
        .into_iter()
        .filter_map(|(_, _, table)| table);
    raw.into_iter().chain(built).collect()
}

/// Every index statement in the migration, raw SQL and builder.
fn index_builds(code: &str) -> Vec<IndexBuild> {
    let mut out = Vec::new();
    for lit in string_literals(code) {
        for m in CREATE_INDEX.captures_iter(&lit) {
            let whole = m.get(0).expect("group 0");
            // This statement only: a literal can hold several.
            let rest = lit[whole.end()..].split(';').next().unwrap_or_default();
            out.push(IndexBuild {
                what: one_line(&format!("{}{rest}", whole.as_str())),
                table: ON_TABLE.captures(rest).map(|on| sql_table(&on[1])),
                concurrent: m.get(1).is_some(),
            });
        }
    }
    for (at, statement, table) in builder_statements(code, "Index::create()") {
        if !inline_in_a_table(code, at) {
            out.push(IndexBuild {
                what: one_line(statement),
                table,
                concurrent: false,
            });
        }
    }
    out
}

/// Rule 2: the plain index builds on a table this migration does not create.
fn plain_builds_on_older_tables(text: &str) -> Vec<String> {
    let code = without_fn_body(&migration_code(text), "down");
    let created = created_tables(&code);
    index_builds(&code)
        .into_iter()
        .filter(|build| !build.concurrent)
        .filter(|build| !build.table.as_ref().is_some_and(|t| created.contains(t)))
        .map(|build| build.what)
        .collect()
}

/// Rule 1: the strings that say `CONCURRENTLY` and are not written inside a
/// [`HELPER`] call.
fn concurrently_outside_the_helper(text: &str) -> Vec<String> {
    let code = migration_code(text);
    let says_it = |code: &str| -> Vec<String> {
        string_literals(code)
            .into_iter()
            .filter(|lit| CONCURRENTLY.is_match(lit))
            .collect()
    };
    let mut inside: Vec<String> = call_args(&code, HELPER)
        .iter()
        .flat_map(|args| says_it(args))
        .collect();
    says_it(&code)
        .into_iter()
        .filter(|lit| match inside.iter().position(|i| i == lit) {
            Some(n) => {
                inside.swap_remove(n);
                false
            }
            None => true,
        })
        .map(|lit| one_line(&lit))
        .collect()
}

fn one_line(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 140 {
        format!("{}…", s.chars().take(140).collect::<String>())
    } else {
        s
    }
}

/// What the walk found, for the assertions.
#[derive(Default)]
struct Found {
    files: usize,
    judged: usize,
    outside_helper: Vec<String>,
    plain: Vec<String>,
    allowed_hits: Vec<usize>,
}

fn scan() -> Found {
    let crates = crate::crates_root();
    let mut found = Found {
        allowed_hits: vec![0; PLAIN_INDEX_ALLOWED.len()],
        ..Found::default()
    };
    visit(&crates, &mut |path, text| {
        let code = migration_code(text);
        if !code.contains("impl MigrationTrait for") {
            return;
        }
        let rel = relative(&crates, path);
        found.files += 1;
        found.outside_helper.extend(
            concurrently_outside_the_helper(text)
                .into_iter()
                .map(|lit| format!("{rel}: {lit}")),
        );
        if dated(&rel, &code).is_some_and(|date| date < RULE_APPLIES_FROM) {
            return;
        }
        found.judged += 1;
        for what in plain_builds_on_older_tables(text) {
            let allowed = PLAIN_INDEX_ALLOWED
                .iter()
                .position(|(file, needle, _)| *file == rel && what.contains(needle));
            match allowed {
                Some(n) => found.allowed_hits[n] += 1,
                None => found.plain.push(format!("{rel}: {what}")),
            }
        }
    });
    found
}

#[test]
fn migrations_build_indexes_without_blocking_writers() {
    let found = scan();

    assert!(
        found.files >= 290 && found.judged >= 1,
        "found {} migration sources and judged {}: the walk is broken, and a guard that \
         scans nothing passes",
        found.files,
        found.judged
    );
    assert!(
        found.outside_helper.is_empty(),
        "these migrations hold a `CONCURRENTLY` statement that is not written inside \
         `oxy_migration_tolerance::concurrently::execute(manager, &sql)`. The migration \
         session has a lock_timeout (OXY_MIGRATION_LOCK_TIMEOUT_SECS) and Postgres applies \
         it to the waits a concurrent build makes for older transactions, so sent through \
         `execute_unprepared` the build is cancelled on a busy database and leaves an \
         INVALID index. Replace `manager.get_connection().execute_unprepared(&sql)` with \
         `concurrently::execute(manager, &sql)`, with the SQL written in the call (not in a \
         `const`), as crates/infrastructure/migration/src/\
         m20261213_000001_function_invocation_created_at_index.rs does:\n  {}",
        found.outside_helper.join("\n  ")
    );
    assert!(
        found.plain.is_empty(),
        "these migrations build an index without CONCURRENTLY on a table they do not \
         create. A plain CREATE INDEX blocks every write to the table for the length of the \
         build. Build it in a migration of its own that opts out of its transaction \
         (`use_transaction() -> Some(false)`) with `CREATE INDEX CONCURRENTLY IF NOT EXISTS` \
         sent through `oxy_migration_tolerance::concurrently::execute`, dropping an INVALID \
         leftover first: copy crates/infrastructure/migration/src/\
         m20261213_000001_function_invocation_created_at_index.rs. The sea-query builder \
         (`manager.create_index`) cannot say CONCURRENTLY, so that index is raw SQL. If the \
         table is created by this same migration and the scan could not tell, or it is small \
         enough for its writers to wait, add the file to PLAIN_INDEX_ALLOWED in \
         crates/tooling/guards/tests/integration/migration_index_builds.rs with the reason \
         (internal-docs/revert-safe-migrations.md, \"Locks\"):\n  {}",
        found.plain.join("\n  ")
    );
    let stale: Vec<_> = PLAIN_INDEX_ALLOWED
        .iter()
        .zip(&found.allowed_hits)
        .filter(|(_, hits)| **hits == 0)
        .map(|((file, needle, _), _)| format!("{file}: {needle}"))
        .collect();
    assert!(
        stale.is_empty(),
        "these PLAIN_INDEX_ALLOWED entries match no plain index build any more. Delete them:\n  {}",
        stale.join("\n  ")
    );
}

/// A guard that only ever passes is no guard: the detectors on each shape a
/// migration writes an index in, and on the ones they must leave alone.
mod detector {
    use super::*;

    fn plain(src: &str) -> Vec<String> {
        plain_builds_on_older_tables(src)
    }

    #[test]
    fn a_plain_raw_index_on_an_older_table_is_reported() {
        let src = r#"
            async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
                manager.get_connection().execute_unprepared(
                    "CREATE UNIQUE INDEX IF NOT EXISTS idx_apps_slug \
                     ON apps (org_id, slug)",
                ).await?;
                Ok(())
            }
        "#;
        assert_eq!(
            plain(src),
            ["CREATE UNIQUE INDEX IF NOT EXISTS idx_apps_slug ON apps (org_id, slug)"]
        );
    }

    #[test]
    fn an_index_on_a_table_the_migration_creates_is_fine() {
        let src = r#"
            const UP: &str = "
                CREATE TABLE IF NOT EXISTS public.kiosk_labels (id UUID PRIMARY KEY, org UUID);
                CREATE INDEX idx_kiosk_labels_org ON \"kiosk_labels\" (org);
                CREATE INDEX idx_apps_org ON apps(org_id);
            ";
        "#;
        assert_eq!(plain(src), ["CREATE INDEX idx_apps_org ON apps(org_id)"]);
    }

    #[test]
    fn a_concurrent_build_is_not_a_plain_one() {
        let src = r#"
            concurrently::execute(manager, &format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {INDEX} ON app_function_invocations (created_at)"
            )).await?;
        "#;
        assert!(plain(src).is_empty());
        assert_eq!(index_builds(src).len(), 1);
        assert!(index_builds(src)[0].concurrent);
    }

    #[test]
    fn the_builder_is_read_and_cannot_be_concurrent() {
        let on_an_older_table = r#"
            manager.create_index(
                Index::create().name("idx_apps_slug").table(Apps::Table).col(Apps::Slug).to_owned(),
            ).await?;
        "#;
        assert_eq!(plain(on_an_older_table).len(), 1);

        let on_its_own_table = r#"
            manager.create_table(
                Table::create()
                    .table(Labels::Table)
                    .col(ColumnDef::new(Labels::Id).uuid().not_null())
                    .primary_key(Index::create().col(Labels::Id))
                    .index(Index::create().unique().name("uq").col(Labels::Id))
                    .to_owned(),
            ).await?;
            let by_org = Index::create()
                .name("idx_labels_org")
                .table( Labels::Table )
                .col(Labels::Org)
                .to_owned();
            manager.create_index(by_org).await?;
        "#;
        assert!(
            plain(on_its_own_table).is_empty(),
            "{:?}",
            plain(on_its_own_table)
        );
        assert_eq!(
            index_builds(on_its_own_table).len(),
            1,
            "an index inside a table definition is part of that CREATE TABLE"
        );
    }

    #[test]
    fn the_builder_and_raw_sql_agree_on_an_alias() {
        let src = r#"
            db.execute_unprepared("CREATE TABLE labels (id UUID)").await?;
            manager.create_index(
                Index::create().name("i").table(Alias::new("labels")).col(Alias::new("id")).to_owned(),
            ).await?;
        "#;
        assert!(plain(src).is_empty(), "{:?}", plain(src));
    }

    /// The common mixed shape: the table from the builder, its indexes raw.
    #[test]
    fn the_builder_and_raw_sql_agree_on_a_derived_table_name() {
        let src = r#"
            manager.create_table(Table::create().table(KioskLabels::Table).to_owned()).await?;
            db.execute_unprepared("CREATE INDEX idx_kl_org ON kiosk_labels (org_id)").await?;
            db.execute_unprepared("CREATE INDEX idx_k_org ON kiosks (org_id)").await?;
        "#;
        assert_eq!(plain(src), ["CREATE INDEX idx_k_org ON kiosks (org_id)"]);
    }

    #[test]
    fn a_table_the_scan_cannot_resolve_is_reported_not_assumed() {
        let src = r#"
            db.execute_unprepared("CREATE TABLE labels (id UUID)").await?;
            db.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS {index} ON {table} (id)")).await?;
            db.execute_unprepared(&format!("CREATE INDEX IF NOT EXISTS {REST}")).await?;
        "#;
        assert_eq!(plain(src).len(), 2);
    }

    #[test]
    fn down_comments_and_test_modules_are_not_read() {
        let src = r#"
            // "CREATE INDEX idx_a ON apps (a)"
            /* db.execute_unprepared("CREATE INDEX idx_b ON apps (b)") */
            async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> { Ok(()) }
            async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
                manager.get_connection().execute_unprepared("CREATE INDEX idx_c ON apps (c)").await?;
                Ok(())
            }
            const AFTER_DOWN: &str = "CREATE INDEX idx_d ON apps (d)";
#[cfg(test)]
mod tests {
    const T: &str = "CREATE INDEX idx_e ON apps (e)";
}
        "#;
        assert_eq!(plain(src), ["CREATE INDEX idx_d ON apps (d)"]);
    }

    #[test]
    fn a_concurrently_statement_outside_the_helper_is_reported() {
        let raw = r#"
            manager.get_connection()
                .execute_unprepared(&format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {INDEX} ON t (a)"))
                .await?;
        "#;
        assert_eq!(concurrently_outside_the_helper(raw).len(), 1);

        let through_the_helper = r#"
            // CONCURRENTLY, because the table is hot: "DROP INDEX CONCURRENTLY x"
            oxy_migration_tolerance::concurrently::execute(
                manager,
                &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {INDEX} ON t (a)"),
            ).await?;
            concurrently::execute(manager, "DROP INDEX CONCURRENTLY IF EXISTS old (really)").await?;
        "#;
        assert!(concurrently_outside_the_helper(through_the_helper).is_empty());

        // A statement held in a constant is not written in the call, so the
        // scan cannot tell where it goes: reported, and the fix is to inline it.
        let in_a_const = r#"
            const SQL: &str = "CREATE INDEX CONCURRENTLY idx ON t (a)";
            concurrently::execute(manager, SQL).await?;
        "#;
        assert_eq!(concurrently_outside_the_helper(in_a_const).len(), 1);

        // The same statement twice, once inside and once outside, is one report.
        let twice = r#"
            concurrently::execute(manager, "DROP INDEX CONCURRENTLY IF EXISTS i").await?;
            db.execute_unprepared("DROP INDEX CONCURRENTLY IF EXISTS i").await?;
        "#;
        assert_eq!(concurrently_outside_the_helper(twice).len(), 1);
    }

    #[test]
    fn a_file_is_dated_by_its_name_or_its_newest_migration() {
        let by_name = "infrastructure/migration/src/m20261213_000001_an_index.rs";
        assert_eq!(dated(by_name, ""), Some(2026_12_13));

        let chain = r#"
            fn name(&self) -> &str { "m20260415_000003_rationalize_status_model" }
            fn name(&self) -> &str { "m20261105_000002_add_task_queue_run_id_index" }
            let not_a_name = "m20270101 is next year";
        "#;
        assert_eq!(
            dated("agentic/runtime/src/migration.rs", chain),
            Some(2026_11_05)
        );
        assert_eq!(
            dated("agentic/runtime/src/migration/helper.rs", "fn f() {}"),
            None
        );
    }
}
