//! The engine's store contract (`oxy_airdynamic::testkit`), every function, over
//! `LiveAirhouseStore` on an in-process DuckDB: the same functions the in-memory fake passes.

use crate::duckdb_airhouse::DuckDbAirhouse;
use crate::probed::Probed;
use crate::store_live::{Isolated, all_contracts, now_us};
use oxy_airdynamic::testkit;
use std::sync::Arc;
use uuid::Uuid;

/// A fresh DuckDB under a store that can also put support bins.
fn store() -> Arc<Probed> {
    Arc::new(Probed::new(Arc::new(DuckDbAirhouse::new()), 1_000_000))
}

fn ws() -> Uuid {
    Uuid::new_v4()
}

#[tokio::test]
async fn uncommitted_rows_are_invisible() {
    testkit::contract_uncommitted_rows_are_invisible(store(), ws()).await;
}

#[tokio::test]
async fn committed_state_covers_window_keys() {
    testkit::contract_committed_state_covers_window_keys(store(), ws()).await;
}

#[tokio::test]
async fn first_seen_reads_first_settled_version() {
    testkit::contract_first_seen_reads_first_settled_version(store(), ws()).await;
}

#[tokio::test]
async fn score_dedupe_orders_by_observation_first() {
    testkit::contract_score_dedupe_orders_by_observation_first(store(), ws()).await;
}

#[tokio::test]
async fn newest_version_ties_break_on_written_at() {
    testkit::contract_newest_version_ties_break_on_written_at(store(), ws()).await;
}

#[tokio::test]
async fn commit_is_idempotent() {
    testkit::contract_commit_is_idempotent(store(), ws()).await;
}

#[tokio::test]
async fn append_is_idempotent_per_run() {
    testkit::contract_append_is_idempotent_per_run(store(), ws()).await;
}

#[tokio::test]
async fn state_at_reads_as_of() {
    testkit::contract_state_at_reads_as_of(store(), ws()).await;
}

#[tokio::test]
async fn entity_first_t() {
    testkit::contract_entity_first_t(store(), ws()).await;
}

#[tokio::test]
async fn scored_range_and_retractions() {
    testkit::contract_scored_range_and_retractions(store(), ws()).await;
}

#[tokio::test]
async fn warehouse_predictions_outside_window() {
    testkit::contract_warehouse_predictions_outside_window(store(), ws()).await;
}

#[tokio::test]
async fn world_kind_isolation() {
    testkit::contract_world_kind_isolation(store(), ws()).await;
}

#[tokio::test]
async fn support_newest_per_model_version() {
    let s = store();
    testkit::contract_support_newest_per_model_version(s.clone(), &*s, ws()).await;
}

#[tokio::test]
async fn values_round_trip_bit_exact() {
    testkit::contract_values_round_trip_bit_exact(store(), ws()).await;
}

#[tokio::test]
async fn every_batch_round_trips() {
    testkit::contract_every_batch_round_trips(store(), ws()).await;
}

/// Every contract in sequence on one shared DuckDB, each call in its own world through
/// [`Isolated`]: what the live suite does on a tenant, so its isolation is proved here.
#[tokio::test]
async fn all_contracts_on_one_shared_store() {
    let sql = Isolated {
        inner: DuckDbAirhouse::new(),
        ws: Uuid::new_v4(),
    };
    all_contracts(Arc::new(Probed::new(Arc::new(sql), now_us()))).await;
}
