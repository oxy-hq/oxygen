//! Guard for domain R5: the contracts that left a data-plane prefix log nothing.
//!
//! `oxy_airlayer_compat::workspace_semantic` (out of `agentic_semantic`) and
//! `agentic_core::connector::{config, project}` (out of `agentic_connector`)
//! are no longer under any `DATA_PLANE_MODULE_PREFIXES` entry
//! (`sentry_filter_r5_pins_tests`). That is safe only while they write no log
//! line: a line there reaches Sentry unscrubbed, and these modules hold
//! connection parameters and the semantic query context. So this scans their
//! source and fails on any logging macro.
//!
//! A source scan, like the other guards in this repo: it links nothing. Every
//! listed file must exist, so a move fails here instead of passing silently.
//! Adding a file to either module means listing it here.

use std::path::PathBuf;

/// The moved files, relative to this crate's manifest directory.
const GUARDED: &[&str] = &[
    "../infrastructure/semantic/src/workspace_semantic/mod.rs",
    "../infrastructure/semantic/src/workspace_semantic/metric_sink.rs",
    "../infrastructure/semantic/src/workspace_semantic/metric_workspace.rs",
    "../infrastructure/semantic/src/workspace_semantic/preagg_context.rs",
    "../infrastructure/semantic/src/workspace_semantic/refresh_key_cache.rs",
    "../infrastructure/semantic/src/workspace_semantic/rollup_manifests.rs",
    "../infrastructure/semantic/src/workspace_semantic/workspace.rs",
    "../agentic/core/src/connector/config.rs",
    "../agentic/core/src/connector/project.rs",
];

/// The guarded directory, whose every `.rs` file must be listed above.
const GUARDED_DIR: &str = "../infrastructure/semantic/src/workspace_semantic";

/// The logging macros, by `tracing` path, `log` path, or bare name after a
/// `use tracing::…` / `use log::…`.
const MACROS: &[&str] = &["trace", "debug", "info", "warn", "error", "event", "span"];

fn path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// The non-comment text of `src`, one entry per line.
fn code_lines(src: &str) -> Vec<(usize, &str)> {
    src.lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.trim_start()))
        .filter(|(_, l)| !l.starts_with("//"))
        .collect()
}

/// Every logging call or import on a code line of `src`.
fn logging_sites(src: &str) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    for (n, line) in code_lines(src) {
        let imports_logging = line.starts_with("use tracing") || line.starts_with("use log");
        let calls = MACROS.iter().any(|m| {
            [
                format!("tracing::{m}!"),
                format!("log::{m}!"),
                format!(" {m}!("),
                format!("({m}!("),
            ]
            .iter()
            .any(|pat| line.contains(pat.as_str()))
                || line.starts_with(&format!("{m}!("))
        });
        if imports_logging || calls {
            hits.push((n, line.to_string()));
        }
    }
    hits
}

#[test]
fn the_r5_contracts_off_the_data_plane_write_no_log_line() {
    let mut offenders = Vec::new();
    for rel in GUARDED {
        let file = path(rel);
        let src = std::fs::read_to_string(&file).unwrap_or_else(|e| {
            panic!(
                "{rel} is missing ({e}). It moved or was renamed: point this guard at its new \
                 path, and check its Sentry classification there (`sentry_filter_r5_pins_tests`)."
            )
        });
        for (n, line) in logging_sites(&src) {
            offenders.push(format!("{rel}:{n}: {line}"));
        }
    }
    assert!(
        offenders.is_empty(),
        "a logging call in a module that left the data-plane prefix: its line would reach \
         Sentry unscrubbed. Classify the module as data plane first (add its path to \
         `DATA_PLANE_MODULE_PREFIXES` in `sentry_filter.rs` and update \
         `sentry_filter_r5_pins_tests`), then remove it from this guard:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn every_file_of_the_semantic_contract_is_guarded() {
    let dir = path(GUARDED_DIR);
    let entries = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{GUARDED_DIR} is missing ({e}); repoint this guard"));
    for entry in entries {
        let name = entry.expect("a directory entry").file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".rs") {
            continue;
        }
        let rel = format!("{GUARDED_DIR}/{name}");
        assert!(
            GUARDED.contains(&rel.as_str()),
            "{rel} is not in this guard's list: add it, so a logging call there is caught"
        );
    }
}

/// The scanner itself: each spelling is caught, a comment is not.
#[test]
fn the_scan_catches_every_spelling() {
    for src in [
        "tracing::warn!(\"x\");",
        "    tracing::event!(Level::INFO, \"x\");",
        "log::error!(\"x\");",
        "use tracing::warn;",
        "use log::info;",
        "warn!(\"x\");",
        "let _ = (debug!(\"x\"));",
        "if a { info!(\"x\") }",
    ] {
        assert!(!logging_sites(src).is_empty(), "missed: {src}");
    }
    for src in [
        "// tracing::warn!(\"x\")",
        "/// warn!(\"x\")",
        "let warned = 1;",
    ] {
        assert!(logging_sites(src).is_empty(), "false hit: {src}");
    }
}
