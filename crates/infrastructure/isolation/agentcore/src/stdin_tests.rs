use tokio::io::AsyncWriteExt;

use super::*;

#[tokio::test]
async fn shutdown_hands_over_everything_written() {
    let (mut stdin, rx) = StdinBuf::new();
    stdin.write_all(b"ab").await.unwrap();
    stdin.write_all(b"cd").await.unwrap();
    stdin.shutdown().await.unwrap();
    assert_eq!(rx.await.unwrap(), b"abcd");
    assert!(
        stdin.write_all(b"late").await.is_err(),
        "no writes after the end"
    );
}

#[tokio::test]
async fn dropping_without_shutdown_also_ends_the_input() {
    let (mut stdin, rx) = StdinBuf::new();
    stdin.write_all(b"xy").await.unwrap();
    drop(stdin);
    assert_eq!(rx.await.unwrap(), b"xy");
}

#[tokio::test]
async fn input_past_the_cap_is_refused_not_truncated() {
    let (mut stdin, _rx) = StdinBuf::new();
    let chunk = vec![0u8; 8 * 1024 * 1024];
    let mut result = Ok(());
    for _ in 0..9 {
        result = stdin.write_all(&chunk).await;
        if result.is_err() {
            break;
        }
    }
    assert!(result.is_err());
}
