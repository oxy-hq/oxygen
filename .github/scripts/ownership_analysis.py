#!/usr/bin/env python3
"""Ownership analysis for the team responsibility matrix.

Parses the full non-merge `main` history, attributes every file change to a
person (email-mapped), buckets by code area, and prints a Markdown report that
suggests a PRIMARY (highest file-touch share) and a BACKUP (next contributor)
for each area — plus bus-factor risks and newly-appeared hot areas.

Deterministic (stdlib + `git` only). The weekly `ownership-matrix-refresh`
workflow runs this and hands the report to Claude, which reconciles it with
feature ownership (from PRs) and rewrites `internal-docs/team-ownership-matrix.md`
and `.github/CODEOWNERS`.

Run locally:  python3 .github/scripts/ownership_analysis.py
Scope a window:  python3 .github/scripts/ownership_analysis.py --since 2026-01-01

KEEP IN SYNC when the team or layout changes:
  * PEOPLE  — add/remove engineers and their git emails + GitHub handles.
  * AREAS   — keep aligned with the rules in .github/CODEOWNERS.
"""
from __future__ import annotations
import argparse, re, subprocess, sys
from collections import Counter, defaultdict

# ── Team roster ──────────────────────────────────────────────────────────────
# person -> {"handle": "@gh", "emails": [...]}  (emails span company renames)
PEOPLE = {
    "Luong": {"handle": "@luong-komorebi", "emails": [
        "vo.tran.thanh.luong@gmail.com", "luong@hyperquery.ai",
        "luong@oxy.tech", "luong@onyxint.ai"]},
    "Hai":   {"handle": "@haitrr",  "emails": ["h@hai.fyi"]},
    "Tay":   {"handle": "@hotay",   "emails": ["15603942+hotay@users.noreply.github.com"]},
    "Nick":  {"handle": "@nresh",   "emails": ["nick.reshetnikov@gmail.com"]},
    "Mars":  {"handle": "@NTtanh",  "emails": ["lenhattanh95@gmail.com"]},
}
FOCUS = list(PEOPLE)
EMAIL2PERSON = {e: p for p, v in PEOPLE.items() for e in v["emails"]}

# ── Areas (keep aligned with .github/CODEOWNERS) ─────────────────────────────
# (path-prefix, friendly area name).  A file counts toward an area if its path
# equals the prefix or starts with prefix + "/".
# Several prefixes MAY share one friendly name (an area whose files don't sit
# under a single directory): touches aggregate and the report prints one row.
AREAS = [
    # Phase D wave 4c (crates/composition/, crates/tooling/): the same areas at their
    # new paths, ahead of the other waves' blocks and the flat paths below.
    ("crates/composition/compile-runtime/src/preagg_promote.rs",      "Pre-aggregation runtime"),
    ("crates/composition/compile-runtime",                            "Compile boundary"),
    ("crates/composition/workspace-runtime/src/metric_tree_exec.rs",  "Metric tree & anomaly monitoring"),
    ("crates/composition/workspace-runtime",                          "Workspace runtime"),
    # Phase D wave 4b (infrastructure crates into crates/infrastructure/): the same
    # areas at their new paths, ahead of the flat paths below for the same reason.
    ("crates/infrastructure/oltp",                         "OLTP (per-org Postgres)"),
    ("crates/infrastructure/oxy-compile",                  "Compile boundary"),
    ("crates/infrastructure/app-core",                     "App-layer core seam"),
    ("crates/infrastructure/telemetry",                    "Platform telemetry"),
    ("crates/infrastructure/feature-flags",                "Feature flags"),
    ("crates/infrastructure/airhouse",                     "Airhouse (warehouse+connector)"),
    ("crates/infrastructure/platform",                     "Platform services"),
    ("crates/infrastructure/git",                          "Git client / IDE git"),
    # Phase D wave 4a (crates/kernel/): the same areas at their new paths, ahead
    # of the later waves' blocks and the flat paths below for the same reason.
    ("crates/kernel/authz",                                      "Authorization model"),
    ("crates/kernel/config/src/llm",                             "LLM vendor infra"),
    ("crates/kernel/semantic",                                   "Semantic model"),
    ("crates/kernel/simulation",                                 "Metric-tree scenario simulation"),
    ("crates/kernel/migration-tolerance",                        "Revert-safe migrations"),
    # Phase D wave 3b (the agentic API surfaces into crates/agentic/*-api): the same
    # areas at their new paths, ahead of the flat paths below for the same reason.
    ("crates/agentic/airway-api",                         "Airway surface"),
    ("crates/agentic/analytics-api",                      "Evals (oxy dev test)"),
    ("crates/agentic/automation-api",                     "Schedules & automation runs"),
    # Phase D wave 3a (semantic-model/{core,api}): the same areas at their new paths,
    # ahead of the flat paths below for the same reason.
    ("crates/semantic-model/api/src/preagg_executor.rs",        "Pre-aggregation runtime"),
    ("crates/semantic-model/api",                               "Semantic model"),
    ("crates/semantic-model/core",                                     "Pre-aggregation runtime"),
    # Phase D wave 2 (identity/authn, access/{core,api}): the same areas at their
    # new paths, listed with wave 1 ahead of the flat paths below for the same reason.
    ("crates/identity/authn",                                       "Authentication"),
    ("crates/access/api/src/feature_flags.rs",             "Feature flags"),
    ("crates/access/api",                                  "Admin (backend)"),
    ("crates/access/core",                               "Server-authz plumbing"),
    # Phase D wave 1 (domain folders): the same areas at their new paths. Listed
    # first so a new nested path wins over an old flat parent below; the flat
    # paths keep their history.
    ("crates/workspace-health/core",                           "Workspace health & reconcile"),
    ("crates/workspace-health/api",                       "Workspace health & reconcile"),
    ("crates/infrastructure/observability",                              "Observability (traces)"),
    ("crates/observability/api",                          "Observability (traces)"),
    ("crates/world-model/core",                                "World Model (backend)"),
    ("crates/world-model/api/src/video.rs",               "Cameras / edge / video"),
    ("crates/world-model/api",                            "World Model (backend)"),
    ("crates/previews/api",                               "Workspace previews"),
    ("crates/previews/core",                                   "Workspace previews"),
    ("crates/billing/core",                               "Admin (backend)"),
    ("crates/billing/api/src/billing",                    "Billing (backend)"),
    ("crates/billing/api",                                "Admin (backend)"),
    ("crates/metric-monitoring/core",                          "Metric tree & anomaly monitoring"),
    ("crates/metric-monitoring/api",                      "Metric tree & anomaly monitoring"),
    ("crates/experiment/core",                                 "Experiments"),
    ("crates/cameras/api",                                "Cameras / edge / video"),
    ("crates/cameras/core",                                    "Cameras / edge / video"),
    ("crates/workspace-config/api/src/secrets.rs",        "Secrets"),
    ("crates/documents/api",                              "Document model (KB & compliance)"),
    ("crates/threads/api/src/chat",                       "Chat channels"),
    ("crates/github/api",                                 "GitHub integration (backend)"),
    # Moved into oxy-api-custom-apps 2026-10-21 (#3717). Nested paths first — they
    # must win over the crate-wide "serve" prefix below; old paths keep the history.
    # In the crates/custom-apps folder since phase D (D-CA2b); the flat path keeps the history.
    ("crates/custom-apps/api-functions/src/custom_apps_functions",  "Custom Apps — functions"),
    ("crates/api-custom-apps-functions/src/custom_apps_functions",  "Custom Apps — functions"),
    # The function host, cut out of it in custom-apps functions split F5.
    ("crates/custom-apps/host",                                    "Custom Apps — functions"),
    # The V8 isolates, cut out of it in custom-apps functions split F4.
    ("crates/custom-apps/isolate",                        "Custom Apps — functions"),
    # The surfaces in the crates/custom-apps folder since phase D (D-CA2); the
    # flat crates/api-custom-apps* paths below keep their history.
    ("crates/custom-apps/api/src/admin/custom_app_template",      "Custom Apps — template"),
    ("crates/custom-apps/api-launcher/src/custom_apps_shell_context.rs", "Client shell context"),
    ("crates/api-custom-apps/src/admin/custom_app_template",      "Custom Apps — template"),
    ("crates/api-custom-apps-launcher/src/custom_apps_shell_context.rs", "Client shell context"),
    ("crates/api-custom-apps/src/admin/custom_apps_shell_context.rs", "Client shell context"),
    ("crates/api-custom-apps/src/serve/custom_apps_shell_context.rs", "Client shell context"),
    # The same three before the CA0 module grouping (2026-12-01); kept for history.
    ("crates/api-custom-apps/src/custom_apps_functions",  "Custom Apps — functions"),
    ("crates/api-custom-apps/src/custom_app_template",    "Custom Apps — template"),
    ("crates/api-custom-apps/src/custom_apps_shell_context.rs", "Client shell context"),
    # The template's path in the publish group (CA0 to custom-apps split C10a,
    # which moved it to admin/); kept for history.
    ("crates/api-custom-apps/src/publish/custom_app_template",    "Custom Apps — template"),
    ("crates/api-custom-apps",                            "Custom Apps — serve"),
    # The publish saga, cut out of crates/api-custom-apps/ in custom-apps split
    # C10b: the same area it counted toward there.
    ("crates/api-custom-apps-publish",                    "Custom Apps — serve"),
    # The demo seed, cut out of crates/api-custom-apps/ in custom-apps split
    # C11c: the same area it counted toward there.
    ("crates/custom-apps-seed",                           "Custom Apps — serve"),
    # The launcher, cut out of crates/api-custom-apps/ in custom-apps split
    # C11a: the same area it counted toward there.
    ("crates/api-custom-apps-launcher",                   "Custom Apps — serve"),
    # The operate surface, cut out of crates/api-custom-apps/ in custom-apps
    # split C11b: the same area it counted toward there.
    ("crates/api-custom-apps-operate",                    "Custom Apps — serve"),
    # The same five in the crates/custom-apps folder since phase D (D-CA2).
    ("crates/custom-apps/api",                            "Custom Apps — serve"),
    ("crates/custom-apps/api-publish",                    "Custom Apps — serve"),
    ("crates/custom-apps/seed",                           "Custom Apps — serve"),
    ("crates/custom-apps/api-launcher",                   "Custom Apps — serve"),
    ("crates/custom-apps/api-operate",                    "Custom Apps — serve"),
    # Pre-lift path of what moved into crates/api-custom-apps/.
    ("crates/app/src/server/api/custom_apps_serve",       "Custom Apps — serve"),
    ("crates/app/src/server/api/custom_apps_functions",   "Custom Apps — functions"),
    # Storage moved into the domain crate (oxy-custom-apps) in the same lift,
    # then into its `planes` group (CA0, 2026-12-01); the old path keeps its history.
    # In the crates/custom-apps folder since phase D (crates/custom-apps/core).
    ("crates/custom-apps/core/src/planes/storage",        "Custom Apps — storage"),
    ("crates/custom-apps/src/planes/storage",             "Custom Apps — storage"),
    ("crates/custom-apps/src/storage",                    "Custom Apps — storage"),
    ("crates/app/src/server/api/custom_apps_storage",     "Custom Apps — storage"),
    ("crates/app/src/custom_app_template",                "Custom Apps — template"),
    ("sdk/create-oxy-app",                                "Custom Apps — scaffold SDK"),
    # NOTE: list a nested path BEFORE its parent — the AREAS loop takes the first match.
    ("crates/workspace-health",                           "Workspace health & reconcile"),
    ("crates/api-workspace-health",                       "Workspace health & reconcile"),
    # Pre-extraction path — without it the extraction reads as authorship.
    ("crates/app/src/server/api/admin/workspace_health",  "Workspace health & reconcile"),
    # Moved into crates/api-airway 2026-11-11; the old path keeps its history.
    ("crates/app/src/server/api/admin/airway_config",     "Airway admission (admin)"),
    ("crates/app/src/server/api/admin/airhouse.rs",       "Airhouse fleet console (admin)"),
    ("crates/app/src/server/api/admin/oltp.rs",           "OLTP console (admin)"),
    ("crates/app/src/server/api/admin",                   "Admin (backend)"),
    # The console shell, up into oxy-server with the router 2026-11-23 (LIFT).
    ("crates/server/src/admin",                           "Admin (backend)"),
    ("web-app/src/pages/admin/AdminAirhouse",             "Airhouse fleet console (UI)"),
    ("web-app/src/pages/admin/AdminOltp",                 "OLTP console (UI)"),
    ("web-app/src/pages/admin",                           "Admin (UI)"),
    ("crates/oltp",                                       "OLTP (per-org Postgres)"),
    ("crates/authz",                                      "Authorization model"),
    ("crates/app/src/server/authz",                       "Authorization (app enforce)"),
    ("crates/auth",                                       "Authentication"),
    ("crates/oxy-compile",                                "Compile boundary"),
    # The post-promote rollup nudge moved out of crates/preagg into
    # compile-runtime 2026-11-27 (crate depth); it stays pre-aggregation's, so
    # it is listed before the crate's own prefix (first match wins).
    ("crates/compile-runtime/src/preagg_promote.rs",      "Pre-aggregation runtime"),
    # The compile boundary's runtime leaves moved into crates/compile-runtime
    # 2026-11-21; the pre-extraction paths keep their history.
    ("crates/compile-runtime",                            "Compile boundary"),
    ("crates/app/src/server/compile_git",                 "Compile boundary"),
    ("crates/app/src/server/compile_oltp.rs",             "Compile boundary"),
    ("crates/app/src/server/compile_config_gate.rs",      "Compile boundary"),
    ("crates/app/src/server/compile_maintenance.rs",      "Compile boundary"),
    # compile_request followed on 2026-11-22 (as compile-runtime's `request`).
    ("crates/app/src/server/compile_request",             "Compile boundary"),
    # compile_reconcile followed the same day (as compile-runtime's `reconcile`).
    ("crates/app/src/server/compile_reconcile",           "Compile boundary"),
    # compile_worker followed the same day (as compile-runtime's `worker`).
    ("crates/app/src/server/compile_worker.rs",           "Compile boundary"),
    ("crates/app/src/server/compile_worker_tests.rs",     "Compile boundary"),
    ("crates/app-core",                                   "App-layer core seam"),
    # The metric tree's executor-facing core, down into the workspace runtime
    # with the runner (W2, 2026-11-22): CODEOWNERS keeps it with the metric
    # tree, so it is listed before its crate. The old path keeps its history.
    ("crates/workspace-runtime/src/metric_tree_exec.rs",  "Metric tree & anomaly monitoring"),
    ("crates/app/src/agentic_wiring/metric_tree_exec.rs", "Metric tree & anomaly monitoring"),
    # The workspace runtime, 2026-11-21, going down out of
    # crates/app/src/agentic_wiring; the pre-extraction paths keep their history.
    ("crates/workspace-runtime",                          "Workspace runtime"),
    ("crates/app/src/agentic_wiring/airhouse_pool.rs",    "Workspace runtime"),
    ("crates/app/src/agentic_wiring/airhouse_pool",       "Workspace runtime"),
    ("crates/app/src/agentic_wiring/app_airhouse.rs",     "Workspace runtime"),
    ("crates/app/src/agentic_wiring/metric_sink.rs",      "Workspace runtime"),
    ("crates/app/src/agentic_wiring/string_literal.rs",   "Workspace runtime"),
    ("crates/app/src/agentic_wiring/thread_owner.rs",     "Workspace runtime"),
    ("crates/app/src/server/runtime_artifact.rs",         "Workspace runtime"),
    ("crates/app/src/server/api/typed_stream.rs",         "Workspace runtime"),
    # W1b, 2026-11-22: project_ctx's connector half, the SQL execute and the
    # preagg cycle's workspace manager.
    ("crates/app/src/agentic_wiring/sql_exec.rs",        "Workspace runtime"),
    ("crates/app/src/agentic_wiring/sql_http.rs",        "Workspace runtime"),
    ("crates/app/src/agentic_wiring/project_ctx/connector.rs", "Workspace runtime"),
    ("crates/app/src/agentic_wiring/project_ctx/connector_translation_tests.rs", "Workspace runtime"),
    ("crates/app/src/server/preagg_workspace.rs",         "Workspace runtime"),
    # W2, 2026-11-22: the metric-tree runner and the semantic scan resolution.
    ("crates/app/src/agentic_wiring/metric_tree_runner.rs", "Workspace runtime"),
    ("crates/app/src/agentic_wiring/scan_source.rs",      "Workspace runtime"),
    # W3, 2026-11-22: the preview connector and its DuckDB double (listed
    # before crates/app/src/server/previews, so it wins).
    ("crates/app/src/agentic_wiring/preview_airhouse.rs", "Workspace runtime"),
    ("crates/app/src/agentic_wiring/preview_airhouse",    "Workspace runtime"),
    ("crates/app/src/server/previews/airhouse_duckdb.rs", "Workspace runtime"),
    # W4, 2026-11-22: the project context and the compile dispatcher (the
    # preagg executor shell keeps its history under the preagg runtime below).
    ("crates/app/src/agentic_wiring/project_ctx",         "Workspace runtime"),
    ("crates/app/src/agentic_wiring/compile_dispatcher.rs", "Workspace runtime"),
    # W5, 2026-11-22: the preview platform and its run resolver (listed
    # before crates/app/src/server/previews, so the resolver wins).
    ("crates/app/src/agentic_wiring/preview_ctx.rs",      "Workspace runtime"),
    ("crates/app/src/agentic_wiring/preview_ctx",         "Workspace runtime"),
    ("crates/app/src/server/previews/runtime.rs",         "Workspace runtime"),
    # W6a, 2026-11-22: the custom-app data plane's composition root and the
    # semantic boundary.
    ("crates/app/src/server/api/custom_apps_gates.rs",    "Workspace runtime"),
    ("crates/app/src/server/api/projects/semantic_boundary.rs", "Workspace runtime"),
    # W7, 2026-11-22: the workspace middleware, its extractor, the Factory-access
    # gate and the preview read-only adapter (listed before
    # crates/app/src/server/previews, so it wins).
    ("crates/app/src/server/api/middlewares/workspace_context.rs", "Workspace runtime"),
    ("crates/app/src/server/api/middlewares/workspace_extractor.rs", "Workspace runtime"),
    ("crates/app/src/server/factory_access",              "Workspace runtime"),
    ("crates/app/src/server/previews/read_only.rs",       "Workspace runtime"),
    ("crates/app/src/server/previews/read_only_tests.rs", "Workspace runtime"),
    ("crates/app/src/server/router",                      "HTTP router / fleet routing"),
    # The run drivers and the periodic tick, out of server/router 2026-11-23.
    ("crates/server/src/drivers",                         "HTTP router / fleet routing"),
    # The surfaces' route-role tests, up from their crates 2026-11-23.
    ("crates/server/tests/integration/route_roles",       "HTTP router / fleet routing"),
    # The route catalog's router-building tests, up from crates/route-catalog 2026-11-23.
    ("crates/server/tests/integration/route_catalog",     "HTTP router / fleet routing"),
    # The router assembly, its middlewares, the route-role installer and the
    # routing tests that build it, up from oxy-app 2026-11-23 (decompose LIFT).
    ("crates/server/src/router",                          "HTTP router / fleet routing"),
    ("crates/server/src/role_manifest.rs",                "HTTP router / fleet routing"),
    ("crates/server/src/role_manifest_tests.rs",          "HTTP router / fleet routing"),
    ("crates/server/src/role_middleware.rs",              "HTTP router / fleet routing"),
    ("crates/server/src/role_middleware_tests.rs",        "HTTP router / fleet routing"),
    ("crates/server/tests/integration/routing",           "HTTP router / fleet routing"),
    ("crates/observability",                              "Observability (traces)"),
    # The console's handlers moved out of oxy-app into crates/api-observability
    # 2026-11-15; the old paths keep their history.
    ("crates/api-observability",                          "Observability (traces)"),
    ("crates/telemetry",                                  "Platform telemetry"),
    ("crates/api-tenancy/src/partner_console",            "Partner platform (backend)"),
    ("crates/tenancy/api/src/partner_console",            "Partner platform (backend)"),
    ("web-app/src/pages/partners",                        "Partner platform (UI)"),
    ("crates/infrastructure/llm",                         "LLM vendor infra"),
    # oxy-llm folded into oxy-config's llm module in depth G1 (2026-11-30);
    # the old path keeps its history.
    ("crates/config/src/llm",                             "LLM vendor infra"),
    ("crates/agentic/llm",                                "Agentic LLM client"),
    ("crates/semantic",                                   "Semantic model"),
    ("crates/agentic/semantic",                           "Semantic (agentic shim)"),
    # The semantic surface, out of oxy-app into crates/api-semantic 2026-11-16
    # (#4155); the old paths keep their history.
    # The preagg_cycle executor went up into crates/api-semantic in depth E2
    # (2026-11-29); it is still the pre-aggregation runtime.
    ("crates/api-semantic/src/preagg_executor.rs",        "Pre-aggregation runtime"),
    ("crates/api-semantic",                               "Semantic model"),
    ("crates/app/src/server/api/semantic.rs",             "Semantic model"),
    ("crates/app/src/server/api/semantic_scan.rs",        "Semantic model"),
    # The pre-aggregation runtime's domain half, 2026-11-20; the pre-extraction
    # paths keep their history (`preagg_promote.rs` followed as
    # `oxy_preagg::promote` the same day, then moved on to
    # `oxy_compile_runtime::preagg_promote` 2026-11-27; the cycle's body as
    # `oxy_preagg::cycle`), and the executor shell that stayed in oxy-app
    # joins them.
    ("crates/preagg",                                     "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_freshness.rs",         "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_generation.rs",        "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_rebuild.rs",           "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_rebuild",              "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_retract.rs",           "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_executor.rs",          "Pre-aggregation runtime"),
    ("crates/app/src/server/preagg_promote.rs",           "Pre-aggregation runtime"),
    ("crates/world-model",                                "World Model (backend)"),
    ("crates/app/src/server/api/world_model_graph",       "World Model (backend)"),
    # The IDE graph + cohort handlers moved into crates/api-world-model 2026-11-12;
    # the old paths keep their history.
    # The UniFi camera list and the weather moved into crates/api-world-model
    # 2026-11-15 (was crates/app/src/server/api/video.rs); CODEOWNERS keeps
    # them with the cameras owners, so the area follows. Before its parent.
    ("crates/api-world-model/src/video.rs",               "Cameras / edge / video"),
    ("crates/api-world-model",                            "World Model (backend)"),
    # Workspace previews: the upper half moved into crates/api-previews
    # 2026-11-14, the rows into crates/previews 2026-11-22; the rest of the
    # lower half stays in oxy-app (crates/app/src/server/previews, below).
    ("crates/api-previews",                               "Workspace previews"),
    ("crates/previews",                                   "Workspace previews"),
    # The feature-flag routes, 2026-11-21, out of
    # crates/app/src/server/feature_flags/routes.rs: still "Feature flags",
    # listed before the crate so it wins.
    ("crates/api-admin/src/feature_flags.rs",             "Feature flags"),
    # The staff console crate, started 2026-11-19 (admin split PR 7); its
    # sections leave crates/app/src/server/api/admin, the "Admin (backend)" area
    # (the routing manifest, routing.rs, the last of them on 2026-11-21).
    ("crates/api-admin",                                  "Admin (backend)"),
    # Usage reporting's domain crate, 2026-11-20 (admin split PR 8a): the usage
    # report's pure half, out of crates/app/src/server/api/admin/usage_report.
    ("crates/usage-report",                               "Admin (backend)"),
    # The feature-flag runtime's domain half, 2026-11-20, out of
    # crates/app/src/server/feature_flags (whose routes followed into
    # crates/api-admin on 2026-11-21, above); the old path keeps the history.
    ("crates/feature-flags",                              "Feature flags"),
    ("crates/app/src/server/feature_flags",               "Feature flags"),
    # Billing's surface crate, 2026-11-20 (admin split PR 8b): the usage
    # report's routes, delivery and job, out of the same directory. Its
    # `billing/` (PR 9: the tenant's billing routes and the Stripe webhook,
    # out of crates/app/src/server/api/billing) stays "Billing (backend)", and
    # is listed first so it wins; the Billing queue (`admin/`, out of
    # crates/app/src/server/api/admin) is Admin, with the crate.
    ("crates/api-billing/src/billing",                    "Billing (backend)"),
    ("crates/api-billing",                                "Admin (backend)"),
    ("crates/app/src/server/previews",                    "Workspace previews"),
    ("crates/app/src/server/api/cohort",                  "World Model (backend)"),
    ("web-app/src/pages/ide/WorldModel",                  "World Model (UI)"),
    ("crates/metric-monitoring",                          "Metric tree & anomaly monitoring"),
    # The IDE metric tree and the anomaly inbox handlers moved out of oxy-app
    # into crates/api-metric-monitoring 2026-11-15; the old paths keep their history.
    ("crates/api-metric-monitoring",                      "Metric tree & anomaly monitoring"),
    ("crates/simulation",                                 "Metric-tree scenario simulation"),
    ("web-app/src/pages/ide/MetricTree",                  "Metric Tree (UI)"),
    ("web-app/src/pages/ide/SemanticLayer/AnomaliesInbox", "Anomalies Inbox (UI)"),
    # Experiments (new 2026-10, #3662) — crate, API and the IDE page, one row.
    ("crates/experiment",                                 "Experiments"),
    ("crates/app/src/server/api/experiment",              "Experiments"),
    # Decision: crates/decision/{wire,core,api} since #5303; the pre-move crates
    # (api-decision, decision-wire) keep their history.
    ("crates/decision",                                   "Decision"),
    ("crates/api-decision",                               "Decision"),
    ("crates/decision-wire",                              "Decision"),
    ("web-app/src/pages/ide/Experiments",                 "Experiments"),
    # The camera routes moved into crates/api-cameras 2026-12-01 (domain wave D).
    ("crates/api-cameras",                                "Cameras / edge / video"),
    ("crates/cameras",                                    "Cameras / edge / video"),
    ("crates/airhouse",                                   "Airhouse (warehouse+connector)"),
    ("crates/agentic/connector",                          "Warehouse connector"),
    ("crates/agentic/airway",                             "Airway ELT"),
    # The airway UI spans two trees: pages/ and the backfill/reset controls in
    # components/. Two prefixes, one row.
    ("web-app/src/pages/airway",                          "Airway ELT (UI)"),
    ("web-app/src/components/airway",                     "Airway ELT (UI)"),
    # Airway's HTTP surface. Extracted as crates/api-source-upload 2026-10
    # (#3397), renamed crates/api-airway 2026-11-11; the old paths keep the
    # feature history attributed.
    ("crates/api-airway",                                 "Airway surface"),
    ("crates/api-source-upload",                          "Airway surface"),
    # The eval context: `oxy dev test`, its reporters and the engine moved out of
    # oxy-app into crates/api-eval 2026-11-20; the old path keeps its history.
    ("crates/api-eval",                                   "Evals (oxy dev test)"),
    ("crates/app/src/integrations/eval",                  "Evals (oxy dev test)"),
    # The BIRD benchmark harness (#4204). generic_area() buckets at evals/<name>.
    ("evals/bird",                                        "Evals (oxy dev test)"),
    ("crates/app/src/server/api/source_upload.rs",        "Source uploads"),
    # Schedules + the automation run surface, out of oxy-app 2026-11-15; the old
    # paths keep the scheduler's history attributed.
    ("crates/api-automations",                            "Schedules & automation runs"),
    ("crates/app/src/server/api/schedules.rs",            "Schedules & automation runs"),
    ("crates/app/src/server/api/automation.rs",           "Schedules & automation runs"),
    ("crates/agentic/runtime",                            "Agentic runtime / task queue"),
    ("crates/infrastructure/airconductor",                "Agentic runtime / task queue"),
    ("crates/agentic/core",                               "Agentic FSM core"),
    ("crates/agentic/pipeline",                           "Agentic pipeline facade"),
    ("crates/agentic/http",                               "Agentic transport"),
    ("crates/platform",                                   "Platform services"),
    ("crates/server-authz",                               "Server-authz plumbing"),
    ("crates/migration-tolerance",                        "Revert-safe migrations"),
    # The shell spans two trees: the home in pages/launcher and the top bar, rail
    # and nav sheet in components/Shell. Two prefixes, one row.
    ("web-app/src/pages/launcher",                        "Web shell / HQ launcher"),
    ("web-app/src/components/Shell",                      "Web shell / HQ launcher"),
    ("crates/api-tenancy/src/onboarding",                 "Onboarding (backend)"),
    ("crates/tenancy/api/src/onboarding",                 "Onboarding (backend)"),
    ("web-app/src/pages/onboarding",                      "Onboarding (UI)"),
    ("web-app/src/pages/create-workspace",               "Create workspace (UI)"),
    ("web-app/tests/agentic",                             "Agentic browser tests"),
    ("crates/agentic/analytics",                          "Analytics agent"),
    ("crates/agentic/automation",                         "Automation/workflow engine"),
    ("web-app/src/pages/automation",                      "Automation (UI)"),
    ("crates/billing",                                    "Billing / Stripe"),
    ("crates/app/src/server/api/billing",                 "Billing (backend)"),
    ("web-app/src/pages/billing",                         "Billing (UI)"),
    # Moved into oxy-api-tenancy 2026-10 (#3460); old prefix keeps the history.
    ("crates/api-tenancy/src/organizations",              "Multi-tenancy / orgs"),
    ("crates/tenancy/api/src/organizations",              "Multi-tenancy / orgs"),
    ("crates/app/src/server/api/organizations",           "Multi-tenancy / orgs"),
    ("crates/app/src/server/api/secrets.rs",              "Secrets"),
    # Moved into crates/api-workspace-config 2026-11-15; the old path keeps its history.
    ("crates/api-workspace-config/src/secrets.rs",        "Secrets"),
    # Frontline & crew ops (new 2026-09) — one area, one live prefix.
    ("crates/api-frontline",                              "Frontline & crew ops"),
    ("crates/identity/api-frontline",                              "Frontline & crew ops"),
    # Pre-extraction paths of what moved into crates/api-frontline/ (#3390,
    # and frontline_admin/frontline_grants with the frontline completion).
    ("crates/app/src/server/api/frontline_admin.rs",      "Frontline & crew ops"),
    ("crates/app/src/server/api/frontline_grants.rs",     "Frontline & crew ops"),
    ("crates/app/src/server/api/frontline.rs",            "Frontline & crew ops"),
    ("crates/app/src/server/api/frontline_devices.rs",    "Frontline & crew ops"),
    ("crates/app/src/server/api/frontline_kiosk_cookie.rs", "Frontline & crew ops"),
    ("crates/app/src/server/api/frontline_kiosk_mode.rs", "Frontline & crew ops"),
    ("web-app/src/components/settings/SettingsDialog/sections/organization/Crew",
                                                          "Frontline & crew ops"),
    ("web-app/src/pages/login",                           "Login & crew sign-in (UI)"),
    ("web-app/src/pages/auth",                            "Sign-in callbacks & CLI auth (UI)"),
    # API & agent tokens (new 2026-10, #3408) — API + settings surfaces; the
    # token core is under crates/auth and counts toward Authentication.
    ("crates/app/src/server/api/user_tokens",             "API & agent tokens"),
    ("web-app/src/components/settings/SettingsDialog/sections/account/PersonalTokens",
                                                          "API & agent tokens"),
    ("web-app/src/components/settings/SettingsDialog/sections/organization/ApiAccess",
                                                          "API & agent tokens"),
    ("crates/api-operating-graph",                        "Work assignment graph"),
    ("crates/tenancy/api-operating-graph",                        "Work assignment graph"),
    # Pre-extraction paths of what moved into crates/api-operating-graph/
    # (2026-11-14) — without them the extraction reads as authorship.
    ("crates/app/src/server/api/work",                    "Work assignment graph"),
    ("crates/app/src/server/api/operating_graph",         "Work assignment graph"),
    ("crates/api-documents",                              "Document model (KB & compliance)"),
    # Pre-extraction path (#3388) — without it the extraction reads as authorship.
    ("crates/app/src/server/api/documents",               "Document model (KB & compliance)"),
    ("crates/api-threads/src/chat",                       "Chat channels"),
    # Pre-extraction path (2026-11-16) — without it the extraction reads as authorship.
    ("crates/app/src/server/api/chat",                    "Chat channels"),
    ("crates/notifications/api",                          "Notifications & push"),
    # Its path until phase D's folder move (2026-12), for the history.
    ("crates/api-notifications",                          "Notifications & push"),
    # Pre-extraction path (#4038) — without it the extraction reads as authorship.
    ("crates/app/src/server/api/notifications",           "Notifications & push"),
    # The inbox page and notification settings UI (#3626, #3640).
    ("web-app/src/pages/Notifications",                   "Notifications & push"),
    ("web-app/src/components/Notifications",              "Notifications & push"),
    # The Slack bot + delivery, split into crates/slack and crates/api-slack
    # 2026-11-12, one folder (crates/slack/{contracts,core,api}) since phase D;
    # the older paths keep the history attributed.
    ("crates/slack",                                      "Slack bot & delivery"),
    ("crates/api-slack",                                  "Slack bot & delivery"),
    ("crates/app/src/integrations/slack",                 "Slack bot & delivery"),
    ("crates/git",                                        "Git client / IDE git"),
    ("crates/app/src/server/api/custom_apps_shell_context.rs", "Client shell context"),
    ("web-app/.agents",                                   "Client shell (.agents)"),
    # Native mobile apps (new 2026-10, #3628). Three prefixes, not `mobile`:
    # generic_area() buckets at mobile/<platform>, so a bare prefix wouldn't
    # clear them from the "unlisted" report.
    ("mobile/ios",                                        "Mobile apps (iOS/Android)"),
    ("mobile/android",                                    "Mobile apps (iOS/Android)"),
    ("mobile/design",                                     "Mobile apps (iOS/Android)"),
    # The UI kit and theme (`@oxy-hq/sdk/ui`, Mars's) — before their parent.
    ("sdk/typescript/src/ui",                             "SDK UI kit (@oxy-hq/sdk/ui)"),
    ("sdk/typescript/src/theme",                          "SDK UI kit (@oxy-hq/sdk/ui)"),
    ("sdk/typescript",                                    "TypeScript SDK"),
    ("sdk/cli",                                           "oxyc CLI"),
    ("web-app/src/pages/context-graph",                   "Context graph (UI)"),
    ("crates/api-github",                                 "GitHub integration (backend)"),
    ("web-app/src/pages/github",                          "GitHub import (UI)"),
    ("web-app/src/pages/Invite",                          "Invites (UI)"),
    ("web-app/src/pages/ide/observability",               "Metrics-observability IDE tab"),
    ("crates/api-workspaces",                             "Workspaces API"),
    ("crates/tenancy/api-workspaces",                             "Workspaces API"),
    # Pre-extraction path (2026-11-16) — without it the extraction reads as authorship.
    ("crates/app/src/server/api/workspaces",              "Workspaces API"),
    # Crabbox remote build boxes (new 2026-11-30, #4641): config, scripts, skill, doc.
    (".crabbox.yaml",                                     "Crabbox remote build"),
    ("scripts/crabbox",                                   "Crabbox remote build"),
    (".claude/skills/crabbox-remote-build",               "Crabbox remote build"),
    ("internal-docs/crabbox-control-plane.md",            "Crabbox remote build"),
]

NOISE = re.compile(r"(^|/)(Cargo\.lock|pnpm-lock\.yaml|package-lock\.json|yarn\.lock)$"
                   r"|(^|/)dist/|(^|/)\.snap$|(^|/)node_modules/")

BACKUP_MIN_TOUCHES = 10   # a credible backup needs at least this many touches …
BACKUP_MIN_SHARE   = 8    # … and this % share of the area
BUS_FACTOR_SHARE   = 75   # primary this dominant …
BUS_FACTOR_BACKUP  = 12   # … with backup below this % = single point of failure


def person_of(email: str, name: str) -> str:
    if email in EMAIL2PERSON:
        return EMAIL2PERSON[email]
    if "[bot]" in name or "[bot]" in email or name in ("Copilot", "Claude"):
        return "__bot__"
    return "__other__"


def generic_area(path: str) -> str:
    p = path.split("/")
    if p[0] == "crates" and len(p) > 1:
        if p[1] in ("agentic", "infrastructure", "integration") and len(p) > 2:
            return f"crates/{p[1]}/{p[2]}"
        return f"crates/{p[1]}"
    if p[0] == "web-app" and len(p) > 3 and p[1] == "src" and p[2] == "pages":
        return f"web-app/src/pages/{p[3]}"
    if p[0] == "web-app" and len(p) > 2 and p[1] == "src":
        return f"web-app/src/{p[2]}"
    if p[0] == "sdk" and len(p) > 1:
        return f"sdk/{p[1]}"
    return p[0] if len(p) == 1 else f"{p[0]}/{p[1]}"


def collect(since: str | None):
    fmt = "\x01%ae\x02%an"
    cmd = ["git", "log", "--no-merges", f"--pretty=format:{fmt}", "--name-only"]
    if since:
        cmd.insert(2, f"--since={since}")
    raw = subprocess.run(cmd, capture_output=True, text=True, check=True).stdout

    area_touch = defaultdict(Counter)      # AREAS friendly name -> person -> touches
    generic_touch = defaultdict(Counter)   # generic area -> person -> touches
    per_person_commits = Counter()
    per_person_files = Counter()
    cur = None
    for line in raw.split("\n"):
        if line.startswith("\x01"):
            email, name = line[1:].split("\x02")
            cur = person_of(email, name)
            per_person_commits[cur] += 1
            continue
        path = line.strip()
        if not path or cur is None or NOISE.search(path):
            continue
        if cur in FOCUS:
            per_person_files[cur] += 1
        for prefix, friendly in AREAS:
            if path == prefix or path.startswith(prefix + "/"):
                area_touch[friendly][cur] += 1
                break
        generic_touch[generic_area(path)][cur] += 1
    return area_touch, generic_touch, per_person_commits, per_person_files


def rank_focus(ctr: Counter):
    return [(p, c) for p, c in ctr.most_common() if p in FOCUS]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--since", help="git --since date to scope the window (default: all history)")
    args = ap.parse_args()

    area_touch, generic_touch, commits, files = collect(args.since)
    total = sum(commits.values())
    scope = f"since {args.since}" if args.since else "full main history"

    out = []
    out.append(f"# Ownership analysis — {total} non-merge commits ({scope})\n")
    out.append("_Data-derived suggestion. PRIMARY = highest file-touch share; BACKUP = next "
               "contributor. Reconcile with PR feature-ownership before writing the matrix — "
               "the file-touch leader is not always the feature owner (e.g. onboarding)._\n")

    out.append("## Per-person totals\n")
    out.append("| Person | Handle | Commits | File-touches |")
    out.append("| --- | --- | ---: | ---: |")
    for p in FOCUS:
        out.append(f"| {p} | {PEOPLE[p]['handle']} | {commits.get(p,0)} | {files.get(p,0)} |")
    out.append(f"| _(others)_ | | {commits.get('__other__',0)} | |")
    out.append(f"| _(bots)_ | | {commits.get('__bot__',0)} | |\n")

    bus = []
    out.append("## Per-area primary / backup (by file-touch share)\n")
    out.append("| Area | Primary | Backup | Other focus touches |")
    out.append("| --- | --- | --- | --- |")
    seen_areas = set()
    for _prefix, friendly in AREAS:
        if friendly in seen_areas:        # multi-prefix area — one row, counts aggregated
            continue
        seen_areas.add(friendly)
        ranked = rank_focus(area_touch.get(friendly, Counter()))
        tot = sum(c for _, c in ranked)
        if tot == 0:
            out.append(f"| {friendly} | _(no history)_ | | |")
            continue
        pri_p, pri_c = ranked[0]
        pri_sh = round(100 * pri_c / tot)
        primary = f"{PEOPLE[pri_p]['handle']} ({pri_sh}%)"
        backup, flag = "_(none — bus factor)_", ""
        if len(ranked) > 1:
            b_p, b_c = ranked[1]
            b_sh = round(100 * b_c / tot)
            if b_c >= BACKUP_MIN_TOUCHES and b_sh >= BACKUP_MIN_SHARE:
                backup = f"{PEOPLE[b_p]['handle']} ({b_sh}%)"
            else:
                backup = f"~{PEOPLE[b_p]['handle']} ({b_sh}%, thin)"
        others = ", ".join(f"{PEOPLE[p]['handle'].lstrip('@')} {c}" for p, c in ranked[2:5])
        if pri_sh >= BUS_FACTOR_SHARE and (len(ranked) < 2 or round(100*ranked[1][1]/tot) < BUS_FACTOR_BACKUP):
            flag = " ⚠️"
            bus.append((friendly, primary))
        out.append(f"| {friendly}{flag} | {primary} | {backup} | {others} |")

    out.append("\n## ⚠️ Bus-factor risks (one dominant owner, thin/absent backup)\n")
    out.append("_Cross-training candidates — the backup below is a senior generalist, not a "
               "second specialist._\n" if bus else "_None._\n")
    for friendly, primary in bus:
        out.append(f"- **{friendly}** — only {primary}")

    # New / unlisted hot areas not covered by AREAS (so coverage keeps up)
    listed_prefixes = {generic_area(pfx) for pfx, _ in AREAS}
    unlisted = []
    for a, ctr in generic_touch.items():
        ft = sum(c for p, c in ctr.items() if p in FOCUS)
        if ft >= 40 and a not in listed_prefixes:
            top = rank_focus(ctr)[:2]
            if top:
                lead = ", ".join(f"{PEOPLE[p]['handle']} {c}" for p, c in top)
                unlisted.append((ft, a, lead))
    unlisted.sort(reverse=True)
    out.append("\n## Unlisted hot areas (candidates to add to AREAS + CODEOWNERS)\n")
    if unlisted:
        out.append("| Area | Focus touches | Leaders |")
        out.append("| --- | ---: | --- |")
        for ft, a, lead in unlisted[:20]:
            out.append(f"| `{a}` | {ft} | {lead} |")
    else:
        out.append("_None above threshold._")

    print("\n".join(out))


if __name__ == "__main__":
    sys.exit(main())
