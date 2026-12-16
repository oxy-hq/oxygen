//! The filter, run on a small classic-BPF interpreter: what each call gets,
//! without installing anything.

use super::*;

/// What the kernel would return for a call `nr` through `arch` with first
/// argument `arg0`. Panics on an instruction the program should not have,
/// or a jump out of it.
fn verdict(prog: &[libc::sock_filter], arch: u32, nr: u32, arg0: u64) -> u32 {
    let load = |offset: u32| match offset {
        NR => nr,
        ARCH => arch,
        ARG0_LO => arg0 as u32,
        other => panic!("loads offset {other}"),
    };
    let (mut pc, mut acc) = (0usize, 0u32);
    loop {
        let ins = prog.get(pc).expect("every path ends in a return");
        let jump = |taken: bool| pc + 1 + usize::from(if taken { ins.jt } else { ins.jf });
        pc = match ins.code {
            LD_W_ABS => {
                acc = load(ins.k);
                pc + 1
            }
            JEQ_K => jump(acc == ins.k),
            #[cfg(target_arch = "x86_64")]
            JGE_K => jump(acc >= ins.k),
            JSET_K => jump(acc & ins.k != 0),
            RET_K => return ins.k,
            other => panic!("opcode {other:#x}"),
        };
    }
}

const PID: u32 = 4242;

fn call(nr: libc::c_long, arg0: u64) -> u32 {
    verdict(&program(PID), AUDIT_ARCH, nr as u32, arg0)
}

#[test]
fn every_denied_call_is_refused_with_eperm() {
    for nr in DENIED.iter().chain(DENIED_ON_THIS_ARCH) {
        assert_eq!(call(*nr, 0), DENY, "call {nr}");
    }
    #[cfg(target_arch = "x86_64")]
    for nr in [libc::SYS_fork, libc::SYS_vfork] {
        assert_eq!(call(nr, 0), DENY, "call {nr}");
    }
    assert_eq!(DENY, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);
}

#[test]
fn only_unix_sockets_can_be_opened() {
    for family in [
        libc::AF_INET,
        libc::AF_INET6,
        libc::AF_NETLINK,
        libc::AF_PACKET,
        libc::AF_VSOCK,
    ] {
        assert_eq!(
            call(libc::SYS_socket, family as u64),
            DENY,
            "family {family}"
        );
        assert_eq!(
            call(libc::SYS_socketpair, family as u64),
            DENY,
            "family {family}"
        );
    }
    assert_eq!(call(libc::SYS_socket, libc::AF_UNIX as u64), ALLOW);
    assert_eq!(call(libc::SYS_socketpair, libc::AF_UNIX as u64), ALLOW);
}

#[test]
fn signals_reach_only_this_process() {
    let senders = [
        libc::SYS_kill,
        libc::SYS_tgkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
    ];
    for nr in senders {
        assert_eq!(call(nr, u64::from(PID)), ALLOW, "call {nr}");
        for other in [1u64, u64::from(PID + 1), 0, u64::from(u32::MAX)] {
            assert_eq!(call(nr, other), DENY, "call {nr} to pid {other}");
        }
    }
}

/// What `pthread_create` passes `clone` (glibc's `create_thread`).
const THREAD: u64 = (libc::CLONE_VM
    | libc::CLONE_FS
    | libc::CLONE_FILES
    | libc::CLONE_SIGHAND
    | libc::CLONE_THREAD
    | libc::CLONE_SYSVSEM
    | libc::CLONE_SETTLS
    | libc::CLONE_PARENT_SETTID
    | libc::CLONE_CHILD_CLEARTID) as u64;

#[test]
fn clone_makes_threads_and_nothing_else() {
    assert_eq!(call(libc::SYS_clone, THREAD), ALLOW);
    // A process: `fork` as glibc makes it, and a bare one.
    let fork = (libc::CLONE_CHILD_SETTID | libc::CLONE_CHILD_CLEARTID | libc::SIGCHLD) as u64;
    assert_eq!(call(libc::SYS_clone, fork), DENY);
    assert_eq!(call(libc::SYS_clone, libc::SIGCHLD as u64), DENY);
    assert_eq!(call(libc::SYS_clone, 0), DENY);
    // `posix_spawn`'s.
    let spawn = (libc::CLONE_VM | libc::CLONE_VFORK | libc::SIGCHLD) as u64;
    assert_eq!(call(libc::SYS_clone, spawn), DENY);
    // A thread may not take a namespace of its own, nor a process.
    for new in [
        libc::CLONE_NEWNS,
        libc::CLONE_NEWCGROUP,
        libc::CLONE_NEWUTS,
        libc::CLONE_NEWIPC,
        libc::CLONE_NEWUSER,
        libc::CLONE_NEWPID,
        libc::CLONE_NEWNET,
        libc::CLONE_NEWTIME,
    ] {
        assert_eq!(call(libc::SYS_clone, THREAD | new as u64), DENY, "{new:#x}");
        assert_eq!(
            call(libc::SYS_clone, (new | libc::SIGCHLD) as u64),
            DENY,
            "{new:#x}"
        );
    }
}

#[test]
fn clone3_is_not_here_so_callers_fall_back_to_clone() {
    assert_eq!(call(libc::SYS_clone3, 0), NOT_HERE);
    assert_eq!(NOT_HERE, libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32);
}

#[test]
fn ordinary_calls_are_allowed() {
    for nr in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_futex,
        libc::SYS_epoll_pwait,
        libc::SYS_recvmsg,
        libc::SYS_exit_group,
    ] {
        assert_eq!(call(nr, 0), ALLOW, "call {nr}");
    }
}

#[test]
fn another_architectures_calls_kill_the_process() {
    assert_eq!(
        verdict(&program(PID), AUDIT_ARCH ^ 1, libc::SYS_read as u32, 0),
        KILL
    );
    #[cfg(target_arch = "x86_64")]
    assert_eq!(
        verdict(
            &program(PID),
            AUDIT_ARCH,
            X32_SYSCALL_BIT | libc::SYS_read as u32,
            0
        ),
        KILL
    );
}

#[test]
fn the_program_fits_the_kernels_limit() {
    // BPF_MAXINSNS.
    assert!(program(PID).len() <= 4096);
}
