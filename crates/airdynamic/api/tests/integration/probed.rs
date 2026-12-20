//! [`Probed`]: a [`LiveAirhouseStore`] the engine's store contract can drive end to end. It is
//! the store itself, delegated, plus the support task's write ([`StoreProbe`]), which no engine
//! port makes. The trait and the store are both foreign to this crate, so the pairing is a
//! newtype here.

use oxy_airdynamic::batch::{DecisionBatch, PredictionBatch, StateBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, DecisionKey, Prior, ReadScope, RunKind, RunRef, StateQuery,
    SupportBins,
};
use oxy_airdynamic::rows::RunRows;
use oxy_airdynamic::testkit::{StoreProbe, run_ref};
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_api_airdynamic::{AirhouseSql, LiveAirhouseStore};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use uuid::Uuid;

pub struct Probed {
    store: LiveAirhouseStore,
    /// The next put's write and fit time: every put is fitted after the one before it.
    next_at: AtomicI64,
}

impl Probed {
    /// Puts are stamped from `first_at` on, one microsecond apart.
    pub fn new(sql: Arc<dyn AirhouseSql>, first_at: i64) -> Self {
        Self {
            store: LiveAirhouseStore::new(sql),
            next_at: AtomicI64::new(first_at),
        }
    }
}

#[async_trait::async_trait]
impl StoreProbe for Probed {
    async fn put_support(&self, ws: Uuid, world: &str, bins: SupportBins) {
        let at = self.next_at.fetch_add(1, Ordering::SeqCst);
        let run = RunRef {
            world: Arc::from(world),
            written_at_us: at,
            grain: None,
            ..run_ref(ws, &format!("support-{at}-{ws}"), RunKind::Ingest)
        };
        self.store
            .append_support(&run, &bins)
            .await
            .expect("append support bins");
        let info = CommitInfo {
            watermark: None,
            committed_at_us: at,
        };
        self.store
            .commit(&run, &info)
            .await
            .expect("commit support");
    }
}

#[async_trait::async_trait]
impl AirhouseStore for Probed {
    async fn committed(&self, s: &ReadScope) -> Result<Prior, PortError> {
        self.store.committed(s).await
    }

    async fn state_at(&self, q: &StateQuery) -> Result<StateBatch, PortError> {
        self.store.state_at(q).await
    }

    async fn support(
        &self,
        workspace_id: Uuid,
        world: &str,
        producers: &[Arc<str>],
    ) -> Result<Vec<SupportBins>, PortError> {
        self.store.support(workspace_id, world, producers).await
    }

    async fn predictions_by_id(
        &self,
        workspace_id: Uuid,
        world: &str,
        ids: &[[u8; 16]],
    ) -> Result<Vec<PredictionBatch>, PortError> {
        self.store.predictions_by_id(workspace_id, world, ids).await
    }

    async fn decisions_by_key(
        &self,
        workspace_id: Uuid,
        world: &str,
        world_kind: WorldKind,
        keys: &[DecisionKey],
    ) -> Result<DecisionBatch, PortError> {
        self.store
            .decisions_by_key(workspace_id, world, world_kind, keys)
            .await
    }

    async fn append(&self, run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError> {
        self.store.append(run, rows).await
    }

    async fn commit(&self, run: &RunRef, c: &CommitInfo) -> Result<(), PortError> {
        self.store.commit(run, c).await
    }
}
