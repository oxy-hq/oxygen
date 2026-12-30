//! The child against a parent the test plays over a real socket: it speaks
//! first, waits for the invocation, and ends on what it cannot place.

use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

use super::super::wire::{Limits, read_frame};
use super::*;

/// How long a child may take to end once it has been told to. A bound on a
/// wait for an event, not a sleep: a passing run takes milliseconds.
const ENDS_WITHIN: Duration = Duration::from_secs(20);

/// Calls `ctx.query` and waits for the answer.
const QUERIES: &str =
    r#"export default async (req, ctx) => Response.json(await ctx.query("select 1"));"#;
/// Spins until terminated.
const SPINS: &str = r#"export default async () => { for (;;) {} };"#;

/// A child serving on a thread of its own, the parent's end of its socket,
/// and word of when the thread is done.
struct Fixture {
    parent: UnixStream,
    ended: std::sync::mpsc::Receiver<()>,
}

fn fixture() -> Fixture {
    let (parent_end, child_end) = std::os::unix::net::UnixStream::pair().unwrap();
    let (ended_tx, ended) = std::sync::mpsc::channel();
    let harness = Harness {
        cpu_tx: None,
        span: tracing::Span::none(),
        hub: sentry::Hub::current(),
        report: Default::default(),
        heap_limit: None,
    };
    std::thread::spawn(move || {
        serve(child_end, harness);
        let _ = ended_tx.send(());
    });
    parent_end.set_nonblocking(true).unwrap();
    Fixture {
        parent: UnixStream::from_std(parent_end).unwrap(),
        ended,
    }
}

impl Fixture {
    /// The next frame, or `None` once the child has closed its end.
    /// Bounded, so a child that stops talking fails the test, not hangs it.
    async fn read(&mut self) -> Option<Frame> {
        tokio::time::timeout(
            ENDS_WITHIN,
            read_frame(&mut self.parent, Direction::ToParent),
        )
        .await
        .expect("the child answers or ends in time")
        .expect("a frame the parent accepts")
        .map(|(frame, _)| frame)
    }

    async fn write(&mut self, frame: Frame) {
        self.parent
            .write_all(&frame.encode().unwrap())
            .await
            .unwrap();
    }

    async fn start(&mut self) {
        let start = Frame::Start(Start {
            ctx: super::super::super::isolate_thread::ctx_json(
                &super::super::super::tests::test_ctx(),
            )
            .unwrap(),
            method: "POST".into(),
            headers: Default::default(),
            limits: Limits {
                heap_limit_bytes: None,
                timeout_ms: 10_000,
            },
        });
        self.write(start).await;
    }

    async fn invoke(&mut self, artifact: &str) {
        self.start().await;
        self.write(Frame::Artifact(artifact.as_bytes().to_vec()))
            .await;
        self.write(Frame::Body(b"{}".to_vec())).await;
    }

    /// Every frame until the child closes its end.
    async fn rest(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        while let Some(frame) = self.read().await {
            frames.push(frame);
        }
        frames
    }

    fn assert_ended(&self) {
        self.ended
            .recv_timeout(ENDS_WITHIN)
            .expect("the child's thread ends");
    }
}

/// `Hello` first, before the parent has said anything, then `Ready` once the
/// isolate is built, and a call numbered from one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_child_says_hello_then_ready_then_calls() {
    let mut f = fixture();
    let Some(Frame::Hello(hello)) = f.read().await else {
        panic!("Hello first");
    };
    assert_eq!(hello.protocol, PROTOCOL_VERSION);
    assert_eq!(hello.sandbox, SandboxReport::default());
    f.invoke(QUERIES).await;
    assert_eq!(f.read().await, Some(Frame::Ready));
    let Some(Frame::Call { id: 1, call }) = f.read().await else {
        panic!("the query, as call 1");
    };
    assert_eq!(
        (call.family.as_str(), call.payload),
        ("query", serde_json::json!("select 1"))
    );
    f.write(Frame::Reply {
        id: 1,
        reply: WireReply::Value(serde_json::json!({ "rows": [] })),
    })
    .await;
    let Some(Frame::Done(done)) = f.read().await else {
        panic!("the result");
    };
    let response = done.into_result().expect("the function answered");
    assert_eq!(response.body, r#"{"rows":[]}"#);
    f.assert_ended();
}

/// A reply to a call the child never made ends it, with no result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_to_an_unknown_call_ends_the_child() {
    let mut f = fixture();
    f.read().await;
    f.invoke(QUERIES).await;
    f.read().await;
    let Some(Frame::Call { id, .. }) = f.read().await else {
        panic!("a call");
    };
    f.write(Frame::Reply {
        id: id + 1,
        reply: WireReply::Dropped,
    })
    .await;
    let rest = f.rest().await;
    assert!(
        !rest.iter().any(|frame| matches!(frame, Frame::Done(_))),
        "{rest:?}"
    );
    f.assert_ended();
}

/// The invocation is `Start`, `Artifact`, `Body`, once: a second `Start`
/// ends the child, and so does a frame out of that order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_frame_with_no_place_ends_the_child() {
    let mut f = fixture();
    f.read().await;
    f.invoke(SPINS).await;
    // `Start` alone: the child ends on it, so a frame after it may find the socket closed.
    f.start().await;
    let rest = f.rest().await;
    assert!(
        !rest.iter().any(|frame| matches!(frame, Frame::Done(_))),
        "{rest:?}"
    );
    f.assert_ended();

    let mut f = fixture();
    f.read().await;
    f.write(Frame::Body(Vec::new())).await;
    assert_eq!(f.rest().await, Vec::new(), "nothing after Hello");
    f.assert_ended();
}

/// `Terminate` stops a function that never yields, and the child still
/// reports how it ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn terminate_stops_a_spinning_function() {
    let mut f = fixture();
    f.read().await;
    f.invoke(SPINS).await;
    assert_eq!(f.read().await, Some(Frame::Ready));
    f.write(Frame::Terminate).await;
    let Some(Frame::Done(done)) = f.read().await else {
        panic!("the result");
    };
    assert!(done.into_result().is_err());
    f.assert_ended();
}

/// A parent that goes away takes its child with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_whose_parent_goes_ends() {
    let mut f = fixture();
    f.read().await;
    f.invoke(SPINS).await;
    assert_eq!(f.read().await, Some(Frame::Ready));
    let Fixture { parent, ended } = f;
    drop(parent);
    ended
        .recv_timeout(ENDS_WITHIN)
        .expect("the child's thread ends");
}
