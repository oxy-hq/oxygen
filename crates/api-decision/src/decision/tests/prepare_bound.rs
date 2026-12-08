//! DE-06: the reads before the module opens end at the run's cancel or its cut-off, on
//! tokio's paused clock (no wall-clock wait).

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::super::hooks::LOADER_ALLOWANCE;
use super::super::run::bound::{Stopped, prepare_cut, until_stop};

#[tokio::test(start_paused = true)]
async fn decision_prepare_a_read_that_hangs_ends_at_the_cut_off_not_before() {
    let started = tokio::time::Instant::now();
    let cut_at = Instant::now() + Duration::from_secs(600);
    let got = until_stop(
        std::future::pending::<()>(),
        &CancellationToken::new(),
        Some(cut_at),
    )
    .await;
    assert_eq!(got, Err(Stopped::Deadline));
    assert!(
        started.elapsed() >= Duration::from_secs(600),
        "not before the cut-off: {:?}",
        started.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn decision_prepare_a_cancel_stops_a_read_that_hangs_at_once() {
    let started = tokio::time::Instant::now();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        stop.cancel();
    });
    let cut_at = Instant::now() + Duration::from_secs(3600);
    let got = until_stop(std::future::pending::<()>(), &cancel, Some(cut_at)).await;
    assert_eq!(got, Err(Stopped::Cancelled));
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn decision_prepare_without_a_cut_off_only_a_cancel_stops_it() {
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(86_400)).await;
        stop.cancel();
    });
    let started = tokio::time::Instant::now();
    let got = until_stop(std::future::pending::<()>(), &cancel, None).await;
    assert_eq!(got, Err(Stopped::Cancelled));
    assert!(started.elapsed() >= Duration::from_secs(86_400));
}

#[tokio::test(start_paused = true)]
async fn decision_prepare_work_that_finishes_first_is_kept() {
    let work = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        7
    };
    let cut_at = Instant::now() + Duration::from_secs(60);
    let got = until_stop(work, &CancellationToken::new(), Some(cut_at)).await;
    assert_eq!(got, Ok(7));
}

#[tokio::test(start_paused = true)]
async fn decision_prepare_a_cancel_wins_over_a_passed_cut_off() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let got = until_stop(async { 7 }, &cancel, Some(Instant::now())).await;
    assert_eq!(got, Err(Stopped::Cancelled));
}

#[test]
fn decision_prepare_cut_is_the_deadline_unless_stored_batches_need_the_allowance() {
    let claimed = Instant::now();
    let past = claimed - Duration::from_secs(60);
    let far = claimed + Duration::from_secs(3600);
    assert_eq!(
        prepare_cut(past, claimed, 0),
        past,
        "nothing stored: the wall cap holds"
    );
    assert_eq!(
        prepare_cut(past, claimed, 2),
        claimed + LOADER_ALLOWANCE,
        "a late re-claim still reaches its stored batches"
    );
    assert_eq!(prepare_cut(far, claimed, 2), far);
}
