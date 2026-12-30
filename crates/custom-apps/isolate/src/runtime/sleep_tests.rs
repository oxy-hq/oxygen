//! `ctx.sleep`'s rules, without an isolate: the refusals, the deadline, and a
//! pending sleep ending on cancellation. Paused tokio time, so nothing here
//! waits for real.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::time::Instant;

use super::{CANCEL_POLL, RunDeadline, SLEEP_MARGIN, sleep, sleep_plan};

fn deadline(timeout_ms: u64) -> RunDeadline {
    RunDeadline::starting_now(Duration::from_millis(timeout_ms))
}

fn refusal(ms_json: &str, deadline: &RunDeadline) -> String {
    sleep_plan(ms_json, deadline, Instant::now())
        .expect_err("refused")
        .0
}

#[tokio::test(start_paused = true)]
async fn a_wait_inside_the_deadline_is_granted_in_full() {
    let d = deadline(10_000);
    let plan = |ms| sleep_plan(ms, &d, Instant::now()).unwrap();
    assert_eq!(plan("0"), Duration::ZERO);
    assert_eq!(plan("1500"), Duration::from_millis(1500));
    let fractional = plan("2.5");
    assert!(fractional > Duration::from_millis(2) && fractional < Duration::from_millis(3));
    // The last wait that still ends SLEEP_MARGIN before the deadline.
    let last = (10_000 - SLEEP_MARGIN.as_millis() as u64).to_string();
    assert_eq!(plan(&last), Duration::from_millis(10_000) - SLEEP_MARGIN);
}

#[tokio::test(start_paused = true)]
async fn a_wait_that_would_pass_the_deadline_is_refused_not_shortened() {
    let d = deadline(10_000);
    tokio::time::advance(Duration::from_millis(7_000)).await;
    // 3 s left: 2.75 s is the most a sleep may take now.
    assert!(sleep_plan("2750", &d, Instant::now()).is_ok());
    let message = refusal("2751", &d);
    assert_eq!(
        message,
        "ctx.sleep: 2751 ms would end past the run's deadline (3000 ms left, 250 ms kept back)"
    );
    // Past the deadline even a zero wait is refused: the run is out of time.
    tokio::time::advance(Duration::from_millis(3_000)).await;
    assert!(refusal("0", &d).contains("(0 ms left"));
}

#[tokio::test(start_paused = true)]
async fn one_call_waits_at_most_the_function_timeout() {
    let d = deadline(30_000);
    assert_eq!(
        refusal("30001", &d),
        "ctx.sleep: 30001 ms is longer than the function's timeout of 30000 ms"
    );
    // Far past what a Duration holds: refused, not a panic.
    assert!(refusal("1e300", &d).contains("longer than the function's timeout"));
}

#[tokio::test(start_paused = true)]
async fn anything_but_a_finite_number_of_zero_or_more_is_refused() {
    let d = deadline(10_000);
    // NaN and ±Infinity cross as `null` (JSON.stringify), strings as strings.
    for bad in [
        "null", "-1", "-0.5", "\"500\"", "true", "{}", "[]", "", "abc",
    ] {
        let message = refusal(bad, &d);
        assert!(
            message.starts_with("ctx.sleep: ms must be a finite number of milliseconds"),
            "{bad}: {message}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn an_uncancelled_sleep_waits_its_whole_length() {
    let cancelled = AtomicBool::new(false);
    let start = Instant::now();
    sleep(Duration::from_millis(1_234), &cancelled)
        .await
        .unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(1_234));
}

#[tokio::test(start_paused = true)]
async fn cancelling_the_run_ends_a_pending_sleep_within_one_poll() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let flag = cancelled.clone();
    let stopper = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        flag.store(true, Ordering::Relaxed);
    });
    let error = sleep(Duration::from_secs(60), &cancelled)
        .await
        .expect_err("a cancelled run's sleep must end");
    stopper.await.unwrap();
    assert_eq!(error.0, "function was cancelled");
    assert!(
        start.elapsed() <= Duration::from_millis(100) + CANCEL_POLL,
        "ended {:?} after the start",
        start.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn a_sleep_on_a_stopped_run_never_starts() {
    let cancelled = AtomicBool::new(true);
    let start = Instant::now();
    assert!(sleep(Duration::from_secs(5), &cancelled).await.is_err());
    assert_eq!(start.elapsed(), Duration::ZERO);
}
