//! Each [`Deadline`](super::super::Deadline) against a real socket: a peer that
//! trickles a body, and a peer that never answers. Every wait the tests make is
//! on the client's own deadline; the outer `GUARD` only turns a hang (a deadline
//! that is not set) into a failure instead of a stuck run.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::super::{Deadline, builder};

/// Far longer than any deadline below: reached only when no deadline applies.
const GUARD: Duration = Duration::from_secs(20);

/// How the test peer answers each connection.
#[derive(Clone, Copy)]
enum Peer {
    /// Headers at once, then one body byte every `gap`, `chunks` times.
    Trickle { gap: Duration, chunks: usize },
    /// Reads the request and sends nothing, holding the socket open.
    Silent,
}

async fn serve(peer: Peer) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(answer(socket, peer));
        }
    });
    format!("http://{addr}/")
}

async fn answer(mut socket: TcpStream, peer: Peer) {
    let mut buf = [0u8; 4096];
    let _ = socket.read(&mut buf).await;
    match peer {
        Peer::Silent => {
            // Hold the socket until the client gives up and closes it.
            let _ = socket.read(&mut buf).await;
        }
        Peer::Trickle { gap, chunks } => {
            let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
            if socket.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            for _ in 0..chunks {
                tokio::time::sleep(gap).await;
                if socket.write_all(b"1\r\nx\r\n").await.is_err() {
                    return;
                }
            }
            let _ = socket.write_all(b"0\r\n\r\n").await;
        }
    }
}

async fn fetch(deadline: Deadline, url: &str) -> Result<usize, reqwest::Error> {
    let client = builder(deadline).build().expect("client");
    let body = client.get(url).send().await?.bytes().await?;
    Ok(body.len())
}

async fn guarded(deadline: Deadline, url: &str) -> Result<usize, reqwest::Error> {
    tokio::time::timeout(GUARD, fetch(deadline, url))
        .await
        .expect("the client's own deadline ends the request, not the test's guard")
}

#[tokio::test]
async fn a_total_deadline_cuts_a_body_that_never_finishes_in_time() {
    // The body takes at least 20 × 50ms = 1s; the deadline is 200ms.
    let url = serve(Peer::Trickle {
        gap: Duration::from_millis(50),
        chunks: 20,
    })
    .await;
    let err = guarded(Deadline::Total(Duration::from_millis(200)), &url)
        .await
        .expect_err("a body slower than the total deadline is cut");
    assert!(err.is_timeout(), "{err:?}");
}

#[tokio::test]
async fn between_reads_lets_a_long_stream_finish_while_it_keeps_sending() {
    // The same 1s body, each byte 50ms after the last, under a 5s idle limit:
    // no overall cap, so it completes though it outlasts the total above.
    let url = serve(Peer::Trickle {
        gap: Duration::from_millis(50),
        chunks: 20,
    })
    .await;
    let len = guarded(Deadline::BetweenReads(Duration::from_secs(5)), &url)
        .await
        .expect("a stream that keeps sending is not cut");
    assert_eq!(len, 20);
}

#[tokio::test]
async fn between_reads_cuts_a_peer_that_never_answers() {
    let url = serve(Peer::Silent).await;
    let err = guarded(Deadline::BetweenReads(Duration::from_millis(200)), &url)
        .await
        .expect_err("a silent peer is cut");
    assert!(err.is_timeout(), "{err:?}");
}

#[tokio::test]
async fn a_total_deadline_cuts_a_peer_that_never_answers() {
    let url = serve(Peer::Silent).await;
    let err = guarded(Deadline::Total(Duration::from_millis(200)), &url)
        .await
        .expect_err("a silent peer is cut");
    assert!(err.is_timeout(), "{err:?}");
}
