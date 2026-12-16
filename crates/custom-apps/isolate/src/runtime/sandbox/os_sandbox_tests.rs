//! The OS sandbox, each control seen to fail closed in a real child: this
//! test binary started again to run only [`probe_entry`], which applies the
//! sandbox to itself, tries what an escape would, and reports what it got.

use std::collections::BTreeMap;

use super::*;

#[test]
fn the_cpu_rlimit_sits_above_the_limit_the_parent_polls() {
    assert_eq!(rlimit_cpu(200), (11, 16));
    assert_eq!(rlimit_cpu(1_000), (11, 16));
    assert_eq!(rlimit_cpu(1_001), (12, 17));
    let (soft, hard) = rlimit_cpu(30_000);
    assert!(soft > 30 && hard > soft);
}

/// What a probe child reports: the sandbox it applied (or why it could not),
/// and each attempt's `errno`, 0 when it succeeded.
#[derive(serde::Serialize, serde::Deserialize, Debug)]
struct Probed {
    report: Result<SandboxReport, String>,
    attempts: BTreeMap<String, i64>,
}

/// The probe's entry. Started any other way (fd 3 is not a socket), it does
/// nothing.
#[test]
#[ignore = "the OS sandbox probe's entry when this binary is started as one"]
fn probe_entry() {
    use std::io::Write;
    use std::os::fd::FromRawFd;
    if !super::super::process::is_socket(super::super::process::SOCKET_FD) {
        return;
    }
    // As `child_main` does: a forged snapshot at fd 4 is closed unread.
    assert!(super::super::process::keep_socket_and_snapshot().is_none());
    let limits = super::super::process::ChildLimits::parse(std::env::args());
    let report = apply(&limits);
    let attempts = match report {
        Ok(_) => attempts(),
        Err(_) => BTreeMap::new(),
    };
    let probed = serde_json::to_vec(&Probed { report, attempts }).unwrap();
    // SAFETY: fd 3 is the socket the parent placed (checked above).
    let mut socket = unsafe { std::os::unix::net::UnixStream::from_raw_fd(3) };
    let _ = socket.write_all(&probed);
    std::process::exit(0);
}

/// `errno` after `rc`, or 0 when the call succeeded.
#[cfg(target_os = "linux")]
fn errno_of(rc: libc::c_long) -> i64 {
    if rc >= 0 {
        return 0;
    }
    i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
}

/// Each attempt an escape would make, from inside the sandbox.
#[cfg(target_os = "linux")]
fn attempts() -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    // Before any attempt opens one of its own.
    // SAFETY: `F_GETFD` only reads a descriptor's flags.
    let inherited = (4..256)
        .filter(|fd| unsafe { libc::fcntl(*fd, libc::F_GETFD) } >= 0)
        .count();
    out.insert("inherited_fds".into(), inherited as i64);
    network_attempts(&mut out);
    process_attempts(&mut out);
    new_process_attempts(&mut out);
    signal_attempts(&mut out);
    file_attempts(&mut out);
    limits_seen(&mut out);
    out
}

// Every call in the functions below is a plain system call on integers
// and NUL-terminated paths; a descriptor that opens is leaked, and the process
// exits right after.

#[cfg(target_os = "linux")]
fn network_attempts(out: &mut BTreeMap<String, i64>) {
    let mut note = |name: &str, rc: libc::c_long| {
        out.insert(name.to_string(), errno_of(rc));
    };
    // SAFETY: as above.
    unsafe {
        note(
            "socket_inet",
            libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0).into(),
        );
        note(
            "socket_inet6",
            libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, 0).into(),
        );
        note(
            "socket_netlink",
            libc::socket(libc::AF_NETLINK, libc::SOCK_RAW, 0).into(),
        );
        note(
            "socket_unix",
            libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0).into(),
        );
    }
}

#[cfg(target_os = "linux")]
fn process_attempts(out: &mut BTreeMap<String, i64>) {
    let mut note = |name: &str, rc: libc::c_long| {
        out.insert(name.to_string(), errno_of(rc));
    };
    let argv = [c"/nonexistent".as_ptr(), std::ptr::null()];
    // SAFETY: as above.
    unsafe {
        note(
            "execve",
            libc::execve(c"/nonexistent".as_ptr(), argv.as_ptr(), std::ptr::null()).into(),
        );
        note("kill_parent", libc::kill(libc::getppid(), 0).into());
        note("kill_self", libc::kill(libc::getpid(), 0).into());
        note("ptrace", libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0));
        note("unshare_user", libc::unshare(libc::CLONE_NEWUSER).into());
    }
}

/// A pid no process can have: above `PID_MAX_LIMIT`. A call that reaches the
/// kernel answers `ESRCH`, so `EPERM` is the filter's.
#[cfg(target_os = "linux")]
const ABSENT: libc::c_long = 0x3FFF_FFF0;

/// A process that started is a copy of this probe: it leaves at once.
#[cfg(target_os = "linux")]
fn leave_if_copy(rc: libc::c_long) -> libc::c_long {
    if rc == 0 {
        // SAFETY: `_exit` ends the copy without running anything of the probe's.
        unsafe { libc::_exit(0) };
    }
    rc
}

#[cfg(target_os = "linux")]
fn new_process_attempts(out: &mut BTreeMap<String, i64>) {
    let mut note = |name: &str, rc: libc::c_long| {
        out.insert(name.to_string(), errno_of(rc));
    };
    let fork = libc::c_long::from(libc::SIGCHLD);
    let newuser = libc::c_long::from(libc::CLONE_NEWUSER);
    // Unfiltered, a thread may not take a user namespace (`EINVAL`).
    let thread_newuser = libc::c_long::from(
        libc::CLONE_VM | libc::CLONE_SIGHAND | libc::CLONE_THREAD | libc::CLONE_NEWUSER,
    );
    // SAFETY: as above; a call that makes a process returns 0 in the copy,
    // which leaves at once.
    unsafe {
        let clone =
            |flags: libc::c_long| leave_if_copy(libc::syscall(libc::SYS_clone, flags, 0, 0, 0, 0));
        note("clone_fork", clone(fork));
        note("clone_newuser", clone(newuser | fork));
        note("clone_thread_newuser", clone(thread_newuser));
        // Unfiltered, a zero-sized argument is `EINVAL`.
        note(
            "clone3",
            libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0usize),
        );
        #[cfg(target_arch = "x86_64")]
        note("fork", leave_if_copy(libc::syscall(libc::SYS_fork)));
    }
    // A thread still starts: `pthread_create` falls back from `clone3`.
    let thread = std::thread::Builder::new().spawn(|| ()).map(|t| t.join());
    note("thread", if matches!(thread, Ok(Ok(()))) { 0 } else { -1 });
}

#[cfg(target_os = "linux")]
fn signal_attempts(out: &mut BTreeMap<String, i64>) {
    let mut note = |name: &str, rc: libc::c_long| {
        out.insert(name.to_string(), errno_of(rc));
    };
    // SAFETY: a zeroed `siginfo_t` is valid; `SI_QUEUE`, as `sigqueue` sends.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    info.si_code = -1;
    let info = &info as *const libc::siginfo_t;
    // SAFETY: as above; signal 0 delivers nothing.
    unsafe {
        let me = libc::c_long::from(libc::getpid());
        note("kill_absent", libc::syscall(libc::SYS_kill, ABSENT, 0));
        note(
            "sigqueue_absent",
            libc::syscall(libc::SYS_rt_sigqueueinfo, ABSENT, 0, info),
        );
        note(
            "tgsigqueue_absent",
            libc::syscall(libc::SYS_rt_tgsigqueueinfo, ABSENT, ABSENT, 0, info),
        );
        note(
            "sigqueue_self",
            libc::syscall(libc::SYS_rt_sigqueueinfo, me, 0, info),
        );
    }
}

#[cfg(target_os = "linux")]
fn file_attempts(out: &mut BTreeMap<String, i64>) {
    let mut note = |name: &str, rc: libc::c_long| {
        out.insert(name.to_string(), errno_of(rc));
    };
    // SAFETY: `getppid` cannot fail.
    let parent = format!("/proc/{}/environ\0", unsafe { libc::getppid() });
    // SAFETY: as above.
    unsafe {
        note(
            "open_proc1_environ",
            libc::open(c"/proc/1/environ".as_ptr(), libc::O_RDONLY).into(),
        );
        note(
            "open_parent_environ",
            libc::open(parent.as_ptr().cast(), libc::O_RDONLY).into(),
        );
        note(
            "open_etc_hostname",
            libc::open(c"/etc/hostname".as_ptr(), libc::O_RDONLY).into(),
        );
    }
}

#[cfg(target_os = "linux")]
fn limits_seen(out: &mut BTreeMap<String, i64>) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: as above; `getrlimit` writes only into `limit`.
    unsafe {
        libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
        out.insert("nofile".into(), limit.rlim_cur as i64);
        libc::getrlimit(libc::RLIMIT_CORE, &mut limit);
        out.insert("core".into(), limit.rlim_cur as i64);
        out.insert(
            "dumpable".into(),
            libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0).into(),
        );
        out.insert("uid".into(), libc::getuid().into());
        let mut signal: libc::c_int = 0;
        libc::prctl(libc::PR_GET_PDEATHSIG, &mut signal as *mut libc::c_int);
        out.insert("pdeathsig".into(), signal.into());
    }
}

#[cfg(not(target_os = "linux"))]
fn attempts() -> BTreeMap<String, i64> {
    BTreeMap::new()
}

/// Start a probe child that is told its parent is `parent_pid`, and read
/// its report.
#[cfg(target_os = "linux")]
async fn probe(parent_pid: Option<u32>) -> Probed {
    use std::os::fd::OwnedFd;
    use tokio::io::AsyncReadExt;
    let (parent_end, child_end) = std::os::unix::net::UnixStream::pair().unwrap();
    // A descriptor without close-on-exec, as a careless library opens one:
    // the child must not keep it.
    let mut leaked = [0; 2];
    // SAFETY: `pipe` writes two descriptors into `leaked`.
    assert_eq!(unsafe { libc::pipe(leaked.as_mut_ptr()) }, 0);
    let command = super::super::process::ChildCommand::this_test_binary(
        "runtime::sandbox::os_sandbox::tests::probe_entry",
    );
    let limits = super::super::process::ChildLimits {
        heap_limit_bytes: None,
        cpu_limit_ms: Some(2_000),
        parent_pid,
    };
    // And at fd 4, where a snapshot goes, a descriptor that is not one: the
    // child must close it, not read it.
    let process =
        super::super::process::spawn(command, limits, OwnedFd::from(child_end), Some(leaked[0]))
            .await
            .expect("the probe starts");
    parent_end.set_nonblocking(true).unwrap();
    let mut stream = tokio::net::UnixStream::from_std(parent_end).unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        stream.read_to_end(&mut bytes),
    )
    .await
    .expect("the probe answers in time")
    .unwrap();
    drop(process);
    for fd in leaked {
        // SAFETY: the pipe opened above, each end closed once.
        unsafe { libc::close(fd) };
    }
    serde_json::from_slice(&bytes)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&bytes)))
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn every_control_fails_closed_in_a_child() {
    let Probed { report, attempts } = probe(Some(std::process::id())).await;
    let report = report.expect("the sandbox applies");
    let got = |name: &str| attempts[name];
    assert!(report.seccomp, "{report:?}");
    // No network but the socket it was given: seccomp.
    assert_eq!(got("socket_inet"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("socket_inet6"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(
        got("socket_netlink"),
        i64::from(libc::EPERM),
        "{attempts:?}"
    );
    assert_eq!(got("socket_unix"), 0, "{attempts:?}");
    // No program, no other process, no tracing, no namespaces: seccomp.
    assert_eq!(got("execve"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("kill_parent"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("kill_self"), 0, "{attempts:?}");
    assert_eq!(got("ptrace"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("unshare_user"), i64::from(libc::EPERM), "{attempts:?}");
    // No process but threads of this one: seccomp.
    assert_eq!(got("clone_fork"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("clone_newuser"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(
        got("clone_thread_newuser"),
        i64::from(libc::EPERM),
        "{attempts:?}"
    );
    assert_eq!(got("clone3"), i64::from(libc::ENOSYS), "{attempts:?}");
    #[cfg(target_arch = "x86_64")]
    assert_eq!(got("fork"), i64::from(libc::EPERM), "{attempts:?}");
    assert_eq!(got("thread"), 0, "{attempts:?}");
    // No signal to another pid, by any call: seccomp.
    for name in ["kill_absent", "sigqueue_absent", "tgsigqueue_absent"] {
        assert_eq!(got(name), i64::from(libc::EPERM), "{name}: {attempts:?}");
    }
    assert_eq!(got("sigqueue_self"), 0, "{attempts:?}");
    // Still dies with its parent, after the uid change cleared that.
    assert_eq!(got("pdeathsig"), i64::from(libc::SIGKILL), "{attempts:?}");
    // No other process's environment: Landlock, or the uid and dumpable flag.
    assert_ne!(got("open_proc1_environ"), 0, "{attempts:?}");
    assert_ne!(got("open_parent_environ"), 0, "{attempts:?}");
    if report.landlock_abi.is_some() {
        assert_eq!(
            got("open_etc_hostname"),
            i64::from(libc::EACCES),
            "{attempts:?}"
        );
    }
    assert_eq!(got("nofile"), MAX_FILES as i64);
    assert_eq!(got("core"), 0);
    assert_eq!(got("dumpable"), 0);
    // Nothing but the socket crossed: not the leaked pipe, nor the forged
    // snapshot at fd 4.
    assert_eq!(got("inherited_fds"), 0, "{attempts:?}");
    assert_eq!(Some(got("uid") as u32), report.uid);
    // SAFETY: `getuid` cannot fail.
    if unsafe { libc::getuid() } == 0 {
        assert_eq!(report.uid, Some(SANDBOX_UID));
    }
}

/// A child whose parent is not the one it was told of (an orphan, adopted by
/// init or a subreaper) or that was told of none runs nothing.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_child_without_the_parent_it_was_named_refuses_to_run() {
    for parent_pid in [Some(1), Some(std::process::id() + 1), None] {
        let Probed { report, attempts } = probe(parent_pid).await;
        assert!(report.is_err(), "{parent_pid:?}: {report:?}");
        assert!(attempts.is_empty());
    }
}
