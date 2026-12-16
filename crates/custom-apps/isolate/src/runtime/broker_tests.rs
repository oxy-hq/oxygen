//! The broker's hold on a child process: killed when the run no longer wants
//! it, never left behind.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::TerminateOnDrop;
use crate::runtime::engine::TerminateHandle;
use crate::runtime::launch::ChildEnd;

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<&'static str>>>);

impl Seen {
    fn all(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

impl ChildEnd for Seen {
    fn kill(&self) {
        self.0.lock().unwrap().push("kill");
    }

    fn reported(&self) {
        self.0.lock().unwrap().push("reported");
    }
}

impl TerminateHandle for Seen {
    fn terminate(&self) {
        self.0.lock().unwrap().push("terminate");
    }
}

fn guard(seen: &Seen, finished: bool) -> TerminateOnDrop {
    TerminateOnDrop {
        handle: Some(Box::new(seen.clone())),
        child: Some(Box::new(seen.clone())),
        cancelled: Arc::new(AtomicBool::new(false)),
        finished,
    }
}

/// Cancelled, timed out past its grace, or dropped by a caller that hung
/// up: the run is told to stop, then its child is killed.
#[test]
fn a_run_that_did_not_finish_terminates_then_kills_its_child() {
    let seen = Seen::default();
    let cancelled = {
        let guard = guard(&seen, false);
        guard.cancelled.clone()
    };
    assert_eq!(seen.all(), ["terminate", "kill"]);
    assert!(cancelled.load(Ordering::Relaxed));
}

/// A child that reported is given its linger to exit, not killed at once.
#[test]
fn a_run_that_finished_lets_its_child_exit() {
    let seen = Seen::default();
    drop(guard(&seen, true));
    assert_eq!(seen.all(), ["reported"]);
}
