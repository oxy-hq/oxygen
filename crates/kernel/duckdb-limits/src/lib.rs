//! The one way a server-side in-process DuckDB is opened.
//!
//! An in-process DuckDB that sets no `memory_limit` takes DuckDB's default,
//! 80% of the memory it can see, which in a pod is the container's cgroup
//! limit, and keeps its buffer pool once it has grown it. Nothing in Oxy set
//! one, so a worker that ran one heavy query against a directory database
//! (cached process-wide) held about 80% of its limit in DuckDB alone, and the
//! next preagg cycle or function pushed it past the limit: staging's worker
//! was OOM-killed in a loop at 1 GiB and again at 2 GiB, its resident size
//! sitting on 80% of each.
//!
//! # The model: a limit per instance, by class
//!
//! DuckDB's `memory_limit` bounds one database instance, and a process holds
//! many, so each class gets a share sized for how many of it can be resident
//! at once:
//!
//! - **Long-lived** ([`open_in_memory`], [`config`]): instances that stay for
//!   the process or a pool's life. The directory cache's shared databases
//!   (at most 16), the preagg primary, DuckLake and the S3 mirror, `oxy`'s
//!   pooled file and directory databases, MotherDuck's local engine, a
//!   connector's database file. Each gets [`LONG_LIVED_PER_MILLE`] of the
//!   container's memory (half of it, split four ways), at least
//!   [`LONG_LIVED_FLOOR_BYTES`]; `OXY_DUCKDB_MEMORY_LIMIT_MB` sets it instead.
//! - **Transient** ([`open_in_memory_transient`], [`config_transient`]):
//!   instances made for one job and dropped. A parquet write, an Airhouse file
//!   import, a CSV's dimensions, a connector's own or private session
//!   database. Each gets the lesser of [`TRANSIENT_CAP_BYTES`] and
//!   [`TRANSIENT_PERCENT`] of the container's memory, at least
//!   [`TRANSIENT_FLOOR_BYTES`]; `OXY_DUCKDB_TRANSIENT_MEMORY_LIMIT_MB` sets it
//!   instead.
//!
//! The container's memory is its cgroup limit (v2 `memory.max`, or v1
//! `memory.limit_in_bytes`), else the machine's; with neither known (a laptop
//! that is not Linux), DuckDB keeps its own default. The two overrides are
//! **per instance**: size one as the memory DuckDB may take divided by how many
//! instances of its class are expected to be resident at once.
//!
//! **What this leaves.** Nothing bounds the process total: the worst case is
//! every instance at its limit at once, and 16 cached directory databases
//! alone are 16 × the long-lived share, two containers' worth on paper. In
//! practice an instance holds what its data needs, not its limit, and the
//! limit is what stops one query from taking the pod; but the full fix is one
//! buffer pool for the process: a single instance with each database
//! `ATTACH`ed as an in-memory catalog, so one `memory_limit` bounds them all.
//! That is a follow-up.
//!
//! Every instance also gets:
//!
//! - `threads`: `OXY_DUCKDB_THREADS`, else the cores, at most
//!   [`DEFAULT_MAX_THREADS`]. Each DuckDB thread grows a glibc malloc arena of
//!   its own, so fewer threads is also less resident memory.
//! - `temp_directory`: `OXY_DUCKDB_TEMP_DIR`, else `<tmp>/oxy-duckdb`, so a
//!   query past its limit spills to disk instead of failing; left unset, with
//!   one warning, when it cannot be created.
//!
//! A query that needs more than its limit and cannot spill fails with
//! DuckDB's own out-of-memory error, which the preagg read path already
//! answers by falling back to the warehouse.
//!
//! The values are computed once per process and logged once at `info`. The
//! `OXY_DUCKDB_*` variables are parsed by the app's central config
//! (`oxy_surface_core::config::BootConfig::duckdb`) and handed down at boot with
//! [`configure`], as the kernel's other settings are: this crate reads no
//! environment of its own. A process that never configures (a CLI command, a
//! test) gets the derived defaults.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use duckdb::{Config, Connection};

const MIB: u64 = 1024 * 1024;

/// A long-lived instance's share of the container's memory, per mille: half
/// of it for DuckDB, split four ways (12.5%).
pub const LONG_LIVED_PER_MILLE: u64 = 125;
/// The smallest derived long-lived `memory_limit`.
pub const LONG_LIVED_FLOOR_BYTES: u64 = 128 * MIB;
/// A transient instance's share of the container's memory, in percent, at
/// most [`TRANSIENT_CAP_BYTES`].
pub const TRANSIENT_PERCENT: u64 = 10;
/// The most a derived transient `memory_limit` is.
pub const TRANSIENT_CAP_BYTES: u64 = 256 * MIB;
/// The smallest derived transient `memory_limit`.
pub const TRANSIENT_FLOOR_BYTES: u64 = 64 * MIB;
/// The most threads an instance gets unless `OXY_DUCKDB_THREADS` says
/// otherwise.
pub const DEFAULT_MAX_THREADS: usize = 4;

/// At or past this a cgroup limit means "no limit": cgroup v1 writes a page
/// rounded `i64::MAX` (9223372036854771712), not "max".
const UNLIMITED_AT: u64 = 1 << 60;

const CGROUP_V2_MAX: &str = "/sys/fs/cgroup/memory.max";
const CGROUP_V1_LIMIT: &str = "/sys/fs/cgroup/memory/memory.limit_in_bytes";
const MEMINFO: &str = "/proc/meminfo";

/// What the deployment set (`OXY_DUCKDB_MEMORY_LIMIT_MB`,
/// `OXY_DUCKDB_TRANSIENT_MEMORY_LIMIT_MB`, `OXY_DUCKDB_THREADS`,
/// `OXY_DUCKDB_TEMP_DIR`), parsed by the app's config and handed down with
/// [`configure`]. `None` derives the value. Both limits are per instance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overrides {
    pub memory_limit_mb: Option<u64>,
    pub transient_memory_limit_mb: Option<u64>,
    pub threads: Option<usize>,
    pub temp_directory: Option<PathBuf>,
}

static OVERRIDES: OnceLock<Overrides> = OnceLock::new();
static LIMITS: OnceLock<Limits> = OnceLock::new();

/// Hand down the deployment's settings, once, at boot, before any instance is
/// opened. `false` when they came too late: the limits were already computed
/// (an instance opened first) or set by an earlier call, and stay as they are.
pub fn configure(overrides: Overrides) -> bool {
    let early = LIMITS.get().is_none() && OVERRIDES.set(overrides).is_ok();
    if !early {
        tracing::warn!("DuckDB: limits configured after they were in use; the first ones stand");
    }
    early
}

/// How long an instance lives, which decides its share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instance {
    /// Kept for the process or a pool's life.
    LongLived,
    /// Made for one job and dropped.
    Transient,
}

/// What every instance is opened with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// A long-lived instance's `memory_limit` in bytes; `None` leaves
    /// DuckDB's default.
    pub memory_limit_bytes: Option<u64>,
    /// A transient instance's `memory_limit` in bytes; `None` leaves
    /// DuckDB's default.
    pub transient_memory_limit_bytes: Option<u64>,
    pub threads: usize,
    /// Where a query past its limit spills; `None` when it could not be made.
    pub temp_directory: Option<PathBuf>,
}

impl Limits {
    /// `instance`'s `memory_limit` in bytes.
    pub fn memory_limit(&self, instance: Instance) -> Option<u64> {
        match instance {
            Instance::LongLived => self.memory_limit_bytes,
            Instance::Transient => self.transient_memory_limit_bytes,
        }
    }
}

/// A cgroup memory limit file's content as bytes: `None` for "max" (v2), a
/// value so large it means unlimited (v1), or anything unreadable.
pub fn parse_cgroup_limit(text: &str) -> Option<u64> {
    let text = text.trim();
    if text == "max" {
        return None;
    }
    text.parse::<u64>()
        .ok()
        .filter(|&bytes| bytes > 0 && bytes < UNLIMITED_AT)
}

/// `MemTotal` of a `/proc/meminfo`, in bytes.
pub fn parse_meminfo_total(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

/// A long-lived instance's `memory_limit` in bytes: `set_mb` MiB when the
/// deployment set a positive number, as given; otherwise
/// [`LONG_LIVED_PER_MILLE`] of `total` (the container's memory, else the
/// machine's), never under [`LONG_LIVED_FLOOR_BYTES`]; `None` when nothing is
/// known.
pub fn budget_bytes(set_mb: Option<u64>, total: Option<u64>) -> Option<u64> {
    if let Some(mb) = set_mb.filter(|&mb| mb > 0) {
        return Some(mb * MIB);
    }
    Some((total? / 1000 * LONG_LIVED_PER_MILLE).max(LONG_LIVED_FLOOR_BYTES))
}

/// A transient instance's `memory_limit` in bytes: `set_mb` MiB when set, as
/// given; otherwise [`TRANSIENT_PERCENT`] of `total`, at most
/// [`TRANSIENT_CAP_BYTES`] and never under [`TRANSIENT_FLOOR_BYTES`]; `None`
/// when nothing is known.
pub fn transient_budget_bytes(set_mb: Option<u64>, total: Option<u64>) -> Option<u64> {
    if let Some(mb) = set_mb.filter(|&mb| mb > 0) {
        return Some(mb * MIB);
    }
    let share = total? / 100 * TRANSIENT_PERCENT;
    Some(share.min(TRANSIENT_CAP_BYTES).max(TRANSIENT_FLOOR_BYTES))
}

/// The thread count: `set` when the deployment set a positive number, else
/// `cores` at most [`DEFAULT_MAX_THREADS`], and at least one.
pub fn thread_count(set: Option<usize>, cores: usize) -> usize {
    set.filter(|&n| n > 0)
        .unwrap_or_else(|| cores.clamp(1, DEFAULT_MAX_THREADS))
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn container_limit() -> Option<u64> {
    read(CGROUP_V2_MAX)
        .as_deref()
        .and_then(parse_cgroup_limit)
        .or_else(|| {
            read(CGROUP_V1_LIMIT)
                .as_deref()
                .and_then(parse_cgroup_limit)
        })
}

fn spill_directory(set: Option<PathBuf>) -> Option<PathBuf> {
    let dir = set.unwrap_or_else(|| std::env::temp_dir().join("oxy-duckdb"));
    match std::fs::create_dir_all(&dir) {
        Ok(()) => Some(dir),
        Err(e) => {
            tracing::warn!(dir = %dir.display(), error = %e, "DuckDB: no spill directory; a query past memory_limit will fail instead of spilling");
            None
        }
    }
}

/// The process's limits, computed and logged once, from what [`configure`]
/// handed down, if anything.
pub fn limits() -> &'static Limits {
    LIMITS.get_or_init(|| {
        let set = OVERRIDES.get().cloned().unwrap_or_default();
        let container = container_limit();
        let total = container.or_else(|| read(MEMINFO).as_deref().and_then(parse_meminfo_total));
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let limits = Limits {
            memory_limit_bytes: budget_bytes(set.memory_limit_mb, total),
            transient_memory_limit_bytes: transient_budget_bytes(
                set.transient_memory_limit_mb,
                total,
            ),
            threads: thread_count(set.threads, cores),
            temp_directory: spill_directory(set.temp_directory),
        };
        tracing::info!(
            memory_limit_mib = limits.memory_limit_bytes.map(|b| b / MIB),
            transient_memory_limit_mib = limits.transient_memory_limit_bytes.map(|b| b / MIB),
            container_limit_mib = container.map(|b| b / MIB),
            threads = limits.threads,
            temp_directory = ?limits.temp_directory,
            "DuckDB: in-process instances are bounded, per instance"
        );
        limits
    })
}

/// The bounded thread count, for a caller that lowers a database's threads
/// further and must never raise them past it.
pub fn threads() -> usize {
    limits().threads
}

/// `limits` for an `instance` as a DuckDB [`Config`].
pub fn config_for(limits: &Limits, instance: Instance) -> duckdb::Result<Config> {
    let mut config = Config::default().threads(limits.threads as i64)?;
    if let Some(bytes) = limits.memory_limit(instance) {
        config = config.max_memory(&format!("{}MiB", bytes / MIB))?;
    }
    if let Some(dir) = limits.temp_directory.as_deref().and_then(Path::to_str) {
        config = config.with("temp_directory", dir)?;
    }
    Ok(config)
}

/// A long-lived instance's bounded [`Config`], for a caller that opens a file
/// or adds flags (`access_mode`) of its own.
pub fn config() -> duckdb::Result<Config> {
    config_for(limits(), Instance::LongLived)
}

/// A transient instance's bounded [`Config`].
pub fn config_transient() -> duckdb::Result<Config> {
    config_for(limits(), Instance::Transient)
}

/// A bounded in-memory database kept for the process or a pool's life.
pub fn open_in_memory() -> duckdb::Result<Connection> {
    Connection::open_in_memory_with_flags(config()?)
}

/// A bounded in-memory database made for one job and dropped.
pub fn open_in_memory_transient() -> duckdb::Result<Connection> {
    Connection::open_in_memory_with_flags(config_transient()?)
}

#[cfg(test)]
mod tests;
