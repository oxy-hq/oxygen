//! The loop that keeps the queue's copy of each app's function pauses and
//! switch equal to the apps' maps, and of the org kill switch equal to the
//! flag: one pass of each at boot, then the apps' every
//! [`function_hold_reconcile::INTERVAL`] and the org switch's every
//! [`org_function_hold::INTERVAL`], until shutdown. The passes are
//! `oxy-api-custom-apps`' (`admin::apps::function_hold_reconcile` and
//! `admin::apps::org_function_hold`); this is only their process-lifetime
//! loop, started by the boot job `custom_app_function_hold_reconcile`
//! (`custom_apps_seams`).
//!
//! **Why an in-process loop and not a `TaskSpec`.** The pass is an idempotent
//! compare that writes only an app that differs, under that app's row lock, so
//! every replica running it is harmless, as for the token-usage prune. A pass
//! lost with a pod is redone by the next one a minute later.

use oxy_api_custom_apps::admin::apps::{function_hold_reconcile, org_function_hold};
use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

/// Start the loop. Best-effort: a failed pass is logged and the next one
/// tries again.
pub(crate) fn spawn(db: DatabaseConnection, shutdown: CancellationToken) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(function_hold_reconcile::INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut org_tick = tokio::time::interval(org_function_hold::INTERVAL);
        org_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = tick.tick() => pass(&db).await,
                _ = org_tick.tick() => org_pass(&db).await,
                _ = shutdown.cancelled() => return,
            }
        }
    });
}

async fn org_pass(db: &DatabaseConnection) {
    match org_function_hold::reconcile_orgs(db).await {
        Ok(pass) if pass.held + pass.released == 0 => {}
        // The switch changed (or an app came or went under it): worth a line,
        // since it held or freed queued runs.
        Ok(pass) => tracing::info!(
            held = pass.held,
            released = pass.released,
            waiting = pass.waiting,
            "org function hold reconcile: the queue's copy of pause_app_functions changed"
        ),
        Err(e) => tracing::warn!(
            error = %e,
            "org function hold reconcile failed; will retry on the next pass"
        ),
    }
}

async fn pass(db: &DatabaseConnection) {
    match function_hold_reconcile::reconcile_all(db).await {
        Ok(0) => {}
        // A copy that differed means a write skipped the mirror (a pause
        // running out is no difference): worth a line, since it held or freed
        // queued runs.
        Ok(apps) => tracing::warn!(
            apps,
            "function hold reconcile: rewrote the queue's copy of app function pauses (or an \
             app's switch) that differed from the apps' maps"
        ),
        Err(e) => {
            tracing::warn!(error = %e, "function hold reconcile failed; will retry on the next pass")
        }
    }
}
