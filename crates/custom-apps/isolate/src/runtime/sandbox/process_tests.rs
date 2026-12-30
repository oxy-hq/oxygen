//! A sandbox child as a real process: this test binary started again to run
//! only [`sandbox_child_entry`], with the socket at fd 3, the parent's
//! snapshot at fd 4 and its OS sandbox applied, as `oxy function-sandbox`
//! starts.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::runtime::launch::Invocation;
use crate::runtime::sandbox::Sandboxes;
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::function_ctx::{FnRequest, FnResponse};

/// The child's entry: [`ChildCommand::this_test_binary`] runs this test and
/// nothing else, and it never returns there. Started any other way (fd 3 is
/// not a socket), it does nothing.
#[test]
#[ignore = "the sandbox child's entry when this binary is started as one"]
fn sandbox_child_entry() {
    if !is_socket(SOCKET_FD) {
        return;
    }
    std::process::exit(super::super::child_main::main_with(std::env::args()));
}

/// [`sandbox_child_entry`]'s name, as `--exact` matches it.
pub(in crate::runtime) const ENTRY: &str = "runtime::sandbox::process::tests::sandbox_child_entry";

/// No ready children, and no fallback: a child that cannot start fails the
/// test rather than running it in this process.
pub(in crate::runtime) fn sandboxes() -> Arc<Sandboxes> {
    Sandboxes::new(
        Ok(ChildCommand::this_test_binary(ENTRY)),
        ChildLimits::of_this_process(),
        0,
        true,
    )
}

/// Bounds every wait, so a broken child fails a test instead of hanging it.
const WITHIN: Duration = Duration::from_secs(30);

async fn within<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(WITHIN, f)
        .await
        .expect("the child answered in time")
}

#[test]
fn limits_cross_as_arguments_and_nothing_else_is_read() {
    let limits = ChildLimits {
        heap_limit_bytes: Some(64 << 20),
        cpu_limit_ms: Some(1_500),
        parent_pid: Some(4242),
    };
    let noise = ["--exact", "--", "a::test", "--heap-limit-bytes=nope"].map(String::from);
    let args = noise[..3].iter().cloned().chain(limits.args());
    assert_eq!(ChildLimits::parse(args), limits);
    assert_eq!(
        ChildLimits::parse(ChildLimits::default().args().into_iter()),
        ChildLimits::default()
    );
    // A malformed value is no limit, never a guess.
    assert_eq!(
        ChildLimits::parse(noise.into_iter()),
        ChildLimits::default()
    );
}

#[test]
fn how_a_child_ended_without_reporting_is_classified() {
    let exit = |code, signal, killed| {
        Some(Exit {
            code,
            signal,
            killed,
        })
    };
    // The parent killed it: the run already has its answer, or gave up.
    assert!(matches!(
        ended(exit(None, Some(libc::SIGKILL), true), true),
        RuntimeError::Internal(_)
    ));
    // The kernel's SIGKILL while the cgroup's OOM kills rose: the app's memory.
    assert!(matches!(
        ended(exit(None, Some(libc::SIGKILL), false), true),
        RuntimeError::OutOfMemory
    ));
    // The same SIGKILL with no OOM kill is a crash.
    let RuntimeError::SandboxCrashed(m) = ended(exit(None, Some(libc::SIGKILL), false), false)
    else {
        panic!("a crash");
    };
    assert!(m.contains("SIGKILL"), "{m}");
    let RuntimeError::SandboxCrashed(m) = ended(exit(None, Some(libc::SIGSEGV), false), false)
    else {
        panic!("a crash");
    };
    assert!(m.contains("SIGSEGV"), "{m}");
    let RuntimeError::SandboxCrashed(m) = ended(exit(Some(78), None, false), false) else {
        panic!("a crash");
    };
    assert!(m.contains("78"), "{m}");
    assert!(matches!(
        ended(None, false),
        RuntimeError::SandboxCrashed(_)
    ));
    assert_eq!(signal_name(libc::SIGSEGV), "SIGSEGV");
    assert_eq!(signal_name(1234), "other");
}

fn invocation(
    artifact: &str,
    logs: Arc<Mutex<Vec<oxy_custom_apps_runtime::log_line::LogLine>>>,
) -> Invocation {
    Invocation {
        artifact_js: artifact.into(),
        ctx_json: crate::runtime::isolate_thread::ctx_json(&crate::runtime::tests::test_ctx())
            .unwrap(),
        req: FnRequest::from_body(b"{}".to_vec()),
        logs,
        meters: InvocationMeters::start(),
        cpu_wanted: false,
        span: tracing::Span::none(),
        cancelled: Arc::new(AtomicBool::new(false)),
        timeout: std::time::Duration::from_secs(10),
    }
}

/// A run's result once its child reports, the `Started` held until then as
/// the broker holds it.
async fn result_of(started: crate::runtime::launch::Started) -> Result<FnResponse, RuntimeError> {
    let crate::runtime::launch::Started {
        done_rx,
        call_rx: _call_rx,
        handle: _handle,
        ..
    } = started;
    within(done_rx).await.expect("the session reports")
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_child_says_hello_from_a_process_of_its_own_with_seccomp_on() {
    let child = within(sandboxes().take()).await.expect("a child");
    assert_eq!(child.hello.pid, child.process.pid());
    assert_ne!(child.hello.pid, std::process::id());
    assert!(child.hello.sandbox.seccomp, "{:?}", child.hello.sandbox);
    assert!(
        child.hello.sandbox.uid.is_some(),
        "{:?}",
        child.hello.sandbox
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_child_the_run_kills_is_reaped_as_killed() {
    use super::super::super::launch::ChildEnd;
    let child = within(sandboxes().take()).await.expect("a child");
    child.process.kill();
    let exit = within(child.process.exited()).await.expect("reaped");
    assert!(exit.killed, "{exit:?}");
    assert_eq!(exit.signal, Some(libc::SIGKILL), "{exit:?}");
}

/// Nothing holds a child it cannot see end: once every holder is gone before
/// the child reported, the reaper kills it.
///
/// The socket stays open until the child is reaped. A child whose socket
/// closes returns from `serve` and exits 0 by itself, and on a busy machine
/// that exit can reach the reaper before the holders' going does: the test
/// then saw `killed: false` with nothing wrong.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_child_whose_holders_are_all_gone_is_killed() {
    let super::super::pool::Child {
        process, stream, ..
    } = within(sandboxes().take()).await.expect("a child");
    let mut exit = process.exit_watch();
    drop(process);
    let ended = within(exit.wait_for(Option::is_some))
        .await
        .expect("reaped");
    let ended = ended.expect("an exit");
    assert!(ended.killed, "{ended:?}");
    assert_eq!(ended.signal, Some(libc::SIGKILL), "{ended:?}");
    drop(stream);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_function_runs_in_a_child_and_the_child_exits_on_its_own() {
    use super::super::super::launch::ChildEnd;
    let child = within(sandboxes().take()).await.expect("a child");
    let process = child.process.clone();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let artifact = "export default async () => { console.log('from the child'); return Response.json({ ok: 7 }); };";
    let started = super::super::start_on_child(child, invocation(artifact, logs.clone()))
        .await
        .expect("started");
    let response = result_of(started).await.expect("the function answers");
    assert_eq!(response.body, r#"{"ok":7}"#);
    let lines: Vec<String> = logs
        .lock()
        .unwrap()
        .iter()
        .map(|l| l.message.clone())
        .collect();
    assert_eq!(lines, ["from the child"]);
    process.reported();
    let exit = within(process.exited()).await.expect("reaped");
    assert_eq!((exit.code, exit.killed), (Some(0), false), "{exit:?}");
}

/// A child process exports nothing: its lines are emitted here, under the
/// isolate span, as an isolate thread's are.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_childs_log_lines_are_emitted_in_this_process() {
    let written = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sink = Captured(written.clone());
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .finish();
    let _default = tracing::subscriber::set_default(subscriber);
    let child = within(sandboxes().take()).await.expect("a child");
    let mut run = invocation(
        "export default async () => { console.warn('loud line'); return new Response('ok'); };",
        Arc::new(Mutex::new(Vec::new())),
    );
    run.span = tracing::info_span!("the_isolate_span");
    let started = super::super::start_on_child(child, run)
        .await
        .expect("started");
    result_of(started).await.expect("the function answers");
    let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
    let line = text
        .lines()
        .find(|line| line.contains("loud line"))
        .unwrap_or_else(|| panic!("re-emitted: {text}"));
    assert!(
        line.contains("WARN") && line.contains("the_isolate_span"),
        "{line}"
    );
}

#[derive(Clone)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A child that dies under a run (here a `SIGABRT` sent to it, as a failed V8
/// `CHECK` raises) ends the run `sandbox_crashed`, never a hang. Not
/// `SIGSEGV`: Rust's stack-overflow handler ignores one that is not a fault.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_child_killed_by_a_signal_ends_its_run_crashed() {
    let child = within(sandboxes().take()).await.expect("a child");
    let pid = libc::pid_t::try_from(child.process.pid()).unwrap();
    let started = super::super::start_on_child(
        child,
        invocation(
            "export default async () => { for (;;) {} };",
            Arc::new(Mutex::new(Vec::new())),
        ),
    )
    .await
    .expect("started");
    // SAFETY: a signal to the child this test started.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGABRT) }, 0);
    let result = result_of(started).await;
    let Err(RuntimeError::SandboxCrashed(message)) = &result else {
        panic!("a crash: {result:?}");
    };
    assert!(message.contains("SIGABRT"), "{message}");
}
