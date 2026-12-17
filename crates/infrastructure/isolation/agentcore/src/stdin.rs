//! The stdin handed to a caller: it collects bytes and gives them to the
//! command when it is shut down or dropped, because the service takes a
//! command's whole input before it starts (no live stream).

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;
use tokio::sync::oneshot;

/// The most stdin one command takes: the port's file cap.
pub const MAX_STDIN: usize = oxy_isolation::MAX_FILE_BYTES as usize;

pub struct StdinBuf {
    bytes: Vec<u8>,
    sink: Option<oneshot::Sender<Vec<u8>>>,
}

impl StdinBuf {
    pub fn new() -> (Self, oneshot::Receiver<Vec<u8>>) {
        let (tx, rx) = oneshot::channel();
        (
            Self {
                bytes: Vec::new(),
                sink: Some(tx),
            },
            rx,
        )
    }

    fn send(&mut self) {
        if let Some(sink) = self.sink.take() {
            let _ = sink.send(std::mem::take(&mut self.bytes));
        }
    }
}

impl AsyncWrite for StdinBuf {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.sink.is_none() {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        if self.bytes.len() + buf.len() > MAX_STDIN {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "stdin is over the 64 MiB cap of this backend",
            )));
        }
        self.bytes.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.send();
        Poll::Ready(Ok(()))
    }
}

impl Drop for StdinBuf {
    fn drop(&mut self) {
        self.send();
    }
}

#[cfg(test)]
#[path = "stdin_tests.rs"]
mod tests;
