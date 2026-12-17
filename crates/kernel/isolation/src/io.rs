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
    let IsolatedProcess {
        mut stdin,
        mut stdout,
        mut stderr,
        exit,
        kill: _,
    } = process;
    // Owns stdin and drops it once written: some writers (tokio's
    // `ChildStdin`) only close the pipe on drop, so a shutdown alone would
    // leave `cat` waiting for more.
    let feed = async move {
        let _ = write_all(stdin.as_mut(), input).await;
        let _ = poll_fn(|cx| stdin.as_mut().poll_shutdown(cx)).await;
        drop(stdin);
    };
    let out = read_capped(stdout.as_mut(), stdout_cap);
    let err = read_capped(stderr.as_mut(), STDERR_CAP);
    let ((), out, err, status) = futures::join!(feed, out, err, exit);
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
