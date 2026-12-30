//! `ctx.sleep(ms)` in a real isolate: it waits, it refuses what would pass
//! the run's deadline, and a stopped run ends a pending sleep. The rules
//! themselves are unit-tested in `runtime/sleep_tests.rs`; these prove they
//! reach the isolate on every launch (and so that the timeout crossed the
//! sandbox wire).

use super::*;

/// Run `artifact` with a wall-clock `timeout` and no cancel.
async fn run_with_timeout(artifact: &str, timeout: std::time::Duration) -> serde_json::Value {
    let (_cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let response = run(
        artifact.to_string(),
        uuid::Uuid::new_v4(),
        test_ctx(),
        FnRequest::from_body(b"{}".to_vec()),
        Arc::new(MockHost::default()),
        cancel_rx,
        timeout,
        Arc::new(std::sync::Mutex::new(Vec::new())),
        InvocationMeters::start(),
        tracing::Span::none(),
    )
    .await
    .expect("the run answers");
    serde_json::from_str(&response.body).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_sleep_waits_as_long_as_asked() {
    let (resp, _host) = run_with_mock(
        "export default async (req, ctx) => {
           const t0 = Date.now();
           await ctx.sleep(150);
           await ctx.sleep(0);
           return Response.json({ waited: Date.now() - t0 });
         };",
    )
    .await;
    let body: serde_json::Value = serde_json::from_str(&resp.unwrap().body).unwrap();
    let waited = body["waited"].as_u64().unwrap();
    assert!(waited >= 150, "waited only {waited} ms");
}

/// Five seconds of timeout: a short wait fits, 4.9 s cannot fit with the
/// margin and is refused rather than cut short, and 6 s is past the timeout
/// itself. The run is never timed out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_sleep_refuses_a_wait_past_the_run_deadline() {
    let body = run_with_timeout(
        "export default async (req, ctx) => {
           const t = async (f) => { try { await f(); return 'ok'; } catch (e) { return e.name + ': ' + e.message; } };
           return Response.json({
             tooLong: await t(() => ctx.sleep(6000)),
             pastDeadline: await t(() => ctx.sleep(4900)),
             fits: await t(() => ctx.sleep(100)),
           });
         };",
        std::time::Duration::from_secs(5),
    )
    .await;
    assert_eq!(
        body["tooLong"],
        "Error: ctx.sleep: 6000 ms is longer than the function's timeout of 5000 ms"
    );
    let past = body["pastDeadline"].as_str().unwrap();
    assert!(
        past.starts_with("Error: ctx.sleep: 4900 ms would end past the run's deadline"),
        "{past}"
    );
    assert_eq!(body["fits"], "ok");
}

/// The wrapper refuses a bad argument with a TypeError; the op refuses it
/// again when app code calls it directly, past the wrapper.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_sleep_refuses_anything_but_a_finite_number_of_zero_or_more() {
    let (resp, _host) = run_with_mock(
        r#"export default async (req, ctx) => {
             const t = async (f) => { try { await f(); return 'ok'; } catch (e) { return e.name + ': ' + e.message; } };
             return Response.json({
               nan: await t(() => ctx.sleep(NaN)),
               negative: await t(() => ctx.sleep(-1)),
               string: await t(() => ctx.sleep("5")),
               missing: await t(() => ctx.sleep()),
               directNull: await t(() => Deno.core.ops.op_ctx_sleep("null")),
               directString: await t(() => Deno.core.ops.op_ctx_sleep('"5"')),
             });
           };"#,
    )
    .await;
    let body: serde_json::Value = serde_json::from_str(&resp.unwrap().body).unwrap();
    let wrapper = "TypeError: ctx.sleep: ms must be a finite number of milliseconds, 0 or more";
    let op = "Error: ctx.sleep: ms must be a finite number of milliseconds, 0 or more";
    for (key, prefix) in [
        ("nan", wrapper),
        ("negative", wrapper),
        ("string", wrapper),
        ("missing", wrapper),
        ("directNull", op),
        ("directString", op),
    ] {
        let got = body[key].as_str().unwrap_or_default();
        assert!(got.starts_with(prefix), "{key}: {got}");
    }
}

/// A cancel ends the run at once, and with it the pending sleep: the run is
/// `Cancelled` long before the 8 s sleep would have ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_a_run_ends_its_pending_sleep() {
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let started = std::time::Instant::now();
    let running = run(
        "export default async (req, ctx) => { await ctx.sleep(8000); return Response.json({}); };"
            .to_string(),
        uuid::Uuid::new_v4(),
        test_ctx(),
        FnRequest::from_body(b"{}".to_vec()),
        Arc::new(MockHost::default()),
        cancel_rx,
        std::time::Duration::from_secs(10),
        Arc::new(std::sync::Mutex::new(Vec::new())),
        InvocationMeters::start(),
        tracing::Span::none(),
    );
    // Joined, not spawned: the run stays on this task.
    let cancel_later = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let _ = cancel_tx.send(());
    };
    let (result, ()) = tokio::join!(running, cancel_later);
    assert!(matches!(result, Err(RuntimeError::Cancelled)), "{result:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}

/// The isolate thread itself, not only the broker, is done promptly once the
/// run is stopped: the sleep watches the `cancelled` flag, because
/// `terminate_execution` cannot reach an awaited op. Only the flag is set
/// here, no terminate, so nothing but the sleep's own check can end it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cancel_flag_alone_ends_a_pending_sleep_on_the_isolate_thread() {
    use crate::runtime::isolate_thread::{IsolateRun, ctx_json};
    use crate::runtime::warm_pool::{Job, global, start_isolate};

    let (call_tx, _call_rx) = tokio::sync::mpsc::unbounded_channel();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let (handle_tx, handle_rx) = tokio::sync::oneshot::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let job = Job {
        run: IsolateRun {
            artifact_js: "export default async (req, ctx) => { await ctx.sleep(8000); return Response.json({}); };"
                .to_string(),
            ctx_json: ctx_json(&test_ctx()).unwrap(),
            req: FnRequest::from_body(b"{}".to_vec()),
            call_tx,
            cancelled: cancelled.clone(),
            logs: Arc::new(std::sync::Mutex::new(Vec::new())),
            meters: InvocationMeters::start(),
            cpu_tx: None,
            timeout: std::time::Duration::from_secs(10),
        },
        handle_tx,
        done_tx,
        hub: sentry::Hub::current(),
        span: tracing::Span::none(),
    };
    start_isolate(global(), job).expect("the isolate starts");
    let _handle = handle_rx.await.expect("the isolate reports ready");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let stopped = std::time::Instant::now();
    cancelled.store(true, Ordering::Relaxed);
    let done = tokio::time::timeout(std::time::Duration::from_secs(2), done_rx)
        .await
        .expect("the isolate thread finished within 2 s of the flag")
        .unwrap();
    let error = format!("{:?}", done.expect_err("a cancelled sleep fails the run"));
    assert!(error.contains("function was cancelled"), "{error}");
    assert!(stopped.elapsed() < std::time::Duration::from_secs(1));
}
