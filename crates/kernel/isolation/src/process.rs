//! A command and the running process it becomes.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::error::{IsolationError, Refused};

/// What to run in an environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The program and its arguments, never parsed by a shell on the way in.
    /// `argv[0]` is looked up on the environment's `PATH`.
    pub argv: Vec<String>,
    /// Extra environment variables. Not for secrets (see the crate docs):
    /// anything else in the environment can read them.
    pub env: Vec<(String, String)>,
    /// When the backend kills it and reports [`ExitStatus::TimedOut`].
    pub timeout: Duration,
}

impl Command {
    pub fn new<I, S>(argv: I, timeout: Duration) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            env: Vec::new(),
            timeout,
        }
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Whether the command is well formed, whatever the backend: a backend
    /// calls this first and refuses with [`crate::Refused::Request`].
    pub fn validate(&self) -> Result<(), IsolationError> {
        self.check()
            .map_err(|why| IsolationError::refused(Refused::Request, why))
    }

    fn check(&self) -> Result<(), String> {
        if self.argv.is_empty() || self.argv[0].is_empty() {
            return Err("a command names a program".to_string());
        }
        if self.argv.iter().any(|a| a.contains('\0')) {
            return Err("an argument contains a NUL byte".to_string());
        }
        if self.timeout.is_zero() {
            return Err("a command has a timeout above zero".to_string());
        }
        for (k, v) in &self.env {
            let name_ok = !k.is_empty()
                && !k.as_bytes()[0].is_ascii_digit()
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !name_ok || v.contains('\0') {
                return Err(format!(
                    "environment variable {k:?} is not a plain NAME=value"
                ));
            }
        }
        Ok(())
    }
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    /// It exited with this code.
    Exited(i32),
    /// It was killed by a signal (the number, when the backend knows it), or
    /// the environment ended under it.
    Killed { signal: Option<i32> },
    /// It ran past [`Command::timeout`] and the backend killed it.
    TimedOut,
}

impl ExitStatus {
    pub fn success(&self) -> bool {
        matches!(self, ExitStatus::Exited(0))
    }

    /// The exit code, when it exited on its own.
    pub fn code(&self) -> Option<i32> {
        match self {
            ExitStatus::Exited(code) => Some(*code),
            _ => None,
        }
    }
}

/// Cancels one running command: kills it and everything it started, at once.
/// Its `exit` then resolves to [`ExitStatus::Killed`] (or to how it ended, if
/// it ended first). Cheap to clone and to call more than once; does nothing
/// once the command has ended. Not a release: the environment lives on.
///
/// What a command leaves running in the background when its leader exits
/// lives no longer than the environment: a backend ends it with the command
/// (local) or at release, the TTL or the idle end (Kubernetes, where the pod
/// goes). A caller never relies on it surviving into the next command.
#[derive(Clone)]
pub struct Kill(Arc<dyn Fn() + Send + Sync>);

impl Kill {
    pub fn new(kill: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(kill))
    }

    pub fn kill(&self) {
        (self.0)()
    }
}

impl fmt::Debug for Kill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kill")
    }
}

/// The write half handed to a caller.
pub type Stdin = Pin<Box<dyn AsyncWrite + Send>>;
/// A read half handed to a caller.
pub type Output = Pin<Box<dyn AsyncRead + Send>>;

/// A running command. Drain `stdout` and `stderr` while awaiting `exit`, and
/// drop or shut down `stdin` when the program expects end of input.
pub struct IsolatedProcess {
    pub stdin: Stdin,
    pub stdout: Output,
    pub stderr: Output,
    /// Resolves when the process has ended and its status is known.
    pub exit: BoxFuture<'static, Result<ExitStatus, IsolationError>>,
    /// Cancels it (a user's stop, a run's cancel).
    pub kill: Kill,
}

impl fmt::Debug for IsolatedProcess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IsolatedProcess").finish_non_exhaustive()
    }
}
