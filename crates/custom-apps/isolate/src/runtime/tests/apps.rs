//! `ctx.apps.call`, `ctx.apps.send` and `ctx.caller` across the boundary.

use oxy_shared::custom_apps_planes::storage::handoff::HandedFile;

use super::*;

/// A call arrives as named fields, and the host's answer comes back as is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_apps_call_reaches_the_host_and_returns_its_answer() {
    let (result, host) = run_with_mock(
        r#"
            export default async (req, ctx) =>
                Response.json(await ctx.apps.call("other-app", "ping", { n: 1 }, { timeoutMs: 2500, app: "evil" }));
        "#,
    )
    .await;
    let resp = result.expect("ctx.apps.call must resolve");
    assert_eq!(resp.body, r#"{"echo":{"n":1}}"#);
    assert_eq!(
        host.apps_calls(),
        vec![(
            "call".to_string(),
            serde_json::json!({
                "app": "other-app", "function": "ping", "body": { "n": 1 }, "timeoutMs": 2500,
            })
        )],
        "options reach the host as `timeoutMs` alone"
    );
}

/// A send carries its own options and answers `{ eventId }`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_apps_send_carries_delay_and_key() {
    let (result, host) = run_with_mock(
        r#"
            export default async (req, ctx) =>
                Response.json(await ctx.apps.send("other-app", "ping", undefined, { delaySeconds: 30, key: "k1", timeoutMs: 9 }));
        "#,
    )
    .await;
    assert_eq!(result.expect("resolves").body, r#"{"eventId":"evt-send"}"#);
    assert_eq!(
        host.apps_calls(),
        vec![(
            "send".to_string(),
            serde_json::json!({
                "app": "other-app", "function": "ping", "body": null, "delaySeconds": 30, "key": "k1",
            })
        )]
    );
}

/// The host's `AppCall<Kind>: text` failure is thrown as an `AppCallError`
/// carrying the kind, the text and the whole host message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_call_throws_an_app_call_error_with_its_kind() {
    let (result, _host) = run_with_mock(
        r#"
            export default async (req, ctx) => {
                try {
                    await ctx.apps.call("other-app", "boom", {});
                    return Response.json({ threw: false });
                } catch (e) {
                    return Response.json({ name: e.name, kind: e.kind, message: e.message, host: e.hostMessage });
                }
            };
        "#,
    )
    .await;
    let body: serde_json::Value =
        serde_json::from_str(&result.expect("handled").body).expect("json");
    assert_eq!(
        body,
        serde_json::json!({
            "name": "AppCallError",
            "kind": "failed",
            "message": "the callee broke",
            "host": "AppCallFailed: the callee broke",
        })
    );
}

/// An error that is not an `AppCall…` one is the host's own, untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_call_error_is_not_retyped() {
    let host = Arc::new(MockHost {
        caps: Some(FunctionCapabilities::default()),
        ..Default::default()
    });
    let resp = run_on(
        &attempt(r#"ctx.apps.call("a", "b", {})"#),
        test_ctx(),
        host.clone(),
    )
    .await
    .unwrap();
    let body: serde_json::Value = serde_json::from_str(&resp.body).unwrap();
    let error = body["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("ctx.apps: AppsCapabilityMissing: this function has not declared"),
        "{error}"
    );
    assert!(host.apps_calls().is_empty(), "never dispatched");
    assert_eq!(host.host_call_failures(), [("apps.call", "not_allowed")]);
}

/// `ctx.caller` is `null` unless the host set it, and then is frozen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_caller_is_the_hosts_fact() {
    let src = r#"
        export default async (req, ctx) => {
            let frozen = Object.isFrozen(ctx.caller);
            try { ctx.caller.app = "x"; } catch {}
            return Response.json({ caller: ctx.caller, frozen });
        };
    "#;
    let (none, _) = run_with_mock(src).await;
    let none: serde_json::Value = serde_json::from_str(&none.unwrap().body).unwrap();
    assert_eq!(none["caller"], serde_json::Value::Null);

    let id = uuid::Uuid::from_u128(7);
    let ctx = InvocationCtx {
        caller: Some(CtxCaller {
            app: "bookkeeping".into(),
            function: "poster".into(),
            invocation_id: id,
            actor: Some("user:ada".into()),
            files: Vec::new(),
        }),
        ..test_ctx()
    };
    let (result, _) = run_with_mock_ctx(src, ctx).await;
    let body: serde_json::Value = serde_json::from_str(&result.unwrap().body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "caller": {
                "app": "bookkeeping", "function": "poster",
                "invocationId": id.to_string(), "actor": "user:ada",
            },
            "frozen": true,
        })
    );
}

/// The files that came with a call are on `ctx.caller`, and frozen all the way
/// down.
#[tokio::test]
async fn ctx_caller_lists_the_files_that_came_with_the_call() {
    let src = r#"
        export default async (req, ctx) => {
            const files = ctx.caller.files;
            const frozen = [files, files[0]].map(Object.isFrozen);
            try { files[0].key = "x"; } catch {}
            try { files.push({}); } catch {}
            return Response.json({ files, frozen });
        };
    "#;
    let file = HandedFile {
        key: "customer-app-storage/a/from/inbox/e/1-a.pdf".into(),
        name: "a.pdf".into(),
        content_type: "application/pdf".into(),
        size: 3,
    };
    let ctx = InvocationCtx {
        caller: Some(CtxCaller {
            app: "inbox".into(),
            function: "on-mail".into(),
            invocation_id: uuid::Uuid::from_u128(7),
            actor: None,
            files: vec![file],
        }),
        ..test_ctx()
    };
    let (result, _) = run_with_mock_ctx(src, ctx).await;
    let body: serde_json::Value = serde_json::from_str(&result.unwrap().body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "files": [{
                "key": "customer-app-storage/a/from/inbox/e/1-a.pdf",
                "name": "a.pdf", "contentType": "application/pdf", "size": 3,
            }],
            "frozen": [true, true],
        })
    );
}

/// `files` crosses as it was given, and is not there at all when it was not:
/// a call without files is the call it was before they existed.
#[tokio::test]
async fn files_cross_only_when_they_are_given() {
    let src = r#"
        export default async (req, ctx) => {
            await ctx.apps.call("a", "b", 1, { files: ["k1", "k2"] });
            await ctx.apps.send("a", "b", 1, { key: "s", files: ["k1"] });
            await ctx.apps.call("a", "b", 1);
            await ctx.apps.send("a", "b", 1, {});
            return new Response("ok");
        };
    "#;
    let (result, host) = run_with_mock(src).await;
    result.expect("the calls resolve");
    let plain = serde_json::json!({ "app": "a", "function": "b", "body": 1 });
    let with = |more: serde_json::Value| {
        let mut fields = plain.clone();
        fields
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        fields
    };
    assert_eq!(
        host.apps_calls(),
        vec![
            (
                "call".to_string(),
                with(serde_json::json!({ "files": ["k1", "k2"] }))
            ),
            (
                "send".to_string(),
                with(serde_json::json!({ "key": "s", "files": ["k1"] }))
            ),
            ("call".to_string(), plain.clone()),
            ("send".to_string(), plain.clone()),
        ]
    );
}
