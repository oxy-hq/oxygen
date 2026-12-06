//! This process's `__oxy/fn-events` subscribers, by project.
//!
//! The listener (`super::listener`) is the only caller of [`deliver`]: every
//! invalidation reaches a process through `LISTEN`, the sending process's own
//! included, so no stream is told one twice.
//!
//! Each subscriber has a buffer of its own, [`SUBSCRIBER_BUFFER`] deep. One
//! that falls that far behind is dropped rather than waited for: its stream
//! ends, and the browser's reconnect starts with `reset`, which says every
//! result is stale. A slow reader costs itself its cache, never the process
//! memory or another reader's events.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use oxy_shared::read_plane::Invalidation;
use tokio::sync::mpsc::{self, error::TrySendError};
use uuid::Uuid;

/// Invalidations one subscriber may have unread before it is dropped.
pub const SUBSCRIBER_BUFFER: usize = 64;

type Registry = Mutex<HashMap<Uuid, Vec<mpsc::Sender<Arc<Invalidation>>>>>;

fn registry() -> &'static Registry {
    static SUBS: OnceLock<Registry> = OnceLock::new();
    SUBS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Subscribe to `project_id`'s invalidations in this process. The receiver
/// closes when the subscriber is dropped for falling behind.
pub fn subscribe(project_id: Uuid) -> mpsc::Receiver<Arc<Invalidation>> {
    let (tx, rx) = mpsc::channel(SUBSCRIBER_BUFFER);
    let mut map = registry().lock().unwrap_or_else(|p| p.into_inner());
    let subs = map.entry(project_id).or_default();
    subs.retain(|s| !s.is_closed());
    subs.push(tx);
    rx
}

/// Hand an invalidation to its project's subscribers in this process, and to
/// no other project's. A project nobody here watches costs a map lookup.
pub fn deliver(i: &Invalidation) {
    let mut map = registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(subs) = map.get_mut(&i.project_id) else {
        return;
    };
    let shared = Arc::new(i.clone());
    subs.retain(|tx| match tx.try_send(shared.clone()) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            tracing::debug!(project_id = %i.project_id, "fn-events: dropped a subscriber that fell behind");
            false
        }
        Err(TrySendError::Closed(_)) => false,
    });
    if subs.is_empty() {
        map.remove(&i.project_id);
    }
}

#[cfg(test)]
mod tests {
    use oxy_shared::read_plane::{INVALIDATION_VERSION, Scope};

    use super::*;

    fn project(project_id: Uuid) -> Invalidation {
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id,
            source: "function".into(),
            scope: Scope::Project,
        }
    }

    fn entries(project_id: Uuid) -> usize {
        registry()
            .lock()
            .unwrap()
            .get(&project_id)
            .map_or(0, Vec::len)
    }

    /// A project's invalidation reaches its own subscribers, every one of
    /// them, and no other project's.
    #[tokio::test]
    async fn a_project_reaches_its_own_subscribers_only() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let (mut a1, mut a2, mut b1) = (subscribe(a), subscribe(a), subscribe(b));
        deliver(&project(a));
        assert_eq!(a1.recv().await.unwrap().project_id, a);
        assert_eq!(a2.recv().await.unwrap().project_id, a);
        assert!(b1.try_recv().is_err(), "b saw a's invalidation");
    }

    /// A subscriber that stops reading keeps the buffer it was given, then is
    /// dropped: it reads what it held, then the end. The others go on.
    #[tokio::test]
    async fn a_slow_subscriber_is_dropped_and_the_others_go_on() {
        let p = Uuid::new_v4();
        let mut slow = subscribe(p);
        for _ in 0..SUBSCRIBER_BUFFER {
            deliver(&project(p));
        }
        let mut fresh = subscribe(p);
        deliver(&project(p));
        for _ in 0..SUBSCRIBER_BUFFER {
            assert!(slow.recv().await.is_some());
        }
        assert!(
            slow.recv().await.is_none(),
            "the slow subscriber was dropped"
        );
        assert!(fresh.recv().await.is_some());
        assert_eq!(entries(p), 1);
    }

    /// A subscriber that went away is forgotten on the next invalidation or
    /// subscription of its project; a project left with none has no entry.
    #[test]
    fn a_gone_subscriber_leaves_no_entry() {
        let p = Uuid::new_v4();
        drop(subscribe(p));
        assert_eq!(entries(p), 1);
        let kept = subscribe(p);
        assert_eq!(entries(p), 1, "the closed one was pruned");
        drop(kept);
        deliver(&project(p));
        assert_eq!(entries(p), 0);
    }
}
