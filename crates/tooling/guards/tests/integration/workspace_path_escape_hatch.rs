//! `workspace_path()` is where a controlled manager becomes a raw `&Path`.
//!
//! Everything else in this design states its requirement in a type.
//! `ConfigManager<ReadOnly>` has no disk methods; `try_resolve_file` fails
//! with a reason; `require_root` refuses an absent root. All of it stops at the
//! moment a handler calls `workspace_path()`: it hands back a plain path, and
//! from there the handler can `std::fs` anything it likes with nothing watching.
//!
//! That is the fragmentation this branch set out to remove, and it is not
//! removed — it is *bounded*. The list below is the whole of it. It exists so
//! that:
//!
//! * a NEW handler reaching for a raw path fails CI instead of relying on a
//!   reviewer noticing, and
//! * the count is a number that can only go down.
//!
//! Sibling guard: `workspace_path_backdoor.rs` covers the *other* way in — the
//! free resolvers that produce a path before any manager exists. Between them,
//! every route to a workspace path is either typed or listed.
//!
//! **Adding an entry is a decision, not a formality.** Before you do, check
//! whether the read has a compiled artifact (`compiled_reader`), whether the
//! write belongs on the ide (`role_manifest`), and whether the path is a
//! *workspace* file at all — runtime artifacts (charts, results, caches) go
//! through `runtime_state_dir()` and S3, and are not this list's business.

use std::collections::BTreeMap;

/// Files permitted to take a raw workspace path out of a manager, and why.
///
/// The count is the point. Each entry is a place the type system stops being
/// able to help, so each needs a reason a reviewer can disagree with.
const ALLOWED: &[(&str, &str)] = &[
    (
        // `oxy-workspace-runtime`'s since 2026-11-22 (W4), was
        // `src/agentic_wiring/project_ctx/context_root.rs`.
        "../composition/workspace-runtime/src/project_ctx/context_root.rs",
        "an agent run's context root on `Origin::Disk` (a draft branch in the \
         IDE, the CLI), or when a compiled revision holds no context. A \
         compiled origin materialises its rows instead, on every role.",
    ),
    (
        // Likewise (was `src/agentic_wiring/project_ctx/monitor_scan.rs`).
        "../composition/workspace-runtime/src/project_ctx/monitor_scan.rs",
        "BACKLOG. Same shape as `oxy-api-metric-monitoring`'s \
         `metric_anomalies/scan.rs`: `.monitor.yml` is \
         compiled and materialised first; the working copy is the fallback \
         when no revision holds one, and it errors where there is none.",
    ),
    (
        // Domain S7-3b(v), F8 iii: the sync-cache reader, out of `oxy_config_loader::semantic`
        // (where `ConfigManager::database_semantic_path()` made the same escape
        // unscanned).
        "../workspace-config/api/src/semantic_cache.rs",
        "the `.databases/` sync cache `oxyc sync` writes into the working copy, \
         which no compiled artifact carries. Reached only through \
         `DiskProbe::working_copy()`, so only on a process that owns its files; \
         elsewhere the database listing answers \"could not look\".",
    ),
];

fn server_files() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if let Ok(body) = std::fs::read_to_string(&path) {
                    out.push((rel, body));
                }
            }
        }
    }
    let manifest = crate::guards_root();
    let mut out = Vec::new();
    // oxy-app's `src/server` and `src/agentic_wiring` were walked first until
    // decompose DEL deleted the crate (2026-11-25). The agent-run host they
    // held is `oxy-workspace-runtime`'s, walked below. `src/integrations` was
    // walked too (Slack once ran an agent from a working-copy path on fleet
    // pods) until its last code, the OAuth connects, left for
    // `oxy-api-workspace-config` on 2026-11-21; that crate is walked below.
    // Extracted from `src/server/api/documents`; still a request path of this
    // server, so still in scope. Labelled `../documents/api/src/…`.
    walk(&manifest.join("../documents/api/src"), &manifest, &mut out);
    // Likewise `src/server/api/source_upload.rs`.
    walk(
        &manifest.join("../agentic/airway-api/src"),
        &manifest,
        &mut out,
    );
    walk(
        &manifest.join("../notifications/api/src"),
        &manifest,
        &mut out,
    );
    // The metric tree and the anomaly inbox (2026-11-15), served by this binary.
    walk(
        &manifest.join("../metric-monitoring/api/src"),
        &manifest,
        &mut out,
    );
    // The observability console (2026-11-15), served by this binary.
    walk(
        &manifest.join("../observability/api/src"),
        &manifest,
        &mut out,
    );
    // The world-model app, served by this binary: the camera list and the
    // weather (2026-11-15, was `src/server/api/video.rs`) and what came before.
    walk(
        &manifest.join("../world-model/api/src"),
        &manifest,
        &mut out,
    );
    // The automation listing and the schedules (2026-11-15), served by this binary.
    walk(
        &manifest.join("../agentic/automation-api/src"),
        &manifest,
        &mut out,
    );
    // The workspace's databases and secrets (2026-11-15), and the OAuth
    // connects (2026-11-21, out of `src/integrations`), served by this binary.
    walk(
        &manifest.join("../workspace-config/api/src"),
        &manifest,
        &mut out,
    );
    // Moved out of `src/server/api/admin/workspace_health` and
    // `src/server/health_eval_executor.rs`.
    walk(
        &manifest.join("../workspace-health/core/src"),
        &manifest,
        &mut out,
    );
    walk(
        &manifest.join("../workspace-health/api/src"),
        &manifest,
        &mut out,
    );
    // The usage report's domain half (2026-11-20), out of
    // `src/server/api/admin/usage_report`.
    walk(&manifest.join("../billing/core/src"), &manifest, &mut out);
    // Its surface (admin split PR 8b): the routes, served by this binary, and
    // the weekly job, which runs in it through the global driver's loop.
    walk(&manifest.join("../billing/api/src"), &manifest, &mut out);
    // The pre-aggregation runtime's domain half (2026-11-20), out of
    // `src/server/preagg_{freshness,generation,rebuild,retract,promote}`; the
    // cycle and the compile worker run it in this binary.
    walk(
        &manifest.join("../semantic-model/core/src"),
        &manifest,
        &mut out,
    );
    // The workspace runtime (2026-11-21): the agentic wiring's leaves, out of
    // `src/agentic_wiring`, and `src/server/{runtime_artifact,api/typed_stream}`;
    // the agent-run host runs them in this binary.
    walk(
        &manifest.join("../composition/workspace-runtime/src"),
        &manifest,
        &mut out,
    );
    // The compile boundary's runtime leaves (2026-11-21), out of
    // `src/server/compile_{git,oltp,config_gate,maintenance}`; the compile
    // worker and the workspace middleware run them in this binary.
    walk(
        &manifest.join("../composition/compile-runtime/src"),
        &manifest,
        &mut out,
    );
    // Workspace previews' rows (2026-11-22), out of `src/server/previews` and
    // the custom-app preview settle; the middleware, the compile worker and
    // the global driver's sweep run them in this binary.
    walk(&manifest.join("../previews/core/src"), &manifest, &mut out);
    // The feature-flag runtime's domain half (2026-11-20), out of
    // `src/server/feature_flags`; every process here loads and reads it.
    walk(
        &manifest.join("../infrastructure/feature-flags/src"),
        &manifest,
        &mut out,
    );
    // Insights delivery's enqueue (2026-11-21), out of
    // `src/server/anomaly_notify`; both monitor scans call it in this binary.
    // (Its executor went to `../metric-monitoring/api/src`, walked above.)
    walk(
        &manifest.join("../metric-monitoring/core/src"),
        &manifest,
        &mut out,
    );
    // `oxy test`'s event handler, reporters and engine (2026-11-20), out of
    // `src/server/service/eval.rs` and `src/integrations/eval/`.
    walk(
        &manifest.join("../agentic/analytics-api/src"),
        &manifest,
        &mut out,
    );
    // `oxy-server`, the whole crate: the health probes and route discovery
    // (2026-11-16, its `core_routes`) and the run drivers and the periodic tick
    // (2026-11-23, decompose BL1, its `drivers`, out of `src/server/router`).
    // And `oxy-commands`, the whole crate: the global driver's loops and the
    // seeds, out of `oxy-server`'s `src` in domain G-root-a (2026-12-01).
    for crate_src in ["../server/src", "../composition/commands/src"] {
        walk(&manifest.join(crate_src), &manifest, &mut out);
    }
    // The conversation surface (2026-11-16), served by this binary from
    // `oxy-api-threads`.
    walk(&manifest.join("../threads/api/src"), &manifest, &mut out);
    // The workspaces surface (2026-11-16), served by this binary from
    // `oxy-api-workspaces`.
    walk(
        &manifest.join("../tenancy/api-workspaces/src"),
        &manifest,
        &mut out,
    );
    // The semantic surface (2026-11-16), served by this binary from
    // `oxy-api-semantic`.
    walk(
        &manifest.join("../semantic-model/api/src"),
        &manifest,
        &mut out,
    );
    // Three files `oxy-api-tenancy` took from `src/server/api` on 2026-11-16
    // (the org subdomain's status, the logo, the consent switch), by name: the
    // rest of that crate provisions and clones working copies on purpose. And
    // one `oxy-api-admin` took from `src/server` on 2026-11-21, by name too.
    for rel in [
        "../tenancy/api/src/org_subdomain.rs",
        "../tenancy/api/src/workspace_logo.rs",
        "../tenancy/api/src/partner_publish_consent.rs",
        // The feature-flag routes, `oxy-api-admin`'s since 2026-11-21 (out of
        // `src/server/feature_flags/routes.rs`).
        "../access/api/src/feature_flags.rs",
    ] {
        let body = std::fs::read_to_string(manifest.join(rel))
            .unwrap_or_else(|e| panic!("{rel} moved, and this guard lost it: {e}"));
        out.push((rel.to_string(), body));
    }
    out.retain(|(rel, _)| !is_test_file(rel));
    out
}

/// Test-only sources: a `tests/` directory, a `tests.rs` or `*_tests.rs`
/// module. A test asserting `workspace_path()` is `None` is not a use.
fn is_test_file(rel: &str) -> bool {
    let stem = rel
        .rsplit('/')
        .next()
        .unwrap_or(rel)
        .trim_end_matches(".rs");
    rel.split('/').any(|part| part == "tests") || stem == "tests" || stem.ends_with("_tests")
}

/// Every use of the escape hatch is on the list.
///
/// The failure message is the interesting part: it asks the three questions
/// that usually make the entry unnecessary, because the cheapest outcome here
/// is that the list does not grow.
#[test]
fn nothing_new_takes_a_raw_workspace_path() {
    let mut unlisted: Vec<String> = Vec::new();
    for (rel, body) in server_files() {
        if !body.contains(".workspace_path()") {
            continue;
        }
        if ALLOWED.iter().any(|(f, _)| *f == rel) {
            continue;
        }
        unlisted.push(rel);
    }
    unlisted.sort();
    assert!(
        unlisted.is_empty(),
        "these files call `workspace_path()` and are not on the list:\n  {}\n\n\
         `workspace_path()` turns a manager that states its requirements into a \
         bare `&Path`, after which nothing checks anything. Before adding an \
         entry, three questions:\n\
         \x20 1. Is there a compiled artifact? `compiled_reader` may already \
         serve this — read it at `config_manager.revision_id()`.\n\
         \x20 2. Is this a workspace FILE, or a runtime artifact? Charts, \
         results and caches belong to `runtime_state_dir()` + S3, not here.\n\
         \x20 3. If it genuinely needs the working copy, is the route IdeOnly?\n\n\
         If the answer to all three leaves you needing the path, add the file to \
         ALLOWED with the reason.",
        unlisted.join("\n  ")
    );
}

/// The list shrinks when a file stops needing the path.
///
/// Without this the allowlist only ever grows, and a stale entry silently
/// re-permits a file that had been cleaned up.
#[test]
fn the_list_has_no_stale_entries() {
    let files: BTreeMap<String, String> = server_files().into_iter().collect();
    let mut stale: Vec<&str> = Vec::new();
    for (rel, _) in ALLOWED {
        match files.get(*rel) {
            Some(body) if body.contains(".workspace_path()") => {}
            _ => stale.push(rel),
        }
    }
    assert!(
        stale.is_empty(),
        "these are on the list but no longer call `workspace_path()` — remove \
         them, so the count keeps meaning something:\n  {}",
        stale.join("\n  ")
    );
}

/// A ratchet on the count itself.
///
/// The per-file list catches a new FILE. It does not catch an existing file
/// growing three more call sites, which is how fragmentation actually returns.
/// Lower this number as the backlog clears; never raise it.
#[test]
fn the_escape_hatch_does_not_widen() {
    // 43 -> 44: `delete_workspace` now reaches its path through a manager
    // instead of the free resolver. That is a rise here and a fall on
    // `workspace_path_backdoor` (8 -> 7), and it is the trade worth making — an
    // escape-hatch use is visible to the type system, a backdoor use is not.
    // Raising this number needs a reason; this is it.
    // 45 -> 39: every artifact read moved the boundary/disk choice into
    // `ConfigManager`, so its callers no longer resolve a raw path. The one site
    // that still needed an absolute path (`automation_run`'s filesystem
    // fallback) goes through `resolve_file`, which checks containment.
    // 36 -> 30: the scan now covers `src/integrations` and `src/agentic_wiring`
    // (+5, all listed above) after Slack's run stopped joining its agent onto
    // the working copy (-1 there). `src/server` alone is 25.
    // 30 -> 5: step B of the Factory retirement (2026-11-14) removed the last
    // uses under `src/server` (the root extractor, the workspace delete, the
    // anomaly scan's fallback, the connection test); what is left is the agent
    // run's disk origin and the Builder bridges.
    // 5 -> 2: the Builder bridges were deleted with the builder crate (-3).
    // 3 since domain S7-3b(v): `semantic_cache.rs`'s use moved here from oxy,
    // where `database_semantic_path()` made it without being counted.
    const CEILING: usize = 3;
    let total: usize = server_files()
        .iter()
        .map(|(_, body)| body.matches(".workspace_path()").count())
        .sum();
    assert!(
        total <= CEILING,
        "`workspace_path()` is used {total} times in the scanned trees, over the \
         ceiling of {CEILING}. This is the measure of how much workspace access \
         still bypasses the type system. Lower the ceiling when you remove a \
         use; raising it needs a reason in the PR.",
    );
}
