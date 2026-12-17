//! Driving an [`IsolatedProcess`] to its end without tokio's `io-util`
//! feature, which the kernel does not take: the default file operations on
//! [`crate::IsolatedEnv`] run over exec and need to feed and drain one.

use std::pin::Pin;

use futures::future::poll_fn;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::error::IsolationError;
use crate::process::{ExitStatus, IsolatedProcess};

/// What a process left behind. `stdout_truncated` is set when it wrote more
/// than the cap the caller drained it with; the rest was read and dropped, so
/// the process never blocks on a full pipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collected {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr: Vec<u8>,
}

/// Most of a process's stderr kept by [`collect`]: enough for an error message.
const STDERR_CAP: usize = 64 * 1024;

/// Write `input` to the process's stdin and close it, drain stdout (keeping at
/// most `stdout_cap` bytes) and stderr, and wait for the exit status. A
/// program that exits without reading all of its input is not an error here.
pub async fn collect(
    process: IsolatedProcess,
    input: &[u8],
    stdout_cap: usize,
) -> Result<Collected, IsolationError> {
    gather(process, input, stdout_cap, StdinEnd::AtEndOfInput).await
}

/// [`collect`] for a program that reads a length it was told (`head -c N`):
/// stdin stays open until the program exits, so nothing depends on end of
/// input reaching it. Over Kubernetes exec it may not: closing stdin can
/// overtake input still in flight between the API server and the kubelet,
/// so a fast writer loses the tail. In-cluster on oxy-dev (EKS 1.36,
/// 2026-12-17), 3 MiB through `cat` arrived as 729 KiB to 790 KiB.
pub async fn collect_holding_stdin(
    process: IsolatedProcess,
    input: &[u8],
    stdout_cap: usize,
) -> Result<Collected, IsolationError> {
    gather(process, input, stdout_cap, StdinEnd::AfterExit).await
}

/// When [`gather`] closes stdin.
#[derive(Clone, Copy)]
enum StdinEnd {
    /// Once `input` is written: the program reads to end of input.
    AtEndOfInput,
    /// Once the program has exited.
    AfterExit,
}

async fn gather(
    process: IsolatedProcess,
    input: &[u8],
    stdout_cap: usize,
    end: StdinEnd,
) -> Result<Collected, IsolationError> {
    let IsolatedProcess {
        mut stdin,
        mut stdout,
        mut stderr,
        exit,
        kill: _,
    } = process;
    // Writing stops at the exit: a program that never reads its input would
    // otherwise hold a writer whose pipe nobody drains (Kubernetes exec's
    // in-memory pipe stays open after the process ends).
    let (exited, exited_rx) = futures::channel::oneshot::channel::<()>();
    let exit = async move {
        let status = exit.await;
        let _ = exited.send(());
        status
    };
    let feed = async move {
        {
            let write = write_all(stdin.as_mut(), input);
            futures::pin_mut!(write);
            let _ = futures::future::select(write, exited_rx).await;
        }
        match end {
            // Owns stdin and drops it once written: some writers (tokio's
            // `ChildStdin`) only close the pipe on drop, so a shutdown alone
            // would leave `cat` waiting for more.
            StdinEnd::AtEndOfInput => {
                let _ = poll_fn(|cx| stdin.as_mut().poll_shutdown(cx)).await;
                None
            }
            StdinEnd::AfterExit => Some(stdin),
        }
    };
    let out = read_capped(stdout.as_mut(), stdout_cap);
    let err = read_capped(stderr.as_mut(), STDERR_CAP);
    let (held, out, err, status) = futures::join!(feed, out, err, exit);
    drop(held);
    let (stdout, stdout_truncated) = out;
    let (stderr, _) = err;
    Ok(Collected {
        status: status?,
        stdout,
        stdout_truncated,
        stderr,
    })
}

/// Write every byte of `buf`.
pub async fn write_all(
    mut writer: Pin<&mut (dyn AsyncWrite + Send)>,
    mut buf: &[u8],
) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = poll_fn(|cx| writer.as_mut().poll_write(cx, buf)).await?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
    }
    poll_fn(|cx| writer.as_mut().poll_flush(cx)).await
}

/// Read to end of stream, keeping the first `cap` bytes. Returns them and
/// whether there were more. A read error ends the stream: the exit status is
/// what reports a failed process.
pub async fn read_capped(
    mut reader: Pin<&mut (dyn AsyncRead + Send)>,
    cap: usize,
) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let mut buf = ReadBuf::new(&mut chunk);
        let read = poll_fn(|cx| reader.as_mut().poll_read(cx, &mut buf)).await;
        let n = buf.filled().len();
        if read.is_err() || n == 0 {
            return (kept, truncated);
        }
        let room = cap.saturating_sub(kept.len());
        kept.extend_from_slice(&buf.filled()[..n.min(room)]);
        truncated |= n > room;
    }
}
