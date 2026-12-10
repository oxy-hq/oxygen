//! Each decision run in a process of its own, so a run can never take the worker down.
//!
//! A run's memory grows with its spec (entities × scenarios × steps, the module's own heap,
//! the `measure:` rows in DuckDB), and the worker shares its process with every other task
//! it claimed. So the worker does not run a decision run itself: it starts `oxy
//! decision-run` ([`child`]), hands it the payload on stdin, and supervises it:
//!
//! - **Memory.** The child's resident size is read every [`Isolation::poll`]; past
//!   [`Isolation::memory_limit`] the child is killed and the run fails, saying so. On Linux
//!   the child also raises its own OOM score, so if the machine runs out before the
//!   watchdog sees it, the kernel kills the run, not the worker.
//! - **Admission.** A child starts once its whole limit is free in the worker's pool
//!   (`OXY_DECISION_RUNS_MEMORY_MB`), so the runs in flight never hold more than the pool between them.
//! - **Budget.** The child is told a share of its limit ([`ChildInput::budget_bytes`]) and sizes its
//!   batches and its DuckDB to it (`caps::sized_to_memory`), so a large spec runs in more,
//!   smaller batches instead of outgrowing its process.
//! - **Cancel.** The task's cancel is SIGTERM to the child, which stops its run as an
//!   in-process cancel does; a child still alive after [`Isolation::term_grace`] is killed.
//! - **Outcome.** The child writes its task outcome to the file [`ChildInput`] names.
//!   A child that ends without one (killed, crashed) leaves the run to the supervisor,
//!   which closes it (`executor`).
//!
//! The run's own writes (claim, checkpoint, terminal row) are the child's, through
//! Postgres, as in process: a killed run keeps its checkpointed batches.

pub mod child;
mod rss;
#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_core::delegation::TaskOutcome;
use tokio::io::AsyncWriteExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// What the supervisor writes to a child's stdin, as JSON: the run, where to write its
/// outcome, and the bytes it may size its work to.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct ChildInput {
    /// The file the child writes its [`TaskOutcome`] to, as JSON.
    pub outcome_file: PathBuf,
    /// A share of the child's memory limit: what its batches and DuckDB are sized to.
    pub budget_bytes: u64,
    /// The run (`DecisionRunPayload`).
    pub payload: serde_json::Value,
    /// The supervisor's queue claim on the run, which the child's writes are fenced on
    /// (DE-07).
    #[serde(default)]
    pub claim_epoch: agentic_core::delegation::ClaimEpoch,
}

impl ChildInput {
    /// Read from this process's stdin: the child's side.
    pub async fn from_stdin() -> Result<Self, String> {
        use tokio::io::AsyncReadExt;
        let mut text = String::new();
        (tokio::io::stdin().read_to_string(&mut text).await)
            .map_err(|e| format!("reading the child's input: {e}"))?;
        serde_json::from_str(&text).map_err(|e| format!("bad child input: {e}"))
    }
}

/// Without `OXY_DECISION_RUNS_MEMORY_MB`: this share of the container's limit; the rest is
/// the worker's own.
const DEFAULT_POOL_SHARE_OF_CONTAINER: f64 = 0.75;
/// Without `OXY_DECISION_RUN_MEMORY_MB`: this share of the container's memory limit, else
/// this many MB.
const DEFAULT_SHARE_OF_CONTAINER: f64 = 0.5;
const DEFAULT_MEMORY_MB: u64 = 4096;
/// The share of a run's limit its batches are sized to (`caps::rows_for_memory`); the rest
/// is the process itself, the module's isolate and the estimates' error.
const BUDGET_SHARE_NUM: u64 = 6;
const BUDGET_SHARE_DEN: u64 = 10;
const MIB: u64 = 1024 * 1024;

/// How to start a run's child process and the memory it may use.
#[derive(Clone, Debug)]
pub struct Isolation {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(String, String)>,
    /// Resident bytes past which the child is killed.
    pub memory_limit: u64,
    /// How often the child's resident size is read.
    pub poll: Duration,
    /// How long a child asked to stop has before it is killed.
    pub term_grace: Duration,
    /// The worker's pool the child's limit is taken from while it runs.
    pub admission: Admission,
}

/// How a child ended.
#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "one per run, returned once and matched at once; TaskOutcome itself is large"
)]
pub enum ChildEnd {
    /// It wrote its outcome.
    Outcome(TaskOutcome),
    /// Its resident size passed the limit, so it was killed.
    OverMemory { limit: u64, peak: u64 },
    /// It was asked to stop and did not within the grace, so it was killed.
    KilledAfterCancel,
    /// It was cancelled while it waited for room in the pool, so it never started.
    CancelledBeforeStart,
    /// It ended without writing an outcome: an exit code, or a signal (the kernel's OOM
    /// killer sends SIGKILL).
    NoOutcome {
        code: Option<i32>,
        signal: Option<i32>,
    },
}

impl Isolation {
    /// The worker's: this binary's `decision-run` command, as the boot config says
    /// (`OXY_DECISION_ISOLATION=inline` runs none). `Err` when the binary's path cannot be
    /// read.
    pub fn from_env() -> Result<Option<Self>, String> {
        let config = oxy_surface_core::config::BootConfig::current().decision_runs;
        if config.inline {
            return Ok(None);
        }
        let exe = std::env::current_exe().map_err(|e| format!("this binary's path: {e}"))?;
        Ok(Some(Self {
            exe,
            args: vec!["decision-run".into()],
            envs: vec![],
            memory_limit: memory_limit(config.run_memory_mb),
            poll: Duration::from_millis(100),
            term_grace: super::hooks::TERMINATE_GRACE + Duration::from_secs(25),
            admission: admission(config.pool_memory_mb),
        }))
    }

    /// Run the child with `payload` (in a [`ChildInput`]) on its stdin until it ends, its
    /// writes fenced on `claim_epoch`.
    pub async fn supervise(
        &self,
        (payload, claim_epoch): (serde_json::Value, agentic_core::delegation::ClaimEpoch),
        cancel: CancellationToken,
    ) -> std::io::Result<ChildEnd> {
        let _held = tokio::select! {
            held = self.admission.take(self.memory_limit) => held,
            _ = cancel.cancelled() => return Ok(ChildEnd::CancelledBeforeStart),
        };
        let budget = self.memory_limit / BUDGET_SHARE_DEN * BUDGET_SHARE_NUM;
        let outcome_file = OutcomeFile::new();
        // The child's temp files (a batch's DuckDB spill) go to a directory of its own,
        // removed once it ends: a child killed over its memory cleans up nothing itself.
        let scratch = ScratchDir::new()?;
        let input = serde_json::to_vec(&ChildInput {
            outcome_file: outcome_file.0.clone(),
            budget_bytes: budget,
            payload,
            claim_epoch,
        })
        .map_err(std::io::Error::other)?;
        let mut child = tokio::process::Command::new(&self.exe)
            .args(&self.args)
            .envs(self.envs.iter().map(|(k, v)| (k, v)))
            .env("TMPDIR", &scratch.0)
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let pid = child
            .id()
            .ok_or_else(|| std::io::Error::other("the child has no pid"))?;
        if let Some(mut stdin) = child.stdin.take() {
            // A child that dies before reading its input says so through its exit.
            let _ = stdin.write_all(&input).await;
        }
        let mut tick = tokio::time::interval(self.poll);
        let mut peak = 0;
        let mut stop_asked: Option<Instant> = None;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status?,
                _ = cancel.cancelled(), if stop_asked.is_none() => {
                    terminate(pid);
                    stop_asked = Some(Instant::now());
                }
                _ = tick.tick() => {
                    peak = peak.max(rss::resident_bytes(pid).unwrap_or(0));
                    if peak > self.memory_limit {
                        kill(&mut child).await?;
                        return Ok(ChildEnd::OverMemory { limit: self.memory_limit, peak });
                    }
                    if stop_asked.is_some_and(|at| at.elapsed() >= self.term_grace) {
                        kill(&mut child).await?;
                        return Ok(ChildEnd::KilledAfterCancel);
                    }
                }
            }
        };
        Ok(match outcome_file.read() {
            Some(outcome) => ChildEnd::Outcome(outcome),
            None => ChildEnd::NoOutcome {
                code: status.code(),
                signal: std::os::unix::process::ExitStatusExt::signal(&status),
            },
        })
    }
}

/// `configured` MB, else half the container's limit, else [`DEFAULT_MEMORY_MB`].
fn memory_limit(configured: Option<u64>) -> u64 {
    let mb = |n: u64| n.saturating_mul(MIB);
    if let Some(n) = configured {
        return mb(n);
    }
    match rss::container_limit_bytes() {
        Some(limit) => (limit as f64 * DEFAULT_SHARE_OF_CONTAINER) as u64,
        None => mb(DEFAULT_MEMORY_MB),
    }
}

/// `configured` MB, else a share of the container's limit, else no pool (a developer's
/// machine).
/// The process's one pool. The server builds a task registry, and with it an isolation,
/// many times (per drive pass, per workspace), so the pool is built once and every build
/// shares it: otherwise each executor would admit a pool's worth of runs (review F13). The
/// boot config is fixed for the process, so the first build's sizing holds for all.
fn admission(configured: Option<u64>) -> Admission {
    static POOL: std::sync::OnceLock<Admission> = std::sync::OnceLock::new();
    POOL.get_or_init(|| sized_admission(configured)).clone()
}

fn sized_admission(configured: Option<u64>) -> Admission {
    if let Some(n) = configured {
        return Admission::new(n.saturating_mul(MIB));
    }
    match rss::container_limit_bytes() {
        Some(limit) => Admission::new((limit as f64 * DEFAULT_POOL_SHARE_OF_CONTAINER) as u64),
        None => Admission::unbounded(),
    }
}

async fn kill(child: &mut tokio::process::Child) -> std::io::Result<()> {
    child.start_kill()?;
    child.wait().await.map(|_| ())
}

/// SIGTERM: the child's cancel.
fn terminate(pid: u32) {
    let Ok(pid) = i32::try_from(pid) else { return };
    // SAFETY: `kill` takes no pointers; a pid that has already exited is a harmless ESRCH.
    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }
}

/// A unique path in the temp directory, removed when dropped.
struct OutcomeFile(PathBuf);

impl OutcomeFile {
    fn new() -> Self {
        let name = format!("oxy-decision-outcome-{}.json", uuid::Uuid::new_v4());
        Self(std::env::temp_dir().join(name))
    }

    fn read(&self) -> Option<TaskOutcome> {
        let bytes = std::fs::read(&self.0).ok()?;
        serde_json::from_slice(&bytes)
            .inspect_err(|e| tracing::warn!(error = %e, "decision run: unreadable child outcome"))
            .ok()
    }
}

/// A child's own temp directory, removed with everything in it when dropped.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new() -> std::io::Result<Self> {
        let name = format!("oxy-decision-run-{}", uuid::Uuid::new_v4());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(error = %e, dir = %self.0.display(), "decision run: scratch left behind");
        }
    }
}

impl Drop for OutcomeFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The memory the worker lends its runs' processes: a child starts only once its whole limit
/// is free, so the runs in flight never hold more than the pool between them.
#[derive(Clone, Debug)]
pub struct Admission(Option<(Arc<Semaphore>, u32)>);

impl Admission {
    /// A pool of `bytes`, counted in MiB.
    pub fn new(bytes: u64) -> Self {
        let mib = (bytes / MIB).clamp(1, u64::from(u32::MAX).min(Semaphore::MAX_PERMITS as u64));
        let mib = u32::try_from(mib).unwrap_or(u32::MAX);
        Self(Some((Arc::new(Semaphore::new(mib as usize)), mib)))
    }

    /// No pool: every child starts at once.
    pub fn unbounded() -> Self {
        Self(None)
    }

    /// Wait until `bytes` of the pool are free and hold them while the child runs. A limit
    /// larger than the whole pool takes the whole pool, so it runs alone rather than never.
    async fn take(&self, bytes: u64) -> Option<OwnedSemaphorePermit> {
        let (pool, size) = self.0.clone()?;
        let want = u32::try_from((bytes / MIB).max(1))
            .unwrap_or(u32::MAX)
            .min(size);
        pool.acquire_many_owned(want).await.ok()
    }
}
