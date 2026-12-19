//! The audit and usage record: [`Metered`] wraps any port and reports every
//! acquire, refusal, exec and release to a [`UsageSink`]. `oxy-server` wraps
//! the port it installs, so no caller can run isolated work unrecorded.
//!
//! What it does not have yet: CPU seconds and peak memory. A backend that can
//! read them (a cgroup inside the guest, a provider's bill) will add them to
//! [`UsageEvent::Released`]; until then they are `None`, never guessed.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::FutureExt;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::error::IsolationError;
use crate::files::FileEntry;
use crate::grant::{BackendInfo, Grant};
use crate::process::{Command, ExitStatus, IsolatedProcess};
use crate::request::{AcquireRequest, Level, Owner, Profile};
use crate::{CodeRun, IsolatedEnv, Isolation, Language};

/// One thing that happened, with who it happened for.
#[derive(Debug, Clone, PartialEq)]
pub enum UsageEvent {
    Acquired {
        env_id: String,
        backend: &'static str,
        level: Level,
        owner: Owner,
        profile: Profile,
        purpose: String,
        /// From the call to the environment being ready.
        waited: Duration,
        /// Whether this was a re-attach to an environment acquired earlier.
        reattached: bool,
    },
    Refused {
        backend: &'static str,
        owner: Owner,
        profile: Profile,
        purpose: String,
        error: IsolationError,
    },
    Exec {
        env_id: String,
        owner: Owner,
        /// The program and its arguments. Code passed as an argument is here
        /// in full: a sink that keeps events for long hashes it.
        argv: Vec<String>,
        status: Result<ExitStatus, IsolationError>,
        took: Duration,
        stdin_bytes: u64,
        stdout_bytes: u64,
        stderr_bytes: u64,
    },
    Released {
        env_id: String,
        owner: Owner,
        /// The profile it was acquired for (`reattach` for a re-attach).
        profile: Profile,
        /// From acquire (or re-attach) to release, as this process saw it.
        held: Duration,
        cpu_seconds: Option<f64>,
        peak_memory_mib: Option<u32>,
    },
}

/// Where usage goes: a log line, an audit table, a bill. Must not block.
pub trait UsageSink: Send + Sync {
    fn record(&self, event: UsageEvent);
}

/// A port that reports everything to a sink and otherwise does exactly what
/// the port inside does.
pub struct Metered {
    inner: Arc<dyn Isolation>,
    sink: Arc<dyn UsageSink>,
}

impl Metered {
    pub fn new(inner: Arc<dyn Isolation>, sink: Arc<dyn UsageSink>) -> Self {
        Self { inner, sink }
    }

    fn wrap(
        &self,
        got: Result<Box<dyn IsolatedEnv>, IsolationError>,
        started: Instant,
        who: (Owner, Profile, String),
        reattached: bool,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let backend = self.inner.backend().name;
        let (owner, profile, purpose) = who;
        match got {
            Ok(env) => {
                self.sink.record(UsageEvent::Acquired {
                    env_id: env.id().to_string(),
                    backend,
                    level: env.grant().level,
                    owner,
                    profile: profile.clone(),
                    purpose,
                    waited: started.elapsed(),
                    reattached,
                });
                Ok(Box::new(MeteredEnv {
                    inner: Some(env),
                    owner,
                    profile,
                    sink: self.sink.clone(),
                    since: Instant::now(),
                }))
            }
            Err(error) => {
                self.sink.record(UsageEvent::Refused {
                    backend,
                    owner,
                    profile,
                    purpose,
                    error: error.clone(),
                });
                Err(error)
            }
        }
    }
}

#[async_trait]
impl Isolation for Metered {
    fn backend(&self) -> BackendInfo {
        self.inner.backend()
    }

    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let who = (
            request.owner,
            request.profile.clone(),
            request.purpose.clone(),
        );
        let started = Instant::now();
        let got = self.inner.acquire(request).await;
        self.wrap(got, started, who, false)
    }

    async fn attach(
        &self,
        id: &str,
        owner: &Owner,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let started = Instant::now();
        let got = self.inner.attach(id, owner).await;
        let who = (*owner, Profile::new("reattach"), String::new());
        self.wrap(got, started, who, true)
    }
}

struct MeteredEnv {
    /// `None` only after release, which consumes it.
    inner: Option<Box<dyn IsolatedEnv>>,
    owner: Owner,
    profile: Profile,
    sink: Arc<dyn UsageSink>,
    since: Instant,
}

impl MeteredEnv {
    fn env(&self) -> &dyn IsolatedEnv {
        self.inner.as_deref().expect("used after release")
    }
}

#[async_trait]
impl IsolatedEnv for MeteredEnv {
    fn id(&self) -> &str {
        self.env().id()
    }

    fn grant(&self) -> &Grant {
        self.env().grant()
    }

    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        let argv = command.argv.clone();
        let started = Instant::now();
        let process = match self.env().exec(command).await {
            Ok(process) => process,
            Err(error) => {
                self.sink.record(UsageEvent::Exec {
                    env_id: self.id().to_string(),
                    owner: self.owner,
                    argv,
                    status: Err(error.clone()),
                    took: started.elapsed(),
                    stdin_bytes: 0,
                    stdout_bytes: 0,
                    stderr_bytes: 0,
                });
                return Err(error);
            }
        };
        let counts = Arc::new([AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)]);
        let IsolatedProcess {
            stdin,
            stdout,
            stderr,
            exit,
            kill,
        } = process;
        let sink = self.sink.clone();
        let env_id = self.id().to_string();
        let owner = self.owner;
        let tally = counts.clone();
        let exit = async move {
            let status = exit.await;
            let read = |i: usize| tally[i].load(Ordering::Relaxed);
            sink.record(UsageEvent::Exec {
                env_id,
                owner,
                argv,
                status: status.clone(),
                took: started.elapsed(),
                stdin_bytes: read(0),
                stdout_bytes: read(1),
                stderr_bytes: read(2),
            });
            status
        }
        .boxed();
        Ok(IsolatedProcess {
            stdin: Box::pin(Counted::new(stdin, counts.clone(), 0)),
            stdout: Box::pin(Counted::new(stdout, counts.clone(), 1)),
            stderr: Box::pin(Counted::new(stderr, counts, 2)),
            exit,
            kill,
        })
    }

    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), IsolationError> {
        self.env().put_file(path, bytes).await
    }

    async fn get_file(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, IsolationError> {
        self.env().get_file(path, max_bytes).await
    }

    async fn list(&self, dir: &str) -> Result<Vec<FileEntry>, IsolationError> {
        self.env().list(dir).await
    }

    async fn run_code(
        &self,
        language: Language,
        code: &str,
        timeout: Duration,
    ) -> Result<CodeRun, IsolationError> {
        self.env().run_code(language, code, timeout).await
    }

    async fn release(mut self: Box<Self>) -> Result<(), IsolationError> {
        let env = self.inner.take().expect("released once");
        let env_id = env.id().to_string();
        let result = env.release().await;
        self.sink.record(UsageEvent::Released {
            env_id,
            owner: self.owner,
            profile: self.profile.clone(),
            held: self.since.elapsed(),
            cpu_seconds: None,
            peak_memory_mib: None,
        });
        result
    }
}

impl Drop for MeteredEnv {
    /// An environment dropped unreleased: the backend ends it best effort (or
    /// its TTL does); record that it was let go.
    fn drop(&mut self) {
        if let Some(env) = self.inner.take() {
            self.sink.record(UsageEvent::Released {
                env_id: env.id().to_string(),
                owner: self.owner,
                profile: self.profile.clone(),
                held: self.since.elapsed(),
                cpu_seconds: None,
                peak_memory_mib: None,
            });
        }
    }
}

/// A stream half that counts the bytes through it into `counts[slot]`.
struct Counted<S: ?Sized> {
    counts: Arc<[AtomicU64; 3]>,
    slot: usize,
    inner: Pin<Box<S>>,
}

impl<S: ?Sized> Counted<S> {
    fn new(inner: Pin<Box<S>>, counts: Arc<[AtomicU64; 3]>, slot: usize) -> Self {
        Self {
            counts,
            slot,
            inner,
        }
    }

    fn add(&self, n: usize) {
        self.counts[self.slot].fetch_add(n as u64, Ordering::Relaxed);
    }
}

impl<S: AsyncRead + ?Sized> AsyncRead for Counted<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = self.inner.as_mut().poll_read(cx, buf);
        let n = buf.filled().len() - before;
        self.add(n);
        polled
    }
}

impl<S: AsyncWrite + ?Sized> AsyncWrite for Counted<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let polled = self.inner.as_mut().poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = polled {
            self.add(n);
        }
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_shutdown(cx)
    }
}
