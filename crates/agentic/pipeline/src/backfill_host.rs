//! [`BackfillHost`]: what a backfill drive runs its chunks on (domain AC0b).

use std::sync::Arc;

use agentic_runtime::state::RunObservers;

use crate::platform::PlatformContext;

/// The run's platform and the observers its chunk runs report to.
///
/// One value rather than two parameters: the drive's functions are already at
/// their argument limit. Each chunk builds its own `RuntimeState` (its cancel
/// and answer registrations live and die with the chunk) from these
/// observers, so a chunk run that fails or finishes is told to the host
/// exactly as every other run is.
#[derive(Clone)]
pub struct BackfillHost {
    pub platform: Arc<dyn PlatformContext>,
    pub observers: RunObservers,
}
