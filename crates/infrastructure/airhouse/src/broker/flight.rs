//! Per-key single-flight for the credential cache.
//!
//! A caller that misses the cache takes the key's gate before it mints. A
//! second caller for the same key waits at the gate, and when it gets in it
//! looks at the cache again: it finds what the first one stored, so one mint
//! serves both. A failed mint stores nothing, so the next caller in simply
//! mints again. Different keys have different gates and never wait on each
//! other.
//!
//! The gate is released when the [`Flight`] drops, however the leader's future
//! ends (success, error, or being cancelled), so a cancelled leader cannot
//! strand the waiters. The map of gates is a plain `std` mutex that is never
//! held across an await, and a gate leaves the map when its last holder or
//! waiter is gone, so the map does not grow.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

type Gates<K> = Arc<Mutex<HashMap<K, Arc<AsyncMutex<()>>>>>;

/// The gates, one per key that has a mint in flight or waiting.
pub(super) struct Flights<K> {
    gates: Gates<K>,
}

impl<K: Hash + Eq + Clone> Flights<K> {
    pub(super) fn new() -> Self {
        Self {
            gates: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Wait for the key's turn to mint. Hold the returned [`Flight`] until the
    /// cache has been filled (or the mint has failed).
    pub(super) async fn enter(&self, key: &K) -> Flight<K> {
        let gate = {
            let mut gates = self.gates.lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(
                gates
                    .entry(key.clone())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        // The clone above is taken under the map lock, so `Flight::drop` can
        // tell from the reference count whether anyone is still waiting.
        //
        // The `Flight` exists before the gate is held, so a caller cancelled
        // while it waits also runs the cleanup: its clone was the last
        // reference the holder's `drop` saw as "someone is waiting".
        let mut flight = Flight {
            guard: None,
            key: key.clone(),
            gates: Arc::clone(&self.gates),
        };
        flight.guard = Some(gate.lock_owned().await);
        flight
    }

    #[cfg(test)]
    pub(super) fn open_gates(&self) -> usize {
        self.gates.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

/// The right to mint one key. Dropping it lets the next waiter in.
pub(super) struct Flight<K: Hash + Eq> {
    guard: Option<OwnedMutexGuard<()>>,
    key: K,
    gates: Gates<K>,
}

impl<K: Hash + Eq> Drop for Flight<K> {
    fn drop(&mut self) {
        // Release the gate first: the map then holds the only reference
        // unless a waiter cloned one.
        drop(self.guard.take());
        let mut gates = self.gates.lock().unwrap_or_else(|e| e.into_inner());
        if gates
            .get(&self.key)
            .is_some_and(|gate| Arc::strong_count(gate) == 1)
        {
            gates.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests;
