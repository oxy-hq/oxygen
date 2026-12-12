//! The outbox's health gauges (`oxy_app_events_*`): a completed sweep
//! publishes the longest wait and the stale count of the marks it went
//! through, and its time. The gauges are this process's; another test's org
//! in the shared database can only raise them, so each is asserted at least
//! what this org's mark makes it.

use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use oxy_telemetry::metrics::sources::{
    APP_EVENTS_OUTBOX_OLDEST_WAIT, APP_EVENTS_OUTBOX_STALE_ORGS, APP_EVENTS_SWEEP_LAST_RUN,
};

use super::*;

#[tokio::test]
async fn a_sweep_publishes_the_outbox_health_gauges() {
    with_relay(|r| async move {
        r.publish_event("production", EVENT, "statement:1", 0).await;
        marks::mark_published(&r.t.db, r.org(), "production")
            .await
            .expect("mark");
        backdate_mark(&r, "published_at", 120).await;
        backdate_mark(&r, "pending_since", 6 * 60).await;
        let before = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_secs();

        let swept = sweep_once(&r.t.db, crate::QUEUE).await.expect("sweep");
        assert!(swept.stale.contains(&r.org()), "{swept:?}");
        assert!(APP_EVENTS_OUTBOX_OLDEST_WAIT.load(Ordering::Relaxed) >= 6 * 60);
        assert!(APP_EVENTS_OUTBOX_STALE_ORGS.load(Ordering::Relaxed) >= 1);
        assert!(APP_EVENTS_SWEEP_LAST_RUN.load(Ordering::Relaxed) >= before);
    })
    .await;
}
