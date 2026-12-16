//! The parent's session against a child the test plays over a real socket:
//! what it sends, what it hands the broker, and how it ends a child that
//! breaks the protocol.

use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

use super::super::wire::{
    Done, Hello, PROTOCOL_VERSION, SandboxReport, WireCall, WireLog, WireOutcome, WireReply,
    read_frame,
};
use super::*;

/// How long the session may take to act on a frame. A bound on a wait for an
/// event, so a regression fails the test rather than hanging it; a passing
/// run takes milliseconds.
const WITHIN: Duration = Duration::from_secs(20);

/// Waits for `future`, failing the test if it takes longer than [`WITHIN`].
async fn within<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WITHIN, future)
        .await
        .expect("the session acts in time")
}

/// A session, and the child's end of its socket.
struct Fixture {
    child: UnixStream,
    done_rx: oneshot::Receiver<Result<FnResponse, RuntimeError>>,
    call_rx: mpsc::UnboundedReceiver<HostCall>,
    logs: Arc<Mutex<Vec<LogLine>>>,
    /// Held, as the broker holds it, so the socket stays open.
    _terminate: FrameTerminate,
}

fn fixture() -> Fixture {
    let (parent_end, child_end) = std::os::unix::net::UnixStream::pair().unwrap();
    let (call_tx, call_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = oneshot::channel();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let terminate = start(
        parent_end,
        Invocation {
            artifact_js: "export default () => 1".into(),
            ctx_json: r#"{"channel":"production"}"#.into(),
            req: FnRequest::from_body(b"the body".to_vec()),
            heap_limit: Some(16 << 20),
            call_tx,
            done_tx,
            logs: logs.clone(),
            meters: InvocationMeters::start(),
            span: tracing::Span::none(),
            child: None,
            hello: None,
        },
    )
    .unwrap();
    child_end.set_nonblocking(true).unwrap();
    Fixture {
        child: UnixStream::from_std(child_end).unwrap(),
        done_rx,
        call_rx,
        logs,
        _terminate: terminate,
    }
}

impl Fixture {
    async fn read(&mut self) -> Frame {
        within(read_frame(&mut self.child, Direction::ToChild))
            .await
            .expect("a frame the child can read")
            .expect("the parent still writing")
            .0
    }

    async fn write(&mut self, frame: Frame) {
        self.child
            .write_all(&frame.encode().unwrap())
            .await
            .unwrap();
    }

    /// Read the invocation and introduce the child.
    async fn ready(&mut self) {
        for _ in 0..3 {
            self.read().await;
        }
        self.write(Frame::Hello(hello())).await;
        self.write(Frame::Ready).await;
    }

    /// The violation a run ended on.
    async fn violation(self) -> String {
        match within(self.done_rx).await.expect("the session reports") {
            Err(RuntimeError::SandboxProtocol(message)) => message,
            other => panic!("expected a protocol violation, got {other:?}"),
        }
    }
}

fn hello() -> Hello {
    Hello {
        protocol: PROTOCOL_VERSION,
        pid: 1,
        sandbox: SandboxReport::default(),
    }
}

#[tokio::test]
async fn the_parent_sends_the_invocation_first() {
    let mut f = fixture();
    let Frame::Start(start) = f.read().await else {
        panic!("Start first");
    };
    assert_eq!(start.ctx, r#"{"channel":"production"}"#);
    assert_eq!(start.method, "POST");
    assert_eq!(start.limits.heap_limit_bytes, Some(16 << 20));
    assert_eq!(
        f.read().await,
        Frame::Artifact(b"export default () => 1".to_vec())
    );
    assert_eq!(f.read().await, Frame::Body(b"the body".to_vec()));
}

/// A well-behaved child: its call reaches the broker's channel, the broker's
/// answer comes back as a reply, its line lands in the caller's buffer, and
/// its result is the run's.
#[tokio::test]
async fn a_childs_call_reaches_the_broker_and_its_result_the_caller() {
    let mut f = fixture();
    f.ready().await;
    let call = WireCall {
        family: "query".into(),
        op: None,
        payload: serde_json::json!("select 1"),
    };
    f.write(Frame::Call { id: 1, call }).await;
    let Some(HostCall::Query { sql, reply }) = within(f.call_rx.recv()).await else {
        panic!("the broker gets the query");
    };
    assert_eq!(sql, "select 1");
    reply.send(Ok(serde_json::json!([1]))).unwrap();
    assert_eq!(
        f.read().await,
        Frame::Reply {
            id: 1,
            reply: WireReply::Value(serde_json::json!([1]))
        }
    );
    f.write(Frame::Log(WireLog {
        level: "warn".into(),
        message: "careful".into(),
    }))
    .await;
    let response = WireOutcome::Response {
        status: 201,
        body: "made".into(),
        read_clock: true,
        read_random: false,
    };
    let logs = f.logs.clone();
    f.write(Frame::Done(Done {
        outcome: response,
        init_ms: Some(4),
    }))
    .await;
    let result = within(f.done_rx)
        .await
        .unwrap()
        .expect("the child's response");
    assert_eq!((result.status, result.body.as_str()), (201, "made"));
    assert!(result.read_flags.clock);
    assert_eq!(logs.lock().unwrap()[0].message, "careful");
}

/// A call the broker drops unanswered (the run is over) reaches the child as
/// `Dropped`.
#[tokio::test]
async fn a_call_the_broker_drops_is_answered_dropped() {
    let mut f = fixture();
    f.ready().await;
    f.call_rx.close();
    while f.call_rx.try_recv().is_ok() {}
    let call = WireCall {
        family: "org".into(),
        op: Some("people".into()),
        payload: serde_json::Value::Null,
    };
    f.write(Frame::Call { id: 3, call }).await;
    assert_eq!(
        f.read().await,
        Frame::Reply {
            id: 3,
            reply: WireReply::Dropped
        }
    );
}

/// Each way a child breaks the protocol ends it: a `Terminate`, and a
/// platform failure that names the violation.
#[tokio::test]
async fn a_child_that_breaks_the_protocol_is_ended() {
    let unknown_kind = vec![0, 0, 0, 5, 0x7f, 0, 0, 0, 0];
    let call = Frame::Call {
        id: 1,
        call: WireCall {
            family: "query".into(),
            op: None,
            payload: serde_json::json!("x"),
        },
    };
    let cases: Vec<(Vec<Vec<u8>>, &str)> = vec![
        (vec![unknown_kind], "unknown frame kind"),
        (vec![call.encode().unwrap()], "Call out of order"),
        (
            vec![
                Frame::Hello(Hello {
                    protocol: PROTOCOL_VERSION + 1,
                    ..hello()
                })
                .encode()
                .unwrap(),
            ],
            "protocol version",
        ),
        (
            vec![
                Frame::Hello(hello()).encode().unwrap(),
                Frame::Ready.encode().unwrap(),
                call.encode().unwrap(),
                call.encode().unwrap(),
            ],
            "already in flight",
        ),
    ];
    for (frames, expected) in cases {
        let mut f = fixture();
        for _ in 0..3 {
            f.read().await;
        }
        for bytes in frames {
            f.child.write_all(&bytes).await.unwrap();
        }
        // The calls a valid prefix made are the broker's; none is answered.
        assert_eq!(f.read().await, Frame::Terminate, "{expected}");
        let message = f.violation().await;
        assert!(message.contains(expected), "{message}");
    }
}

/// A child that goes away without a result fails the run, as an isolate
/// thread that vanished does.
#[tokio::test]
async fn a_child_that_ends_without_a_result_fails_the_run() {
    let mut f = fixture();
    f.ready().await;
    f.child.shutdown().await.unwrap();
    let Fixture { child, done_rx, .. } = f;
    drop(child);
    let Err(RuntimeError::Internal(message)) = within(done_rx).await.unwrap() else {
        panic!("a platform failure");
    };
    assert!(message.contains("without reporting"), "{message}");
}
