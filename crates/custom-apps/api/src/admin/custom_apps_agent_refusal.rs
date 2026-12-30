//! The sandbox-agent-token refusal tables of the staff console: which writes take
//! [`RefuseSandboxAgent`](oxy_surface_core::agent_refusal::RefuseSandboxAgent) and which
//! are decided by the environment they name.
//!
//! The extractor itself is in `oxy-surface-core` (`agent_refusal`), because a
//! handler outside this crate took it too when it was written
//! (`admin::app_publish_tokens`, `oxy-app`'s until the admin split moved it
//! here); the tables are the console's own, so they live with the console.

/// Every route whose handler takes [`RefuseSandboxAgent`], as `(method, path
/// under /api)`: the staff console's writes to state a sandbox is not.
///
/// Two tests read this table. The route-catalog walk
/// (`infrastructure/route-catalog/src/tests/sandbox_agent_refusal.rs`) fails when the
/// console gains a write that is neither here nor in [`ENVIRONMENT_DECIDED`],
/// and `tests/custom_apps/sandbox_agent_token/second_refusal_writes.rs` sends
/// the token to every row with no allow-list in front.
pub const REFUSED_WRITES: &[(&str, &str)] = &[
    ("POST", "/customer-apps"),
    ("PATCH", "/customer-apps/{id}"),
    ("DELETE", "/customer-apps/{id}"),
    ("POST", "/customer-apps/{id}/publish"),
    ("DELETE", "/customer-apps/{id}/publish"),
    ("PUT", "/customer-apps/{id}/promotion-rule"),
    // Pausing the app's model calls (`admin::apps::llm_usage`).
    ("PUT", "/customer-apps/{id}/llm-access"),
    // Pausing the app's functions (`admin::apps::functions_access`).
    ("PUT", "/customer-apps/{id}/functions-access"),
    ("PUT", "/customer-apps/{id}/functions-access/{function}"),
    // Whether the app is offered for other orgs to install
    // (`admin::apps::catalog`).
    ("PUT", "/customer-apps/{id}/catalog"),
    ("DELETE", "/customer-apps/{id}/catalog"),
    // Installing a built-in app into other orgs (`admin::apps::catalog_console`).
    ("PUT", "/customer-apps/{id}/catalog/default"),
    ("POST", "/customer-apps/{id}/catalog/installs"),
    (
        "POST",
        "/customer-apps/{id}/catalog/installs/{install_id}/refresh",
    ),
    ("POST", "/customer-apps/{id}/catalog/retire"),
    ("PUT", "/customer-apps/{id}/promotion-checks"),
    ("POST", "/customer-apps/{id}/rollback"),
    // A build's promote checks, run again (`custom_apps_build_checks::handlers`).
    ("POST", "/customer-apps/{id}/builds/{build}/checks/rerun"),
    // The promote checks' runner routes (`custom_apps_build_checks::runner`):
    // the platform checker's, or staff's with reach over staging. A sandbox
    // agent token checks its own sandbox, never a build on staging.
    ("POST", "/customer-apps/{id}/builds/{build}/checks/claim"),
    (
        "POST",
        "/customer-apps/{id}/builds/{build}/checks/functions/settle",
    ),
    ("POST", "/customer-apps/{id}/builds/{build}/checks/report"),
    // A file of an attempt's evidence, kept by its runner.
    (
        "PUT",
        "/customer-apps/{id}/builds/{build}/checks/files/{name}",
    ),
    // A person marking the screens a build changes as seen: it can clear a
    // promote's `changes_not_seen`, which is never a token's to clear.
    (
        "POST",
        "/customer-apps/{id}/builds/{build}/checks/changes/seen",
    ),
    ("POST", "/customer-apps/{id}/environments/{name}/promote"),
    ("POST", "/customer-apps/{id}/environments/{name}/rollback"),
    ("POST", "/customer-apps/{id}/oltp-changes/resync"),
    // The org's change-stream cadence, and a pass queued now: staff's, not
    // the sandbox loop's.
    ("PUT", "/customer-apps/{id}/oltp-changes/interval"),
    ("POST", "/customer-apps/{id}/oltp-changes/sync"),
    ("POST", "/customer-apps/batch/publish"),
    ("POST", "/customer-apps/batch/promote-latest"),
    ("POST", "/customer-apps/batch/unpublish"),
    ("POST", "/customer-apps/batch/delete"),
    ("POST", "/customer-apps/storage/sweep"),
    ("POST", "/customer-apps/{id}/storage/delete"),
    ("POST", "/customer-apps/{id}/publishers"),
    ("DELETE", "/customer-apps/{id}/publishers/{publisher_id}"),
    // An environment's schedules switch — a sandbox's included. Turning
    // schedules on costs warehouse reads and third-party calls on a timer;
    // staff flip it, never a token (environments design §4.5, ruling 1).
    ("PUT", "/customer-apps/{id}/environments/{name}/schedules"),
    // An app pipeline's run, reset, rewind and backfill (`oxy-api-custom-apps-operate`'s
    // `pipelines`): a reset drops the pipeline's tables, a run or a rewind
    // pulls from a source on the app's credentials; staff or an app admin
    // ask, never a token.
    (
        "POST",
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/run",
    ),
    (
        "POST",
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/reset",
    ),
    (
        "POST",
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/rewind",
    ),
    (
        "POST",
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/backfill",
    ),
    ("PUT", "/customer-apps/{id}/access"),
    // Sends as the app to the caller. A sandbox agent is not the person a
    // console test is for, and sends nothing as an app outside its sandbox.
    ("POST", "/customer-apps/{id}/notification-test"),
    // Which customer-owned hostnames serve the app's production, and the DNS
    // proof behind one: an org's configuration, not the sandbox loop's.
    ("POST", "/customer-apps/{id}/domains"),
    ("DELETE", "/customer-apps/{id}/domains/{domain_id}"),
    ("POST", "/customer-apps/{id}/domains/{domain_id}/verify"),
    ("POST", "/admin/app-publish-tokens"),
    ("POST", "/admin/app-publish-tokens/{id}/revoke"),
];

/// The console's other writes: the sandbox loop's own. Each handler decides
/// by the environment the request names, through `oxy-authz`
/// (`may_open_environment`) and its own ownership check, and refuses the
/// token anywhere but a sandbox it created — production and staging included
/// — so it takes no [`RefuseSandboxAgent`]. `(method, path, what decides)`.
///
/// A token **granted an app's staging** is admitted to that staging by these
/// and no more: P1 for a draft (`agent_draft::admit_agent_draft`, never a
/// promote), C2 for a check, and the mail writes (M2, M4 to M8, M11 and M13), by C2's
/// admission. The others stay a sandbox's alone, each by its own check and not
/// by the model: E2 and E3 never create or delete staging (`handlers::opens`,
/// `ops::require_sandbox`), E4 and E5 take the delete door, which refuses a
/// token production and staging by name, and S1 and S2 touch a `dev-*`
/// environment's secrets only (`secrets::agent::authorize`).
pub const ENVIRONMENT_DECIDED: &[(&str, &str, &str)] = &[
    (
        "POST",
        "/customer-apps/{id}/environments",
        "E2: sandboxes::handlers admit",
    ),
    (
        "DELETE",
        "/customer-apps/{id}/environments/{name}",
        "E3: sandboxes::handlers admit, then the row lock",
    ),
    (
        "PUT",
        "/customer-apps/{id}/environments/{name}/planes",
        "E4: sandboxes::handlers admit (the delete door), then the row lock",
    ),
    (
        "POST",
        "/customer-apps/{id}/environments/{name}/reset",
        "E5: sandboxes::handlers admit (the delete door)",
    ),
    (
        "POST",
        "/customer-apps/publish",
        "P1: publish_to refuses a channel",
    ),
    (
        "POST",
        "/customer-apps/{id}/functions/{name}/runs",
        "C2: run_function_job refuses production",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail",
        "M2: mail::test_deliver admits through environment_scope::resolve, refuses production",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail/held/{mail_id}/release",
        "M4: mail::release_held admits through environment_scope::resolve",
    ),
    (
        "DELETE",
        "/customer-apps/{id}/mail/held/{mail_id}",
        "M5: mail::discard_held admits through environment_scope::resolve",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail/senders",
        "M6: mail::add_sender admits through environment_scope::resolve",
    ),
    (
        "DELETE",
        "/customer-apps/{id}/mail/senders/{sender_id}",
        "M7: mail::remove_sender admits through environment_scope::resolve",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail/messages/search",
        "M8: mail::search_messages admits through environment_scope::resolve",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail/messages/{mail_id}/run",
        "M11: mail::run_message admits through environment_scope::resolve",
    ),
    (
        "POST",
        "/customer-apps/{id}/mail/senders/check",
        "M13: mail::check_sender admits through environment_scope::resolve",
    ),
    (
        "POST",
        "/customer-apps/{id}/secrets",
        "S1: secrets::agent authorize",
    ),
    (
        "DELETE",
        "/customer-apps/{id}/secrets/{key}",
        "S2: secrets::agent authorize",
    ),
];
