use oxy_airdynamic::ports::control::Clock;
use std::sync::atomic::{AtomicI64, Ordering};

/// A settable clock, in UTC micros.
#[derive(Debug, Default)]
pub(crate) struct FakeClock(AtomicI64);

impl FakeClock {
    pub(crate) fn at(now_us: i64) -> Self {
        Self(AtomicI64::new(now_us))
    }
    pub(crate) fn set(&self, now_us: i64) {
        self.0.store(now_us, Ordering::SeqCst);
    }
    pub(crate) fn advance(&self, by_us: i64) {
        self.0.fetch_add(by_us, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_us(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}
