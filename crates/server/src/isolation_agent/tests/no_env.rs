//! An acquire that finds no environment: retryably, the run goes back on the
//! queue; for good, it fails.

use super::*;

#[tokio::test]
async fn no_environment_yet_hands_the_run_back_to_the_queue_and_records_nothing() {
    for refused in [
        IsolationError::Capacity("none within 60 s".into()),
        IsolationError::Backend("the API server is away".into()),
    ] {
        let e = run(Setup {
            refuse: Some(refused.clone()),
            ..Setup::default()
        })
        .await;
        match e.outcome {
            TaskOutcome::Deferred {
                delay_secs,
                max_wait_secs,
                reason,
            } => {
                assert_eq!(delay_secs, 30);
                assert_eq!(max_wait_secs, 600);
                assert!(reason.contains(&refused.to_string()), "{reason}");
            }
            other => panic!("{refused}: expected Deferred, got {other:?}"),
        }
        assert!(
            e.reports.taken().is_empty(),
            "{refused}: nothing kept on the run"
        );
        assert_eq!(e.seen.lock().unwrap().acquires.len(), 1);
        assert!(
            e.tokens.all_revoked("run-1"),
            "{refused}: the token is revoked"
        );
    }
}

#[tokio::test]
async fn an_environment_refused_for_good_fails_the_run() {
    let e = run(Setup {
        refuse: Some(IsolationError::Gone("no such claim".into())),
        ..Setup::default()
    })
    .await;
    let why = failed(e.outcome);
    assert!(why.contains("not retryable"), "{why}");
}
