//! What the coordinator does to a run's record and tells this process about
//! it, held as ports (domain AC1b).
//!
//! The coordinator writes the run record (events, statuses, suspensions, a
//! delegated child's row) through `RunLedger`, rings this process's streams
//! and fills its status cache through `RunWakes`, and tells the host's
//! observers when a root ends or stops for input. agentic-runtime implements
//! both ports; the coordinator holds them, not the `RuntimeState` behind them,
//! so it names none of the record once it leaves for its own crate (AC1).

use std::sync::Arc;

use agentic_core::run_ledger::{RunLedger, RunWakes};
use sea_orm::DatabaseConnection;

use crate::lifecycle::run_observers::RunObservers;
use crate::lifecycle::state::RuntimeState;
use crate::run_ledger::{DurableRunLedger, DurableRunWakes};

/// The coordinator's view of the run record.
#[derive(Clone)]
pub(super) struct RunRecord {
    pub(super) ledger: Arc<dyn RunLedger<DatabaseConnection>>,
    pub(super) wakes: Arc<dyn RunWakes>,
    pub(super) observers: RunObservers,
}

impl RunRecord {
    /// The runtime's adapters over `state`: the record in Postgres, `state`'s
    /// wake-ups and status cache, and the observers `state` was built with.
    pub(super) fn of(state: &Arc<RuntimeState>) -> Self {
        Self {
            ledger: Arc::new(DurableRunLedger),
            wakes: Arc::new(DurableRunWakes::new(Arc::clone(state))),
            observers: state.observers.clone(),
        }
    }
}
