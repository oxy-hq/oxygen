//! `/boot`'s envelope, its line framing and its stream, without a gate or a
//! warehouse: the stream is driven by answers the test controls. The route end
//! to end (the gate, the cache shared with `/query`, a second project) is
//! `oxy-server`'s integration group's `custom_app_boot`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Json;
use futures::FutureExt as _;
use serde_json::json;
use tokio::sync::{Semaphore, oneshot};

use super::*;

fn envelope(queries: usize) -> Vec<u8> {
    let queries: Vec<_> = (0..queries)
        .map(|i| json!({ "id": format!("q{i}"), "kind": "query", "body": { "sql": "SELECT 1" } }))
        .collect();
    json!({ "v": 1, "queries": queries })
        .to_string()
        .into_bytes()
}

async fn refusal(body: &[u8]) -> (StatusCode, JsonValue) {
    let resp = parse_boot(body).err().expect("a 400");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn more_than_twelve_queries_is_a_400_and_twelve_is_not() {
    assert_eq!(parse_boot(&envelope(MAX_ITEMS)).ok().unwrap().len(), 12);
    let (status, body) = refusal(&envelope(MAX_ITEMS + 1)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "boot_too_many_queries");
}

#[tokio::test]
async fn an_unknown_version_is_a_400() {
    let (status, body) = refusal(br#"{"v":2,"queries":[]}"#).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "unsupported_version");
}

#[tokio::test]
async fn a_malformed_envelope_is_a_400() {
    let bodies: [&[u8]; 9] = [
        b"not json",
        br#"{"queries":[]}"#,
        br#"{"v":"1","queries":[]}"#,
        br#"{"v":1}"#,
        br#"{"v":1,"queries":[],"refresh":true}"#,
        br#"{"v":1,"queries":[{"id":"a","kind":"sql","body":{}}]}"#,
        br#"{"v":1,"queries":[{"id":"a","kind":"query"}]}"#,
        br#"{"v":1,"queries":[{"id":7,"kind":"query","body":{}}]}"#,
        br#"{"v":1,"queries":[{"id":"a","kind":"query","body":{},"debug":1}]}"#,
    ];
    for body in bodies {
        let (status, json) = refusal(body).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{}",
            String::from_utf8_lossy(body)
        );
        assert_eq!(json["code"], "boot_request_invalid");
    }
}

#[test]
fn a_repeated_id_runs_once_as_its_first_occurrence() {
    let items = parse_boot(
        br#"{"v":1,"queries":[
            {"id":"a","kind":"query","body":{"sql":"SELECT 1"}},
            {"id":"b","kind":"semantic","body":{"topic":"t"}},
            {"id":"a","kind":"semantic","body":{"topic":"other"}}
        ]}"#,
    )
    .ok()
    .unwrap();
    let ids: Vec<_> = items.iter().map(|i| (i.id.as_str(), i.kind)).collect();
    assert_eq!(ids, [("a", Kind::Query), ("b", Kind::Semantic)]);
    assert_eq!(items[0].body.get(), r#"{"sql":"SELECT 1"}"#);
}

/// A semantic item is cached under its body text, so the text must reach the
/// endpoint byte for byte, key order and spacing included: that is what lets a
/// boot item and the same single request share an entry.
#[test]
fn an_item_body_is_the_text_the_caller_sent() {
    let sent = r#"{ "topic":"orders",  "measures":["orders.n"], "dimensions":[] }"#;
    let request = format!(r#"{{"v":1,"queries":[{{"id":"k","kind":"semantic","body":{sent}}}]}}"#);
    let items = parse_boot(request.as_bytes()).ok().unwrap();
    assert_eq!(items[0].body.get(), sent);
}

fn item(id: &str) -> BootItem {
    BootItem {
        id: id.to_string(),
        kind: Kind::Query,
        body: RawValue::from_string(format!("{{\"sql\":\"{id}\"}}")).unwrap(),
    }
}

fn ok(n: u32) -> Response {
    Json(json!({ "columns": ["n"], "rows": [[n]], "truncated": false })).into_response()
}

fn parsed(line: &Bytes) -> JsonValue {
    assert!(line.ends_with(b"\n"), "a line ends in a newline");
    assert_eq!(line.iter().filter(|b| **b == b'\n').count(), 1);
    serde_json::from_slice(line).expect("every line is one JSON object")
}

/// The slow item's answer is held until the fast one's line has been read:
/// lines leave in completion order, before the slowest item finishes.
#[tokio::test]
async fn a_line_leaves_before_the_slowest_item_finishes() {
    let (release, held) = oneshot::channel::<()>();
    let held = Arc::new(std::sync::Mutex::new(Some(held)));
    let answer = move |_kind: Kind, body: Box<RawValue>| {
        let held = held.clone();
        async move {
            if body.get().contains("slow") {
                let gate = held.lock().unwrap().take().unwrap();
                gate.await.unwrap();
                return ok(1);
            }
            ok(2)
        }
    };
    let mut stream = Box::pin(lines(vec![item("slow"), item("fast")], answer));

    let first = parsed(&stream.next().await.unwrap());
    assert_eq!(first["id"], "fast");
    assert!(
        stream.next().now_or_never().is_none(),
        "the slow item is still running"
    );
    release.send(()).unwrap();
    let second = parsed(&stream.next().await.unwrap());
    assert_eq!(second["id"], "slow");
    assert!(stream.next().await.is_none(), "every item has its line");
}

/// One item failing is that item's line, with the status and body its single
/// request would have answered; the others still answer.
#[tokio::test]
async fn a_failing_item_is_its_own_line() {
    let answer = |_kind: Kind, body: Box<RawValue>| async move {
        if body.get().contains("bad") {
            return oxy_workspace_request::custom_app_http::err(
                StatusCode::FORBIDDEN,
                "only SELECT/WITH queries are allowed via this endpoint",
            );
        }
        ok(3)
    };
    let all: Vec<_> = lines(vec![item("good"), item("bad"), item("also")], answer)
        .map(|line| parsed(&line))
        .collect()
        .await;
    let by_id = |id: &str| all.iter().find(|l| l["id"] == id).cloned().unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(by_id("bad")["status"], 403);
    assert_eq!(
        by_id("bad")["body"],
        json!({ "message": "only SELECT/WITH queries are allowed via this endpoint" })
    );
    for id in ["good", "also"] {
        assert_eq!(by_id(id)["status"], 200);
        assert_eq!(by_id(id)["body"]["rows"], json!([[3]]));
    }
}

/// No more than `CONCURRENCY` items run at once, however many are queued.
#[tokio::test]
async fn at_most_four_items_run_at_once() {
    let gate = Arc::new(Semaphore::new(0));
    let running = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let answer = {
        let (gate, running, peak) = (gate.clone(), running.clone(), peak.clone());
        move |_kind: Kind, _body: Box<RawValue>| {
            let (gate, running, peak) = (gate.clone(), running.clone(), peak.clone());
            async move {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                gate.acquire().await.unwrap().forget();
                running.fetch_sub(1, Ordering::SeqCst);
                ok(4)
            }
        }
    };
    let items = (0..MAX_ITEMS).map(|i| item(&format!("q{i}"))).collect();
    let mut stream = Box::pin(lines(items, answer));
    assert!(stream.next().now_or_never().is_none());
    assert_eq!(running.load(Ordering::SeqCst), CONCURRENCY);

    gate.add_permits(MAX_ITEMS);
    let mut seen = 0;
    while let Some(line) = stream.next().await {
        assert_eq!(parsed(&line)["status"], 200);
        seen += 1;
    }
    assert_eq!(seen, MAX_ITEMS);
    assert_eq!(peak.load(Ordering::SeqCst), CONCURRENCY);
}

#[test]
fn a_success_body_is_embedded_as_the_bytes_it_was_answered_with() {
    let cached = Bytes::from_static(br#"{"columns":["a"],"rows":[[1]],"truncated":false}"#);
    let embedded = embeddable(StatusCode::OK, true, cached.clone());
    assert_eq!(
        embedded.as_ptr(),
        cached.as_ptr(),
        "no copy, no re-serialising"
    );
    assert_eq!(
        frame("k", StatusCode::OK, &embedded),
        Bytes::from_static(
            b"{\"id\":\"k\",\"status\":200,\"body\":{\"columns\":[\"a\"],\"rows\":[[1]],\"truncated\":false}}\n"
        )
    );
}

#[test]
fn an_answer_that_is_not_one_line_of_json_is_re_encoded() {
    let pretty = Bytes::from_static(b"{\n  \"message\": \"no\"\n}");
    assert_eq!(
        embeddable(StatusCode::BAD_REQUEST, true, pretty),
        Bytes::from_static(br#"{"message":"no"}"#)
    );
    assert_eq!(
        embeddable(
            StatusCode::BAD_GATEWAY,
            false,
            Bytes::from_static(b"upstream gone")
        ),
        Bytes::from_static(br#""upstream gone""#)
    );
    assert_eq!(
        embeddable(StatusCode::NO_CONTENT, false, Bytes::new()),
        Bytes::from_static(b"null")
    );
    assert_eq!(
        embeddable(
            StatusCode::OK,
            true,
            Bytes::from_static(b"{\"a\":\"x\ny\"}")
        ),
        Bytes::from_static(b"\"{\\\"a\\\":\\\"x\\ny\\\"}\""),
        "invalid JSON with a raw newline becomes a string"
    );
}

#[test]
fn an_id_is_escaped_as_a_json_string() {
    let line = frame("a\"b\n", StatusCode::OK, b"null");
    let parsed = parsed(&line);
    assert_eq!(parsed["id"], "a\"b\n");
    assert_eq!(parsed["body"], JsonValue::Null);
}
