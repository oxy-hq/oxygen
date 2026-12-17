//! The idle timeout, kept on the server side. The reaper is the claim's
//! `spec.lifecycle.shutdownTime`: it is `idle` ahead of the last use and never
//! past the TTL deadline. While a command runs it is pushed forward every
//! third of the idle timeout, and when one starts or ends, so a running
//! command is use however long it runs, and a worker that dies leaves the
//! reaper at most `idle` from firing.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use oxy_isolation::IsolationError;

use crate::claim::shutdown_time;
use crate::cluster::Cluster;

/// The shortest push interval, so a one-second idle timeout does not hammer the API.
const MIN_TICK: Duration = Duration::from_millis(250);

/// How often the reaper is pushed while a command runs: a third of `idle`.
pub fn tick_every(idle: Duration) -> Duration {
    (idle / 3).max(MIN_TICK)
}

#[derive(Default)]
struct State {
    running: usize,
    ticker: bool,
}

pub struct Idle {
    cluster: Cluster,
    claim: String,
    idle: Duration,
    expires_at: DateTime<Utc>,
    state: Mutex<State>,
    gone: std::sync::atomic::AtomicBool,
}

/// Held while a command runs; ends the use when dropped.
pub struct ExecGuard(Option<Arc<Idle>>);

impl Drop for ExecGuard {
    fn drop(&mut self) {
        if let Some(idle) = self.0.take() {
            idle.end();
        }
    }
}

enum Pushed {
    Done,
    Gone,
}

impl Idle {
    pub fn new(
        cluster: Cluster,
        claim: String,
        idle: Duration,
        expires_at: DateTime<Utc>,
    ) -> Arc<Self> {
        Arc::new(Self {
            cluster,
            claim,
            idle,
            expires_at,
            state: Mutex::new(State::default()),
            gone: false.into(),
        })
    }

    /// The environment is released or known gone: stop pushing.
    pub fn mark_gone(&self) {
        self.gone.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn is_gone(&self) -> bool {
        self.gone.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Start the idle clock now: acquiring can take longer than a short idle
    /// timeout, and the claim was made with the deadline of its creation.
    pub async fn restart(&self) -> Result<(), IsolationError> {
        match self.push().await? {
            Pushed::Done => Ok(()),
            Pushed::Gone => {
                self.mark_gone();
                Err(self.gone_error())
            }
        }
    }

    /// A command is starting: push the reaper, and keep pushing until it ends.
    pub async fn begin(self: &Arc<Self>) -> Result<ExecGuard, IsolationError> {
        if self.is_gone() {
            return Err(self.gone_error());
        }
        match self.push().await {
            Ok(Pushed::Done) => {}
            Ok(Pushed::Gone) => {
                self.mark_gone();
                return Err(self.gone_error());
            }
            Err(e) => return Err(e),
        }
        let start_ticker = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.running += 1;
            !std::mem::replace(&mut state.ticker, true)
        };
        if start_ticker {
            let this = Arc::clone(self);
            tokio::spawn(async move { this.tick().await });
        }
        Ok(ExecGuard(Some(Arc::clone(self))))
    }

    fn gone_error(&self) -> IsolationError {
        IsolationError::Gone(format!(
            "{} no longer exists (its ttl or idle timeout ran?)",
            self.claim
        ))
    }

    /// A command ended: when it was the last, the idle clock starts from now.
    fn end(self: &Arc<Self>) {
        let last = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.running = state.running.saturating_sub(1);
            state.running == 0
        };
        if !last || self.is_gone() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let this = Arc::clone(self);
        handle.spawn(async move {
            match this.push().await {
                Ok(Pushed::Gone) => this.mark_gone(),
                Ok(Pushed::Done) => {}
                Err(e) => tracing::warn!(claim = %this.claim, error = %e, "could not restart the idle clock"),
            }
        });
    }

    async fn tick(self: Arc<Self>) {
        loop {
            tokio::time::sleep(tick_every(self.idle)).await;
            {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if state.running == 0 || self.is_gone() {
                    state.ticker = false;
                    return;
                }
            }
            match self.push().await {
                Ok(Pushed::Done) => {}
                Ok(Pushed::Gone) => {
                    self.mark_gone();
                    self.state.lock().unwrap_or_else(|p| p.into_inner()).ticker = false;
                    return;
                }
                Err(e) => {
                    tracing::warn!(claim = %self.claim, error = %e, "could not push the idle deadline")
                }
            }
        }
    }

    async fn push(&self) -> Result<Pushed, IsolationError> {
        let at = shutdown_time(Utc::now(), self.expires_at, Some(self.idle));
        match self.cluster.set_shutdown(&self.claim, at).await? {
            true => Ok(Pushed::Done),
            false => Ok(Pushed::Gone),
        }
    }
}

#[cfg(test)]
#[path = "idle_tests.rs"]
mod tests;
