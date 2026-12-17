//! One command of the isolation probe: start it, feed it deterministic input,
//! drain both output streams while it runs, and time every step.
//!
//! Stdin, stdout and stderr are driven together (`tokio::join!`), so a command
//! that writes while we write (or a backend that applies back-pressure, per
//! `IsolatedProcess`) never deadlocks.

use std::time::{Duration, Instant};

use oxy_isolation::{Command, ExitStatus, IsolatedEnv, IsolationError, Kill};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use oxy_api_admin::isolation_probe::IsolationProbeTask;

/// How much of a command's stderr (and of the stdout the scratch exec reads
/// its `dd` summary from) is kept.
pub(super) const TAIL_BYTES: usize = 2048;
const CHUNK: usize = 64 * 1024;
/// Below this a transfer is too short for a rate to mean anything.
const MIN_RATE_BYTES: u64 = 1024 * 1024;
/// How many bytes the scratch write exec writes (`dd`'s `count` at 1 MiB).
const SCRATCH_MIB: u32 = 32;

/// What to run: a name for the report, the program and what to feed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExecSpec {
    pub name: String,
    pub argv: Vec<String>,
    pub stdin_bytes: u32,
}

/// What one command did.
#[derive(Debug, Clone, Serialize)]
pub(super) struct ExecReport {
    pub name: String,
    /// Until `exec()` returned: the environment started the command.
    pub start_ms: f64,
    /// Until the command had exited and every stream was drained.
    pub total_ms: f64,
    pub exit: Value,
    pub stdin_bytes: u64,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub mb_per_s: Option<f64>,
    #[serde(skip)]
    pub stdout_tail: Vec<u8>,
    #[serde(skip)]
    pub stderr_tail: Vec<u8>,
}

impl ExecReport {
    pub(super) fn succeeded(&self) -> bool {
        self.exit["kind"] == "exited" && self.exit["code"] == 0
    }
}

pub(super) fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

/// The commands to run: the staff-supplied one `execs` times, or the built-in
/// cycle (stdin throughput, stdout throughput, scratch write) repeated until
/// `execs` are planned. `scratch` is the environment's scratch directory.
pub(super) fn plan(task: &IsolationProbeTask, scratch: &str) -> Vec<ExecSpec> {
    let n = task.stdin_bytes;
    let cycle = [
        ("stdin_throughput", vec!["sh", "-c", "cat >/dev/null"], n),
        ("stdout_throughput", vec!["head", "-c", "N", "/dev/zero"], 0),
        (
            "scratch_write",
            vec!["sh", "-c", "SCRATCH", "sh", "SCRATCH_DIR"],
            0,
        ),
    ];
    let scratch_script = format!(
        "dd if=/dev/zero of=\"$1/probe\" bs=1M count={SCRATCH_MIB} conv=fsync 2>&1; rm -f \"$1/probe\""
    );
    (0..task.execs as usize)
        .map(|i| {
            let round = i / cycle.len() + 1;
            let (base, argv, stdin_bytes) = match &task.argv {
                Some(argv) => ("custom", argv.clone(), n),
                None => {
                    let (base, template, stdin) = &cycle[i % cycle.len()];
                    let argv = template
                        .iter()
                        .map(|a| match *a {
                            "N" => n.to_string(),
                            "SCRATCH" => scratch_script.clone(),
                            "SCRATCH_DIR" => scratch.to_string(),
                            other => other.to_string(),
                        })
                        .collect();
                    (*base, argv, *stdin)
                }
            };
            let name = match (&task.argv, round) {
                (Some(_), _) => format!("{base}#{}", i + 1),
                (None, 1) => base.to_string(),
                (None, r) => format!("{base}#{r}"),
            };
            ExecSpec {
                name,
                argv,
                stdin_bytes,
            }
        })
        .collect()
}

/// Run `spec` in `env`. An error is the environment's (it is gone, the
/// backend failed); a command that exits non-zero is a report, not an error.
pub(super) async fn run_one(
    env: &dyn IsolatedEnv,
    spec: &ExecSpec,
    timeout: Duration,
) -> Result<ExecReport, IsolationError> {
    let started = Instant::now();
    let process = env.exec(Command::new(spec.argv.clone(), timeout)).await?;
    // A cancelled run drops this future mid-command: the guard kills the
    // command then, rather than leaving it to its timeout.
    let mut guard = KillOnDrop(Some(process.kill));
    let start_ms = ms(started.elapsed());
    let (written, (out, out_tail), (err, err_tail), exit) = tokio::join!(
        feed(process.stdin, spec.stdin_bytes as u64, seed_of(&spec.name)),
        drain(process.stdout),
        drain(process.stderr),
        process.exit,
    );
    guard.0 = None;
    let exit = exit?;
    let total = started.elapsed();
    Ok(ExecReport {
        name: spec.name.clone(),
        start_ms,
        total_ms: ms(total),
        exit: exit_json(exit),
        stdin_bytes: written,
        stdout_bytes: out,
        stderr_bytes: err,
        mb_per_s: rate(written.max(out), total),
        stdout_tail: out_tail,
        stderr_tail: err_tail,
    })
}

fn rate(bytes: u64, elapsed: Duration) -> Option<f64> {
    let secs = elapsed.as_secs_f64();
    if bytes < MIN_RATE_BYTES || secs <= 0.0 {
        return None;
    }
    Some(((bytes as f64 / 1_000_000.0) / secs * 100.0).round() / 100.0)
}

/// Kills the command it holds when dropped still holding it.
struct KillOnDrop(Option<Kill>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(kill) = self.0.take() {
            kill.kill();
        }
    }
}

fn exit_json(exit: ExitStatus) -> Value {
    match exit {
        ExitStatus::Exited(code) => json!({ "kind": "exited", "code": code }),
        ExitStatus::Killed { signal } => json!({ "kind": "killed", "signal": signal }),
        ExitStatus::TimedOut => json!({ "kind": "timed_out" }),
    }
}

fn seed_of(name: &str) -> u64 {
    name.bytes().fold(0x9E37_79B9_7F4A_7C15, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01B3)
    })
}

/// Write `total` deterministic pseudo-random bytes, then end the input.
/// Returns what was written: a command that stops reading early (a closed
/// pipe) is not an error, just a shorter count.
async fn feed(mut stdin: impl AsyncWrite + Unpin, total: u64, seed: u64) -> u64 {
    let mut state = seed;
    let mut buf = vec![0u8; CHUNK];
    let mut written = 0u64;
    while written < total {
        let n = (total - written).min(CHUNK as u64) as usize;
        fill(&mut buf[..n], &mut state);
        if stdin.write_all(&buf[..n]).await.is_err() {
            return written;
        }
        written += n as u64;
    }
    let _ = stdin.shutdown().await;
    written
}

/// splitmix64: deterministic, and incompressible enough that a backend which
/// compresses the stream cannot flatter itself.
fn fill(buf: &mut [u8], state: &mut u64) {
    for chunk in buf.chunks_mut(8) {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
    }
}

/// Read to the end, counting every byte and keeping the last [`TAIL_BYTES`].
async fn drain(mut stream: impl AsyncRead + Unpin) -> (u64, Vec<u8>) {
    let mut buf = vec![0u8; CHUNK];
    let mut count = 0u64;
    let mut tail: Vec<u8> = Vec::new();
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return (count, tail),
            Ok(n) => {
                count += n as u64;
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > TAIL_BYTES {
                    tail.drain(..tail.len() - TAIL_BYTES);
                }
            }
        }
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use oxy_api_admin::isolation_probe::MinLevel;
    use uuid::Uuid;

    fn task(execs: u8, argv: Option<Vec<String>>) -> IsolationProbeTask {
        IsolationProbeTask {
            workspace_id: Uuid::nil(),
            org_id: Uuid::nil(),
            argv,
            stdin_bytes: 1000,
            execs,
            timeout_secs: 10,
            min_level: MinLevel::Process,
        }
    }

    #[test]
    fn the_built_in_probe_cycles_stdin_stdout_scratch() {
        let plan = plan(&task(4, None), "/scratch");
        let names: Vec<_> = plan.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "stdin_throughput",
                "stdout_throughput",
                "scratch_write",
                "stdin_throughput#2"
            ]
        );
        assert_eq!(plan[0].stdin_bytes, 1000);
        assert_eq!(plan[1].argv, ["head", "-c", "1000", "/dev/zero"]);
        assert_eq!(plan[1].stdin_bytes, 0);
        assert_eq!(plan[2].argv.last().unwrap(), "/scratch");
        assert!(plan[2].argv[2].contains("conv=fsync"));
    }

    #[test]
    fn a_supplied_command_runs_execs_times_with_the_stdin_each_time() {
        let plan = plan(&task(2, Some(vec!["wc".into(), "-c".into()])), "/s");
        assert_eq!(plan.len(), 2);
        assert!(
            plan.iter()
                .all(|p| p.argv == ["wc", "-c"] && p.stdin_bytes == 1000)
        );
        assert_ne!(plan[0].name, plan[1].name);
    }

    #[test]
    fn the_input_is_deterministic_and_not_constant() {
        let (mut a, mut b) = ([0u8; 100], [0u8; 100]);
        let (mut sa, mut sb) = (seed_of("x"), seed_of("x"));
        fill(&mut a, &mut sa);
        fill(&mut b, &mut sb);
        assert_eq!(a, b);
        assert!(a.iter().any(|&x| x != a[0]));
        let mut c = [0u8; 100];
        fill(&mut c, &mut seed_of("y"));
        assert_ne!(a, c);
    }

    #[tokio::test]
    async fn drain_counts_everything_and_keeps_only_the_tail() {
        let data = vec![7u8; TAIL_BYTES * 3 + 5];
        let (count, tail) = drain(&data[..]).await;
        assert_eq!(count, data.len() as u64);
        assert_eq!(tail.len(), TAIL_BYTES);
    }

    #[test]
    fn a_rate_needs_a_transfer_worth_timing() {
        assert_eq!(rate(10, Duration::from_secs(1)), None);
        assert_eq!(rate(4_000_000, Duration::from_secs(2)), Some(2.0));
    }
}
