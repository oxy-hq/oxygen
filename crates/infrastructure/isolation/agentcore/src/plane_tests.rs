use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

fn done() -> ToolOutput {
    ToolOutput {
        stdout: "ok".into(),
        ..ToolOutput::default()
    }
}

#[tokio::test(start_paused = true)]
async fn a_throttled_poll_is_retried_and_the_command_still_completes() {
    let calls = AtomicU32::new(0);
    let out = poll_until_done(|| {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        async move {
            match n {
                0 => Ok(Polled::Running),
                1 => Err(PlaneError::Throttled("slow down".into())),
                2 => Err(PlaneError::Other("reset".into())),
                _ => Ok(Polled::Finished(done())),
            }
        }
    })
    .await
    .expect("completes");
    assert_eq!(out.stdout, "ok");
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test(start_paused = true)]
async fn ten_failures_in_a_row_give_up_and_a_gone_task_gives_up_at_once() {
    let calls = AtomicU32::new(0);
    let got = poll_until_done(|| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Err(PlaneError::Throttled("no".into())) }
    })
    .await;
    assert!(matches!(got, Err(PlaneError::Throttled(_))));
    assert_eq!(calls.load(Ordering::SeqCst), POLL_FAILURES);
    let gone = poll_until_done(|| async { Err(PlaneError::NotFound("task".into())) }).await;
    assert!(matches!(gone, Err(PlaneError::NotFound(_))));
}

#[test]
fn polls_slow_down_to_fifteen_seconds() {
    assert_eq!(poll_delay(0), Duration::from_secs(2));
    assert!(poll_delay(3) > poll_delay(1));
    assert_eq!(poll_delay(500), Duration::from_secs(15));
}
