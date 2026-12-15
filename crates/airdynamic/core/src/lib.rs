//! The Airdynamic engine: pure, deterministic kernels. No I/O, no clock.
//! Wire items are imported from `oxy-airdynamic-wire`, never re-exported.

pub mod attribute;
pub mod batch;
pub mod checks;
pub mod cusum;
pub mod dist;
pub mod error;
pub mod group;
pub mod lag1;
pub mod normal;
pub mod ports;
pub mod reference;
pub mod score;
pub mod support;
pub mod validate;

pub use error::{IssueCode, KResult, KernelError, RowIssue};

pub const KERNEL_VERSION: &str = env!("CARGO_PKG_VERSION");
