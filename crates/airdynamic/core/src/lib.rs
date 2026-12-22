//! The Airdynamic engine. The maths stays pure: the kernels are deterministic functions over
//! columnar batches, with no I/O and no clock. The lifecycle does I/O only through the traits
//! in [`ports`] (and reads time only from its `Clock`), so the same inputs and the same clock
//! give bit-identical outputs. Wire items are imported from `oxy-airdynamic-wire`, never
//! re-exported.

pub mod attribute;
pub mod batch;
pub mod checks;
pub mod cusum;
pub mod dist;
pub mod entities;
pub mod error;
pub mod gate;
pub mod grain;
pub mod group;
pub mod lag1;
pub mod migration;
pub mod normal;
pub mod observation;
pub mod ports;
pub mod prediction;
pub mod reference;
pub mod rows;
pub mod run;
pub mod run_error;
pub mod score;
pub mod scoring;
pub mod support;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod validate;

pub use crate::migration::AirdynamicMigrator;
pub use error::{IssueCode, KResult, KernelError, RowIssue};

pub const KERNEL_VERSION: &str = env!("CARGO_PKG_VERSION");
