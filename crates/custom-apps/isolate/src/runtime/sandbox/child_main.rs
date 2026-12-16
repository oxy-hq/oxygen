//! A sandbox child process's entry, `oxy function-sandbox`
//! (`crates/server/src/main.rs` runs it before anything else in `main`: no
//! `.env`, no telemetry, no Sentry client, no runtime).
//!
//! In order: check fd 3 is the socket a parent placed there, close every
//! other descriptor above the standard three that was inherited by mistake
//! but a sealed snapshot at fd 4, install that bootstrap snapshot when the
//! parent sent one, apply the OS
//! sandbox ([`super::os_sandbox`]), then serve one invocation over the socket
//! ([`super::child::serve`]), building the isolate while the parent decides
//! what to send. Nothing here logs: the child has nowhere to export to, and
//! what the parent needs to know crosses the socket or is the exit status.

use std::os::fd::FromRawFd;

use super::child::{Harness, serve};
use super::os_sandbox;
use super::process::{ChildLimits, SOCKET_FD, is_socket, keep_socket_and_snapshot};

/// The child exits with this when fd 3 is not a socket: it was not started
/// by a sandbox parent.
pub const EXIT_NO_SOCKET: i32 = 64;
/// The child exits with this when it could not apply the OS sandbox, rather
/// than run tenant code without it.
pub const EXIT_NO_SANDBOX: i32 = 78;

/// Run a child to completion; the process's exit status.
pub fn main_with(args: impl Iterator<Item = String>) -> i32 {
    if !is_socket(SOCKET_FD) {
        return EXIT_NO_SOCKET;
    }
    let snapshot = keep_socket_and_snapshot();
    let limits = ChildLimits::parse(args);
    if let Some(snapshot) = snapshot {
        super::super::engine::install_bootstrap_snapshot(snapshot);
    }
    let report = match os_sandbox::apply(&limits) {
        Ok(report) => report,
        Err(_) => return EXIT_NO_SANDBOX,
    };
    // SAFETY: fd 3 is the socket the parent placed there (checked above), and
    // nothing else in this process owns it.
    let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(SOCKET_FD) };
    serve(
        stream,
        Harness {
            cpu_tx: None,
            span: tracing::Span::none(),
            hub: sentry::Hub::current(),
            report,
            heap_limit: limits.heap_limit_bytes,
        },
    );
    0
}
