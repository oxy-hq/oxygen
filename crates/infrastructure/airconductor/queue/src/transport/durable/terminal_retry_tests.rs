use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use agentic_core::airconductor::TerminalWrite;

use super::retry_terminal_write;

fn err() -> sea_orm::DbErr {
    sea_orm::DbErr::Custom("boom".into())
}

#[tokio::test]
async fn retries_until_the_write_lands() {
    let calls = AtomicU32::new(0);
    let res = retry_terminal_write("t", 4, Duration::from_millis(1), || async {
        if calls.fetch_add(1, Ordering::SeqCst) < 2 {
            Err(err())
        } else {
            Ok(TerminalWrite::Stamped)
        }
    })
    .await;
    assert_eq!(res.unwrap(), TerminalWrite::Stamped);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn gives_up_after_the_bounded_number_of_attempts() {
    let calls = AtomicU32::new(0);
    let res = retry_terminal_write("t", 4, Duration::from_millis(1), || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Err::<TerminalWrite, _>(err())
    })
    .await;
    assert!(res.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn does_not_retry_a_write_that_succeeds_first_time() {
    let calls = AtomicU32::new(0);
    let res = retry_terminal_write("t", 4, Duration::from_millis(1), || async {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(TerminalWrite::AlreadyTerminal)
    })
    .await;
    assert_eq!(res.unwrap(), TerminalWrite::AlreadyTerminal);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
