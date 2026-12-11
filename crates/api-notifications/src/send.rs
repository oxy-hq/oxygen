//! `oxy_notifications::send` plus the one thing it cannot do: deliver
//! inline.
//!
//! A send with no workspace has no run to queue the delivery under, so it is
//! delivered here, in the request. Delivery is the push, email and Slack
//! transport, which is this crate's; everything else is re-exported.

use oxy_notifications::ports::DeliveryQueue;
use oxy_slack_contracts::dm::SlackDirectMessages;
use sea_orm::DatabaseConnection;

use super::catalog::live::LiveBuildsPort;

use oxy_notifications::send::{Outgoing, SendError, Sent};

/// Send one notification; deliver it inline when it has no workspace to queue
/// the delivery under. See [`oxy_notifications::send::send`] for the
/// order of writes. The delivery is queued through `queue`, the run queue
/// `oxy-server` hands in (domain S1); an inline delivery DMs through `slack`,
/// the Slack domain's port (Slack contracts PR1), and reads an app's catalogue
/// through `live`, the custom-apps `LiveBuilds` port.
pub async fn send(
    db: &DatabaseConnection,
    queue: &DeliveryQueue,
    live: &LiveBuildsPort,
    slack: &dyn SlackDirectMessages<DatabaseConnection>,
    out: Outgoing,
) -> Result<Sent, SendError> {
    let inline = out.workspace_id.is_none();
    let sent =
        oxy_notifications::send::send(db, &super::inbox_store::OltpInbox, queue, out).await?;
    if !sent.deduplicated && sent.recipients > 0 && inline {
        // Best-effort: the inbox row is written, and that is the contract.
        let report = super::delivery::deliver_send(db, live, sent.id, slack).await;
        tracing::info!(send = %sent.id, ?report, "notification delivered inline");
    }
    Ok(sent)
}
