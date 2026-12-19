//! The engine's store contract over [`LiveAirhouse`]: every contract function against a real
//! Airhouse tenant, so the read and write SQL is proved on DuckLake over pgwire as well as on
//! the in-process DuckDB the `store::contract` tests use.
//!
//! ## Running it
//!
//! `#[ignore]`d: it needs a running Airhouse and a workspace that has a tenant there.
//!
//! ```bash
//! set -a; . ./.env; set +a     # AIRHOUSE_BASE_URL, _ADMIN_TOKEN, _WIRE_HOST, _WIRE_PORT, OXY_DATABASE_URL
//! export OXY_AIRHOUSE_OBS_INSECURE=1                      # a local Airhouse speaks no TLS
//! export OXY_AIRDYNAMIC_LIVE_WORKSPACE=<a workspace id with an Airhouse tenant>
//! cargo nextest run -p oxy-api-airdynamic --test integration \
//!     -E 'test(all_store_contracts_on_a_live_tenant)' --run-ignored only --no-capture
//! ```
//!
//! ## Isolation on a shared tenant
//!
//! The tables carry no workspace column (the tenant is the workspace), and the contract's world
//! is a constant. So each contract call gets a fresh id, and [`Isolated`] sends every
//! statement to the one live workspace with the world literal `'contract_world'` rewritten to
//! `'contract_world_<id>'`. Each call then sees only its own rows, a rerun included, and
//! nothing is deleted. The rows stay in `oxy_airdynamic` on that tenant.
//! `store::contract::all_contracts_on_one_shared_store` runs the same sequence through
//! [`Isolated`] on one DuckDB, so the isolation itself is tested without a tenant.

use crate::probed::Probed;
use async_trait::async_trait;
use oxy_airdynamic::testkit::{self, WORLD};
use oxy_api_airdynamic::{AirhouseSql, LiveAirhouse, StoreError};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const WORKSPACE_VAR: &str = "OXY_AIRDYNAMIC_LIVE_WORKSPACE";

/// An [`AirhouseSql`] pinned to one workspace, each contract call in a world of its own: every
/// statement goes to `ws`, with the world literal renamed for the call's id.
pub struct Isolated<S> {
    pub inner: S,
    pub ws: Uuid,
}

/// `sql` with the contract world renamed for the call `id`.
fn isolate(id: Uuid, sql: &str) -> String {
    let world = format!("'{WORLD}'");
    sql.replace(&world, &format!("'{WORLD}_{}'", id.simple()))
}

#[async_trait]
impl<S: AirhouseSql> AirhouseSql for Isolated<S> {
    async fn ensure(&self, _id: Uuid) -> Result<(), StoreError> {
        self.inner.ensure(self.ws).await
    }

    async fn exec(&self, id: Uuid, sql: &str) -> Result<(), StoreError> {
        self.inner.exec(self.ws, &isolate(id, sql)).await
    }

    async fn query(&self, id: Uuid, sql: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        self.inner.query(self.ws, &isolate(id, sql)).await
    }

    async fn query_routes(
        &self,
        id: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        self.inner.query_routes(self.ws, &isolate(id, sql)).await
    }
}

pub fn now_us() -> i64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
    i64::try_from(d.as_micros()).expect("micros fit")
}

/// A fresh id per contract call, named in the output so a failure can be found on the tenant.
fn call(name: &str) -> Uuid {
    let id = Uuid::new_v4();
    eprintln!("store_live: {name} in world {WORLD}_{}", id.simple());
    id
}

/// Visibility, dedupe, first-seen and idempotence.
async fn store_contracts(s: &Arc<Probed>) {
    testkit::contract_uncommitted_rows_are_invisible(s.clone(), call("uncommitted")).await;
    testkit::contract_committed_state_covers_window_keys(s.clone(), call("window_keys")).await;
    testkit::contract_first_seen_reads_first_settled_version(s.clone(), call("first_seen")).await;
    testkit::contract_score_dedupe_orders_by_observation_first(s.clone(), call("score_dedupe"))
        .await;
    testkit::contract_newest_version_ties_break_on_written_at(s.clone(), call("ties")).await;
    testkit::contract_commit_is_idempotent(s.clone(), call("commit_twice")).await;
    testkit::contract_append_is_idempotent_per_run(s.clone(), call("append_twice")).await;
}

/// The reads beyond visibility and dedupe, and value fidelity.
async fn read_contracts(s: &Arc<Probed>) {
    testkit::contract_state_at_reads_as_of(s.clone(), call("state_at")).await;
    testkit::contract_entity_first_t(s.clone(), call("entity_first_t")).await;
    testkit::contract_scored_range_and_retractions(s.clone(), call("scored")).await;
    testkit::contract_warehouse_predictions_outside_window(s.clone(), call("warehouse")).await;
    testkit::contract_world_kind_isolation(s.clone(), call("world_kind")).await;
    testkit::contract_support_newest_per_model_version(s.clone(), &**s, call("support")).await;
    testkit::contract_values_round_trip_bit_exact(s.clone(), call("values")).await;
    testkit::contract_every_batch_round_trips(s.clone(), call("every_batch")).await;
}

/// Every store contract, one after another, on one shared store.
pub async fn all_contracts(s: Arc<Probed>) {
    store_contracts(&s).await;
    read_contracts(&s).await;
}

#[tokio::test]
#[ignore = "needs a live Airhouse tenant: see the module doc"]
async fn all_store_contracts_on_a_live_tenant() {
    oxy_platform::ProcessPlatformDb::install();
    let ws: Uuid = std::env::var(WORKSPACE_VAR)
        .unwrap_or_else(|_| panic!("set {WORKSPACE_VAR} to a workspace with an Airhouse tenant"))
        .parse()
        .expect("a workspace uuid");
    let sql = Isolated {
        inner: LiveAirhouse,
        ws,
    };
    all_contracts(Arc::new(Probed::new(Arc::new(sql), now_us()))).await;
    eprintln!("store_live: all 15 store contracts passed on workspace {ws}");
}
