//! The child's Landlock ruleset, best effort
//! (`internal-docs/custom-app-function-sandbox.md` §3): every filesystem
//! access the kernel's ABI can name is refused everywhere, with no rule
//! granting any back, so the service-account and Pod Identity token files and
//! `/proc/<serve pid>/environ` are out of reach. From ABI 4 TCP `bind` and
//! `connect` are refused too, and from ABI 6 signals and abstract Unix
//! sockets outside the child's own domain. The child reads what it needs
//! (its snapshot) before this, and holds its socket as a descriptor, which
//! Landlock does not reach.
//!
//! A kernel without Landlock (before 5.13, or not in the boot LSM list) gets
//! none of this, and the child says so in `Hello`; seccomp still holds.

/// `LANDLOCK_CREATE_RULESET_VERSION`: ask the kernel for its ABI.
const CREATE_RULESET_VERSION: u32 = 1;

/// `struct landlock_ruleset_attr`, at its ABI 6 size. Fields an older kernel
/// does not know stay zero, which it accepts.
#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

/// Every `LANDLOCK_ACCESS_FS_*` right ABI `abi` defines.
fn fs_rights(abi: u32) -> u64 {
    // ABI 1: EXECUTE through MAKE_SYM, bits 0 to 12.
    let mut rights = (1u64 << 13) - 1;
    if abi >= 2 {
        rights |= 1 << 13; // REFER
    }
    if abi >= 3 {
        rights |= 1 << 14; // TRUNCATE
    }
    if abi >= 5 {
        rights |= 1 << 15; // IOCTL_DEV
    }
    rights
}

/// `LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP`, ABI 4.
fn net_rights(abi: u32) -> u64 {
    if abi >= 4 { 0b11 } else { 0 }
}

/// `LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET | LANDLOCK_SCOPE_SIGNAL`, ABI 6.
fn scopes(abi: u32) -> u64 {
    if abi >= 6 { 0b11 } else { 0 }
}

/// The kernel's Landlock ABI, `None` without Landlock.
fn abi() -> Option<u32> {
    // SAFETY: the version query takes no attribute and creates nothing.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    u32::try_from(abi).ok().filter(|abi| *abi >= 1)
}

/// Restrict this process (every thread made after it, and itself) to no
/// filesystem access. Needs `PR_SET_NO_NEW_PRIVS` set first. Returns the ABI
/// applied, `None` when the kernel has no Landlock or refused it.
pub(super) fn apply() -> Option<u32> {
    let abi = abi()?;
    let attr = RulesetAttr {
        handled_access_fs: fs_rights(abi),
        handled_access_net: net_rights(abi),
        scoped: scopes(abi),
    };
    // SAFETY: `attr` is a valid ruleset attribute of the size passed.
    let ruleset = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr as *const RulesetAttr,
            std::mem::size_of::<RulesetAttr>(),
            0u32,
        )
    };
    let ruleset = libc::c_int::try_from(ruleset).ok().filter(|fd| *fd >= 0)?;
    // SAFETY: `ruleset` is the descriptor just created; closed right after.
    let restricted = unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset, 0u32) } == 0;
    // SAFETY: closing the descriptor this function created.
    unsafe { libc::close(ruleset) };
    restricted.then_some(abi)
}
