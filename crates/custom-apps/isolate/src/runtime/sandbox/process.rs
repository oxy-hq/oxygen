//! A sandbox child as a process of its own (stage 2 of
//! `internal-docs/custom-app-function-sandbox.md`): the command that starts
//! it, the descriptors it inherits, and the parent's hold on it until it is
//! reaped.
//!
//! The child gets an empty environment, its socket at fd 3, the bootstrap
//! snapshot at fd 4 when the parent has one, and its limits as arguments. It
//! is never detached: a run that is dropped or gives up kills it
//! ([`Process::kill`]), a run that reported gives it [`LINGER`] to exit
//! before it is killed, and the task that reaps it holds it until it has.

use std::ffi::OsString;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use std::sync::OnceLock;

use sentry::SentryFutureExt;
use tokio::sync::{mpsc, oneshot, watch};

use super::super::launch::ChildEnd;
use oxy_custom_apps_runtime::function_ctx::RuntimeError;

/// Where the child's end of the socket is in the child.
pub(super) const SOCKET_FD: RawFd = 3;
/// Where the bootstrap snapshot is in the child, when the parent sent one.
pub(super) const SNAPSHOT_FD: RawFd = 4;

/// How long a child that reported its result has to exit before it is killed.
pub(super) const LINGER: Duration = Duration::from_secs(5);

/// The subcommand of `oxy` a child runs (`crates/server/src/main.rs`).
pub const SUBCOMMAND: &str = "function-sandbox";

/// How a child is started: the program and the arguments ahead of its limits.
#[derive(Clone, Debug)]
pub(in crate::runtime) struct ChildCommand {
    pub(in crate::runtime) program: PathBuf,
    pub(in crate::runtime) args: Vec<OsString>,
    /// Whether the program is this one, so the parent's bootstrap snapshot is
    /// valid in it. V8 refers to the ops by address, so a snapshot only works
    /// in the binary that built it.
    pub(in crate::runtime) same_binary: bool,
}

impl ChildCommand {
    /// `oxy function-sandbox`: this binary's hidden subcommand, so parent and
    /// child are always one version.
    pub(in crate::runtime) fn this_binary() -> std::io::Result<Self> {
        Ok(Self {
            program: std::env::current_exe()?,
            args: vec![SUBCOMMAND.into()],
            same_binary: true,
        })
    }
}

#[cfg(test)]
impl ChildCommand {
    /// This test binary, started to run only the `#[ignore]`d test `entry`
    /// (with `--include-ignored`): how the tests get a real child process
    /// without building the server. Limits follow `--`, where libtest takes
    /// them for filters that match nothing under `--exact`.
    pub(in crate::runtime) fn this_test_binary(entry: &str) -> Self {
        let args = [
            "--exact",
            "--include-ignored",
            "--test-threads=1",
            "--quiet",
            "--",
            entry,
        ];
        Self {
            program: std::env::current_exe().expect("the test binary's path"),
            args: args.iter().map(OsString::from).collect(),
            same_binary: true,
        }
    }
}

/// What a child applies to itself: its limits, and the parent it must still
/// have. Arguments, because the child has no environment to read them from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::runtime) struct ChildLimits {
    /// The isolate's heap ceiling (`isolate_heap::heap_limit_bytes`).
    pub(in crate::runtime) heap_limit_bytes: Option<usize>,
    /// The run's CPU-time limit; the child sets `RLIMIT_CPU` above it as a
    /// kernel backstop to the parent's poll.
    pub(in crate::runtime) cpu_limit_ms: Option<u64>,
    /// The pid of the process that starts the child. Once its death signal
    /// is armed for the last time (`os_sandbox`), the child checks it still
    /// has this parent, and refuses to run when it has none to check.
    pub(in crate::runtime) parent_pid: Option<u32>,
}

const HEAP_FLAG: &str = "--heap-limit-bytes=";
const CPU_FLAG: &str = "--cpu-limit-ms=";
const PARENT_FLAG: &str = "--parent-pid=";

impl ChildLimits {
    /// This process's limits, as every isolate it starts gets them.
    pub(in crate::runtime) fn of_this_process() -> Self {
        Self {
            heap_limit_bytes: oxy_custom_apps_runtime::isolate_heap::heap_limit_bytes(),
            cpu_limit_ms: super::super::cpu_time::cpu_limit()
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            parent_pid: Some(std::process::id()),
        }
    }

    pub(super) fn args(&self) -> Vec<String> {
        let heap = self.heap_limit_bytes.map(|n| format!("{HEAP_FLAG}{n}"));
        let cpu = self.cpu_limit_ms.map(|n| format!("{CPU_FLAG}{n}"));
        let parent = self.parent_pid.map(|n| format!("{PARENT_FLAG}{n}"));
        heap.into_iter().chain(cpu).chain(parent).collect()
    }

    /// The limits among `args`; anything else is ignored, so a child started
    /// from a test harness can carry the harness's own arguments too.
    pub(super) fn parse(args: impl Iterator<Item = String>) -> Self {
        let mut limits = Self::default();
        for arg in args {
            if let Some(n) = arg.strip_prefix(HEAP_FLAG) {
                limits.heap_limit_bytes = n.parse().ok();
            } else if let Some(n) = arg.strip_prefix(CPU_FLAG) {
                limits.cpu_limit_ms = n.parse().ok();
            } else if let Some(n) = arg.strip_prefix(PARENT_FLAG) {
                limits.parent_pid = n.parse().ok();
            }
        }
        limits
    }
}

/// How a child ended, as its reaper saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Exit {
    pub(super) code: Option<i32>,
    pub(super) signal: Option<i32>,
    /// The parent killed it.
    pub(super) killed: bool,
}

/// What the parent asks of a child's reaper.
enum Control {
    Kill,
    Reported,
}

/// The parent's hold on one child process. Cloned by the session and the
/// broker; the child is killed once every clone is gone unless it reported.
#[derive(Clone)]
pub(super) struct Process {
    pid: u32,
    control: mpsc::UnboundedSender<Control>,
    exit: watch::Receiver<Option<Exit>>,
    /// The cgroup's OOM kills when the child started, to tell the kernel's
    /// `SIGKILL` from a crash.
    oom_kills_at_start: Option<u64>,
}

impl Process {
    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether the child has exited and been reaped.
    pub(super) fn has_exited(&self) -> bool {
        self.exit.borrow().is_some()
    }

    /// How the child ended, without holding it: a test that drops every
    /// holder watches this to see the reaper kill it.
    #[cfg(test)]
    pub(super) fn exit_watch(&self) -> watch::Receiver<Option<Exit>> {
        self.exit.clone()
    }

    /// How the child ended, once it has.
    pub(super) async fn exited(&self) -> Option<Exit> {
        let mut exit = self.exit.clone();
        let ended = exit.wait_for(Option::is_some).await.ok()?;
        *ended
    }

    /// The error a run whose child ended without reporting ends with.
    pub(super) fn ended_without_reporting(&self, exit: Option<Exit>) -> RuntimeError {
        let oom = self
            .oom_kills_at_start
            .zip(oom_kills())
            .is_some_and(|(before, now)| now > before);
        ended(exit, oom)
    }
}

impl ChildEnd for Process {
    fn kill(&self) {
        let _ = self.control.send(Control::Kill);
    }

    fn reported(&self) {
        let _ = self.control.send(Control::Reported);
    }
}

/// Start a child running `command` with `limits`, its socket `child_end` and,
/// when there is one, the snapshot at `snapshot`.
///
/// Every child is started and reaped on one thread that lives as long as the
/// process ([`spawner`]): `PR_SET_PDEATHSIG` fires when the *thread* that
/// started a child ends, so a child started on a Tokio worker that later
/// retired (`block_in_place`) would be killed mid-run.
pub(super) async fn spawn(
    command: ChildCommand,
    limits: ChildLimits,
    child_end: OwnedFd,
    snapshot: Option<RawFd>,
) -> std::io::Result<Process> {
    let (reply, started) = oneshot::channel();
    spawner()?
        .send(Request {
            command,
            limits,
            child_end,
            snapshot,
            reply,
        })
        .map_err(|_| std::io::Error::other("the sandbox spawner is gone"))?;
    started
        .await
        .map_err(|_| std::io::Error::other("the sandbox spawner dropped the request"))?
}

/// A child to start, and where to say how that went.
struct Request {
    command: ChildCommand,
    limits: ChildLimits,
    child_end: OwnedFd,
    snapshot: Option<RawFd>,
    reply: oneshot::Sender<std::io::Result<Process>>,
}

/// The spawner thread's queue, started the first time a child is.
fn spawner() -> std::io::Result<&'static mpsc::UnboundedSender<Request>> {
    static SPAWNER: OnceLock<Result<mpsc::UnboundedSender<Request>, String>> = OnceLock::new();
    SPAWNER
        .get_or_init(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            let hub = sentry::Hub::current();
            std::thread::Builder::new()
                .name("oxy-sandbox-spawner".into())
                .spawn(move || sentry::Hub::run(hub, || runtime.block_on(serve_spawns(rx))))
                .map_err(|e| e.to_string())?;
            Ok(tx)
        })
        .as_ref()
        .map_err(|e| std::io::Error::other(e.clone()))
}

/// The spawner thread: start each child asked for, and reap it on this
/// thread's runtime. The queue's sender is static, so this never returns.
async fn serve_spawns(mut requests: mpsc::UnboundedReceiver<Request>) {
    while let Some(request) = requests.recv().await {
        let Request {
            command,
            limits,
            child_end,
            snapshot,
            reply,
        } = request;
        let _ = reply.send(spawn_here(&command, limits, child_end, snapshot));
    }
}

/// Start the child on this thread, and its reaper on this thread's runtime.
fn spawn_here(
    command: &ChildCommand,
    limits: ChildLimits,
    child_end: OwnedFd,
    snapshot: Option<RawFd>,
) -> std::io::Result<Process> {
    let mut cmd = tokio::process::Command::new(&command.program);
    cmd.args(&command.args)
        .args(limits.args())
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // A V8 `CHECK` or a panic says why on stderr: the pod's log keeps it.
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    let socket = child_end.as_raw_fd();
    let snapshot = snapshot.filter(|_| command.same_binary);
    // SAFETY: the closure runs in the forked child before `exec` and calls only
    // async-signal-safe functions (`fcntl`, `dup2`, `prctl`), allocating nothing.
    unsafe {
        cmd.pre_exec(move || place_fds(socket, snapshot));
    }
    let oom_kills_at_start = oom_kills();
    let child = cmd.spawn()?;
    // The child has its copy; the parent's would keep the socket open after
    // the child is gone, hiding its end from the session.
    drop(child_end);
    let pid = child
        .id()
        .ok_or_else(|| std::io::Error::other("the sandbox child exited at once"))?;
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    let (exit_tx, exit_rx) = watch::channel(None);
    tokio::spawn(reap(child, control_rx, exit_tx).bind_hub(sentry::Hub::current()));
    Ok(Process {
        pid,
        control: control_tx,
        exit: exit_rx,
        oom_kills_at_start,
    })
}

/// In the forked child: the socket at [`SOCKET_FD`], the snapshot at
/// [`SNAPSHOT_FD`], each without close-on-exec, and death with the parent.
/// The child closes whatever else it inherited first thing
/// ([`keep_socket_and_snapshot`]); here it would close the pipe `exec`
/// reports on.
fn place_fds(socket: RawFd, snapshot: Option<RawFd>) -> std::io::Result<()> {
    // Above both targets first, so neither move can overwrite the other.
    let socket = dup_above(socket)?;
    let snapshot = snapshot.map(dup_above).transpose()?;
    dup_to(socket, SOCKET_FD)?;
    if let Some(snapshot) = snapshot {
        dup_to(snapshot, SNAPSHOT_FD)?;
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: a plain prctl with integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Close every descriptor above `fd`: a child does it before anything else,
/// so a descriptor a library of the parent's opened without close-on-exec (a
/// database socket, say) never reaches tenant code. `close_range` where the
/// kernel has it (Linux 5.9), one by one up to the descriptor limit otherwise.
pub(super) fn close_above(fd: RawFd) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `close_range` takes integer arguments and only closes.
        let first = libc::c_uint::try_from(fd + 1).unwrap_or(libc::c_uint::MAX);
        if unsafe { libc::syscall(libc::SYS_close_range, first, libc::c_uint::MAX, 0) } == 0 {
            return;
        }
    }
    // SAFETY: `sysconf` and `close` are async-signal-safe and take integers.
    let max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let max = RawFd::try_from(max).unwrap_or(1024).clamp(fd + 1, 65_536);
    for open in (fd + 1)..max {
        // SAFETY: as above; closing a descriptor that is not open is `EBADF`.
        unsafe { libc::close(open) };
    }
}

/// A close-on-exec copy of `fd` numbered above the fds the child expects.
fn dup_above(fd: RawFd) -> std::io::Result<RawFd> {
    // SAFETY: `fcntl` on a descriptor this process holds open.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, SNAPSHOT_FD + 1) };
    if copy < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(copy)
}

/// `fd` at `target`, which `dup2` leaves without close-on-exec.
fn dup_to(fd: RawFd, target: RawFd) -> std::io::Result<()> {
    // SAFETY: `dup2` between descriptors this process holds; `fd != target`
    // since `fd` is above every target.
    if unsafe { libc::dup2(fd, target) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Hold the child until it exits: kill it when asked, or when every holder
/// is gone before it reported; after a report, kill it if it is still there
/// [`LINGER`] later. Then say how it ended.
async fn reap(
    mut child: tokio::process::Child,
    mut control: mpsc::UnboundedReceiver<Control>,
    exit: watch::Sender<Option<Exit>>,
) {
    let mut killed = false;
    let mut holders = true;
    let mut deadline: Option<tokio::time::Instant> = None;
    let status = loop {
        let linger = deadline.unwrap_or_else(|| tokio::time::Instant::now() + LINGER);
        tokio::select! {
            status = child.wait() => break status,
            command = control.recv(), if holders => match command {
                Some(Control::Kill) => {
                    killed = true;
                    let _ = child.start_kill();
                }
                Some(Control::Reported) => {
                    deadline.get_or_insert(tokio::time::Instant::now() + LINGER);
                }
                None => {
                    holders = false;
                    if deadline.is_none() {
                        killed = true;
                        let _ = child.start_kill();
                    }
                }
            },
            _ = tokio::time::sleep_until(linger), if deadline.is_some() && !killed => {
                killed = true;
                let _ = child.start_kill();
            }
        }
    };
    let (code, signal) = match status {
        Ok(status) => (status.code(), status.signal()),
        Err(_) => (None, None),
    };
    let _ = exit.send(Some(Exit {
        code,
        signal,
        killed,
    }));
}

/// What a child that ended without reporting means for its run: an OOM kill
/// is the app's memory, anything else the parent did not do is a crash.
fn ended(exit: Option<Exit>, oom_rose: bool) -> RuntimeError {
    let Some(exit) = exit else {
        oxy_telemetry::metrics::record::sandbox_crash("unknown");
        return RuntimeError::SandboxCrashed("closed its socket without reporting a result".into());
    };
    match exit {
        Exit { killed: true, .. } => {
            RuntimeError::Internal("the sandbox child was ended by its parent".into())
        }
        Exit {
            signal: Some(libc::SIGKILL),
            ..
        } if oom_rose => RuntimeError::OutOfMemory,
        Exit {
            signal: Some(signal),
            ..
        } => {
            let name = signal_name(signal);
            oxy_telemetry::metrics::record::sandbox_crash(name);
            RuntimeError::SandboxCrashed(format!("killed by {name} (signal {signal})"))
        }
        Exit { code, .. } => {
            oxy_telemetry::metrics::record::sandbox_crash("exit");
            let code = code.map_or_else(|| "no code".to_string(), |c| c.to_string());
            RuntimeError::SandboxCrashed(format!("exited ({code}) without reporting a result"))
        }
    }
}

/// A signal's name for the crash counter's label: a closed set.
pub(super) fn signal_name(signal: i32) -> &'static str {
    match signal {
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGBUS => "SIGBUS",
        libc::SIGILL => "SIGILL",
        libc::SIGABRT => "SIGABRT",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGSYS => "SIGSYS",
        libc::SIGTRAP => "SIGTRAP",
        libc::SIGXCPU => "SIGXCPU",
        libc::SIGTERM => "SIGTERM",
        _ => "other",
    }
}

/// The cgroup's OOM-kill count (cgroup v2 `memory.events`), where it can be
/// read: a child's `SIGKILL` that the parent did not send, while this rose,
/// was the kernel out of memory, not a crash.
fn oom_kills() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let events = std::fs::read_to_string("/sys/fs/cgroup/memory.events").ok()?;
        events
            .lines()
            .find_map(|line| line.strip_prefix("oom_kill "))
            .and_then(|n| n.trim().parse().ok())
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// The bootstrap snapshot as a sealed, read-only memory file every child
/// inherits, built once per process. `None` off Linux, or when no snapshot
/// could be built; the child then builds its own.
pub(super) fn snapshot_fd() -> Option<RawFd> {
    static FD: std::sync::OnceLock<Option<OwnedFd>> = std::sync::OnceLock::new();
    FD.get_or_init(|| {
        let bytes = super::super::engine::bootstrap_snapshot(super::super::BOOTSTRAP_JS)?;
        sealed_memfd(bytes)
            .inspect_err(|error| {
                tracing::warn!(
                    target: "oxy.custom_app.sandbox",
                    %error,
                    "could not hand the bootstrap snapshot to sandbox children; each builds its own"
                );
            })
            .ok()
    })
    .as_ref()
    .map(AsRawFd::as_raw_fd)
}

#[cfg(target_os = "linux")]
fn sealed_memfd(bytes: &[u8]) -> std::io::Result<OwnedFd> {
    use std::io::Write;
    use std::os::fd::FromRawFd;
    // SAFETY: a NUL-terminated name and plain flags.
    let fd = unsafe {
        libc::memfd_create(
            c"oxy-function-snapshot".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just created and is owned by nothing else.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes)?;
    // Sealed against every change: the file is shared by every child, so one
    // that rewrote it would reach the next tenant's isolate.
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    // SAFETY: `fcntl` on the descriptor `file` owns.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(OwnedFd::from(file))
}

#[cfg(not(target_os = "linux"))]
fn sealed_memfd(_: &[u8]) -> std::io::Result<OwnedFd> {
    Err(std::io::Error::other("no sealed memory files off Linux"))
}

/// The snapshot a parent sent, read whole from [`SNAPSHOT_FD`] without moving
/// the offset every child shares. `None` when there is none.
/// A child's first step: close every descriptor it inherited but its socket
/// and a snapshot, and read the snapshot. Descriptor 4 counts as one only
/// when it is a memfd sealed as [`sealed_memfd`] seals it; anything else
/// there (a descriptor of the parent's opened without close-on-exec, when no
/// snapshot was placed over it) is closed unread.
pub(super) fn keep_socket_and_snapshot() -> Option<&'static [u8]> {
    close_above(SNAPSHOT_FD);
    if !is_sealed(SNAPSHOT_FD) {
        // SAFETY: closing a descriptor nothing in this process owns yet;
        // `EBADF` when it is not open.
        unsafe { libc::close(SNAPSHOT_FD) };
        return None;
    }
    read_snapshot()
}

/// Whether `fd` carries every seal [`sealed_memfd`] adds.
#[cfg(target_os = "linux")]
fn is_sealed(fd: RawFd) -> bool {
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    // SAFETY: `F_GET_SEALS` only reads the descriptor's seals.
    let held = unsafe { libc::fcntl(fd, libc::F_GET_SEALS) };
    held >= 0 && held & seals == seals
}

#[cfg(not(target_os = "linux"))]
fn is_sealed(_: RawFd) -> bool {
    false
}

fn read_snapshot() -> Option<&'static [u8]> {
    use std::os::fd::FromRawFd;
    use std::os::unix::fs::FileExt;
    if !is_open(SNAPSHOT_FD) {
        return None;
    }
    // SAFETY: the parent placed the snapshot here (`place_fds`) and nothing
    // else in this process owns it; the file closes when dropped below.
    let file = unsafe { std::fs::File::from_raw_fd(SNAPSHOT_FD) };
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    let mut bytes = vec![0u8; len];
    file.read_exact_at(&mut bytes, 0).ok()?;
    Some(Box::leak(bytes.into_boxed_slice()))
}

/// Whether `fd` is an open descriptor.
pub(super) fn is_open(fd: RawFd) -> bool {
    // SAFETY: `F_GETFD` only reads the descriptor's flags.
    unsafe { libc::fcntl(fd, libc::F_GETFD) >= 0 }
}

/// Whether `fd` is a socket, as the child's [`SOCKET_FD`] must be.
pub(super) fn is_socket(fd: RawFd) -> bool {
    // SAFETY: `stat` is a plain struct, zeroed, that `fstat` fills in.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstat` writes only into `stat`.
    if unsafe { libc::fstat(fd, &mut stat) } != 0 {
        return false;
    }
    stat.st_mode & libc::S_IFMT == libc::S_IFSOCK
}

#[cfg(test)]
#[path = "process_tests.rs"]
pub(in crate::runtime) mod tests;
