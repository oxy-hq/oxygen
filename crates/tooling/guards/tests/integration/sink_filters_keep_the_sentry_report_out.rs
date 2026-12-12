//! Every `tracing` sink but Sentry is built with the `OxyError` Sentry report
//! switched off.
//!
//! `oxy_shared::errors` files an `OxyError` as a Sentry issue through a
//! `tracing` event on its own target (`SENTRY_REPORT_TARGET`). That event
//! carries what only a Sentry issue's extras ever held: a tool call's `param`,
//! which can quote tenant data. Sentry's layer makes it an issue and nothing
//! else; every other sink (stderr, the log file, JSON, OTLP traces and logs, the
//! product observability store) must switch it off, or the value lands there.
//! A filter is opt-in per sink, so a sink added without it fails open. This scan
//! makes it fail closed.
//!
//! **The rule.** Every production line that builds a filter or a sink, a
//! [`NEEDLES`] hit, must either go through the report filter on that line (a
//! [`MARKERS`] hit: `oxy_telemetry::sink_filter`, the one constructor, or
//! `without_sentry_report` / `SENTRY_REPORT_OFF`), or sit in a function named in
//! [`ALLOWED`], each with the reason it is safe and the test that holds it.
//!
//! **Fixing a failure.** Build the sink's filter with
//! `oxy_telemetry::sink_filter(directives)` instead of `EnvFilter::new`. Where
//! that cannot work (a crate below `oxy-telemetry`, a layer filtered by its
//! caller), add an `ALLOWED` entry whose reason names the test that proves the
//! report stays out.
//!
//! Out of scope, as in `handler_spawns`: test files and `#[cfg(test)] mod … { … }`
//! blocks (cut on rustfmt's column-0 `}`), and comment lines. A test's own
//! subscriber is not a sink.

use std::fs;
use std::path::{Path, PathBuf};

/// What builds a filter or a sink.
const NEEDLES: &[&str] = &[
    "EnvFilter::new(",
    "EnvFilter::try_new(",
    "EnvFilter::builder(",
    "EnvFilter::from_default_env(",
    "EnvFilter::try_from_default_env(",
    "EnvFilter::from_env(",
    "EnvFilter::try_from_env(",
    "tracing_subscriber::registry()",
    "tracing_subscriber::Registry::default()",
    "tracing_subscriber::fmt()",
    "fmt::Subscriber::builder(",
    "set_global_default(",
    "fmt::layer()",
    "json_format::layer(",
    "OpenTelemetryTracingBridge::new(",
    "tracing_opentelemetry::layer()",
];

/// A line that goes through the report filter.
const MARKERS: &[&str] = &[
    "oxy_telemetry::sink_filter(",
    "without_sentry_report(",
    "SENTRY_REPORT_OFF",
];

/// `oxy-telemetry` calls its own constructor as `crate::sink_filter(`; that
/// spelling counts only there, where `crate` is that crate.
const TELEMETRY_SRC: &str = "infrastructure/telemetry/src/";
const TELEMETRY_MARKER: &str = "crate::sink_filter(";

/// `(file under crates/, enclosing fn, why every sink it builds keeps the report out)`.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "server/src/logging.rs",
        "init",
        "the process subscriber: every stderr, file and JSON layer is `.with_filter(make_filter())`, \
         and `make_filter` is `oxy_telemetry::sink_filter`; the OTLP layers come from `otel::layers`; \
         the Sentry layer is the one sink that must see the report",
    ),
    (
        "infrastructure/telemetry/src/json_format.rs",
        "layer",
        "returns the JSON layer unfiltered; its caller filters it, and `json_format::layer(` is itself \
         a needle, so a new caller is a new site",
    ),
    (
        "infrastructure/telemetry/src/otel.rs",
        "trace_layer",
        "filtered by `crate::sink_filter(&config.filter)` two lines below, \
         `.and`-ed with the failures-only filter",
    ),
    (
        "infrastructure/observability/src/telemetry.rs",
        "console_filter",
        "below `oxy-telemetry`, so it cannot call `sink_filter`; its only caller, `build_env_filter`, \
         appends `SENTRY_REPORT_OFF` to what it returns",
    ),
    (
        "infrastructure/observability/src/telemetry.rs",
        "observability_filter_for",
        "appends `SENTRY_REPORT_OFF` before either return; pinned by \
         `the_sentry_report_never_reaches_the_product_store`",
    ),
    (
        "infrastructure/observability/src/telemetry.rs",
        "init_observability",
        "its fmt layer is `.with_filter(build_env_filter())` and its store layer \
         `.with_filter(build_observability_filter())`, both carrying `SENTRY_REPORT_OFF`",
    ),
    (
        "infrastructure/observability/src/telemetry.rs",
        "init_stdout",
        "`build_env_filter()` is the subscriber-wide filter, so its fmt layer sees nothing it drops",
    ),
];

/// Files that compile only under `cfg(test)` without saying so in their name:
/// each is declared `#[cfg(test)] mod x;` by its parent.
const TEST_ONLY_FILES: &[&str] = &["agentic/llm/src/engine/tests_ids.rs"];

/// One line that builds a sink without the report filter.
#[derive(Debug, PartialEq)]
struct Unfiltered {
    file: String,
    line: usize,
    function: Option<String>,
    text: String,
    /// The statement the line starts: it and the lines after it up to the one
    /// ending it with `;`, so a rustfmt-wrapped `.with_filter(…)` still counts.
    statement: String,
}

/// How far a statement is followed looking for its `;`.
const STATEMENT_LINES: usize = 12;

/// The `crates/` root, found by walking up to `Cargo.lock` ([`crate::crates_root`]).
fn crates_root() -> &'static Path {
    static ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(crate::crates_root);
    &ROOT
}

/// Every `*.rs` under `dir`, recursively, skipping build output.
fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != "node_modules" {
                rust_sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn rel_of(path: &Path) -> String {
    path.strip_prefix(crates_root())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// A production source: under some crate's `src/`, and not a test file.
fn is_production_source(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((name, dirs)) = parts.split_last() else {
        return false;
    };
    if !dirs.contains(&"src") || dirs.contains(&"tests") {
        return false;
    }
    let stem = name.trim_end_matches(".rs");
    !(stem == "tests" || stem.ends_with("_tests") || TEST_ONLY_FILES.contains(&rel))
}

/// `source` with every `#[cfg(test)] mod … { … }` block and every comment line
/// blanked, so line numbers still point at the file. As `handler_spawns`.
fn production_lines(source: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        if line == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'))
        {
            out.push("");
            for inner in lines.by_ref() {
                out.push("");
                if inner == "}" {
                    break;
                }
            }
            continue;
        }
        out.push(if line.trim_start().starts_with("//") {
            ""
        } else {
            line
        });
    }
    out
}

/// The name after the last `fn ` on `line`, if it declares one.
fn declared_fn(line: &str) -> Option<&str> {
    let at = line.rfind("fn ")?;
    if at > 0 && !line[..at].ends_with([' ', '(', '\t']) {
        return None;
    }
    let rest = &line[at + 3..];
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    (end > 0).then_some(&rest[..end])
}

fn is_marked(rel: &str, line: &str) -> bool {
    MARKERS.iter().any(|m| line.contains(m))
        || (rel.starts_with(TELEMETRY_SRC) && line.contains(TELEMETRY_MARKER))
}

fn is_allowed(rel: &str, function: Option<&str>) -> bool {
    function.is_some_and(|f| {
        ALLOWED
            .iter()
            .any(|(file, func, _)| *file == rel && *func == f)
    })
}

/// Every sink-building line in `source` (the file `rel`), each with the
/// function it sits in. Unfiltered or not is decided by [`unfiltered`].
fn sites(rel: &str, source: &str) -> Vec<Unfiltered> {
    let lines = production_lines(source);
    let mut out = Vec::new();
    let mut function = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(name) = declared_fn(line) {
            function = Some(name.to_string());
        }
        if NEEDLES.iter().any(|n| line.contains(n)) {
            out.push(Unfiltered {
                file: rel.to_string(),
                line: i + 1,
                function: function.clone(),
                text: line.trim().to_string(),
                statement: statement_from(&lines[i..]),
            });
        }
    }
    out
}

/// `lines[0]` and what follows it, through the first line holding a `;`.
fn statement_from(lines: &[&str]) -> String {
    let mut out = String::new();
    for line in lines.iter().take(STATEMENT_LINES) {
        out.push_str(line.trim());
        if line.contains(';') {
            break;
        }
    }
    out
}

/// The sites in `source` that neither go through the report filter in their
/// statement nor sit in an [`ALLOWED`] function.
fn unfiltered(rel: &str, source: &str) -> Vec<Unfiltered> {
    sites(rel, source)
        .into_iter()
        .filter(|site| {
            !is_marked(rel, &site.statement) && !is_allowed(rel, site.function.as_deref())
        })
        .collect()
}

/// Every production source under `crates/`, as `(rel, text)`.
fn production_sources() -> Vec<(String, String)> {
    let mut files = Vec::new();
    rust_sources(crates_root(), &mut files);
    let mut out: Vec<(String, String)> = files
        .iter()
        .map(|path| (rel_of(path), path))
        .filter(|(rel, _)| is_production_source(rel))
        .filter_map(|(rel, path)| fs::read_to_string(path).ok().map(|text| (rel, text)))
        .collect();
    out.sort();
    out
}

#[test]
fn sink_filters_keep_the_sentry_report_out() {
    let sources = production_sources();
    assert!(
        sources
            .iter()
            .any(|(rel, _)| rel == "server/src/logging.rs"),
        "the scan no longer reaches crates/server/src/logging.rs; it would pass by reading nothing"
    );
    let found: Vec<String> = sources
        .iter()
        .flat_map(|(rel, text)| unfiltered(rel, text))
        .map(|site| {
            format!(
                "{}:{} (fn {}): {}",
                site.file,
                site.line,
                site.function.as_deref().unwrap_or("?"),
                site.text
            )
        })
        .collect();
    assert!(
        found.is_empty(),
        "these lines build a `tracing` filter or sink without switching off the `OxyError` Sentry \
         report, which carries a tool call's `param`. Build the filter with \
         `oxy_telemetry::sink_filter(directives)`; if that cannot work, add an `ALLOWED` entry in \
         crates/tooling/guards/tests/integration/sink_filters_keep_the_sentry_report_out.rs naming the test \
         that keeps the report out:\n{}",
        found.join("\n")
    );
}

/// An entry nothing under it still needs is an open door for whatever is
/// written in that function next. Every entry must still cover a site.
#[test]
fn every_sink_allowlist_entry_still_covers_a_site() {
    let sources = production_sources();
    let stale: Vec<_> = ALLOWED
        .iter()
        .filter(|(file, func, _)| {
            !sources.iter().any(|(rel, text)| {
                rel == file
                    && sites(rel, text)
                        .iter()
                        .any(|site| site.function.as_deref() == Some(*func))
            })
        })
        .map(|(file, func, _)| format!("{file}::{func}"))
        .collect();
    assert!(
        stale.is_empty(),
        "these ALLOWED entries no longer cover a sink; remove them: {stale:?}"
    );
}

/// The scan itself, on fixtures: a new unfiltered sink fails it, and only the
/// two ways out pass.
#[test]
fn the_sink_scan_catches_a_new_unfiltered_sink() {
    let new_sink = "fn boot() {\n    tracing_subscriber::registry()\n        \
                    .with(fmt::layer().with_filter(EnvFilter::new(&level)))\n        .init();\n}\n";
    let found = unfiltered("newcrate/src/boot.rs", new_sink);
    assert_eq!(
        found.iter().map(|site| site.line).collect::<Vec<_>>(),
        [2, 3],
        "{found:#?}"
    );
    assert_eq!(found[0].function.as_deref(), Some("boot"));

    // Through the constructor, or the directive, on the same line: clean.
    let filtered = "pub(crate) fn boot() {\n    let f = oxy_telemetry::sink_filter(&level);\n    \
                    let g = EnvFilter::new(&level).add_directive(SENTRY_REPORT_OFF.parse().unwrap());\n}\n";
    assert!(unfiltered("newcrate/src/boot.rs", filtered).is_empty());

    // A statement rustfmt wrapped still counts as one: the filter on the next
    // line covers the sink on this one, up to the `;`.
    let wrapped = "fn layers() {\n    let layer = OpenTelemetryTracingBridge::new(&provider)\n        \
                   .with_filter(oxy_telemetry::sink_filter(&d));\n    let bare = fmt::layer();\n}\n";
    let found = unfiltered("newcrate/src/otel.rs", wrapped);
    assert_eq!(
        found.iter().map(|site| site.line).collect::<Vec<_>>(),
        [4],
        "{found:#?}"
    );

    // `crate::sink_filter` is the constructor only inside oxy-telemetry.
    let elsewhere = "fn boot() {\n    let l = OpenTelemetryTracingBridge::new(&p).with_filter(crate::sink_filter(&d));\n}\n";
    assert!(unfiltered("infrastructure/telemetry/src/otel.rs", elsewhere).is_empty());
    assert_eq!(unfiltered("newcrate/src/otel.rs", elsewhere).len(), 1);

    // An ALLOWED function is exempt in its own file only.
    let init = "pub fn init() {\n    tracing_subscriber::registry().init();\n}\n";
    assert!(unfiltered("server/src/logging.rs", init).is_empty());
    assert_eq!(unfiltered("server/src/other.rs", init).len(), 1);

    // A test module and a comment are not sinks.
    let tests = "// tracing_subscriber::registry()\n#[cfg(test)]\nmod tests {\n    fn t() {\n        \
                 tracing_subscriber::registry();\n    }\n}\n";
    assert!(unfiltered("newcrate/src/boot.rs", tests).is_empty());

    // `filter_fn(` is not a declaration; the enclosing fn stays `trace_layer`.
    let otel = "fn trace_layer() {\n    let layer = tracing_opentelemetry::layer();\n    \
                let f = filter_fn(|m| m.is_span());\n}\n";
    assert!(unfiltered("infrastructure/telemetry/src/otel.rs", otel).is_empty());
}

#[test]
fn only_production_sources_are_scanned() {
    assert!(is_production_source("server/src/logging.rs"));
    assert!(is_production_source("agentic/llm/src/engine/trace.rs"));
    assert!(!is_production_source(
        "infrastructure/telemetry/src/sentry_config_oxy_error_tests.rs"
    ));
    assert!(!is_production_source("agentic/llm/src/engine/tests_ids.rs"));
    assert!(!is_production_source(
        "custom-apps/api/tests/integration/main.rs"
    ));
    assert!(!is_production_source("server/build.rs"));
}
