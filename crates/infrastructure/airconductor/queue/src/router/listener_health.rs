//! Whether this process's task-router listeners are connected to Postgres.
//!
//! Each [`super::PostgresTaskRouter`] holds one dedicated `LISTEN` connection
//! and reconnects it with backoff when it drops. That connection is the
//! cheapest honest answer to "can this process reach its database": it is
//! already open, it never waits on the query pool (so a busy pool cannot make
//! it look down), and losing it is noticed at once when the server closes the
//! socket, or at the next keepalive ping when the network silently drops it.
//!
//! [`listeners_down`] counts the listeners in this process that are not
//! connected right now, including one still making its first connection.
//! `oxy worker`'s `/readyz` reports not ready while it is above zero. A
//! process-wide count, read without a handle on the router, for the reason
//! [`super::LAST_PROBE_RECEIVED_MILLIS`] is one: the probe server holds no
//! reference to the router the runtime built.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

static LISTENERS_DOWN: AtomicUsize = AtomicUsize::new(0);

/// How many task-router listeners in this process are not connected: still
/// making their first connection, or reconnecting after losing one. `0` when
/// every listener is connected, and when the process runs none.
pub fn listeners_down() -> usize {
    LISTENERS_DOWN.load(Ordering::Relaxed)
}

/// One listener's place in [`listeners_down`]. Counted down from creation
/// until [`Self::connected`], and uncounted when dropped, so a listener that
/// stopped for good never holds readiness down.
#[derive(Debug)]
pub(super) struct ListenerHealth {
    connected: AtomicBool,
}

impl ListenerHealth {
    pub(super) fn new() -> Self {
        LISTENERS_DOWN.fetch_add(1, Ordering::Relaxed);
        Self {
            connected: AtomicBool::new(false),
        }
    }

    /// The connection is open and `LISTEN` was issued.
    pub(super) fn connected(&self) {
        if !self.connected.swap(true, Ordering::Relaxed) {
            LISTENERS_DOWN.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// The connection was lost; the listener is about to reconnect.
    pub(super) fn lost(&self) {
        if self.connected.swap(false, Ordering::Relaxed) {
            LISTENERS_DOWN.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Drop for ListenerHealth {
    fn drop(&mut self) {
        if !self.connected.load(Ordering::Relaxed) {
            LISTENERS_DOWN.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The count follows each listener through connect, loss, reconnect and
    /// shutdown, and a repeated signal is not counted twice. One test, because
    /// the count is process-wide.
    #[test]
    fn the_count_follows_each_listener() {
        let before = listeners_down();

        let first = ListenerHealth::new();
        let second = ListenerHealth::new();
        assert_eq!(listeners_down(), before + 2, "both start down");

        first.connected();
        first.connected();
        assert_eq!(listeners_down(), before + 1, "a connect counts once");

        second.connected();
        assert_eq!(listeners_down(), before, "both connected");

        first.lost();
        first.lost();
        assert_eq!(listeners_down(), before + 1, "a loss counts once");

        first.connected();
        assert_eq!(listeners_down(), before, "reconnected");

        second.lost();
        drop(second);
        assert_eq!(
            listeners_down(),
            before,
            "a listener that stopped while down no longer holds readiness down"
        );
        drop(first);
        assert_eq!(
            listeners_down(),
            before,
            "nor does one that stopped while up"
        );
    }
}
