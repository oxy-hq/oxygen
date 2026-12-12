//! `ConfigManager` decides which source an artifact read uses. This keeps that
//! true.
//!
//! `compiled_reader` used to be the way every handler asked "is there a compiled
//! row for this?" and then decided what to do about the answer — nine call sites
//! spelling the same three-arm match, and two of them getting it wrong in a way
//! that reported a platform fault as the customer's configuration. The reads
//! moved onto `ConfigManager`, which matches on `Origin` once and returns a
//! typed error instead of an empty list.
//!
//! Nothing stops the next handler reaching past it. This does.
//!
//! Same shape as `workspace_path_escape_hatch.rs`: a source scan with an
//! allowlist where each entry carries its reason, and where a STALE entry fails
//! too — otherwise the list only grows and stops meaning anything.

use std::path::Path;

/// Files that may name `compiled_reader`, and why.
///
/// Two kinds only. Anything else belongs on `ConfigManager`.
///
///   1. **Resolving the request's `Origin`** — runs before a manager exists, and
///      needs the process role plus a `git` call for the default branch, neither
///      of which belongs in `crates/composition/config-loader`.
///   2. **No manager to have** — the compile worker checking a revision it just
///      wrote, and two decisions taken before there is anything to read from.
const ALLOWED: &[(&str, &str)] = &[
    // Since depth E10 the workspace runtime asks the `oxy_compile::CompiledRevisions`
    // port (`RuntimeHost::resolve_request_revision` and friends), which
    // `compiled_reader` implements, instead of naming this module. The port is
    // scanned too ([`mentions_compiled_reader`]), so the reasons below still
    // hold the door: each of these resolves an `Origin` with no manager.
    (
        // `oxy-workspace-runtime`'s since 2026-11-22 (W7), was
        // `src/server/api/middlewares/workspace_context.rs`.
        "../composition/workspace-runtime/src/request/workspace_context.rs",
        "Resolves the revision the whole request is pinned to, once, and stamps \
         it into `Origin`. This is the source of the answer every other read \
         uses.",
    ),
    (
        "../composition/workspace-runtime/src/driver_ctx.rs",
        "Builds a manager outside the HTTP path, so it resolves the revision the \
         same way the middleware does. (Was `src/server/router/recovery.rs` \
         until the driver's context builders went down into \
         `oxy-workspace-runtime`, 2026-11-23.)",
    ),
    (
        "../composition/config-loader/src/adapters/workspace/background.rs",
        "Same: the pre-aggregation cycle builds its manager on the worker fleet, \
         off the HTTP path. Without the resolved revision the builder reads the \
         worker's absent working copy and self-heal compiles every heartbeat. \
         (Was `src/server/preagg_workspace.rs` until it went down into \
         `oxy-workspace-runtime`, 2026-11-22, then \
         `../composition/workspace-runtime/src/preagg_workspace.rs` until it went into \
         `oxy`, depth G4a, 2026-11-30.)",
    ),
    (
        "../composition/workspace-runtime/src/custom_apps_gates.rs",
        "Same: builds the per-request project context for the public custom-app \
         router, which has no workspace middleware. (Was \
         `src/server/api/custom_apps_gates.rs` until it went down into \
         `oxy-workspace-runtime`, 2026-11-22.)",
    ),
    (
        "../composition/workspace-runtime/src/preview_ctx.rs",
        "Builds the workspace-preview platform's manager: reads the staging \
         revision's compiled config and hands it to the builder as a provided \
         config, because the builder's own load falls back to the working copy \
         (and to an EMPTY config) on a miss. Resolving the `Origin` — there is no \
         manager yet. (Was `src/agentic_wiring/preview_ctx.rs` until it went \
         down into `oxy-workspace-runtime`, 2026-11-22, W5.)",
    ),
    (
        "../composition/workspace-runtime/src/runtime_host.rs",
        "Carries the port and its `resolve_request_revision{,_for_workspace}` \
         shortcuts for the files above (depth E10). It resolves nothing for \
         itself.",
    ),
    (
        "../composition/compile-runtime/src/worker.rs",
        "Kind 2, through the compile runtime's own `CompiledConfigReader` port: \
         the health-schedule reconcile pins one revision for the pass and reads \
         that revision's compiled config (`reconcile_health_from_compiled`). \
         Listed since the scan learned the port's method names (depth E10); the \
         code predates it.",
    ),
    (
        "../composition/compile-runtime/src/lib.rs",
        "`compiled_revisions()` wires that port: it builds the \
         `oxy_compile::CompiledRevisions` `AppState` and every `RuntimeHost` \
         carry, over `compiled_reader`'s `AppCoreRevisions` (depth E10; \
         `../app-core/src/app_state.rs` until domain S2-f2c). It reads nothing \
         itself; the resolution behind it is kind 1.",
    ),
    (
        "../server/src/app_state.rs",
        "`AppState` (`oxy-server`'s since domain S1-6c, `oxy-surface-core`'s \
         before) carries the port. It carries the port and resolves nothing.",
    ),
    (
        "../custom-apps/api-serve/src/lib.rs",
        "`ServeState` carries the `oxy_compile::CompiledRevisions` port the \
         function placement asks through (`servability`, domain S2-f). It \
         carries the port and resolves nothing.",
    ),
    (
        "@ca/function_request.rs",
        "The function `Runtime` carries the port into the `ServeState` it \
         builds (domain S2-f; out of `functions/function_runtime.rs` with \
         custom-apps split B5). It resolves nothing.",
    ),
    (
        "@ca/invocation_placement.rs",
        "Hands the port to `servability`, the placement decision listed below \
         (domain S2-f). It resolves nothing itself.",
    ),
    (
        "../world-model/api/src/state.rs",
        "`WorldModelState` carries the port the Toast webhook pins its read \
         through (domain S2-f). It resolves nothing.",
    ),
    (
        "../workspace-health/api/src/executor.rs",
        "`HealthEvalTaskExecutor` carries the port `oxy-server` hands it into \
         the eval's config check (domain S2-f). It resolves nothing.",
    ),
    (
        "../workspace-health/api/src/lib.rs",
        "`LiveEvalPorts` carries the port to the `CompiledConfigReader` \
         adapter listed below (domain S2-f). It resolves nothing.",
    ),
    (
        "../world-model/api/src/toast_webhook.rs",
        "Same, on the public webhook router (`oxy-api-world-model`'s since \
         2026-11-15, was `src/server/api/webhooks/toast.rs`).",
    ),
    (
        "../slack/api/src/workspace.rs",
        "Same, off the HTTP path entirely. Since domain S2-f2b it asks the \
         port its caller hands it instead of naming `compiled_reader`.",
    ),
    (
        "../slack/api/src/events/execution.rs",
        "Declares the port on `SlackRunHost`, the host every Slack read and run \
         carries to `workspace.rs` (domain S2-f2b). It resolves nothing.",
    ),
    (
        "../slack/api/src/webhooks/state.rs",
        "Declares the port on the webhooks' router state, which `oxy-server` \
         wires and `run_host` copies onto `SlackRunHost` (domain S2-f2b). It \
         resolves nothing.",
    ),
    (
        "../composition/workspace-runtime/src/scan_source.rs",
        "Doc comment only — explains where branch semantics come from. If this \
         ever becomes a call, it is a bug: the caller has a manager. (Was \
         `src/server/api/semantic.rs` until the scan resolution moved down, \
         2026-11-16, then `src/agentic_wiring/scan_source.rs` until it went \
         into `oxy-workspace-runtime`, 2026-11-22.)",
    ),
    (
        // `oxy-server`'s since depth E3 (2026-11-29), `oxy-workspace-runtime`'s before.
        "../server/src/compile_dispatcher.rs",
        "The compile worker's `CompiledConfigReader` adapter. The worker \
         reconciles the health and pre-aggregation schedule rows from the \
         compiled config right after its own promote, and `oxy-server`'s \
         periodic driver does the same off the HTTP path; neither has a \
         manager. (The worker, `../composition/compile-runtime/src/worker.rs`, named \
         `compiled_reader` itself until it took these reads through \
         `oxy_compile_runtime::ports`, depth stage C, 2026-11-27.)",
    ),
    (
        "../workspace-health/api/src/compiled_config.rs",
        "Workspace health's `CompiledConfigReader` adapter. The smoke config \
         resolution reads the compiled config BEFORE building a workspace \
         context, deliberately — a promoted revision with no `smoke_test` block \
         is authoritative, and building a context to re-learn that on every \
         eval pass is the cost this avoids. (Was \
         `../workspace-health/core/src/smoke/config.rs` until that read went \
         through `oxy_workspace_health::ports`, depth D5 prep, 2026-11-28.)",
    ),
    (
        "@ca/custom_apps_functions/preflight.rs",
        "Runs inside `oxy migrate`, before any server or manager exists, and takes \
         the `databases` key from the compiled config of every workspace that has \
         a live custom app — the promoted revision the serve fleet reads. Building \
         a workspace context per workspace in a deploy hook to learn a list of \
         names is the cost this avoids.",
    ),
    (
        "@ca/core/nonproduction_destinations/mod.rs",
        "Publish checks a build's `nonProduction.destinations` against the \
         `databases` key of the promoted revision's compiled config; publish \
         has no manager, and building one would read the node's working copy. \
         The host re-checks every staging write against its manager's config. \
         Since domain S2-f2a it reads through `oxy_custom_apps::publisher::\
         CompiledWorkspaceConfig`, which the publish and the sandbox planes \
         carry on the `Publisher`.",
    ),
    (
        "../server/src/custom_apps_seams.rs",
        "The `CompiledWorkspaceConfig` adapter over the port (domain S2-f2a), \
         the one read the nonProduction checks above make, and the preflight's \
         port handed to `oxy migrate`. It resolves for no request of its own.",
    ),
];

/// Every `.rs` under `oxy-surface-core` (where `compiled_reader` lived until
/// domain S2-f2c moved it into `oxy-compile-runtime`, walked below),
/// `oxy-custom-apps`, `oxy-api-custom-apps` (the custom-app
/// vertical lifted out of `src/server/api`) and `oxy-api-documents` and
/// `oxy-api-airway`, `oxy-api-notifications`, `oxy-api-slack`,
/// `oxy-api-operating-graph`, `oxy-api-metric-monitoring`,
/// `oxy-api-observability`, `oxy-api-automations`,
/// `oxy-api-workspace-config` and
/// `oxy-api-world-model` (with `oxy-world-model`, where the graph's cores
/// went down to), and workspace health's
/// two crates, extracted from oxy-app's
/// `src/server/api` and still served
/// by this binary, and the rest walked below — as
/// (`../<crate>/src/…` path, contents).
fn source_files() -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, label: &str, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, label, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
                && let Ok(body) = std::fs::read_to_string(&path)
            {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((format!("{label}{rel}"), body));
            }
        }
    }
    /// `../<name>/src`, labelled as the calls below label it. `name` may have
    /// several segments (`previews/core`, a crate in a domain folder). A root
    /// that is not there fails: `walk` skips an unreadable directory, so a name
    /// left behind by a crate move would otherwise scan nothing and pass.
    fn walk_src(name: &str, out: &mut Vec<(String, String)>) {
        let root = crate::guards_root().join(format!("../{name}/src"));
        assert!(
            root.is_dir(),
            "{} is not a directory: a crate moved and this walk was not updated",
            root.display()
        );
        walk(&root, &root, &format!("../{name}/src/"), out);
    }
    // oxy-app's own `src` was walked first, labelled `src/…`, until decompose
    // DEL deleted the crate (2026-11-25); every tree below is a sibling crate.
    let documents = crate::guards_root().join("../documents/api/src");
    let mut out = Vec::new();
    walk(&documents, &documents, "../documents/api/src/", &mut out);
    let app_core = crate::guards_root().join("../infrastructure/app-core/src");
    walk(
        &app_core,
        &app_core,
        "../infrastructure/app-core/src/",
        &mut out,
    );
    // The notifications domain, out of app-core in domain S2: still scanned. It
    // sits in a domain folder (`notifications/{contracts,core,api}`; `api` is
    // walked below); the flat `notifications/src` this walked had scanned
    // nothing since that move.
    for name in ["notifications/contracts", "notifications/core"] {
        walk_src(name, &mut out);
    }
    // The custom-app domain, its surface and the pieces cut out of that in
    // domain CA3 (the agent piece, then the promote checks).
    let custom_apps_from = out.len();
    for name in crate::custom_apps::crate_dirs() {
        walk_src(name, &mut out);
    }
    assert!(
        out.len() > custom_apps_from,
        "the custom-apps crates (crates/infrastructure/route-catalog/custom_apps_crates.rs) hold no source"
    );
    // A custom-apps file is labelled `@ca/<path in its crate's src>`, as the
    // `ALLOWED` pins are written, so a move between those crates keeps matching.
    // (A crate root, `lib.rs`, keeps its crate: the same name in every crate.)
    for (label, _) in &mut out[custom_apps_from..] {
        *label = crate::custom_apps::neutral(label);
    }
    let source_upload = crate::guards_root().join("../agentic/airway-api/src");
    walk(
        &source_upload,
        &source_upload,
        "../agentic/airway-api/src/",
        &mut out,
    );
    let notifications = crate::guards_root().join("../notifications/api/src");
    walk(
        &notifications,
        &notifications,
        "../notifications/api/src/",
        &mut out,
    );
    let slack = crate::guards_root().join("../slack/api/src");
    walk(&slack, &slack, "../slack/api/src/", &mut out);
    let operating_graph = crate::guards_root().join("../tenancy/api-operating-graph/src");
    walk(
        &operating_graph,
        &operating_graph,
        "../tenancy/api-operating-graph/src/",
        &mut out,
    );
    // `oxy-api-previews` (2026-11-14): the previews' upper half.
    let previews = crate::guards_root().join("../previews/api/src");
    walk(&previews, &previews, "../previews/api/src/", &mut out);
    // `oxy-api-metric-monitoring` (2026-11-15): the metric tree and the
    // anomaly inbox, whose scan reads `.monitor.yml` through the compile boundary.
    let metric_monitoring = crate::guards_root().join("../metric-monitoring/api/src");
    walk(
        &metric_monitoring,
        &metric_monitoring,
        "../metric-monitoring/api/src/",
        &mut out,
    );
    // `oxy-api-observability` (2026-11-15): the observability console, which
    // reads the ClickHouse product store.
    let observability = crate::guards_root().join("../observability/api/src");
    walk(
        &observability,
        &observability,
        "../observability/api/src/",
        &mut out,
    );
    // `oxy-api-automations` (2026-11-15): the compile-boundary automation
    // listing and the schedule CRUD.
    let automations = crate::guards_root().join("../agentic/automation-api/src");
    walk(
        &automations,
        &automations,
        "../agentic/automation-api/src/",
        &mut out,
    );
    // `oxy-api-workspace-config` (2026-11-15): the workspace's databases and
    // secrets, and (2026-11-21) the OAuth connects out of `src/integrations`,
    // walked above (under `src`) before the move.
    let workspace_config = crate::guards_root().join("../workspace-config/api/src");
    walk(
        &workspace_config,
        &workspace_config,
        "../workspace-config/api/src/",
        &mut out,
    );
    // `oxy-api-tenancy`: the org subdomain's status, the logo and the consent
    // switch moved there from `src/server/api` on 2026-11-16. The whole
    // crate, since none of it names `compiled_reader`.
    let tenancy = crate::guards_root().join("../tenancy/api/src");
    walk(&tenancy, &tenancy, "../tenancy/api/src/", &mut out);
    // `oxy-server`, the whole crate: the health probes and route discovery
    // (`core_routes`) moved UP there from `src/server/api` on 2026-11-16, and
    // the run drivers and the periodic tick (`drivers`) from `src/server/router`
    // on 2026-11-23 (decompose BL1). None of it names `compiled_reader`.
    let server = crate::guards_root().join("../server/src");
    walk(&server, &server, "../server/src/", &mut out);
    // `oxy-commands`, the whole crate: the drivers' loops and the seeds, out
    // of `oxy-server` in domain G-root-a (2026-12-01). None of it names
    // `compiled_reader`.
    let commands = crate::guards_root().join("../composition/commands/src");
    walk(
        &commands,
        &commands,
        "../composition/commands/src/",
        &mut out,
    );
    // `oxy-api-threads`: the conversation surface moved there from
    // `src/server/api` on 2026-11-16. The whole crate.
    let threads = crate::guards_root().join("../threads/api/src");
    walk(&threads, &threads, "../threads/api/src/", &mut out);
    // `oxy-api-workspaces`: the workspaces surface moved there from
    // `src/server/api` on 2026-11-16. The whole crate.
    let workspaces = crate::guards_root().join("../tenancy/api-workspaces/src");
    walk(
        &workspaces,
        &workspaces,
        "../tenancy/api-workspaces/src/",
        &mut out,
    );
    // `oxy-api-semantic`: the semantic surface moved there from
    // `src/server/api` on 2026-11-16. The whole crate.
    let semantic = crate::guards_root().join("../semantic-model/api/src");
    walk(&semantic, &semantic, "../semantic-model/api/src/", &mut out);
    let world_model = crate::guards_root().join("../world-model/api/src");
    walk(
        &world_model,
        &world_model,
        "../world-model/api/src/",
        &mut out,
    );
    let world_model_domain = crate::guards_root().join("../world-model/core/src");
    walk(
        &world_model_domain,
        &world_model_domain,
        "../world-model/core/src/",
        &mut out,
    );
    let health = crate::guards_root().join("../workspace-health/core/src");
    walk(&health, &health, "../workspace-health/core/src/", &mut out);
    // `oxy-usage-report` (2026-11-20): the usage report's domain half, out of
    // `src/server/api/admin/usage_report`, and the usage trio out of
    // `../app-core/src`, both walked above before the move.
    let usage_report = crate::guards_root().join("../billing/core/src");
    walk(
        &usage_report,
        &usage_report,
        "../billing/core/src/",
        &mut out,
    );
    // `oxy-api-billing` (admin split PR 8b): the usage report's surface, out
    // of `src/server/api/admin/usage_report`, walked above before the move.
    let billing = crate::guards_root().join("../billing/api/src");
    walk(&billing, &billing, "../billing/api/src/", &mut out);
    // `oxy-preagg` (2026-11-20): the pre-aggregation runtime's domain half,
    // out of `src/server/preagg_{freshness,generation,rebuild,retract}`, and
    // the post-promote nudge (`src/server/preagg_promote.rs`) the same day,
    // walked above before the moves.
    let preagg = crate::guards_root().join("../semantic-model/core/src");
    walk(&preagg, &preagg, "../semantic-model/core/src/", &mut out);
    // `oxy-workspace-runtime` (2026-11-21): the agentic wiring's leaves, out
    // of `src/agentic_wiring`, and `src/server/{runtime_artifact,
    // api/typed_stream}.rs`, all walked above before the move; then (W1b,
    // 2026-11-22) `project_ctx`'s connector half, `sql_exec`, `sql_http` and
    // `src/server/preagg_workspace.rs`.
    let runtime = crate::guards_root().join("../composition/workspace-runtime/src");
    walk(
        &runtime,
        &runtime,
        "../composition/workspace-runtime/src/",
        &mut out,
    );
    // `oxy` (depth G4a, 2026-11-30): the background workspace manager, out of
    // `../composition/workspace-runtime/src/preagg_workspace.rs`, walked above before the
    // move. The whole crate, so nothing else in it starts resolving an
    // `Origin` unseen.
    walk_src("composition/config-loader", &mut out);
    // `oxy-compile-runtime` (2026-11-21): the compile boundary's runtime
    // leaves, out of `src/server/compile_{git,oltp,config_gate,maintenance}`,
    // walked above before the move.
    let compile_runtime = crate::guards_root().join("../composition/compile-runtime/src");
    walk(
        &compile_runtime,
        &compile_runtime,
        "../composition/compile-runtime/src/",
        &mut out,
    );
    // `oxy-previews` (2026-11-22): workspace previews' rows, out of
    // `src/server/previews` and `src/server/api/projects/automation_run/
    // preview_settle.rs`, walked above before the move.
    walk_src("previews/core", &mut out);
    // `oxy-feature-flags` (2026-11-20): the feature-flag runtime's domain
    // half, out of `src/server/feature_flags`, walked above before the move.
    walk_src("infrastructure/feature-flags", &mut out);
    // `oxy-metric-monitoring` (2026-11-21): insights delivery's enqueue, out
    // of `src/server/anomaly_notify`, walked above before the move. (Its
    // executor went to `../metric-monitoring/api/src`, walked above too.)
    let monitoring = crate::guards_root().join("../metric-monitoring/core/src");
    walk(
        &monitoring,
        &monitoring,
        "../metric-monitoring/core/src/",
        &mut out,
    );
    // `oxy-api-eval` (2026-11-20): `oxy test`, its event handler, the
    // reporters and the engine, out of `src/cli/commands/test.rs`,
    // `src/server/service/eval.rs` and `src/integrations/eval/`, all walked
    // above before the move.
    walk_src("agentic/analytics-api", &mut out);
    // `oxy-api-admin` (2026-11-21): the feature-flag routes, out of
    // `src/server/feature_flags/routes.rs`, walked above before the move,
    // with the rest of the staff console crate.
    walk_src("access/api", &mut out);
    let api_health = crate::guards_root().join("../workspace-health/api/src");
    walk(
        &api_health,
        &api_health,
        "../workspace-health/api/src/",
        &mut out,
    );
    out
}

/// Whether `body` reaches the revision resolution: the module itself, or since
/// depth E10 the `oxy_compile::CompiledRevisions` port it implements (its trait
/// name and its resolving methods, under any receiver: `RuntimeHost`'s
/// shortcuts, a `compiled_revisions()` value, a compile-runtime reader). Building
/// the port for `AppState` or a `RuntimeHost` resolves nothing and is not
/// matched.
fn mentions_compiled_reader(body: &str) -> bool {
    body.contains("compiled_reader::")
        || body.contains("CompiledRevisions")
        || body.contains(".resolve_request_revision(")
        || body.contains(".resolve_request_revision_for_workspace(")
        || body.contains(".resolve_workspace_config_at(")
        // The port's widening in domain S2-f.
        || body.contains(".resolve_workspace_config(")
        // The custom-app domain's own port over it (domain S2-f2a): its read,
        // not its name, which the publish and the sandbox planes only carry.
        || body.contains(".compiled_workspace_config(")
}

#[test]
fn nothing_new_reaches_past_config_manager() {
    let offenders: Vec<String> = source_files()
        .into_iter()
        .filter(|(rel, body)| {
            rel != "../composition/compile-runtime/src/compiled_reader.rs"
                && mentions_compiled_reader(body)
                && !ALLOWED.iter().any(|(f, _)| f == rel)
        })
        .map(|(rel, _)| rel)
        .collect();

    assert!(
        offenders.is_empty(),
        "these files name `compiled_reader` and are not on the list:\n  {}\n\n\
         Reading an artifact through `compiled_reader` means deciding \
         compiled-vs-disk at the call site, which is what `ConfigManager` is \
         for. Before adding an entry:\n\
         \x20 1. Does `ConfigManager` already answer this? `list_apps`, \
         `resolve_app`, `list_automations`, `automation_definition`, \
         `monitor_config`, `semantics_scan` and friends cover every artifact \
         kind, and each owns BOTH arms — there is no `compiled_*` left to \
         call.\n\
         \x20 2. Do you have a manager? If the caller has a `WorkspaceManager`, \
         use it — the middleware already pinned its revision.\n\
         \x20 3. If you genuinely have no manager (you are resolving the \
         `Origin`, or checking a revision you just wrote), add the file WITH the \
         reason.",
        offenders.join("\n  ")
    );
}

/// Without this the allowlist only ever grows. A stale entry is worse than a
/// missing one: it reads as "this file needs the escape hatch" long after it
/// stopped needing it, and the next person copies it.
#[test]
fn the_list_has_no_stale_entries() {
    let files = source_files();
    // One label per file: a custom-apps pin that two crates both satisfy
    // (`usage/mod.rs` is in two today) would exempt both.
    for (f, _) in ALLOWED {
        let n = files.iter().filter(|(rel, _)| rel == f).count();
        assert!(
            n <= 1,
            "{f} is on the list but labels {n} files: a custom-apps pin must name one file"
        );
    }
    let stale: Vec<&str> = ALLOWED
        .iter()
        .map(|(f, _)| *f)
        .filter(|f| {
            !files
                .iter()
                .any(|(rel, body)| rel == f && mentions_compiled_reader(body))
        })
        .collect();

    assert!(
        stale.is_empty(),
        "these are on the list but no longer name `compiled_reader` — remove \
         them:\n  {}",
        stale.join("\n  ")
    );
}

/// The counter-guard: if someone "fixes" the test above by deleting the module,
/// this fails. `compiled_reader` still owns the one question `ConfigManager`
/// cannot answer — which revision this request reads — and that has to keep
/// living somewhere the process role and `git` are reachable.
#[test]
fn the_origin_resolver_still_exists() {
    let path = crate::guards_root().join("../composition/compile-runtime/src/compiled_reader.rs");
    let body =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    for expected in ["pub async fn resolve_request_revision"] {
        assert!(
            body.contains(expected),
            "`{expected}` should still live in `compiled_reader` — resolving the \
             request's revision needs the process role and a `git` call for the \
             default branch, so it cannot move into `crates/composition/config-loader` with the \
             queries."
        );
    }
}

/// The other half of the counter-guard: the pin the resolver's answer is
/// scoped under. It moved to the kernel in depth E10 (it needs neither the
/// process role nor `git`, only a task-local), and must still exist there.
#[test]
fn the_revision_pin_scope_still_exists() {
    let path = crate::guards_root().join("../kernel/shared/src/pin_scope.rs");
    let body =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert!(
        body.contains("pub async fn with_pinned_revision"),
        "`with_pinned_revision` should still live in `oxy_shared::pin_scope`: \
         every compile-boundary reader in a request trusts the pin it sets"
    );
}

/// The servability check's validity cache is one instance, in
/// `oxy_compile::servability` (since depth G0b; the `oxy_config_loader::config::servability`
/// wrappers over it are gone), and the resolver here reads it through
/// `revision_config_loads`, over `oxy_config`'s `Config` (since depth G4c,
/// when `oxy-surface-core` stopped depending on `oxy`). A second memo in `compiled_reader` would let the
/// promoted-revision pin and the preview pin disagree about one revision.
#[test]
fn the_resolver_shares_the_one_validity_cache() {
    let path = crate::guards_root().join("../composition/compile-runtime/src/compiled_reader.rs");
    let body =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert!(
        body.contains(
            "oxy_compile::servability::revision_config_loads::<oxy_config::model::Config>"
        ),
        "`compiled_reader` should take `revision_config_loads` from \
         `oxy_compile::servability`, over `oxy_config`'s `Config`: the one \
         validity cache, keyed by the config type"
    );
    assert!(
        !body.contains("fn config_validity_cache")
            && !body.contains("OnceLock<Mutex<HashMap<Uuid, bool>>>"),
        "`compiled_reader` must not keep its own validity cache: the one instance \
         lives in `oxy_compile::servability`"
    );
    let home = crate::guards_root().join("../infrastructure/oxy-compile/src/servability.rs");
    let home =
        std::fs::read_to_string(&home).unwrap_or_else(|e| panic!("read {}: {e}", home.display()));
    assert_eq!(
        home.matches("fn config_validity_cache").count(),
        1,
        "exactly one validity cache, in `oxy_compile::servability`"
    );
    // The pin rule left the walk above with it (`crates/composition/config-loader` is walked since
    // depth G4a, but `oxy-compile` is not), so the moved file is checked here. `oxy`
    // sits below `oxy-surface-core` and cannot call `compiled_reader`; this keeps
    // a re-export or a doc from naming it without a reason either.
    assert!(
        !mentions_compiled_reader(&home),
        "`oxy_compile::servability` should not name `compiled_reader`: it was \
         `../app-core/src/revision_pin.rs`, whose allowlist entry went with the move"
    );
    // The pod servability rule (`servability()`, a custom-app function's
    // placement, taken before there is a manager) left the walk the same way
    // in domain S2-f3, out of `../app-core/src/pods/servability.rs`, whose
    // allowlist entry went with it. Its one revision read is the placement
    // question through the port; a second would be a read past `ConfigManager`.
    let pods = crate::guards_root().join("../infrastructure/oxy-compile/src/pod_servability.rs");
    let pods =
        std::fs::read_to_string(&pods).unwrap_or_else(|e| panic!("read {}: {e}", pods.display()));
    assert_eq!(
        pods.matches(".resolve_request_revision(").count(),
        1,
        "`oxy_compile::pod_servability` reads one revision, `servability()`'s, \
         through the `CompiledRevisions` port"
    );
    assert!(
        !pods.contains("compiled_reader::")
            && !pods.contains(".resolve_workspace_config")
            && !pods.contains(".resolve_request_revision_for_workspace("),
        "`oxy_compile::pod_servability` should read nothing past its placement question"
    );
}
