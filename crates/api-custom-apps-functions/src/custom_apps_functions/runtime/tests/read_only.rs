//! The read-only gate (hook H1 of the function read plane) and what a
//! `readOnly` function's run notes on its recorder.

use oxy_shared::read_plane::Uncacheable;

use super::super::host_call::dispatch_host_call;
use super::super::test_calls::sample;
use super::*;
use oxy_custom_apps_runtime::function_host::ReadPlaneHost;
use oxy_custom_apps_runtime::read_plane::class::ReadClass;
use oxy_custom_apps_runtime::read_plane::class::read_class;
use oxy_custom_apps_runtime::read_plane::recorder::READ_ONLY_FUNCTION;
use oxy_custom_apps_runtime::read_plane::recorder::ReadRecorder;

/// A host for a function that declares `readOnly`, granted everything else,
/// so only the read-only gate can refuse.
fn read_only_host() -> Arc<MockHost> {
    Arc::new(MockHost {
        caps: Some(FunctionCapabilities {
            read_only: true,
            ..FunctionCapabilities::granting_everything()
        }),
        recorder: Some(ReadRecorder::default()),
        ..Default::default()
    })
}

/// Whether `result` is the read-only gate's refusal.
fn refused(result: &Result<serde_json::Value, HostError>) -> bool {
    matches!(result, Err(e) if e.to_string().starts_with(&format!("{READ_ONLY_FUNCTION}: ")))
}

/// `call` dispatched through the broker on `host`, as the isolate's call is.
async fn dispatch(call: HostCall, host: &Arc<MockHost>) -> Result<serde_json::Value, HostError> {
    dispatch_host_call(call, host.clone()).await.1
}

/// A `fetch` with `init`.
fn fetch(init: serde_json::Value) -> HostCall {
    let (reply, _rx) = tokio::sync::oneshot::channel();
    HostCall::Fetch {
        url: "https://x.example".into(),
        init,
        reply,
    }
}

/// Every op the registry classes as a side effect is refused before the host
/// sees it, and no other op is. A `fetch` is classed by its method: the
/// sample's has none, so it is a `GET`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_side_effect_op_is_refused_for_a_read_only_function() {
    let mut refusals = 0;
    for op in HostOp::ALL {
        let host = read_only_host();
        let side_effect = read_class(*op) == ReadClass::SideEffect && *op != HostOp::Fetch;
        let result = dispatch(sample(*op), &host).await;
        assert_eq!(refused(&result), side_effect, "{op:?}: {result:?}");
        if side_effect {
            refusals += 1;
            assert!(
                host.last_email.lock().unwrap().is_none(),
                "{op:?} reached the host"
            );
            assert!(host.tx_ops().is_empty(), "{op:?} reached the host");
            assert!(host.apps_calls().is_empty(), "{op:?} reached the host");
        }
    }
    assert!(refusals > 20, "only {refusals} ops refused");
}

/// A `fetch` that is not a `GET` or a `HEAD` is a send; one whose method is
/// not a string is never taken for a `GET`. A `GET` goes on, and makes the
/// result uncacheable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fetch_is_refused_unless_it_only_reads() {
    let host = read_only_host();
    for init in [
        serde_json::json!({ "method": "POST" }),
        serde_json::json!({ "method": "delete" }),
        serde_json::json!({ "method": 7 }),
    ] {
        let result = dispatch(fetch(init.clone()), &host).await;
        assert!(refused(&result), "{init}: {result:?}");
    }
    let result = dispatch(fetch(serde_json::json!({ "method": "POST" })), &host).await;
    let message = result.unwrap_err().to_string();
    assert!(message.contains("a fetch with method POST"), "{message}");
    assert!(message.contains("\"readOnly\": true"), "{message}");

    for init in [
        serde_json::json!({}),
        serde_json::json!({ "method": null }),
        serde_json::json!({ "method": "head" }),
    ] {
        let result = dispatch(fetch(init.clone()), &host).await;
        assert!(!refused(&result), "{init}: {result:?}");
    }
    let set = host.recorder.as_ref().unwrap().finish(true);
    assert_eq!(set.uncacheable, Some(Uncacheable::ExternalFetch));
}

/// A function that does not declare `readOnly` is untouched: its send
/// reaches the host, and it has no recorder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_that_is_not_read_only_may_write() {
    let host = Arc::new(MockHost::default());
    let call = || {
        let (reply, _rx) = tokio::sync::oneshot::channel();
        HostCall::SendEmail {
            input: serde_json::json!({ "to": "a@b.com", "subject": "s", "text": "t" }),
            reply,
        }
    };
    let result = dispatch(call(), &host).await;
    assert!(!refused(&result), "{result:?}");
    assert!(
        host.last_email.lock().unwrap().is_some(),
        "the send reached the host"
    );
    assert!(!refused(
        &dispatch(fetch(serde_json::json!({ "method": "POST" })), &host).await
    ));
    assert!(host.read_recorder().is_none());
}

/// The broker notes each admitted op's class: an `org` read caps the
/// result's age, a storage read makes it uncacheable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn admitted_ops_note_their_class() {
    let host = read_only_host();
    let _ = dispatch(sample(HostOp::OrgPeople), &host).await;
    let set = host.recorder.as_ref().unwrap().finish(true);
    assert_eq!(set.ttl_cap_secs, Some(60));
    assert_eq!(set.uncacheable, None);

    let _ = dispatch(sample(HostOp::StorageGet), &host).await;
    let set = host.recorder.as_ref().unwrap().finish(true);
    assert_eq!(set.uncacheable, Some(Uncacheable::Storage));
}

/// A failed call makes the run `non_success` even when the handler caught it
/// and a later call to the same op answered (which clears the pager's note),
/// and whatever kind of failure it was: the answer may stand on a fallback.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caught_failure_is_never_kept() {
    let host = Arc::new(MockHost {
        caps: Some(FunctionCapabilities {
            read_only: true,
            ..FunctionCapabilities::granting_everything()
        }),
        recorder: Some(ReadRecorder::default()),
        query_error: Some("bad request: no such column".into()),
        query_error_once: true,
        ..Default::default()
    });
    let resp = run_on(
        r#"
            export default async (req, ctx) => {
                let first = [];
                try { first = await ctx.query("select 1"); } catch (e) {}
                const second = await ctx.query("select 2");
                return Response.json({ first, second });
            };
        "#,
        test_ctx(),
        host.clone(),
    )
    .await
    .expect("the handler answered");
    assert_eq!(resp.status, 200, "{}", resp.body);
    let set = host.recorder.as_ref().unwrap().finish(true);
    assert_eq!(set.uncacheable, Some(Uncacheable::NonSuccess));
}

/// What the isolate's own code read, as the run reports it: a random number,
/// or the clock (`Date.now()`, `new Date()`, `Date()`); a date built from a
/// value reads neither, and `Date` still behaves as `Date`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_run_reports_clock_and_random_use() {
    let cases = [
        (
            "Math.random()",
            ReadFlags {
                clock: false,
                random: true,
            },
        ),
        (
            "Date.now()",
            ReadFlags {
                clock: true,
                random: false,
            },
        ),
        (
            "new Date().getTime()",
            ReadFlags {
                clock: true,
                random: false,
            },
        ),
        (
            "Date()",
            ReadFlags {
                clock: true,
                random: false,
            },
        ),
        (
            "[new Date(0).toISOString(), new Date(0) instanceof Date, Date.UTC(2020, 0), Date.name]",
            ReadFlags::default(),
        ),
    ];
    for (expr, flags) in cases {
        let artifact = format!("export default async () => Response.json({{ value: {expr} }});");
        let resp = run_on(&artifact, test_ctx(), Arc::new(MockHost::default()))
            .await
            .unwrap();
        assert_eq!(resp.read_flags, flags, "{expr}: {}", resp.body);
    }
    let artifact = "export default async () => Response.json({ value: \
        [new Date(0).toISOString(), new Date(0) instanceof Date, Date.name] });";
    let resp = run_on(artifact, test_ctx(), Arc::new(MockHost::default()))
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_str(&resp.body).unwrap();
    assert_eq!(
        body["value"],
        serde_json::json!(["1970-01-01T00:00:00.000Z", true, "Date"])
    );
}
