//! When a persistent tenant client is closed.
//!
//! An open connection keeps its Airhouse instance alive. Past its maximum
//! lifetime (2h in prod) an instance takes no new sessions, but it holds its
//! memory until its last session closes. Clients that stayed open for the life
//! of the process therefore kept old instances in memory, and the analytics
//! data plane ran out of it (prod 2026-12-29).
//!
//! So a client closes once it has been unused for [`IDLE_LIMIT`], or once it is
//! [`MAX_AGE`] old even if it is in constant use. A client that a caller still
//! holds is never closed under it: the registry only lets go of its own
//! reference, and the connection closes when the last holder drops theirs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use super::{Cell, Key, registry};

/// The default of the query pool too (`OXY_AIRHOUSE_POOL_IDLE_SECS`).
const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);

/// Bounds how long a client in constant use can keep an instance past the
/// instance's own lifetime.
const MAX_AGE: Duration = Duration::from_secs(30 * 60);

const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// When a client was opened and last handed out.
pub(super) struct Usage {
    opened: Instant,
    last_used: Mutex<Instant>,
}

impl Usage {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            opened: now,
            last_used: Mutex::new(now),
        }
    }

    pub(super) fn touch(&self) {
        *self
            .last_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    pub(super) fn is_too_old(&self) -> bool {
        self.opened.elapsed() >= MAX_AGE
    }

    fn is_idle(&self) -> bool {
        let last_used = *self
            .last_used
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        last_used.elapsed() >= IDLE_LIMIT
    }
}

/// Start the process's one sweeper, on the first checkout.
pub(super) fn ensure_sweeper() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        tokio::spawn(async {
            loop {
                tokio::time::sleep(SWEEP_EVERY).await;
                let closed = sweep(&mut *registry().lock().await);
                if closed > 0 {
                    tracing::info!(closed, "airhouse tenant clients closed: idle or too old");
                }
            }
        });
    });
}

/// Drop every client nobody holds that is idle or too old; returns how many.
///
/// The caller holds the registry lock, and a checkout takes its reference to
/// the cell under that lock, so a cell with one reference is not being handed
/// out. A cell with no client yet is left alone.
fn sweep(clients: &mut HashMap<Key, Cell>) -> usize {
    let before = clients.len();
    clients.retain(|_, cell| {
        let Some(client) = cell.get() else {
            return true;
        };
        let held = Arc::strong_count(cell) > 1 || Arc::strong_count(client) > 1;
        held || !(client.usage.is_idle() || client.usage.is_too_old())
    });
    before - clients.len()
}

#[cfg(test)]
mod tests;
