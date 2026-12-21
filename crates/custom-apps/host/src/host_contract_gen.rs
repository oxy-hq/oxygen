//! Renders `host-contract.gen.ts` from the host's own compiled values, and
//! fails when the committed copies are stale.
//!
//! `@oxy-hq/sdk/testing` and `oxyc` both repeat facts the host already knows:
//! the op list, each gate's ops, a few limits, the SQL dialects a test
//! database can be. Text-scanning the TypeScript for them was the old guard;
//! this reads the Rust values themselves, so there is nothing to scan and
//! nothing to drift. The refusal sentences, absent globals and fetch rules stay
//! with `sdk_testing_drift.rs`, which still scans for them.
//!
//! To refresh after changing a host fact: `just gen-host-contract`
//! (`BLESS_HOST_CONTRACT=1` makes the freshness test write instead of compare).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use agentic_connector::SqlDialect;
use oxy_notifications_contracts::input::{MAX_THREAD_CHARS, RESERVED_KIND_PREFIX};
use oxy_oltp::schema::MAX_NAME_LEN;

use super::host::FETCH_MAX_BYTES;
use super::host::tasks_hold_op::{MAX_HOLD_REASON_CHARS, MAX_HOLD_SECS, MIN_HOLD_SECS};
use super::host::tasks_op::{
    MAX_LIVE_TASKS, MAX_TASK_DELAY_SECS, MAX_TASK_ENQUEUES_PER_INVOCATION, MAX_TASK_KEY_CHARS,
    MAX_TASK_REF_CHARS, MIN_TASK_RUN_ENQUEUE_DELAY_SECS,
};
use super::tx::MAX_OPEN;
use oxy_custom_apps_runtime::env_policy::HostOp;

/// The committed copies, as workspace-relative paths from this crate.
const TARGETS: [(&str, &str); 2] = [
    (
        "../../../sdk/typescript/src/testing/host-contract.gen.ts",
        include_str!("../../../../sdk/typescript/src/testing/host-contract.gen.ts"),
    ),
    (
        "../../../sdk/cli/src/publish/host-contract.gen.ts",
        include_str!("../../../../sdk/cli/src/publish/host-contract.gen.ts"),
    ),
];

const HEADER: &str = "\
// GENERATED: do not edit. The host's Rust source is the truth and this file is
// rendered from it by `host_contract_gen.rs` in
// crates/custom-apps/host/src/. A unit test
// there fails when this file is stale; `just gen-host-contract` rewrites it.
";

/// A TypeScript string literal for `s`, escaped.
fn lit(s: &str) -> String {
    serde_json::to_string(s).expect("a string always serializes")
}

/// `["a", "b"]` on one line.
fn array(items: &[&str]) -> String {
    let parts: Vec<String> = items.iter().map(|s| lit(s)).collect();
    format!("[{}]", parts.join(", "))
}

/// The key a dialect has in the contract, or `None` with the reason it is out.
/// Exhaustive on purpose: a new `SqlDialect` variant fails to compile here
/// until someone decides whether a test database can be it.
fn contract_key(dialect: SqlDialect) -> Option<&'static str> {
    match dialect {
        SqlDialect::Postgres => Some("postgres"),
        SqlDialect::DuckDb => Some("duckdb"),
        // No Oxy connector reports it; it exists for SQL-shape questions.
        SqlDialect::Sqlite => None,
        // No test fixture renders its types.
        SqlDialect::BigQuery => None,
        // No test fixture renders its types.
        SqlDialect::Snowflake => None,
        // The open arm: ClickHouse rides it through `SqlDialect::CLICKHOUSE`.
        SqlDialect::Other(_) => {
            (dialect.as_str() == SqlDialect::CLICKHOUSE.as_str()).then_some("clickhouse")
        }
    }
}

/// The gate fields the registry reads, sorted, each with the ops it gates.
fn gate_ops() -> Vec<(&'static str, Vec<&'static str>)> {
    let fields: BTreeSet<&'static str> = HostOp::ALL
        .iter()
        .filter_map(|op| op.spec().capability.host_field())
        .collect();
    fields
        .into_iter()
        .map(|field| (field, HostOp::gated_by(field)))
        .collect()
}

fn render_host_ops() -> String {
    let mut out = String::from(
        "/** Every name the host pages an op under: the registry's closed list, in its order. */\nexport const HOST_OPS = [\n",
    );
    let names: Vec<String> = HostOp::NAMES
        .iter()
        .map(|n| format!("  {}", lit(n)))
        .collect();
    out.push_str(&names.join(",\n"));
    out.push_str("\n] as const;\n");
    out
}

fn render_gate_ops() -> String {
    let mut out = String::from(
        "/** Each `FunctionCapabilities` gate field and the ops the broker refuses without it. */\nexport const GATE_OPS = {\n",
    );
    let rows: Vec<String> = gate_ops()
        .iter()
        .map(|(field, ops)| format!("  {field}: {}", array(ops)))
        .collect();
    out.push_str(&rows.join(",\n"));
    out.push_str("\n} as const;\n");
    out
}

fn render_limits() -> String {
    let mut out = String::from(
        "/** Limits the host enforces, read from its constants. */\nexport const HOST_LIMITS = {\n",
    );
    let _ = writeln!(out, "  fetchMaxBytes: {FETCH_MAX_BYTES},");
    let _ = writeln!(out, "  maxOpenTransactions: {MAX_OPEN},");
    let _ = writeln!(
        out,
        "  reservedNotifyKindPrefix: {},",
        lit(RESERVED_KIND_PREFIX)
    );
    let _ = writeln!(out, "  maxNotifyThreadChars: {MAX_THREAD_CHARS},");
    let _ = writeln!(out, "  maxSchemaNameLen: {MAX_NAME_LEN},");
    let _ = writeln!(out, "  maxTaskKeyChars: {MAX_TASK_KEY_CHARS},");
    let _ = writeln!(out, "  maxTaskRefChars: {MAX_TASK_REF_CHARS},");
    let _ = writeln!(out, "  maxTaskDelaySeconds: {MAX_TASK_DELAY_SECS},");
    let _ = writeln!(
        out,
        "  maxTaskEnqueuesPerInvocation: {MAX_TASK_ENQUEUES_PER_INVOCATION},"
    );
    let _ = writeln!(out, "  maxLiveTasks: {MAX_LIVE_TASKS},");
    let _ = writeln!(
        out,
        "  minTaskRunEnqueueDelaySeconds: {MIN_TASK_RUN_ENQUEUE_DELAY_SECS},"
    );
    let _ = writeln!(out, "  maxHoldReasonChars: {MAX_HOLD_REASON_CHARS},");
    let _ = writeln!(out, "  minHoldSeconds: {MIN_HOLD_SECS},");
    let _ = writeln!(out, "  maxHoldSeconds: {MAX_HOLD_SECS}");
    out.push_str("} as const;\n");
    out
}

fn render_dialects() -> String {
    let mut out = String::from(
        "/** How each engine a test database can be names itself, and whether it parses `ON CONFLICT`. */\nexport const DIALECT_FACTS = {\n",
    );
    let dialects = [
        SqlDialect::CLICKHOUSE,
        SqlDialect::Postgres,
        SqlDialect::DuckDb,
    ];
    let rows: Vec<String> = dialects
        .into_iter()
        .map(|d| {
            let key = contract_key(d).expect("a listed dialect has a contract key");
            format!(
                "  {key}: {{ name: {}, parsesOnConflict: {} }}",
                lit(d.as_str()),
                d.parses_on_conflict()
            )
        })
        .collect();
    out.push_str(&rows.join(",\n"));
    out.push_str("\n} as const;\n");
    out
}

/// The whole module, byte for byte.
fn render() -> String {
    [
        HEADER.to_string(),
        render_host_ops(),
        render_gate_ops(),
        render_limits(),
        render_dialects(),
    ]
    .join("\n")
}

#[test]
fn the_generated_host_contract_is_current() {
    let fresh = render();
    if std::env::var_os("BLESS_HOST_CONTRACT").is_some() {
        for (rel, _) in TARGETS {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
            std::fs::write(&path, &fresh)
                .unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
        }
        return;
    }
    for (rel, committed) in TARGETS {
        assert!(
            committed == fresh,
            "{rel} is stale: the host's compiled values no longer render to it. \
             Run `just gen-host-contract` and commit the rewritten files."
        );
    }
}

#[test]
fn gate_ops_are_sorted_non_empty_and_storage_copy_needs_both() {
    let rows = gate_ops();
    let keys: Vec<&str> = rows.iter().map(|(k, _)| *k).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(keys, sorted, "GATE_OPS keys are sorted and unique");
    assert!(rows.iter().all(|(_, ops)| !ops.is_empty()));
    let under = |field: &str| {
        rows.iter()
            .find(|(k, _)| *k == field)
            .is_some_and(|(_, ops)| ops.contains(&"storage.copy"))
    };
    assert!(under("storage_read") && under("storage_write"));
}

#[test]
fn rendering_escapes_strings_and_ends_with_a_newline() {
    assert_eq!(lit("a\"b\\c"), r#""a\"b\\c""#);
    assert_eq!(array(&["x", "y"]), r#"["x", "y"]"#);
    assert!(render().ends_with("} as const;\n"));
    assert_eq!(contract_key(SqlDialect::CLICKHOUSE), Some("clickhouse"));
    assert_eq!(contract_key(SqlDialect::Other("MySQL")), None);
}
