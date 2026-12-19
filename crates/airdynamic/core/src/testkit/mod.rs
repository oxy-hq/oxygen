//! The port contract as functions over `Arc<dyn Port>`. The in-memory fakes run it in this
//! crate's tests, and each real adapter reruns the same functions against its backend, so the
//! fakes and the adapters are held to one meaning. Nothing here names a fake: what a port
//! alone cannot express (stalling a lease, reading back the check summary, writing support
//! bins) goes through [`LedgerProbe`] and [`StoreProbe`], which each backend implements.
//!
//! Each `contract_*` takes its own workspace id and derives every run id from it, so a
//! shared, non-empty backend can run the suite with a fresh id per call.

mod fixtures;
mod ledger;
mod reads;
mod rows;
mod store;
mod values;

pub use fixtures::{WORLD, WS, job, run_at, run_ref, scope_all, stamp};
pub use ledger::*;
pub use reads::*;
pub use store::*;
pub use values::*;
