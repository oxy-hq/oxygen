//! The org traffic reads against a real ClickHouse.
//!
//! The unit tests in [`super::org_apps`] hold the text of each statement, and
//! that text was exactly what they said it should be while ClickHouse refused
//! the first of the five on every call: `sum(init_ms) AS init_ms` renamed the
//! column under the `quantileIf` beside it (`ILLEGAL_AGGREGATION`, code 184).
//! Admin → Observability answered 503 for every org from the day it shipped.
//! Only a server can say a statement runs, so these run all of them.
//!
//! They use [`super::replay_revert_live_tests`]'s harness: without
//! `OXY_TEST_CLICKHOUSE_URL` each returns at once, and with
//! `OXY_TEST_REQUIRE_CLICKHOUSE=1` (CI) that is a failure instead.
//!
//! ```text
//! OXY_TEST_CLICKHOUSE_URL=http://localhost:8123 \
//!   cargo nextest run -p oxy-observability --lib -E 'test(org_apps_live)'
//! ```

use super::replay_revert_live_tests::{fresh, on_default};
use crate::store::ObservabilityStore;
use crate::types::CustomAppEventRecord;

const ORG: &str = "org-1";

/// A served `fn` request: `init_ms` is 0 when it was warm.
fn served(user: &str, duration_ms: u32, init_ms: u32, outcome: &str) -> CustomAppEventRecord {
    CustomAppEventRecord {
        timestamp_ms: chrono::Utc::now().timestamp_millis(),
        org_id: ORG.into(),
        app_id: "app-1".into(),
        build_id: "b1".into(),
        request_id: uuid::Uuid::new_v4().to_string(),
        session_id: format!("s-{user}"),
        user_id: user.into(),
        kind: "fn".into(),
        route: "orders".into(),
        status: 200,
        duration_ms,
        host_calls: 2,
        init_ms,
        bytes: 10,
        app_role: "member".into(),
        outcome: outcome.into(),
        error_kind: if outcome == "ok" { "" } else { "threw" }.into(),
        error_detail: String::new(),
        trace_id: String::new(),
        span_id: String::new(),
        environment: "production".into(),
    }
}

/// Every statement behind Admin → Observability's per-org pages and its fleet
/// list is one the server accepts, and the totals add up: start-up time summed
/// over all requests, its tail over the cold ones only.
#[tokio::test]
async fn the_org_and_fleet_reads_run_and_add_up() {
    let Some((storage, database)) = fresh() else {
        return;
    };
    storage.ensure_schema().await.expect("schema");
    // 20 warm requests, so the route passes its minimum sample, then a cold
    // one and one that failed.
    let mut events: Vec<_> = (0..20).map(|_| served("ann", 100, 0, "ok")).collect();
    events.push(served("bob", 500, 300, "ok"));
    events.push(served("", 10, 0, "error"));
    storage
        .insert_custom_app_events(events)
        .await
        .expect("insert the requests");

    let traffic = storage
        .get_org_app_traffic(ORG, 7)
        .await
        .expect("the five org statements");
    let totals = &traffic.totals;
    assert_eq!((totals.requests, totals.failed), (22, 1));
    assert_eq!((totals.people, totals.sessions, totals.apps), (2, 3, 1));
    assert_eq!(totals.wall_ms, 20 * 100 + 500 + 10);
    assert_eq!(totals.init_ms, 300, "summed over every request");
    assert_eq!(totals.cold_start_p95_ms, 300.0, "over the cold one only");
    assert_eq!((totals.host_calls, totals.bytes), (44, 220));
    assert_eq!(totals.p50_ms, 100.0);

    assert_eq!(traffic.outcomes.len(), 1, "{:?}", traffic.outcomes);
    assert_eq!(traffic.outcomes[0].outcome, "error");
    // Two when the test straddles midnight UTC.
    let by_day: u64 = traffic.by_day.iter().map(|d| d.init_ms).sum();
    assert_eq!(by_day, 300, "{:?}", traffic.by_day);
    assert_eq!(traffic.by_app.len(), 1, "{:?}", traffic.by_app);
    assert_eq!(traffic.by_app[0].cold_start_p95_ms, 300.0);
    assert_eq!(traffic.routes.len(), 1, "{:?}", traffic.routes);
    assert_eq!(traffic.routes[0].requests, 22);

    let fleet = storage
        .get_fleet_org_traffic(&[ORG.into(), "org-idle".into()], 7, 0)
        .await
        .expect("the fleet list");
    assert_eq!(fleet[ORG].requests, 22);
    assert!(!fleet.contains_key("org-idle"), "it served nothing");
    let wall = storage.get_fleet_wall_ms(7, 0).await.expect("the fleet's");
    assert_eq!(wall, totals.wall_ms);

    on_default(&storage, &format!("DROP DATABASE IF EXISTS `{database}`")).await;
}
