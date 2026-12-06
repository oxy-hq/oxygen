//! Publish, promote and rollback, their audit and refusals, build history,
//! and an app's secrets.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

/// The staff console's publish and unpublish, as the port the partner console
/// calls (moved from the serve group, custom-apps split B6b).
pub mod app_lifecycle;
/// What a build a sandbox agent token published may not do: the mark, and the
/// promote refusal (out of the `agent` group with domain CA3, 2026-12-02).
pub mod custom_apps_agent_built;
/// A sandbox agent token's draft to staging (moved from the sandboxes, B6a).
pub mod custom_apps_agent_draft;
/// The mark a sandbox agent token's publish leaves on its build, and its audit.
pub(crate) mod custom_apps_agent_publish;
pub mod custom_apps_build_history;
/// The console's moves of one app's production pointer, *Make Live*,
/// *Unpublish* and *promote latest*, and the error they share (moved from
/// `admin::apps::ops`, custom-apps split B6b).
pub mod custom_apps_console_moves;
/// `oxyc promote` / `oxyc rollback`, and the one function that moves
/// production's pointer for every writer.
pub mod custom_apps_promote;
pub mod custom_apps_publish;
/// The audit row of a bundle publish, and what one says of a publish token.
pub(crate) mod custom_apps_publish_audit;
pub mod custom_apps_publish_form;
pub mod custom_apps_publish_oidc;
pub mod custom_apps_publish_refusal;
pub mod custom_apps_sandbox_publish;
pub mod custom_apps_secrets;
/// The dev seed's moves through the saga: the example app made live, and the
/// demo fixture's releases published and promoted (moved from the admin
/// group's seed, custom-apps split C10a).
pub mod custom_apps_seed_moves;

/// What a move queues a build's checks through (domain CA3): the org's flags
/// and the durable run queue. Publish and promote have no surface state to
/// carry the queue yet, so this is the one place here that names its adapter,
/// as the promote checks' production follow-up does, until S1's custom-apps
/// PR hands in `oxy-server`'s `runtime_host::run_queue()`.
pub(crate) fn build_checks_producer() -> oxy_custom_apps::build_checks::task::Producer<'static> {
    oxy_custom_apps::build_checks::task::Producer {
        flags: oxy_feature_flags::port(),
        queue: &agentic_runtime::run_queue::DurableRunQueue,
    }
}
