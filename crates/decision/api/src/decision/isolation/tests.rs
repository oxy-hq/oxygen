//! The supervisor against real child processes: this test binary re-runs itself as the
//! child ([`child_entry`]), told what to do by [`MODE`]; it answers through the outcome
//! file, as `oxy decision-run` does.

use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use tokio_util::sync::CancellationToken;

use super::{Admission, ChildEnd, ChildInput, Isolation, rss};

/// A file the child writes once its SIGTERM handler is installed, so a test cancels a
/// child that can hear it rather than after a guessed delay.
const READY: &str = "DECISION_TEST_CHILD_READY";
/// A file the child writes its temp directory's path to, before it outgrows its limit.
const TEMP_REPORT: &str = "DECISION_TEST_CHILD_TEMP";

/// Set only on a child this binary spawned of itself; names what it does.
const MODE: &str = "OXY_TEST_DECISION_CHILD";

/// This binary as a child that runs [`child_entry`] in `mode`, limited to `limit_mb`.
fn isolation(mode: &str, limit_mb: u64) -> Isolation {
    Isolation {
        exe: std::env::current_exe().expect("the test binary's path"),
        args: [
            "--exact",
            "decision::isolation::tests::child_entry",
            "--nocapture",
            "--test-threads=1",
        ]
        .map(Into::into)
        .to_vec(),
        envs: vec![(MODE.into(), mode.into())],
        memory_limit: limit_mb * 1024 * 1024,
        poll: Duration::from_millis(20),
        term_grace: Duration::from_secs(5),
        admission: Admission::unbounded(),
    }
}

/// The child's body: a no-op in a normal test run (no [`MODE`]).
#[test]
fn child_entry() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).unwrap();
    let input: ChildInput = serde_json::from_str(&text).expect("the supervisor's input");
    let outcome = |o: &TaskOutcome| {
        std::fs::write(&input.outcome_file, serde_json::to_vec(o).unwrap()).unwrap();
    };
    let ready = || {
        if let Ok(path) = std::env::var(READY) {
            std::fs::write(path, b"ready").unwrap();
        }
    };
    match mode.as_str() {
        "done" => outcome(&TaskOutcome::Done {
            answer: format!("read {}", input.payload.as_str().unwrap()),
            metadata: None,
        }),
        // Allocates and touches memory without end, as a run that outgrows its limit would.
        "hog" => hog(),
        // Waits for SIGTERM, then answers cancelled, as a run asked to stop does.
        "cancellable" => {
            on_terminate(ready, false);
            outcome(&TaskOutcome::Cancelled);
        }
        // Ignores SIGTERM: only SIGKILL ends it.
        "stubborn" => on_terminate(ready, true),
        "crash" => std::process::exit(3),
        // Spills a file to its temp directory, as a batch's DuckDB does, says where, then
        // outgrows its limit: killed, it cleans up nothing itself.
        "spill" => {
            spill();
            hog()
        }
        "budget" => outcome(&TaskOutcome::Done {
            answer: input.budget_bytes.to_string(),
            metadata: None,
        }),
        // Answers when it started and ended, in ms since the epoch, a second apart.
        "span" => outcome(&TaskOutcome::Done {
            answer: span(),
            metadata: None,
        }),
        other => panic!("unknown child mode {other}"),
    }
    std::process::exit(0);
}

/// Allocates and touches memory without end.
fn hog() -> ! {
    let mut held: Vec<Vec<u8>> = vec![];
    loop {
        held.push(vec![1u8; 16 * 1024 * 1024]);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits for SIGTERM once its handler is installed (then `ready`); `ignore` waits forever.
fn on_terminate(ready: impl Fn(), ignore: bool) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut term =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        ready();
        term.recv().await;
        if ignore {
            loop {
                term.recv().await;
            }
        }
    });
}

/// A file in the temp directory, and its path reported to the test.
fn spill() {
    let temp = std::env::temp_dir();
    std::fs::write(temp.join("spill.bin"), vec![7u8; 1024]).unwrap();
    std::fs::write(
        std::env::var(TEMP_REPORT).unwrap(),
        temp.to_string_lossy().as_bytes(),
    )
    .unwrap();
}

/// `start,end` in ms since the epoch, a second apart.
fn span() -> String {
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    };
    let start = now();
    std::thread::sleep(Duration::from_secs(1));
    format!("{start},{}", now())
}

async fn end(iso: &Isolation, cancel: CancellationToken) -> ChildEnd {
    iso.supervise(
        (serde_json::json!("payload-42"), agentic_core::NO_CLAIM),
        cancel,
    )
    .await
    .expect("the child spawns")
}

#[tokio::test]
async fn a_childs_outcome_is_read_back_from_its_outcome_file() {
    let got = end(&isolation("done", 512), CancellationToken::new()).await;
    match got {
        ChildEnd::Outcome(TaskOutcome::Done { answer, .. }) => {
            assert_eq!(answer, "read payload-42")
        }
        other => panic!("expected the child's outcome, got {other:?}"),
    }
}

#[tokio::test]
async fn a_child_over_its_memory_limit_is_killed_and_said_so() {
    let iso = isolation("hog", 128);
    let got = end(&iso, CancellationToken::new()).await;
    match got {
        ChildEnd::OverMemory { limit, peak } => {
            assert_eq!(limit, iso.memory_limit);
            assert!(peak > limit, "peak {peak} should exceed the limit {limit}");
        }
        other => panic!("expected the child killed over its memory limit, got {other:?}"),
    }
}

/// A unique path in the temp directory for a child to write to.
fn scratch_path(what: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "oxy-isolation-test-{what}-{}",
        uuid::Uuid::new_v4()
    ))
}

/// `iso` told to say when it is ready, and a token cancelled once it has.
fn cancelled_once_ready(iso: &mut Isolation) -> CancellationToken {
    let ready = scratch_path("ready");
    iso.envs
        .push((READY.into(), ready.to_string_lossy().into_owned()));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        for _ in 0..6000 {
            if ready.exists() {
                let _ = std::fs::remove_file(&ready);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        stop.cancel();
    });
    cancel
}

#[tokio::test]
async fn a_cancelled_child_is_asked_to_stop_and_answers_cancelled() {
    let mut iso = isolation("cancellable", 512);
    let cancel = cancelled_once_ready(&mut iso);
    let got = end(&iso, cancel).await;
    assert!(
        matches!(got, ChildEnd::Outcome(TaskOutcome::Cancelled)),
        "expected the child's own cancelled outcome, got {got:?}"
    );
}

#[tokio::test]
async fn a_cancelled_child_that_will_not_stop_is_killed_after_the_grace() {
    let mut iso = isolation("stubborn", 512);
    iso.term_grace = Duration::from_millis(300);
    let cancel = cancelled_once_ready(&mut iso);
    let got = end(&iso, cancel).await;
    assert!(
        matches!(got, ChildEnd::KilledAfterCancel),
        "expected the child killed after the grace, got {got:?}"
    );
}

#[tokio::test]
async fn a_child_that_exits_without_an_outcome_is_said_so() {
    let got = end(&isolation("crash", 512), CancellationToken::new()).await;
    match got {
        ChildEnd::NoOutcome { code, signal } => {
            assert_eq!(code, Some(3));
            assert_eq!(signal, None);
        }
        other => panic!("expected no outcome, got {other:?}"),
    }
}

#[test]
fn this_process_has_a_resident_size() {
    let mine = rss::resident_bytes(std::process::id()).expect("readable");
    assert!(mine > 1024 * 1024, "resident size {mine} looks wrong");
}

#[tokio::test]
async fn a_child_is_told_its_batch_budget_from_its_limit() {
    let iso = isolation("budget", 500);
    match end(&iso, CancellationToken::new()).await {
        ChildEnd::Outcome(TaskOutcome::Done { answer, .. }) => {
            assert_eq!(answer, (iso.memory_limit * 6 / 10).to_string());
        }
        other => panic!("expected the child's outcome, got {other:?}"),
    }
}

/// A pool with room for one child's limit runs two children one after the other.
#[tokio::test]
async fn children_wait_for_their_limit_to_be_free_in_the_pool() {
    let mut iso = isolation("span", 100);
    iso.admission = Admission::new(150 * 1024 * 1024);
    let (a, b) = tokio::join!(
        end(&iso, CancellationToken::new()),
        end(&iso, CancellationToken::new())
    );
    let span = |e: ChildEnd| match e {
        ChildEnd::Outcome(TaskOutcome::Done { answer, .. }) => {
            let (s, e) = answer.split_once(',').unwrap();
            (s.parse::<u128>().unwrap(), e.parse::<u128>().unwrap())
        }
        other => panic!("expected the child's outcome, got {other:?}"),
    };
    let (mut first, mut second) = (span(a), span(b));
    if second.0 < first.0 {
        std::mem::swap(&mut first, &mut second);
    }
    assert!(
        second.0 >= first.1,
        "the second started ({}) before the first ended ({})",
        second.0,
        first.1
    );
}

/// A child killed over its limit cleans up nothing, so its temp directory (where a batch's
/// DuckDB spills) is one of its own, which the supervisor removes once the child is gone.
#[tokio::test]
async fn a_killed_childs_temp_directory_is_removed() {
    let report = scratch_path("temp");
    let mut iso = isolation("spill", 128);
    iso.envs
        .push((TEMP_REPORT.into(), report.to_string_lossy().into_owned()));
    let got = end(&iso, CancellationToken::new()).await;
    assert!(matches!(got, ChildEnd::OverMemory { .. }), "{got:?}");
    let temp = std::path::PathBuf::from(std::fs::read_to_string(&report).unwrap());
    let _ = std::fs::remove_file(&report);
    assert_ne!(
        temp.canonicalize().ok(),
        std::env::temp_dir().canonicalize().ok(),
        "the child spilled to the worker's shared temp directory"
    );
    assert!(!temp.exists(), "{} outlived its child", temp.display());
}

/// Review F13: the server builds a task registry, and with it an executor and its
/// isolation, many times (per drive pass, per workspace). Every build must share the one
/// process-wide pool, or each executor admits a pool's worth of runs on its own.
#[test]
fn every_isolation_built_shares_one_memory_pool() {
    let (a, b) = (super::admission(Some(64)), super::admission(Some(64)));
    let (Some((a, _)), Some((b, _))) = (a.0, b.0) else {
        panic!("a configured pool is bounded");
    };
    assert!(std::sync::Arc::ptr_eq(&a, &b), "two builds made two pools");
}
