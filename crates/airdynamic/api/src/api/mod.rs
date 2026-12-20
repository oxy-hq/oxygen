//! The HTTP handlers on the workspace tree (`/api/{workspace_id}/airdynamic/…`, plan S15):
//! [`record`] (`POST …/predictions`, `…/decisions`), [`rescore`] (`POST …/rescore`) and
//! [`read`] (the `GET`s). Each parses, calls one thing and serializes; [`errors`] picks every
//! status and code.

pub mod errors;
pub mod read;
pub mod record;
pub mod rescore;

use crate::record::HttpPredictionRecorder;
use crate::store::AirhouseSql;
use crate::{
    LiveAirhouse, LiveAirhouseStore, PostgresModelRegistry, PostgresRunLedger, SystemClock,
};
use agentic_core::task_queue::TaskQueue;
use axum::extract::FromRef;
use axum::response::Response;
use oxy_access::PlatformDatabase;
use oxy_airdynamic::ports::RecordPorts;
use oxy_airdynamic::ports::control::Clock;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use std::sync::Arc;

/// The routes' state: the platform database (the guards' facts, and the connection every
/// handler works on), the queue a rescore enqueues on, the Airhouse the store writes to and
/// the clock a record stamps.
#[derive(Clone)]
pub struct AirdynamicState {
    pub platform: PlatformDatabase,
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    pub airhouse: Arc<dyn AirhouseSql>,
    pub clock: Arc<dyn Clock>,
}

impl AirdynamicState {
    /// Production: the process's Airhouse and the system clock.
    pub fn production(
        platform: PlatformDatabase,
        queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    ) -> Self {
        Self {
            platform,
            queue,
            airhouse: Arc::new(LiveAirhouse),
            clock: Arc::new(SystemClock),
        }
    }

    /// A connection to the platform database, or the 503 a handler answers without one.
    pub(crate) async fn connect(&self) -> Result<DatabaseConnection, Response> {
        self.platform.connect().await.map_err(errors::unavailable)
    }

    /// The writer over this state's ports, on `db`.
    pub(crate) fn recorder(&self, db: DatabaseConnection) -> HttpPredictionRecorder {
        let ports = RecordPorts {
            store: Arc::new(LiveAirhouseStore::new(self.airhouse.clone())),
            ledger: Arc::new(PostgresRunLedger::new(db.clone())),
            registry: Arc::new(PostgresModelRegistry::new(db.clone())),
            clock: self.clock.clone(),
        };
        HttpPredictionRecorder::new(db, ports)
    }
}

impl FromRef<AirdynamicState> for PlatformDatabase {
    fn from_ref(state: &AirdynamicState) -> Self {
        state.platform.clone()
    }
}
