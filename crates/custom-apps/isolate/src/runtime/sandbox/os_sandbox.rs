//! Stage 3: the OS sandbox a child applies to itself before it reads its
//! first frame (`internal-docs/custom-app-function-sandbox.md` §3), and the
//! report of it the child sends in `Hello`. All of it is unprivileged, so it
//! needs no pod or node change.
//!
//! | Control | What it stops |
//! | --- | --- |
//! | `PR_SET_NO_NEW_PRIVS`, then a seccomp denylist ([`seccomp`], which lists what it refuses and the risk a denylist leaves) | sockets but `AF_UNIX`; signals to other processes; new processes (`clone` makes threads only, `clone3` answers `ENOSYS`, no `fork`/`vfork`); `ptrace`, `exec`, namespaces, mounts, BPF, keyrings |
//! | Landlock, best effort ([`landlock`]) | the filesystem, and from its ABI 4 TCP |
//! | a uid of its own when the container runs as root | signalling or reading the parent and other children by uid |
//! | `PR_SET_DUMPABLE 0` | another process of the same uid reading its memory or `/proc` |
//! | `PR_SET_PDEATHSIG(SIGKILL)`, set before `exec` (`process::place_fds`) and again after the uid changes, which clears it; then the parent pid checked against the one the parent passed | a child that outlives its parent |
//! | `nice +10`, `oom_score_adj 1000`, `RLIMIT_CORE 0`, `RLIMIT_NOFILE 64`, `RLIMIT_CPU` | the CPU going to a function before product routes; the kernel killing serve rather than a child; core files of tenant memory |
//!
//! Linux only. Seccomp is required: a child that cannot apply it exits
//! rather than run unfiltered, and the parent counts the spawn as failed.
//! Everything else is best effort and reported. Off Linux nothing is applied
//! and the routing engine never starts a child (`sandbox_engine`).

use super::process::ChildLimits;
use super::wire::SandboxReport;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod landlock;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod seccomp;

/// The uid a child takes when it starts as root: unused by anything else in
/// the image, so it can signal or read no other process by uid.
pub(super) const SANDBOX_UID: u32 = 64_534;

/// How long past its CPU-time limit a child may run before the kernel's
/// `RLIMIT_CPU` stops it: the parent's poll normally ends it first.
const RLIMIT_CPU_SLACK_SECS: u64 = 10;

/// Descriptors a child may hold: its socket, two runtimes' epoll and event
/// descriptors, the standard three, with room to spare.
const MAX_FILES: u64 = 64;

/// Apply every control to this process. `Err` when a required one could not
/// be applied: the child must then not run tenant code.
pub(super) fn apply(limits: &ChildLimits) -> Result<SandboxReport, String> {
    imp::apply(limits)
}

/// `RLIMIT_CPU` for a CPU-time limit of `cpu_limit_ms`: soft and hard limits
/// in seconds, the slack above it.
pub(super) fn rlimit_cpu(cpu_limit_ms: u64) -> (u64, u64) {
    let soft = cpu_limit_ms.div_ceil(1000) + RLIMIT_CPU_SLACK_SECS;
    (soft, soft + 5)
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod imp {
    use super::{
        ChildLimits, MAX_FILES, SANDBOX_UID, SandboxReport, landlock, rlimit_cpu, seccomp,
    };

    pub(super) fn apply(limits: &ChildLimits) -> Result<SandboxReport, String> {
        lower_priority();
        set_limits(limits);
        // SAFETY: a plain prctl with integer arguments.
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
        let uid = drop_root()?;
        die_with_parent(limits.parent_pid)?;
        let landlock_abi = landlock_or_none();
        seccomp::apply().map_err(|e| format!("seccomp: {e}"))?;
        Ok(SandboxReport {
            seccomp: true,
            landlock_abi,
            uid: Some(uid),
        })
    }

    /// Arm the death signal again (a change of uid or gid clears it), then
    /// check the parent is still `expected`. It may have gone at any point
    /// before the signal was armed, and an orphan's new parent is a
    /// subreaper as often as init, so the pid is compared, not tested for 1.
    fn die_with_parent(expected: Option<u32>) -> Result<(), String> {
        // SAFETY: a plain prctl with integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } != 0 {
            return Err(format!("death signal: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: `getppid` cannot fail.
        let parent = unsafe { libc::getppid() };
        match expected {
            Some(pid) if u32::try_from(parent) == Ok(pid) => Ok(()),
            Some(pid) => Err(format!("the parent {pid} is gone (now {parent})")),
            None => Err("no parent pid to check".into()),
        }
    }

    /// Landlock needs `PR_SET_NO_NEW_PRIVS` first; seccomp sets it again.
    fn landlock_or_none() -> Option<u32> {
        // SAFETY: a plain prctl with integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return None;
        }
        landlock::apply()
    }

    /// `nice +10`, and first in line for the OOM killer. Both best effort.
    fn lower_priority() {
        // SAFETY: plain setpriority on this process.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
        let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    }

    fn set_limits(limits: &ChildLimits) {
        set_limit(libc::RLIMIT_CORE, 0, 0);
        set_limit(libc::RLIMIT_NOFILE, MAX_FILES, MAX_FILES);
        if let Some(ms) = limits.cpu_limit_ms {
            let (soft, hard) = rlimit_cpu(ms);
            set_limit(libc::RLIMIT_CPU, soft, hard);
        }
    }

    fn set_limit(resource: libc::__rlimit_resource_t, soft: u64, hard: u64) {
        let limit = libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: `limit` is a valid rlimit; lowering a limit needs no privilege.
        unsafe { libc::setrlimit(resource, &limit) };
    }

    /// As root, take [`SANDBOX_UID`] (and its gid), with no supplementary
    /// groups. The uid it runs as either way.
    fn drop_root() -> Result<u32, String> {
        // SAFETY: `getuid` cannot fail.
        if unsafe { libc::getuid() } != 0 {
            // SAFETY: as above.
            return Ok(unsafe { libc::getuid() });
        }
        // SAFETY: plain identity calls; each result is checked.
        let dropped = unsafe {
            libc::setgroups(0, std::ptr::null()) == 0
                && libc::setresgid(SANDBOX_UID, SANDBOX_UID, SANDBOX_UID) == 0
                && libc::setresuid(SANDBOX_UID, SANDBOX_UID, SANDBOX_UID) == 0
        };
        if !dropped {
            return Err(format!("setuid: {}", std::io::Error::last_os_error()));
        }
        Ok(SANDBOX_UID)
    }
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod imp {
    use super::{ChildLimits, SandboxReport};

    /// Nothing to apply here; the report says so.
    pub(super) fn apply(_: &ChildLimits) -> Result<SandboxReport, String> {
        Ok(SandboxReport::default())
    }
}

#[cfg(test)]
#[path = "os_sandbox_tests.rs"]
mod tests;
