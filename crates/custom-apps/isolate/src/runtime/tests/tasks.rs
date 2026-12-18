//! `ctx.tasks.enqueue` and `ctx.task` across the boundary.

use super::*;
use oxy_custom_apps_runtime::function_ctx::{CtxTask, CtxTaskEnqueuer};

/// An enqueue arrives as named fields, unknown options dropped, and the
/// host's answer comes back as is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_tasks_enqueue_reaches_the_host_as_named_fields() {
    let (result, host) = run_with_mock(
        r#"
            export default async (req, ctx) =>
                Response.json(await ctx.tasks.enqueue("run-pipeline", { key: "wake:1", delaySeconds: 30, ref: "2026-12-18", app: "evil" }));
        "#,
    )
    .await;
    let resp = result.expect("ctx.tasks.enqueue must resolve");
    assert_eq!(resp.body, r#"{"taskId":"task-1","deduped":false}"#);
    assert_eq!(
        host.enqueued(),
        vec![serde_json::json!({
            "function": "run-pipeline", "key": "wake:1", "delaySeconds": 30, "ref": "2026-12-18",
        })],
        "no app crosses: the host's is the only one"
    );
}

/// `ctx.task` is undefined on any other run, and on a task's run the host's
/// facts, frozen to the last level.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ctx_task_is_the_hosts_facts_frozen() {
    let src = r#"
        export default async (req, ctx) => {
            if (ctx.task === undefined) return Response.json({ task: "undefined" });
            const frozen = Object.isFrozen(ctx.task) && Object.isFrozen(ctx.task.enqueuedBy);
            try { ctx.task.key = "x"; } catch {}
            return Response.json({ task: ctx.task, frozen, hasRef: "ref" in ctx.task });
        };
    "#;
    let (none, _) = run_with_mock(src).await;
    let none: serde_json::Value = serde_json::from_str(&none.unwrap().body).unwrap();
    assert_eq!(none["task"], "undefined");

    let id = uuid::Uuid::from_u128(9);
    let ctx = InvocationCtx {
        task: Some(CtxTask {
            key: "wake:1".into(),
            reference: None,
            attempt: 2,
            enqueued_by: CtxTaskEnqueuer {
                function: "seal".into(),
                invocation_id: id,
            },
        }),
        ..test_ctx()
    };
    let (result, _) = run_with_mock_ctx(src, ctx).await;
    let body: serde_json::Value = serde_json::from_str(&result.unwrap().body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "task": {
                "key": "wake:1", "attempt": 2,
                "enqueuedBy": { "function": "seal", "invocationId": id.to_string() },
            },
            "frozen": true,
            "hasRef": false,
        })
    );
}
