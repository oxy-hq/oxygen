//! The child's seccomp-bpf filter (`internal-docs/custom-app-function-sandbox.md`
//! §3), built by hand: a short classic-BPF program, so no dependency.
//!
//! **A denylist, not the allowlist §3 names.** An allowlist has to list every
//! call V8, glibc and Tokio make on each architecture and kernel, and one
//! they start making after an upgrade kills every sandboxed run. So the
//! filter refuses, and enforces, exactly this:
//!
//! - `socket` and `socketpair` for any family but `AF_UNIX`: no TCP or UDP to
//!   RDS, Neon, the Pod Identity agent or the internet;
//! - `kill`, `tgkill`, `rt_sigqueueinfo` and `rt_tgsigqueueinfo` to any
//!   process but this one; `tkill` and `pidfd_send_signal` always;
//! - a new process: `clone` only with `CLONE_THREAD` set and no `CLONE_NEW*`
//!   bit (a thread of this process, which dies with it); `clone3` fails with
//!   `ENOSYS`, so glibc and Rust fall back to `clone`, whose flags a classic
//!   filter can read (`clone3`'s sit behind a pointer); `fork` and `vfork`
//!   where the architecture has them (x86-64);
//! - `execve` and `execveat` (the child never runs a program), `ptrace`,
//!   `process_vm_readv`/`writev`, `pidfd_getfd`, `kcmp`;
//! - `unshare`, `setns`, mounts, BPF, keyrings, modules, `io_uring`,
//!   `userfaultfd`, `perf_event_open` and the other administration calls in
//!   [`DENIED`].
//!
//! **The residual risk of a denylist:** every call not named here is
//! allowed, so a kernel bug in one nobody listed is reachable from tenant
//! code, and a call a later kernel adds is allowed until it is listed. The
//! other controls narrow what such a call can reach (the uid, Landlock,
//! `PR_SET_NO_NEW_PRIVS`, the rlimits), but none of them is a syscall
//! allowlist. Connecting an `AF_UNIX` socket to a path or an abstract name is
//! allowed here; Landlock's ABI 6 scopes abstract sockets, and nothing in
//! this filter stops a connect to a socket file the pod exposes.
//!
//! A refused call fails with `EPERM` (`clone3` with `ENOSYS`), so V8 or Tokio
//! sees an ordinary error rather than the process dying in a library. A call
//! made through another architecture's table (the x32 ABI on x86-64, or a
//! foreign `AUDIT_ARCH`) kills the process: no legitimate code here makes
//! one.

/// `AUDIT_ARCH_*`, from `linux/audit.h` (not in `libc`).
#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: u32 = 0xC000_00B7;

/// x86-64's x32 ABI marks its call numbers with this bit.
#[cfg(target_arch = "x86_64")]
const X32_SYSCALL_BIT: u32 = 0x4000_0000;

// Classic BPF opcodes (`linux/filter.h`).
const LD_W_ABS: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const JEQ_K: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
#[cfg(target_arch = "x86_64")]
const JGE_K: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const JSET_K: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
const RET_K: u16 = 0x06; // BPF_RET | BPF_K

// `struct seccomp_data` offsets.
const NR: u32 = 0;
const ARCH: u32 = 4;
/// The low 32 bits of the first argument (both architectures are
/// little-endian). `clone`'s flags are its first argument on both, and the
/// kernel reads only their low 32 bits.
const ARG0_LO: u32 = 16;

const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
const KILL: u32 = libc::SECCOMP_RET_KILL_PROCESS;
const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;
/// `clone3`'s answer: not "refused" but "not here", which is what makes
/// glibc's `pthread_create` and Rust's spawn fall back to `clone`.
const NOT_HERE: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;

/// `clone` flags that would put the new task in a namespace of its own.
/// `CLONE_NEWTIME` shares `clone`'s exit-signal byte; no thread sets it.
const CLONE_NEW_ANY: u32 = (libc::CLONE_NEWNS
    | libc::CLONE_NEWCGROUP
    | libc::CLONE_NEWUTS
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUSER
    | libc::CLONE_NEWPID
    | libc::CLONE_NEWNET
    | libc::CLONE_NEWTIME) as u32;

/// Calls refused whatever their arguments.
const DENIED: &[libc::c_long] = &[
    libc::SYS_execve,
    libc::SYS_execveat,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_tkill,
    libc::SYS_pidfd_send_signal,
    libc::SYS_pidfd_getfd,
    libc::SYS_kcmp,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_mount_setattr,
    libc::SYS_fsopen,
    libc::SYS_fsmount,
    libc::SYS_fspick,
    libc::SYS_move_mount,
    libc::SYS_open_tree,
    libc::SYS_pivot_root,
    libc::SYS_chroot,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_kexec_load,
    libc::SYS_reboot,
    libc::SYS_swapon,
    libc::SYS_swapoff,
    libc::SYS_open_by_handle_at,
    libc::SYS_name_to_handle_at,
    libc::SYS_quotactl,
    libc::SYS_acct,
    libc::SYS_syslog,
];

/// Process-creating calls only some architectures have; refused whatever
/// their arguments.
#[cfg(target_arch = "x86_64")]
const DENIED_ON_THIS_ARCH: &[libc::c_long] = &[libc::SYS_fork, libc::SYS_vfork];
#[cfg(target_arch = "aarch64")]
const DENIED_ON_THIS_ARCH: &[libc::c_long] = &[];

/// Calls allowed only when their first argument is `value`, refused
/// otherwise.
fn only_when_first_argument_is(pid: u32) -> [(libc::c_long, u32); 6] {
    let unix = libc::AF_UNIX as u32;
    [
        (libc::SYS_socket, unix),
        (libc::SYS_socketpair, unix),
        (libc::SYS_kill, pid),
        (libc::SYS_tgkill, pid),
        (libc::SYS_rt_sigqueueinfo, pid),
        (libc::SYS_rt_tgsigqueueinfo, pid),
    ]
}

fn stmt(code: u16, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

fn jeq(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter {
        code: JEQ_K,
        jt,
        jf,
        k,
    }
}

fn jset(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter {
        code: JSET_K,
        jt,
        jf,
        k,
    }
}

/// The program, for a process whose pid is `pid`.
pub(super) fn program(pid: u32) -> Vec<libc::sock_filter> {
    let mut prog = vec![
        stmt(LD_W_ABS, ARCH),
        jeq(AUDIT_ARCH, 1, 0),
        stmt(RET_K, KILL),
        stmt(LD_W_ABS, NR),
    ];
    #[cfg(target_arch = "x86_64")]
    prog.extend([
        libc::sock_filter {
            code: JGE_K,
            jt: 0,
            jf: 1,
            k: X32_SYSCALL_BIT,
        },
        stmt(RET_K, KILL),
    ]);
    for nr in DENIED.iter().chain(DENIED_ON_THIS_ARCH) {
        // Equal: fall into the refusal; otherwise skip it.
        prog.extend([jeq(*nr as u32, 0, 1), stmt(RET_K, DENY)]);
    }
    prog.extend([jeq(libc::SYS_clone3 as u32, 0, 1), stmt(RET_K, NOT_HERE)]);
    // `clone`: a thread of this process, in its namespaces, or nothing. Like
    // the blocks below, it returns on every path.
    prog.extend([
        jeq(libc::SYS_clone as u32, 0, 5),
        stmt(LD_W_ABS, ARG0_LO),
        jset(libc::CLONE_THREAD as u32, 0, 2),
        jset(CLONE_NEW_ANY, 1, 0),
        stmt(RET_K, ALLOW),
        stmt(RET_K, DENY),
    ]);
    for (nr, allowed) in only_when_first_argument_is(pid) {
        // Each block ends in a return on both paths, so the call number need
        // not be reloaded after it.
        prog.extend([
            jeq(nr as u32, 0, 4),
            stmt(LD_W_ABS, ARG0_LO),
            jeq(allowed, 0, 1),
            stmt(RET_K, ALLOW),
            stmt(RET_K, DENY),
        ]);
    }
    prog.push(stmt(RET_K, ALLOW));
    prog
}

/// Install the filter on every thread of this process, after
/// `PR_SET_NO_NEW_PRIVS`. Irreversible.
pub(super) fn apply() -> Result<(), std::io::Error> {
    let pid = std::process::id();
    let mut prog = program(pid);
    let fprog = libc::sock_fprog {
        len: u16::try_from(prog.len()).map_err(std::io::Error::other)?,
        filter: prog.as_mut_ptr(),
    };
    // SAFETY: plain prctl with integer arguments.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fprog` points at `prog`, which outlives the call; the kernel
    // copies the program.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            libc::SECCOMP_FILTER_FLAG_TSYNC,
            &fprog as *const libc::sock_fprog,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
#[path = "seccomp_tests.rs"]
mod tests;
