//! A request skips its host's circuit breaker when it is sent with plain
//! `.send()`. This guard holds the sends that still do to a list that only
//! shrinks: in a file that names `reqwest` or `oxy_http`, every bare `.send()`
//! outside test code is counted, and the count may not exceed the file's entry
//! in `UNGUARDED`.
//!
//! **Move a site** with `use oxy_http::SendGuarded;` and `.send_guarded()`, or
//! `.send_guarded_for(tenant)` where a customer chose the host, then lower the
//! file's count (or delete its line). An entry that counts more than the file
//! holds fails until it is lowered, so the list cannot drift above the code.
//!
//! The count is by text: a `.send()` in such a file that is not an HTTP send (a
//! cloud SDK's builder) is counted too and stays listed, with the reason beside
//! it once someone checks.

use super::{non_test_lines, rel_of, sources};
use std::collections::BTreeMap;
use std::fs;

/// Files still sending with plain `.send()`, and how many: the backlog of
/// G4 (internal-docs/2026-12-13-reference-architecture-review.md).
const UNGUARDED: &[(&str, usize)] = &[
    ("crates/agentic/analytics/src/engine/cube.rs", 2),
    ("crates/agentic/analytics/src/engine/looker.rs", 2),
    // The `http_request` task: a host the workspace chose, so it needs `send_guarded_for` with a
    // tenant key, and agentic-automation does not see the workspace id.
    ("crates/agentic/automation/src/step_executor.rs", 1),
    ("crates/agentic/connector/src/clickhouse.rs", 2),
    ("crates/agentic/connector/src/domo.rs", 2),
    ("crates/agentic/pipeline/src/executor/mod.rs", 1),
    ("crates/cameras/core/src/service/preview.rs", 4),
    // Local `oxy start` health probes on loopback.
    ("crates/composition/commands/src/docker.rs", 1),
    ("crates/composition/commands/src/docker/airhouse.rs", 1),
    ("crates/custom-apps/api-build-checks/src/dispatch.rs", 1),
    (
        "crates/custom-apps/api-functions/src/custom_apps_functions/failure_incident.rs",
        1,
    ),
    (
        "crates/custom-apps/api/src/admin/custom_apps_scaffold.rs",
        7,
    ),
    ("crates/custom-apps/core/src/core/custom_domains/dns.rs", 1),
    ("crates/identity/api/src/oidc_issuer_fetch.rs", 1),
    ("crates/identity/api/src/org_api_access/repo_resolve.rs", 1),
    ("crates/identity/api/src/sign_in/ops.rs", 7),
    ("crates/identity/authn/src/github_oidc/process_keys.rs", 1),
    ("crates/infrastructure/airhouse/src/admin/client.rs", 15),
    (
        "crates/infrastructure/airhouse/src/admin/client/capabilities.rs",
        1,
    ),
    ("crates/infrastructure/airhouse/src/config.rs", 1),
    ("crates/infrastructure/airhouse/src/stats/mod.rs", 1),
    ("crates/infrastructure/oltp/src/provider/neon.rs", 1),
    ("crates/integration/looker/src/client.rs", 7),
    ("crates/integration/omni/src/client.rs", 4),
    // The IDE pod over the cluster network, not a provider.
    ("crates/server/src/ide_proxy.rs", 1),
    ("crates/tenancy/api/src/llm_key_validation.rs", 2),
    (
        "crates/workspace-config/api/src/integrations/quickbooks/oauth/callback.rs",
        1,
    ),
    (
        "crates/workspace-health/core/src/reconcile/toast/analytics.rs",
        2,
    ),
    (
        "crates/workspace-health/core/src/reconcile/toast/auth.rs",
        1,
    ),
    ("crates/world-model/api/src/competitors.rs", 1),
    ("crates/world-model/api/src/foot_traffic.rs", 2),
    ("crates/world-model/api/src/video.rs", 3),
];

fn is_code(line: &str) -> bool {
    !line.trim_start().starts_with("//")
}

/// Bare `.send()` calls outside test code, if the file names an HTTP client.
fn unguarded_sends(text: &str) -> usize {
    let lines: Vec<&str> = non_test_lines(text)
        .into_iter()
        .map(|(_, line)| line)
        .filter(|line| is_code(line))
        .collect();
    let names_http = lines
        .iter()
        .any(|line| line.contains("reqwest") || line.contains("oxy_http"));
    if !names_http {
        return 0;
    }
    lines
        .iter()
        .map(|line| line.matches(".send()").count())
        .sum()
}

fn counts() -> BTreeMap<String, usize> {
    sources()
        .into_iter()
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            let n = unguarded_sends(&text);
            (n > 0).then(|| (rel_of(&path), n))
        })
        .collect()
}

#[test]
fn no_file_gains_a_send_that_skips_the_breaker() {
    let listed: BTreeMap<&str, usize> = UNGUARDED.iter().copied().collect();
    let found = counts();
    let over: Vec<String> = found
        .iter()
        .filter(|(file, n)| **n > listed.get(file.as_str()).copied().unwrap_or(0))
        .map(|(file, n)| {
            let was = listed.get(file.as_str()).copied().unwrap_or(0);
            format!("  {file}: {n} bare `.send()` (allowed {was})")
        })
        .collect();
    assert!(
        over.is_empty(),
        "these files send without the host's circuit breaker:\n{}\n\
         Send with `use oxy_http::SendGuarded;` and `.send_guarded()` \
         (or `.send_guarded_for(tenant)` for a host a customer chose). \
         Full count, for the list:\n{}",
        over.join("\n"),
        found
            .iter()
            .map(|(f, n)| format!("    (\"{f}\", {n}),"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn every_backlog_entry_still_counts_what_the_file_holds() {
    let found = counts();
    let stale: Vec<String> = UNGUARDED
        .iter()
        .filter(|(file, n)| found.get(*file).copied().unwrap_or(0) < *n)
        .map(|(file, n)| {
            let now = found.get(*file).copied().unwrap_or(0);
            format!("  {file}: listed {n}, holds {now}")
        })
        .collect();
    assert!(
        stale.is_empty(),
        "lower these entries in UNGUARDED (delete one at 0):\n{}",
        stale.join("\n")
    );
}

#[test]
fn the_count_reads_only_code_in_a_file_that_names_a_client() {
    let http = "use reqwest::Client;\nlet r = c.get(u).send().await;\n// .send() in a comment\n";
    assert_eq!(unguarded_sends(http), 1);
    let guarded = "use oxy_http::SendGuarded;\nlet r = c.get(u).send_guarded().await;\n";
    assert_eq!(unguarded_sends(guarded), 0);
    let other = "let r = s3.put_object().send().await;\n";
    assert_eq!(unguarded_sends(other), 0, "no HTTP client named");
    let tests_only =
        "use reqwest::Client;\n#[cfg(test)]\nmod tests {\n    fn f() { c.get(u).send(); }\n}\n";
    assert_eq!(unguarded_sends(tests_only), 0);
}
