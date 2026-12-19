//! The lifecycle's error (design §7.4, Call 51). The engine never names `OxyError`; the task
//! executor in `oxy-api-airdynamic` maps this to it, using [`RunError::retryable`].

use crate::error::KernelError;
use crate::ports::PortError;
use std::fmt::Write as _;
use std::sync::Arc;

fn hex(b: &[u8; 16]) -> String {
    b.iter().fold(String::with_capacity(32), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(transparent)]
    Kernel(#[from] KernelError),
    #[error(transparent)]
    Port(#[from] PortError),
    /// The promoted revision has no compiled definition yet. The run keeps its lease until it
    /// expires; the retry waits that out (`Busy`).
    #[error("revision {revision} is not compiled yet")]
    NotCompiled { revision: Arc<str> },
    /// The production build was compiled against another schema. The run keeps its lease
    /// until it expires, as for `NotCompiled`.
    #[error(
        "build {build} has schema hash {}, but the compiled world expects {}: \
         publish a matching build with `oxyc airdynamic publish`",
        hex(.got),
        hex(.expected)
    )]
    BuildMismatch {
        build: Arc<str>,
        expected: [u8; 16],
        got: [u8; 16],
    },
    /// A module world has no production build; a publish fixes it, so the task fails rather
    /// than waits.
    #[error("world {world} has no production build: publish one with `oxyc airdynamic publish`")]
    NoBuild { world: Arc<str> },
    /// Another run holds the lease.
    #[error("another run holds the lease; retry in {retry_after_us}us")]
    Busy { retry_after_us: i64 },
    /// The lease expired before the run advanced the watermark; nothing was advanced.
    #[error("the run lost its lease before advancing the watermark")]
    LeaseLost,
}

impl RunError {
    /// Worth re-queueing: not compiled yet, a build mismatch (a publish fixes it), a busy
    /// lease, or an unavailable port. Everything else fails the task. `NoBuild` is
    /// deliberately not retryable: a retry reads the same absent build, and the fix is
    /// `oxyc airdynamic publish`, not time.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            RunError::NotCompiled { .. }
                | RunError::BuildMismatch { .. }
                | RunError::Busy { .. }
                | RunError::Port(PortError::Unavailable(_))
        )
    }
}
