//! A process's resident memory, and the container's memory limit.

/// Resident bytes of `pid`; `None` when it cannot be read (gone, or an unsupported OS).
pub fn resident_bytes(pid: u32) -> Option<u64> {
    imp::resident_bytes(pid)
}

/// The memory limit of the cgroup this process runs in (a container's), when it has one.
pub fn container_limit_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // cgroup v2, then v1; v1 says "no limit" with a page-rounded i64::MAX.
        let read = |p: &str| std::fs::read_to_string(p).ok()?.trim().parse::<u64>().ok();
        read("/sys/fs/cgroup/memory.max")
            .or_else(|| read("/sys/fs/cgroup/memory/memory.limit_in_bytes"))
            .filter(|&b| b < (1 << 60))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
mod imp {
    /// `/proc/<pid>/statm`'s second field is resident pages.
    pub fn resident_bytes(pid: u32) -> Option<u64> {
        let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: `sysconf` reads a constant and takes no pointers.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Some(pages.saturating_mul(u64::try_from(page).ok()?))
    }
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn resident_bytes(pid: u32) -> Option<u64> {
        let pid = i32::try_from(pid).ok()?;
        let size = std::mem::size_of::<libc::proc_taskinfo>();
        // SAFETY: an all-zero `proc_taskinfo` is valid (plain integers); `proc_pidinfo`
        // writes at most `size` bytes into it and returns how many it wrote.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let wrote = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKINFO,
                0,
                (&raw mut info).cast::<libc::c_void>(),
                i32::try_from(size).ok()?,
            )
        };
        (usize::try_from(wrote).ok()? == size).then_some(info.pti_resident_size)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod imp {
    pub fn resident_bytes(_pid: u32) -> Option<u64> {
        None
    }
}
