//! When [`super::io`] closes a process's stdin, against a hand-made process:
//! the kernel takes no tokio `io-util`, so no pipes.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll};

use futures::executor::block_on;
use futures::future::{FutureExt, poll_fn};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::io::{collect, collect_holding_stdin};
use crate::process::{ExitStatus, IsolatedProcess, Kill};

/// What the process saw of its stdin.
#[derive(Default)]
struct Seen {
    written: AtomicUsize,
    closed: AtomicBool,
    closed_before_exit: AtomicBool,
}

/// A stdin that takes every byte, or none at all (a program that never
/// reads, behind a full pipe).
struct In {
    seen: Arc<Seen>,
    takes: bool,
}

impl AsyncWrite for In {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if !self.takes {
            return Poll::Pending;
        }
        self.seen.written.fetch_add(buf.len(), Ordering::SeqCst);
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.seen.closed.store(true, Ordering::SeqCst);
        Poll::Ready(Ok(()))
    }
}

impl Drop for In {
    fn drop(&mut self) {
        self.seen.closed.store(true, Ordering::SeqCst);
    }
}

/// An output that ends at once.
struct Empty;

impl AsyncRead for Empty {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// A process that exits once it has `wants` bytes (`head -c`), or at end of
/// input when `wants` is `None` (`cat`).
fn process(seen: &Arc<Seen>, takes: bool, wants: Option<usize>) -> IsolatedProcess {
    let at_exit = Arc::clone(seen);
    let exit = poll_fn(move |cx| {
        let done = match wants {
            Some(n) => at_exit.written.load(Ordering::SeqCst) >= n,
            None => at_exit.closed.load(Ordering::SeqCst),
        };
        if !done {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let closed = at_exit.closed.load(Ordering::SeqCst);
        at_exit.closed_before_exit.store(closed, Ordering::SeqCst);
        Poll::Ready(Ok(ExitStatus::Exited(0)))
    });
    IsolatedProcess {
        stdin: Box::pin(In {
            seen: Arc::clone(seen),
            takes,
        }),
        stdout: Box::pin(Empty),
        stderr: Box::pin(Empty),
        exit: exit.boxed(),
        kill: Kill::new(|| {}),
    }
}

#[test]
fn collect_closes_stdin_at_end_of_input() {
    let seen = Arc::new(Seen::default());
    let done = block_on(collect(process(&seen, true, None), &[7; 4096], 0)).expect("collects");
    assert_eq!(done.status, ExitStatus::Exited(0));
    assert_eq!(seen.written.load(Ordering::SeqCst), 4096);
    assert!(
        seen.closed_before_exit.load(Ordering::SeqCst),
        "cat needs end of input"
    );
}

#[test]
fn holding_stdin_closes_it_only_after_the_exit() {
    let seen = Arc::new(Seen::default());
    let done = block_on(collect_holding_stdin(
        process(&seen, true, Some(4096)),
        &[7; 4096],
        0,
    ))
    .expect("collects");
    assert_eq!(done.status, ExitStatus::Exited(0));
    assert_eq!(seen.written.load(Ordering::SeqCst), 4096);
    assert!(
        !seen.closed_before_exit.load(Ordering::SeqCst),
        "end of input must not reach a program that reads a length"
    );
    assert!(
        seen.closed.load(Ordering::SeqCst),
        "closed once it has exited"
    );
}

#[test]
fn a_program_that_never_reads_does_not_hold_the_writer() {
    for hold in [false, true] {
        let seen = Arc::new(Seen::default());
        let run = process(&seen, false, Some(0));
        let done = if hold {
            block_on(collect_holding_stdin(run, &[7; 4096], 0))
        } else {
            block_on(collect(run, &[7; 4096], 0))
        };
        assert_eq!(done.expect("collects").status, ExitStatus::Exited(0));
        assert_eq!(seen.written.load(Ordering::SeqCst), 0);
    }
}
