//! Fan-out of `oxy_run_events` notifications into this process's stream
//! registry.
//!
//! The listener is started before the `RuntimeState` whose streams it wakes
//! exists (`oxy-app` builds the router first and the state around it), so the
//! sink is bound late through [`RunEventWaker`]. Until it is bound, or when no
//! stream here is parked on the run named, a notification is dropped on the
//! floor: the stream's timer still delivers, so nothing hangs.
//!
//! Public for runtime's integration group, whose cases pair it with the
//! lifecycle's `RemoteWakes` (domain AC1e-0c): a unit test here would name
//! the run side, which the queue does not.

use std::sync::{Arc, RwLock};

use agentic_core::airconductor::RunEventWaker;

pub struct RunEventFanout {
    waker: RwLock<Option<Arc<dyn RunEventWaker>>>,
}

impl Default for RunEventFanout {
    fn default() -> Self {
        Self::new()
    }
}

impl RunEventFanout {
    /// A fanout with no waker bound: every notification drops until
    /// [`Self::bind`].
    pub fn new() -> Self {
        Self {
            waker: RwLock::new(None),
        }
    }

    /// Route every later notification to `waker`. Rebinding replaces.
    pub fn bind(&self, waker: Arc<dyn RunEventWaker>) {
        *self.waker.write().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }

    fn waker(&self) -> Option<Arc<dyn RunEventWaker>> {
        self.waker.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Deliver one notification. The payload is the run id and nothing else;
    /// anything empty is ignored. Returns whether a stream here was woken.
    pub fn deliver(&self, payload: &str) -> bool {
        let run_id = payload.trim();
        if run_id.is_empty() {
            return false;
        }
        match self.waker() {
            Some(waker) => waker.wake_run(run_id),
            None => false,
        }
    }

    /// The listener (re)connected: notifications sent while it was down are
    /// lost server-side, so every parked stream reads once to catch up —
    /// the stream-side twin of the `Wake::All` the task waiters get.
    pub fn catch_up(&self) {
        if let Some(waker) = self.waker() {
            waker.wake_all_runs();
        }
    }
}
