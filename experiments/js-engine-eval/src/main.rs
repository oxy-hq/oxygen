//! Measures `deno_core` (V8) against `rquickjs` (QuickJS) on the six
//! properties the Oxy Functions `IsolateEngine` seam requires of an engine.
//!
//! Why this exists: `awslabs/llrt` was evaluated as a `deno_core` replacement
//! and ruled out (see `internal-docs/2026-12-05-llrt-deno-core-evaluation.md`).
//! The engine *underneath* LLRT — QuickJS, through `rquickjs` — is the part of
//! the idea worth a number, and the runtime already has the seam for a second
//! engine. This answers "would it buy anything" with measurements rather than
//! an argument.
//!
//! ## Each case runs in its own process, on purpose
//!
//! Two of the six cases are about whether an engine can be stopped without
//! taking the process with it. A harness that ran them in-process would lose
//! every other number to the first abort, and would report "it aborted" as a
//! crash rather than as the result. So the default run spawns this binary once
//! per (engine, case) and records the child's exit status alongside its
//! measurement: a child that dies *is* the finding.
//!
//! ```text
//! cargo run                      # the whole matrix, as a table
//! cargo run -- run v8 memcap     # one cell, as one JSON line
//! ```

mod js;
mod qjs_engine;
mod report;
mod v8_engine;

use report::Case;

/// The shipped default (`OXY_FUNCTION_HEAP_LIMIT_MB`, 128 MiB).
const HEAP_LIMIT: usize = 128 * 1024 * 1024;
/// A deliberately small cap for the containment case, so the loop reaches it
/// in well under a second.
const CAP_BYTES: usize = 32 * 1024 * 1024;
/// Chunks of 8192 doubles (~64 KiB) — small allocations are what reached V8's
/// near-limit callback in production. Far more than the cap can hold.
const ALLOC_CHUNKS: usize = 20_000;
const CREATE_ITERS: usize = 30;
const LIVE_CONTEXTS: usize = 16;
/// Matches `decide_throughput.rs`: 100k calls × 20 rounds.
const HOT_CALLS: u64 = 100_000;
const HOT_ROUNDS: u64 = 20;
const JSON_ROWS: usize = 40_000;
const INTERRUPT_AFTER_MS: u64 = 250;
/// A child that has not finished by now is wedged; that is a result too.
const CHILD_TIMEOUT_SECS: u64 = 180;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("run") => {
            let engine = args.get(2).expect("usage: run <v8|qjs> <case>").as_str();
            let case = Case::parse(args.get(3).expect("usage: run <v8|qjs> <case>"))
                .expect("unknown case");
            let outcome = match engine {
                "v8" => v8_engine::run(case),
                "qjs" => qjs_engine::run(case),
                other => panic!("unknown engine: {other}"),
            };
            // The one line the parent reads.
            println!("@@RESULT@@{}", outcome.0);
        }
        _ => orchestrate(),
    }
}

fn orchestrate() {
    let exe = std::env::current_exe().expect("current exe");
    println!("js-engine-eval — deno_core (V8) vs rquickjs (QuickJS)");
    println!(
        "heap limit {} MiB · cap case {} MiB · hot loop {}×{} calls · {} live contexts\n",
        HEAP_LIMIT / 1024 / 1024,
        CAP_BYTES / 1024 / 1024,
        HOT_CALLS,
        HOT_ROUNDS,
        LIVE_CONTEXTS,
    );

    let mut rows: Vec<(Case, &'static str, Child)> = Vec::new();
    for case in Case::ALL {
        for engine in ["v8", "qjs"] {
            eprint!("  running {engine}/{case} … ");
            let child = spawn(&exe, engine, case);
            eprintln!("{}", child.status_line());
            rows.push((case, engine, child));
        }
    }

    println!();
    for case in Case::ALL {
        println!("── {case} ──");
        for engine in ["v8", "qjs"] {
            let child = rows
                .iter()
                .find(|(c, e, _)| *c == case && *e == engine)
                .map(|(_, _, ch)| ch)
                .expect("row");
            println!("  {engine:>4}: {}", child.render());
        }
        println!();
    }
}

struct Child {
    result: Option<serde_json::Value>,
    exit: String,
    stderr_tail: String,
}

impl Child {
    fn status_line(&self) -> String {
        match &self.result {
            Some(_) => format!("ok ({})", self.exit),
            None => format!("NO RESULT ({})", self.exit),
        }
    }

    fn render(&self) -> String {
        match &self.result {
            Some(v) => {
                let mut parts: Vec<String> = v
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .filter(|(_, val)| !val.is_null())
                            .map(|(k, val)| format!("{k}={}", fmt_val(val)))
                            .collect()
                    })
                    .unwrap_or_default();
                parts.sort();
                format!("[{}] {}", self.exit, parts.join("  "))
            }
            None => format!(
                "[{}] no measurement — child produced none. stderr: {}",
                self.exit, self.stderr_tail
            ),
        }
    }
}

fn fmt_val(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() != 0.0 => format!("{f:.1}"),
            Some(f) => format!("{f}"),
            None => n.to_string(),
        },
        serde_json::Value::String(s) => {
            let one = s.replace('\n', " ");
            if one.chars().count() > 90 {
                format!("\"{}…\"", one.chars().take(90).collect::<String>())
            } else {
                format!("\"{one}\"")
            }
        }
        other => other.to_string(),
    }
}

fn spawn(exe: &std::path::Path, engine: &str, case: Case) -> Child {
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(exe);
    cmd.args(["run", engine, case.slug()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Child {
                result: None,
                exit: format!("spawn failed: {e}"),
                stderr_tail: String::new(),
            };
        }
    };

    // Wait with a ceiling: a wedged child (the terminate gap this is testing
    // for) must not hang the whole matrix.
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let out = child.wait_with_output();
        let _ = tx.send(());
        out
    });
    let timed_out = rx
        .recv_timeout(std::time::Duration::from_secs(CHILD_TIMEOUT_SECS))
        .is_err();
    if timed_out {
        return Child {
            result: None,
            exit: format!("still running after {CHILD_TIMEOUT_SECS}s — wedged"),
            stderr_tail: String::new(),
        };
    }
    let out = match handle.join() {
        Ok(Ok(o)) => o,
        _ => {
            return Child {
                result: None,
                exit: "wait failed".into(),
                stderr_tail: String::new(),
            };
        }
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    let result = stdout
        .lines()
        .find_map(|l| l.strip_prefix("@@RESULT@@"))
        .and_then(|j| serde_json::from_str(j).ok());
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr_tail = stderr
        .lines()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ");

    let exit = match (out.status.code(), signal_of(&out.status)) {
        (Some(0), _) => "exit 0".to_string(),
        (Some(c), _) => format!("exit {c}"),
        (None, Some(s)) => format!("killed by signal {s}"),
        (None, None) => "no exit status".to_string(),
    };

    Child {
        result,
        exit,
        stderr_tail: if stderr_tail.is_empty() {
            "(empty)".into()
        } else {
            stderr_tail
        },
    }
}

#[cfg(unix)]
fn signal_of(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn signal_of(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}
