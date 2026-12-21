//! Guard: **every `app_function` root run is written with its scope**.
//!
//! An app function's root run carries `app_scope`, and its concurrency group
//! (`concurrency_key`, `concurrency_max`) when its function is in one
//! (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2). The queue's
//! lease counts a group by those columns, and an app hold finds an app's runs
//! by `app_scope`. A root inserted without them is in no group and in no app:
//! it is leased past its group's `max`, and runs on through a hold. Nothing
//! fails when that happens; the limit just stops holding.
//!
//! Two paths write such a root today, and both call two stamps after the
//! insert: `app_hold::stamp_app_scope`, the one writer of `app_scope` (in the
//! one format, `app_hold::app_scope`), and
//! `app_function_queue::stamp_concurrency_group`, which keys the group under
//! that same scope string and writes only the group's two columns:
//!
//! - `seed_app_function_task_keyed` (`app_function_queue.rs`): Run now, a
//!   check, `ctx.tasks.enqueue`, an event or a directed send;
//! - the cron fire (`function_schedule.rs`).
//!
//! This guard fails when a third production file inserts an `app_function`
//! run (an `insert_run` / `insert_run_with_schedule` call passing
//! `"app_function"` or `APP_FUNCTION_KIND`, or raw `INSERT INTO agentic_runs`
//! SQL naming it), when either of the two stops calling either stamp, and when
//! production SQL outside `app_hold.rs` writes `app_scope` (a second writer
//! could store a second format, which no hold would match). A new path goes
//! through the seed, or calls both stamps and is added to [`WRITERS`].
//!
//! It reads source, not behaviour: it proves the stamp calls are there, not
//! that they write the right scope and group. `agentic-runtime`'s
//! `app_run_scope_test` and the pipeline's `app_hold_test` check what both
//! writers store.
//!
//! Run with:
//! `cargo nextest run -p oxy-guards --test integration -E 'test(app_function_roots_carry_their_scope)'`

use std::collections::BTreeSet;

use super::source::{call_args, production_code, relative, string_literals, strip_comments, visit};

/// The files that insert an `app_function` root, under `crates/`.
const WRITERS: [&str; 2] = [
    "agentic/runtime/src/app_function_queue.rs",
    "agentic/runtime/src/function_schedule.rs",
];

/// The calls that insert a run row.
const INSERTS: [&str; 2] = ["insert_run", "insert_run_with_schedule"];

/// The calls every writer makes after its insert: the run's `app_scope`, then
/// its concurrency group under that scope.
const STAMPS: [&str; 2] = ["stamp_app_scope", "stamp_concurrency_group"];

/// The one production file whose SQL writes `agentic_runs.app_scope`.
const SCOPE_WRITER: &str = "agentic/runtime/src/app_hold.rs";

/// Does this SQL text write `app_scope`?
fn writes_app_scope(literal: &str) -> bool {
    literal.contains("SET app_scope") || literal.contains(", app_scope =")
}

/// Does this argument list or SQL text name the `app_function` kind?
fn names_app_function(text: &str) -> bool {
    text.contains("\"app_function\"")
        || text.contains("'app_function'")
        || text.contains("APP_FUNCTION_KIND")
}

/// Does this file's production code insert an `app_function` root?
fn inserts_app_function_root(code: &str) -> bool {
    let by_call = INSERTS
        .iter()
        .flat_map(|callee| call_args(code, callee))
        .any(|args| names_app_function(&args));
    let by_sql = string_literals(code)
        .iter()
        .any(|literal| literal.contains("INSERT INTO agentic_runs") && names_app_function(literal));
    by_call || by_sql
}

#[test]
fn app_function_roots_carry_their_scope() {
    let crates = crate::crates_root();
    let mut found = BTreeSet::new();
    let mut unstamped = Vec::new();
    let mut scope_writers = BTreeSet::new();
    visit(&crates, &mut |path, text| {
        let code = strip_comments(&production_code(text));
        let rel = relative(&crates, path);
        if string_literals(&code).iter().any(|l| writes_app_scope(l)) {
            scope_writers.insert(rel.clone());
        }
        if !inserts_app_function_root(&code) {
            return;
        }
        for stamp in STAMPS {
            if call_args(&code, stamp).is_empty() {
                unstamped.push(format!("{rel} ({stamp})"));
            }
        }
        found.insert(rel);
    });

    let expected: BTreeSet<String> = WRITERS.iter().map(|w| w.to_string()).collect();
    let unexpected: Vec<&String> = found.difference(&expected).collect();
    assert!(
        unexpected.is_empty(),
        "these files insert an `app_function` run outside the two writers: {unexpected:?}. \
         Queue it through `app_function_queue::seed_app_function_task_keyed`, or call \
         {STAMPS:?} after the insert and add the file to WRITERS, so the run is counted in \
         its concurrency group and found by an app hold."
    );
    let missing: Vec<&String> = expected.difference(&found).collect();
    assert!(
        missing.is_empty(),
        "the guard found no `app_function` insert in {missing:?}: a writer moved or was \
         renamed, so the scan reads nothing there. Point WRITERS at it."
    );
    assert!(
        unstamped.is_empty(),
        "these files insert an `app_function` run and never call a stamp: {unstamped:?}. \
         The run would be leased past its group's max, or run on through its app's hold."
    );
    let expected_scope_writers = BTreeSet::from([SCOPE_WRITER.to_string()]);
    assert!(
        scope_writers == expected_scope_writers,
        "production SQL writing `app_scope` was found in {scope_writers:?}; only \
         {SCOPE_WRITER} may write it (`stamp_app_scope`, formatted by `app_scope`), so every \
         run's scope has the one format a hold's target is matched against."
    );
}

/// The scan's matchers, on inline fixtures: a guard whose matcher stops
/// matching passes by reading nothing.
#[test]
fn the_matchers_see_each_way_to_insert_a_root() {
    let call = "crate::crud::insert_run(db, &id, &q, None, \"app_function\", None, ws).await";
    let scheduled = "insert_run_with_schedule(&txn, &id, &n, None, APP_FUNCTION_KIND, m, &s, ws)";
    let sql = "db.execute_unprepared(\"INSERT INTO agentic_runs (id, source_type) VALUES ('x', 'app_function')\")";
    for code in [call, scheduled, sql] {
        assert!(inserts_app_function_root(code), "{code}");
    }
    let other = "crate::crud::insert_run(db, &id, &q, None, \"automation\", None, ws).await";
    assert!(!inserts_app_function_root(other));
    let [scope, group] = STAMPS;
    let scope_call = "crate::app_hold::stamp_app_scope(&txn, &run_id, &scope)";
    let group_call = "stamp_concurrency_group(db, &run_id, &scope, g)";
    assert!(call_args(scope_call, scope).len() == 1);
    assert!(call_args(group_call, group).len() == 1);
    assert!(call_args(group_call, scope).is_empty());
    assert!(call_args("fn stamp_concurrency_group<C: X>(db: &C)", group).is_empty());
    for sql in [
        "UPDATE agentic_runs SET app_scope = $2 WHERE id = $1",
        "UPDATE agentic_runs SET x = 1, app_scope = $2",
    ] {
        assert!(writes_app_scope(sql), "{sql}");
    }
    let group_sql = "UPDATE agentic_runs SET concurrency_key = $1";
    assert!(!writes_app_scope(group_sql));
}
