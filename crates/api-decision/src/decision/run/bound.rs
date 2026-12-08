//! The work before the module opens, under the run's stop (DE-06): listing the entities and
//! reading and fitting the platform inputs can hang on a warehouse, so the run's cancel and
//! its deadline cut them as they cut the engine.

use std::future::Future;
use std::time::Instant;

use tokio_util::sync::CancellationToken;

use super::super::hooks::LOADER_ALLOWANCE;
use super::{Closing, wall_time};

/// Why `work` did not finish.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::decision) enum Stopped {
    /// The task's token: a Stop, or a lost claim (`executor::close` tells them apart).
    Cancelled,
    /// The cut-off passed first.
    Deadline,
}

impl Stopped {
    /// The closing it ends the run with: a cancel as any cancel does, the deadline as a
    /// loader or open failure past it does ([`wall_time`]).
    pub(super) fn closing(self, prior_batches: i32) -> Closing {
        match self {
            Stopped::Cancelled => Closing::Cancelled,
            Stopped::Deadline => wall_time(prior_batches),
        }
    }
}

/// `work`, unless the cancel or `cut_at` comes first. A cancel wins over a passed cut-off
/// (an explicit ask wins, as at the engine's stop checks); with no `cut_at` only the cancel
/// stops it.
pub(in crate::decision) async fn until_stop<T>(
    work: impl Future<Output = T>,
    cancel: &CancellationToken,
    cut_at: Option<Instant>,
) -> Result<T, Stopped> {
    let deadline = async {
        match cut_at {
            Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Stopped::Cancelled),
        _ = deadline => Err(Stopped::Deadline),
        out = work => Ok(out),
    }
}

/// When the reads before the module are cut: at the deadline, except that a re-claim with
/// stored batches gets [`LOADER_ALLOWANCE`] from its claim however late it is, as its
/// loaders do, so it still reaches the engine and ends `partial` with them (review I1).
/// A run with nothing stored has nothing to keep, so its wall cap holds.
pub(in crate::decision) fn prepare_cut(
    deadline: Instant,
    claimed: Instant,
    prior_batches: i32,
) -> Instant {
    match prior_batches {
        0 => deadline,
        _ => deadline.max(claimed + LOADER_ALLOWANCE),
    }
}
