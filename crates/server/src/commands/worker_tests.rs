//! Unit tests for the `oxy worker` subcommand's CLI parsing and the
//! in-process gate it drives runs behind.
//!
//! Co-located via `#[path = "worker_tests.rs"] mod tests;` from `worker.rs`.
//! The body's helpers' tests moved with the body to `oxy-commands`
//! (`worker/tests.rs`, domain G-root-a part 2).

use super::*;
use clap::Parser;
use std::sync::Mutex;

/// Serializes env-mutating tests within this binary. Nextest runs tests
/// in parallel by default, so without this mutex two env writes can race
/// and break each other's setup/teardown.
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn worker_args_parse_with_defaults() {
    let args = WorkerArgs::parse_from(["oxy"]);
    assert!(!args.enterprise);
    assert!(!args.skip_migrations);
    assert_eq!(args.recovery_interval_secs, None);
    assert_eq!(args.health_port, None);
}

#[test]
fn worker_args_parse_explicit_flags() {
    let args = WorkerArgs::parse_from([
        "oxy",
        "--enterprise",
        "--skip-migrations",
        "--recovery-interval-secs",
        "5",
        "--health-port",
        "9090",
    ]);
    assert!(args.enterprise);
    assert!(args.skip_migrations);
    assert_eq!(args.recovery_interval_secs, Some(5));
    assert_eq!(args.health_port, Some(9090));
}

/// The kill switch the run-driving comment in `run_worker` promises.
///
/// `oxy worker` drives runs by spawning `drivers::recovery`'s loops,
/// and both of them are gated on `inproc_global_worker_enabled()`. That gate
/// derives from `OXY_ROLE` by default — and `worker` derives to ON, which is
/// what we want — but an operator putting a fleet back to reaper-only
/// behaviour without a rollback depends on the explicit `=0` override winning
/// over the derived default. It is the only way to turn driving off, so pin it
/// rather than trusting the derivation to keep an escape hatch.
#[test]
fn inproc_global_worker_env_override_wins_in_both_directions() {
    use crate::drivers::recovery::{INPROC_GLOBAL_WORKER_ENV, inproc_global_worker_enabled};

    let _g = ENV_LOCK.lock().unwrap();
    let prev = std::env::var(INPROC_GLOBAL_WORKER_ENV).ok();

    // SAFETY: env mutation is serialized via ENV_LOCK above.
    unsafe { std::env::set_var(INPROC_GLOBAL_WORKER_ENV, "0") };
    assert!(
        !inproc_global_worker_enabled(),
        "OXY_INPROC_GLOBAL_WORKER=0 must stop the worker driving runs, whatever \
         OXY_ROLE derives to — this is the documented kill switch"
    );

    unsafe { std::env::set_var(INPROC_GLOBAL_WORKER_ENV, "1") };
    assert!(
        inproc_global_worker_enabled(),
        "and =1 must force it on, which is what the cloud worker deployment sets"
    );

    match prev {
        Some(v) => unsafe { std::env::set_var(INPROC_GLOBAL_WORKER_ENV, v) },
        None => unsafe { std::env::remove_var(INPROC_GLOBAL_WORKER_ENV) },
    }
}
