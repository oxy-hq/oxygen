//! [`LocalEnv`]: one environment, its live process groups and its clock (TTL and idle timeout).

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use oxy_isolation::{
    Command, ExitStatus, Grant, IsolatedEnv, IsolatedProcess, IsolationError, Kill, Owner, Refused,
};
use tempfile::TempDir;
use tokio::io::AsyncWrite;
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

/// Safe default `PATH`. A fixed one, not the server's: the server's `PATH`
/// may hold directories with credentials-bearing tools or secrets-named
/// entries, and a command's lookup should not depend on who started the
/// server. These three exist on macOS and every Linux the suite runs on.
const SAFE_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// Environments of one backend that can be re-attached, by id.
pub(crate) type Registry = Mutex<HashMap<String, Entry>>;

/// A live re-attachable environment, as the registry holds it.
pub(crate) struct Entry {
    pub(crate) owner: Owner,
    pub(crate) shared: Arc<Shared>,
    pub(crate) grant: Grant,
}

/// What the environment, its timer and its running commands share. Whoever
/// ends the environment first (a release from any handle, a drop, the TTL, the
/// idle timeout) ends it for all of them.
pub(crate) struct Shared {
    id: String,
    /// Process groups still running, and whether the environment has ended.
    /// One lock, so an exec cannot register a child after the end, and a
    /// kill cannot signal a group that has been reaped.
    live: Mutex<Live>,
    /// `true` once ended; every running command watches it.
    ended: watch::Sender<bool>,
    /// Woken when a command starts or ends, so the timer recomputes.
    activity: Notify,
    scratch: Mutex<Option<TempDir>>,
    /// Where this environment is listed, if it is re-attachable.
    registry: Weak<Registry>,
}

struct Live {
    ended: bool,
    groups: HashSet<i32>,
    /// Commands started and not yet ended.
    running: usize,
    /// When a command last started or ended (or the environment began).
    last_activity: Instant,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A poisoned lock only means another thread panicked; the data is a set of
    // pids, counters and a flag, all always valid.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Shared {
    /// End the environment: mark it, kill every process group, wake every
    /// command, forget it in the registry, and hand back the scratch
    /// directory (only to the first caller). Never blocks beyond the locks,
    /// never panics; idempotent.
    fn end(&self) -> Option<TempDir> {
        let mut live = lock(&self.live);
        live.ended = true;
        for pgid in live.groups.drain() {
            kill_group(pgid);
        }
        drop(live);
        self.ended.send_replace(true);
        if let Some(registry) = self.registry.upgrade() {
            lock(&registry).remove(&self.id);
        }
        lock(&self.scratch).take()
    }

    /// SIGKILL the group `pgid` through `signal`, only while it is still one
    /// of this environment's live groups. Under the lock `wait` takes to
    /// forget a group, so a pgid the kernel may have recycled is never hit.
    fn kill_command(&self, pgid: i32, signal: impl FnOnce(i32)) {
        let live = lock(&self.live);
        if live.groups.contains(&pgid) {
            signal(pgid);
        }
    }

    /// The live process groups, for tests.
    #[cfg(test)]
    pub(crate) fn live_groups(&self) -> Vec<i32> {
        lock(&self.live).groups.iter().copied().collect()
    }

    /// See [`Shared::kill_command`]; the signal is injected for tests.
    #[cfg(test)]
    pub(crate) fn kill_command_with(&self, pgid: i32, signal: impl FnOnce(i32)) {
        self.kill_command(pgid, signal);
    }

    pub(crate) fn has_ended(&self) -> bool {
        lock(&self.live).ended
    }

    /// Resolves once the environment has ended.
    pub(crate) async fn wait_ended(&self) {
        let mut ended = self.ended.subscribe();
        let _ = ended.wait_for(|e| *e).await;
    }
}

/// A child's stdin whose `shutdown` really closes the pipe. Tokio's own
/// `ChildStdin` closes only when dropped, but a caller of the port shuts the
/// stream down to say "end of input" while it still holds the handle (the
/// kernel's `collect` does), and a program that reads to end of file would
/// wait for ever.
struct ClosingStdin(Option<tokio::process::ChildStdin>);

impl AsyncWrite for ClosingStdin {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.0.as_mut() {
            Some(inner) => Pin::new(inner).poll_write(cx, buf),
            None => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        match self.0.as_mut() {
            Some(inner) => Pin::new(inner).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        if let Some(inner) = self.0.as_mut() {
            std::task::ready!(Pin::new(inner).poll_flush(cx))?;
        }
        // Dropping the handle closes the pipe's write end.
        self.0 = None;
        Poll::Ready(Ok(()))
    }
}

/// SIGKILL to a process group (the child and what it spawned).
pub(crate) fn kill_group(pgid: i32) {
    // SAFETY: kill(2) on a negative pid signals a process group; no memory
    // is touched. A group already gone answers ESRCH, which we ignore.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

/// One running command's claim on the environment: its process group in the
/// live set and its place in the running count.
struct Running {
    shared: Arc<Shared>,
    pgid: i32,
    finished: bool,
}

impl Running {
    /// The command's leader ended on its own account.
    fn finish(mut self) {
        self.finished = true;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut live = lock(&self.shared.live);
        // A command's processes end with it: whether its leader exited (and
        // left something in the background, `sh -c 'sleep 600 &'`) or the
        // command was abandoned (its exit future dropped), the whole group is
        // killed before it is forgotten, so nothing runs unobserved, holds the
        // output pipes open, or outlives release and the scratch it uses. A
        // pgid is not recycled while its group has a member, so this never
        // hits a stranger's group; an empty group answers ESRCH.
        if live.groups.remove(&self.pgid) {
            kill_group(self.pgid);
        }
        live.running = live.running.saturating_sub(1);
        live.last_activity = Instant::now();
        drop(live);
        self.shared.activity.notify_one();
    }
}

/// The one task that ends an environment on its own: at the TTL, or, when an
/// idle timeout is set, once no command has run, started or ended for that
/// long. Waits on conditions (a command starting or ending, the end itself)
/// and on the computed deadline, never a poll.
async fn watch_clock(shared: Arc<Shared>, ttl: Duration, idle: Option<Duration>) {
    let ttl_deadline = Instant::now() + ttl;
    loop {
        let idle_deadline = idle.and_then(|idle| {
            let live = lock(&shared.live);
            (live.running == 0).then(|| live.last_activity + idle)
        });
        let deadline = idle_deadline.map_or(ttl_deadline, |d| d.min(ttl_deadline));
        tokio::select! {
            () = shared.wait_ended() => return,
            () = shared.activity.notified() => {}
            () = tokio::time::sleep_until(deadline) => {
                let now = Instant::now();
                let due_idle = idle.is_some_and(|idle| {
                    let live = lock(&shared.live);
                    live.running == 0 && now >= live.last_activity + idle
                });
                if now >= ttl_deadline || due_idle {
                    tracing::debug!(
                        id = %shared.id,
                        reason = if now >= ttl_deadline { "ttl" } else { "idle" },
                        "local isolated environment ended on its own"
                    );
                    // Scratch is dropped (deleted) here, off any handle.
                    drop(shared.end());
                    return;
                }
            }
        }
    }
}

/// An environment of the local backend.
pub struct LocalEnv {
    id: String,
    grant: Grant,
    pub(crate) shared: Arc<Shared>,
    /// Acquired with `needs.reattach`: dropping a handle leaves it running.
    reattachable: bool,
}

impl LocalEnv {
    /// Start the clock. Needs a Tokio runtime, which `acquire` has. A
    /// re-attachable environment is listed in `registry` for `owner`.
    pub(crate) fn start(
        id: String,
        grant: Grant,
        scratch: TempDir,
        registry: &Arc<Registry>,
        owner: Option<Owner>,
    ) -> Self {
        let (ended, _) = watch::channel(false);
        let shared = Arc::new(Shared {
            id: id.clone(),
            live: Mutex::new(Live {
                ended: false,
                groups: HashSet::new(),
                running: 0,
                last_activity: Instant::now(),
            }),
            ended,
            activity: Notify::new(),
            scratch: Mutex::new(Some(scratch)),
            registry: Arc::downgrade(registry),
        });
        // Listed before the clock starts, so an end cannot precede the entry.
        if let Some(owner) = owner {
            lock(registry).insert(
                id.clone(),
                Entry {
                    owner,
                    shared: Arc::clone(&shared),
                    grant: grant.clone(),
                },
            );
        }
        tokio::spawn(watch_clock(
            Arc::clone(&shared),
            grant.ttl,
            grant.idle_timeout,
        ));
        Self {
            id,
            grant,
            shared,
            reattachable: owner.is_some(),
        }
    }

    /// Another handle on a live environment (a re-attach).
    pub(crate) fn attached(id: String, grant: Grant, shared: Arc<Shared>) -> Self {
        Self {
            id,
            grant,
            shared,
            reattachable: true,
        }
    }

    /// Resolves once the environment has ended, by whatever means.
    #[cfg(test)]
    pub(crate) async fn ended(&self) {
        self.shared.wait_ended().await;
    }

    fn scratch_path(&self) -> &str {
        self.grant.scratch_dir.as_deref().unwrap_or("/")
    }

    fn spawn(&self, command: &Command) -> Result<(tokio::process::Child, Running), IsolationError> {
        let (program, args) = command
            .argv
            .split_first()
            .expect("validated: argv is non-empty");
        let scratch = self.scratch_path();
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .env_clear()
            .env("PATH", SAFE_PATH)
            .env("HOME", scratch)
            .env("TMPDIR", scratch)
            .envs(command.env.iter().map(|(k, v)| (k, v)))
            .current_dir(Path::new(scratch))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0);
        // Registered under the lock the end takes, so a child is either
        // refused here or killed by the end.
        let mut live = lock(&self.shared.live);
        if live.ended {
            return Err(gone(&self.id));
        }
        let child = cmd.spawn().map_err(|e| spawn_error(program, &e))?;
        let pgid = child.id().map(|p| p as i32).ok_or_else(|| {
            IsolationError::Backend("the child ended before it could be tracked".to_string())
        })?;
        live.groups.insert(pgid);
        live.running += 1;
        live.last_activity = Instant::now();
        drop(live);
        self.shared.activity.notify_one();
        Ok((
            child,
            Running {
                shared: Arc::clone(&self.shared),
                pgid,
                finished: false,
            },
        ))
    }
}

fn gone(id: &str) -> IsolationError {
    IsolationError::Gone(format!(
        "local environment {id} was released or reached its ttl"
    ))
}

fn spawn_error(program: &str, e: &io::Error) -> IsolationError {
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => {
            IsolationError::refused(Refused::Request, format!("cannot run {program:?}: {e}"))
        }
        _ => IsolationError::Backend(format!("cannot start {program:?}: {e}")),
    }
}

#[async_trait]
impl IsolatedEnv for LocalEnv {
    fn id(&self) -> &str {
        &self.id
    }

    fn grant(&self) -> &Grant {
        &self.grant
    }

    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        command.validate()?;
        let (mut child, running) = self.spawn(&command)?;
        let pgid = running.pgid;
        let stdin = ClosingStdin(Some(child.stdin.take().expect("stdin is piped")));
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");
        let shared = Arc::clone(&self.shared);
        let kill = {
            let shared = Arc::clone(&self.shared);
            Kill::new(move || shared.kill_command(pgid, kill_group))
        };
        let exit = wait(child, running, command.timeout, shared).boxed();
        Ok(IsolatedProcess {
            stdin: Box::pin(stdin),
            stdout: Box::pin(stdout),
            stderr: Box::pin(stderr),
            exit,
            kill,
        })
    }

    async fn release(self: Box<Self>) -> Result<(), IsolationError> {
        // Whoever ends it first takes the scratch; a release after the TTL,
        // the idle timeout or another handle's release finds none left.
        let Some(scratch) = self.shared.end() else {
            return Ok(());
        };
        tokio::task::spawn_blocking(move || scratch.close())
            .await
            .map_err(|e| IsolationError::Backend(format!("scratch cleanup failed: {e}")))?
            .map_err(|e| IsolationError::Backend(format!("cannot delete scratch: {e}")))
    }
}

impl Drop for LocalEnv {
    fn drop(&mut self) {
        // A re-attachable environment outlives its handles: only release, the
        // idle timeout or the TTL end it.
        if !self.reattachable {
            // TempDir's own drop deletes the scratch, ignoring errors.
            drop(self.shared.end());
        }
    }
}

/// The exit future: ends with the child, its timeout, or the environment.
/// Holds the command's claim on the environment until it is done.
async fn wait(
    mut child: tokio::process::Child,
    running: Running,
    timeout: Duration,
    shared: Arc<Shared>,
) -> Result<ExitStatus, IsolationError> {
    let pgid = running.pgid;
    let mut ended = shared.ended.subscribe();
    let status = tokio::select! {
        status = child.wait() => classify(status),
        () = tokio::time::sleep(timeout) => {
            kill_group(pgid);
            reap(&mut child).await;
            Ok(ExitStatus::TimedOut)
        }
        () = async { let _ = ended.wait_for(|e| *e).await; } => {
            kill_group(pgid);
            Ok(match reap(&mut child).await {
                Some(signal) => ExitStatus::Killed { signal: Some(signal) },
                None => ExitStatus::Killed { signal: Some(libc::SIGKILL) },
            })
        }
    };
    running.finish();
    status
}

/// Wait out a child we just killed; the signal it died of, if any.
async fn reap(child: &mut tokio::process::Child) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    child.wait().await.ok().and_then(|s| s.signal())
}

fn classify(status: io::Result<std::process::ExitStatus>) -> Result<ExitStatus, IsolationError> {
    use std::os::unix::process::ExitStatusExt;
    let status = status.map_err(|e| IsolationError::Backend(format!("wait failed: {e}")))?;
    Ok(match (status.code(), status.signal()) {
        (Some(code), _) => ExitStatus::Exited(code),
        (None, signal) => ExitStatus::Killed { signal },
    })
}
