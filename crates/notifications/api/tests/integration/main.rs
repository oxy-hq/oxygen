//! `oxy-api-notifications`' integration tests — one binary, per the workspace
//! rule (add a case as a `mod` here, never a new top-level `tests/*.rs`).
//!
//! These moved out of `oxy-app`'s `tests/platform/` with the notifications
//! surface. The DB-backed ones keep using
//! `oxy-app`'s harness, included by path rather than copied: it owns the per-run
//! template database and the stray-database sweep, and a second copy would drift
//! from both. Like the oxy-app binaries it serves, it requires nextest's
//! process-per-test mode; the `db-per-test` group in `.config/nextest.toml`
//! covers this binary. The Slack DM's own test (`slack_notify_dm`) went to
//! `oxy-api-slack` with its implementation (Slack contracts PR1); a delivery
//! here runs with [`NoSlack`], an org that has not connected Slack.
//!
//! The two tests that need this surface *and* the custom-app one
//! (`console_test_notification`, `notification_function_action`) are
//! `oxy-server`'s: a surface crate may not depend on another, not even for its
//! tests.

// A test that drives an agentic-http route and the notice it sends in one async
// body (`platform_notices::ask_finished`) needs a type-layout depth past the
// default 128 — the same limit, for the same reason, as `oxy-app`'s own lib.
#![recursion_limit = "256"]

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;
#[path = "../../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;
#[path = "../../../../tooling/test-utils/harness/oltp_fx.rs"]
mod oltp_fx;

mod inbox_retention;
mod notification_categories;
mod notification_devices;
mod notifications_send;
mod platform_notices;
mod test_notices;
mod with_live;

/// The Slack domain's DM port for an org that has not connected Slack: every
/// Slack delivery is `not_configured`, as it is for such an org in production.
/// The real implementation is driven by `oxy-api-slack`'s `slack_notify_dm`.
pub struct NoSlack;

#[async_trait::async_trait]
impl oxy_slack_contracts::dm::SlackDirectMessages<sea_orm::DatabaseConnection> for NoSlack {
    async fn open(
        &self,
        _db: &sea_orm::DatabaseConnection,
        _org_id: uuid::Uuid,
        _recipients: &[uuid::Uuid],
    ) -> Result<Option<Box<dyn oxy_slack_contracts::dm::SlackDmRun>>, oxy_slack_contracts::SlackError>
    {
        Ok(None)
    }
}
