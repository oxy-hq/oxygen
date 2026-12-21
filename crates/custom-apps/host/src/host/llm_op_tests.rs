use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::*;
use agentic_core::llm::{LlmCallUsage, LlmRecordError};

type Script = Box<dyn Fn() -> Result<LlmAnswer, LlmFailure> + Send + Sync>;

/// What the port and its session share: each call seen, each open counted.
struct State {
    seen: Mutex<Vec<LlmCall>>,
    answer: Script,
    opens: AtomicUsize,
    /// Opens still to fail before one succeeds.
    failing_opens: AtomicUsize,
}

/// Records each call and answers from a script.
struct Fake(Arc<State>);

struct FakeSession(Arc<State>);

impl Fake {
    fn scripted(answer: Script) -> Self {
        Self(Arc::new(State {
            seen: Mutex::new(Vec::new()),
            answer,
            opens: AtomicUsize::new(0),
            failing_opens: AtomicUsize::new(0),
        }))
    }

    fn answering(text: &str, stop_reason: &'static str) -> Self {
        let text = text.to_string();
        Self::scripted(Box::new(move || {
            Ok(LlmAnswer {
                text: text.clone(),
                model: "m1".into(),
                stop_reason,
                input_tokens: 11,
                output_tokens: 7,
                cache_read_tokens: 3,
                cache_write_tokens: 2,
            })
        }))
    }

    fn failing(failure: fn() -> LlmFailure) -> Self {
        Self::scripted(Box::new(move || Err(failure())))
    }

    /// The first `n` opens fail as unavailable.
    fn failing_first_opens(self, n: usize) -> Self {
        self.0.failing_opens.store(n, Ordering::SeqCst);
        self
    }

    fn calls(&self) -> usize {
        self.0.seen.lock().unwrap().len()
    }

    fn opens(&self) -> usize {
        self.0.opens.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl FunctionLlm for Fake {
    async fn open(
        &self,
        _db: &DatabaseConnection,
        _workspace_id: Uuid,
    ) -> Result<Arc<dyn LlmSession>, LlmFailure> {
        self.0.opens.fetch_add(1, Ordering::SeqCst);
        let failing = self.0.failing_opens.load(Ordering::SeqCst);
        if failing > 0 {
            self.0.failing_opens.store(failing - 1, Ordering::SeqCst);
            return Err(LlmFailure::Unavailable);
        }
        Ok(Arc::new(FakeSession(self.0.clone())))
    }
}

#[async_trait::async_trait]
impl LlmSession for FakeSession {
    async fn complete(&self, call: LlmCall) -> Result<LlmAnswer, LlmFailure> {
        self.0.seen.lock().unwrap().push(call);
        (self.0.answer)()
    }
}

/// The call gate in memory: the pause switch and the usage rows.
#[derive(Default)]
struct FakeLedger {
    paused: bool,
    pause_read_fails: bool,
    record_fails: bool,
    admitted: Mutex<Vec<LlmCaller>>,
    recorded: Mutex<Vec<(LlmCaller, LlmCallUsage)>>,
}

impl FakeLedger {
    fn paused() -> Self {
        Self {
            paused: true,
            ..Self::default()
        }
    }

    fn recorded(&self) -> Vec<(LlmCaller, LlmCallUsage)> {
        self.recorded.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl LlmCallGate for FakeLedger {
    async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal> {
        self.admitted.lock().unwrap().push(caller.clone());
        if self.pause_read_fails {
            return Err(LlmRefusal::Unavailable("down".into()));
        }
        if self.paused {
            return Err(LlmRefusal::Paused);
        }
        Ok(())
    }

    async fn record(&self, caller: &LlmCaller, usage: &LlmCallUsage) -> Result<(), LlmRecordError> {
        if self.record_fails {
            return Err(LlmRecordError("down".into()));
        }
        self.recorded
            .lock()
            .unwrap()
            .push((caller.clone(), usage.clone()));
        Ok(())
    }
}

/// Who every test call is made for.
fn caller() -> LlmCaller {
    LlmCaller {
        workspace_id: Uuid::from_u128(9),
        source: LlmCallSource::AppFunction {
            app_id: Uuid::from_u128(4),
            function_name: "f".into(),
            environment: "production".into(),
        },
    }
}

async fn run_with(
    port: &Fake,
    ledger: &FakeLedger,
    invocation: &LlmInvocation,
    request: Value,
) -> Result<Value, HostError> {
    run_stored(
        port,
        ledger,
        &attachments::FakeStore::default(),
        invocation,
        request,
    )
    .await
}

async fn run_stored(
    port: &Fake,
    ledger: &FakeLedger,
    storage: &attachments::FakeStore,
    invocation: &LlmInvocation,
    request: Value,
) -> Result<Value, HostError> {
    let db = DatabaseConnection::default();
    Caller {
        storage,
        port,
        gate: ledger,
        db: &db,
        agent_name: "app:a/f@production".into(),
        caller: caller(),
        invocation,
    }
    .complete(request)
    .await
}

async fn run(port: &Fake, invocation: &LlmInvocation, request: Value) -> Result<Value, HostError> {
    run_with(port, &FakeLedger::default(), invocation, request).await
}

fn text_request() -> Value {
    json!({ "content": [{ "type": "text", "text": "hi" }] })
}

#[tokio::test]
async fn a_text_request_reaches_the_port_joined() {
    let port = Fake::answering("ok", "end_turn");
    let request = json!({
        "system": "be brief",
        "content": [{ "type": "text", "text": "a" }, { "type": "text", "text": "b" }],
    });
    run(&port, &LlmInvocation::default(), request)
        .await
        .unwrap();
    let seen = port.0.seen.lock().unwrap();
    let call = &seen[0];
    assert_eq!(call.text, "a\n\nb");
    assert_eq!(call.system, "be brief");
    assert_eq!(call.max_tokens, 4096);
    assert_eq!(call.model, None);
    assert_eq!(call.schema, None);
    assert_eq!(call.agent_name, "app:a/f@production");
}

#[tokio::test]
async fn the_reply_is_camel_case_with_usage() {
    let port = Fake::answering("ok", "end_turn");
    let out = run(&port, &LlmInvocation::default(), text_request())
        .await
        .unwrap();
    assert_eq!(
        out,
        json!({
            "text": "ok", "model": "m1", "stopReason": "end_turn",
            "usage": {
                "inputTokens": 11, "outputTokens": 7,
                "cacheReadTokens": 3, "cacheWriteTokens": 2,
            },
        })
    );
}

#[tokio::test]
async fn json_is_set_only_when_a_schema_was_given_and_the_text_parses() {
    let with_schema = || {
        let mut r = text_request();
        r["schema"] = json!({ "type": "object" });
        r
    };
    let valid = Fake::answering(r#"{"a":1}"#, "end_turn");
    let out = run(&valid, &LlmInvocation::default(), with_schema())
        .await
        .unwrap();
    assert_eq!(out["json"], json!({ "a": 1 }));

    let cut = Fake::answering(r#"{"a":"#, "max_tokens");
    let out = run(&cut, &LlmInvocation::default(), with_schema())
        .await
        .unwrap();
    assert_eq!(out["stopReason"], "max_tokens");
    assert!(out.get("json").is_none(), "a truncated answer has no json");

    let no_schema = Fake::answering(r#"{"a":1}"#, "end_turn");
    let out = run(&no_schema, &LlmInvocation::default(), text_request())
        .await
        .unwrap();
    assert!(out.get("json").is_none(), "no schema, no json");
}

#[tokio::test]
async fn the_twenty_first_call_is_refused_before_the_port() {
    let port = Fake::answering("ok", "end_turn");
    let calls = LlmInvocation::default();
    for _ in 0..MAX_LLM_CALLS_PER_INVOCATION {
        run(&port, &calls, text_request()).await.unwrap();
    }
    let err = run(&port, &calls, text_request()).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmCallLimit: this invocation exceeded the 20-call limit of ctx.llm.complete"
    );
    assert_eq!(port.calls(), 20, "the 21st never reached the port");
}

#[tokio::test]
async fn each_bad_request_is_named() {
    let big = "x".repeat(MAX_TEXT_BYTES + 1);
    let big_schema = json!({ "pad": "x".repeat(MAX_SCHEMA_BYTES) });
    let cases: Vec<Value> = vec![
        json!("text"),
        json!({}),
        json!({ "content": [] }),
        json!({ "content": "hi" }),
        json!({ "content": [{ "type": "image", "text": "x" }] }),
        json!({ "content": [{ "type": "text", "text": 5 }] }),
        json!({ "content": [{ "type": "text" }] }),
        json!({ "content": ["x"] }),
        json!({ "system": 5, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "model": 5, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "schema": "s", "content": [{ "type": "text", "text": "a" }] }),
        json!({ "schema": big_schema, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "maxTokens": 0, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "maxTokens": 32001, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "maxTokens": 1.5, "content": [{ "type": "text", "text": "a" }] }),
        json!({ "maxTokens": "9", "content": [{ "type": "text", "text": "a" }] }),
        json!({ "content": [{ "type": "text", "text": big }] }),
        json!({ "system": big, "content": [{ "type": "text", "text": "a" }] }),
    ];
    let port = Fake::answering("ok", "end_turn");
    for request in cases {
        let err = run(&port, &LlmInvocation::default(), request.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("LlmBadRequest: "), "{request}: {err}");
    }
    assert_eq!(port.calls(), 0, "no bad request reaches the port");
}

#[tokio::test]
async fn a_failure_tells_its_class_and_nothing_else() {
    let port = Fake::failing(|| LlmFailure::Failed {
        class: "rate_limit",
    });
    let err = run(&port, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmFailed: the model call failed (rate_limit)"
    );
}

#[tokio::test]
async fn a_budget_spent_before_any_text_says_to_raise_max_tokens() {
    let port = Fake::failing(|| LlmFailure::Failed {
        class: "empty_response",
    });
    let err = run(&port, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.starts_with("LlmFailed: the model call failed (empty_response): "),
        "{err}"
    );
    assert!(err.contains("raise maxTokens"), "{err}");
}

#[tokio::test]
async fn model_not_found_names_the_model() {
    let port = Fake::failing(|| {
        LlmFailure::ModelNotFound("the workspace has no model named `gpt-9`".into())
    });
    let err = run(&port, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmModelNotFound: the workspace has no model named `gpt-9`"
    );
}

#[test]
fn max_tokens_is_taken_when_in_range() {
    let mut request = text_request();
    request["maxTokens"] = json!(32_000);
    assert_eq!(parse(&request).unwrap().0.max_tokens, 32_000);
    request["model"] = json!("m");
    assert_eq!(parse(&request).unwrap().0.model.as_deref(), Some("m"));
}

#[tokio::test]
async fn a_paused_app_is_refused_before_the_port_and_nothing_is_recorded() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger::paused();
    let err = run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "LlmPaused: model calls are paused for this app. \
         A platform admin turns them back on in the app's console."
    );
    assert_eq!(port.calls(), 0, "a paused call never reaches the model");
    assert!(ledger.recorded().is_empty());
}

#[tokio::test]
async fn the_pause_is_read_before_the_request_is_checked() {
    let port = Fake::answering("ok", "end_turn");
    let err = run_with(
        &port,
        &FakeLedger::paused(),
        &LlmInvocation::default(),
        json!({}),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().starts_with("LlmPaused: "), "{err}");
}

#[tokio::test]
async fn a_pause_that_cannot_be_read_refuses_the_call() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger {
        pause_read_fails: true,
        ..FakeLedger::default()
    };
    let err = run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("LlmUnavailable: "), "{err}");
    assert_eq!(port.calls(), 0);
}

#[tokio::test]
async fn an_answer_is_recorded_once_under_its_model_with_its_tokens() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger::default();
    run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap();
    let recorded = ledger.recorded();
    assert_eq!(recorded.len(), 1);
    let (key, usage) = &recorded[0];
    assert_eq!(
        key,
        &caller(),
        "under the app, its function and environment"
    );
    assert_eq!(usage.model, "m1");
    assert!(!usage.failed);
    assert_eq!(
        (
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_tokens,
            usage.cache_write_tokens
        ),
        (11, 7, 3, 2)
    );
}

#[tokio::test]
async fn a_port_failure_is_recorded_as_failed_under_the_requested_model_or_default() {
    let port = Fake::failing(|| LlmFailure::Failed { class: "timeout" });
    let ledger = FakeLedger::default();
    run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    let mut named = text_request();
    named["model"] = json!("gpt-9");
    run_with(&port, &ledger, &LlmInvocation::default(), named)
        .await
        .unwrap_err();
    let recorded = ledger.recorded();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].1.model, "default");
    assert_eq!(recorded[1].1.model, "gpt-9");
    assert!(
        recorded
            .iter()
            .all(|(_, u)| u.failed && u.input_tokens == 0)
    );

    let missing = Fake::failing(|| LlmFailure::ModelNotFound("none".into()));
    let ledger = FakeLedger::default();
    run_with(&missing, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap_err();
    assert!(
        ledger.recorded()[0].1.failed,
        "a missing model is a failed call"
    );
}

#[tokio::test]
async fn a_recorder_that_fails_does_not_fail_the_call() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger {
        record_fails: true,
        ..FakeLedger::default()
    };
    let out = run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap();
    assert_eq!(out["text"], "ok");
}

#[tokio::test]
async fn a_cap_or_bad_request_refusal_records_nothing() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger::default();
    run_with(&port, &ledger, &LlmInvocation::default(), json!({}))
        .await
        .unwrap_err();
    run_with(
        &port,
        &ledger,
        &LlmInvocation {
            calls: AtomicUsize::new(MAX_LLM_CALLS_PER_INVOCATION),
            ..Default::default()
        },
        text_request(),
    )
    .await
    .unwrap_err();
    assert!(ledger.recorded().is_empty());
    assert_eq!(port.calls(), 0);
}

#[tokio::test]
async fn a_port_unavailable_reaches_the_function_as_llm_unavailable_and_is_recorded_failed() {
    let port = Fake::failing(|| LlmFailure::Unavailable);
    let ledger = FakeLedger::default();
    let mut named = text_request();
    named["model"] = json!("claude-x");
    let err = run_with(&port, &ledger, &LlmInvocation::default(), named)
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("LlmUnavailable: "), "{err}");
    assert!(!err.to_string().contains("LlmModelNotFound"), "{err}");
    let recorded = ledger.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].1.model, "claude-x");
    assert!(recorded[0].1.failed);
}

#[tokio::test]
async fn three_calls_in_one_invocation_open_the_session_once() {
    let port = Fake::answering("ok", "end_turn");
    let invocation = LlmInvocation::default();
    for _ in 0..3 {
        run(&port, &invocation, text_request()).await.unwrap();
    }
    assert_eq!(port.opens(), 1);
    assert_eq!(port.calls(), 3);
}

#[tokio::test]
async fn a_failed_open_is_reported_and_tried_again_on_the_next_call() {
    let port = Fake::answering("ok", "end_turn").failing_first_opens(1);
    let ledger = FakeLedger::default();
    let invocation = LlmInvocation::default();
    let err = run_with(&port, &ledger, &invocation, text_request())
        .await
        .unwrap_err();
    assert!(err.to_string().starts_with("LlmUnavailable: "), "{err}");
    assert_eq!(port.calls(), 0);
    let out = run_with(&port, &ledger, &invocation, text_request())
        .await
        .unwrap();
    assert_eq!(out["text"], "ok");
    assert_eq!(port.opens(), 2, "the failure was not kept");
    let recorded = ledger.recorded();
    assert_eq!(
        recorded.iter().map(|(_, u)| u.failed).collect::<Vec<_>>(),
        [true, false]
    );
}

#[tokio::test]
async fn a_paused_app_or_a_bad_request_opens_nothing() {
    let port = Fake::answering("ok", "end_turn");
    run_with(
        &port,
        &FakeLedger::paused(),
        &LlmInvocation::default(),
        text_request(),
    )
    .await
    .unwrap_err();
    run(&port, &LlmInvocation::default(), json!({}))
        .await
        .unwrap_err();
    assert_eq!(port.opens(), 0);
}

#[tokio::test]
async fn the_gate_is_asked_once_per_call_as_the_apps_function() {
    let port = Fake::answering("ok", "end_turn");
    let ledger = FakeLedger::default();
    run_with(&port, &ledger, &LlmInvocation::default(), text_request())
        .await
        .unwrap();
    assert_eq!(*ledger.admitted.lock().unwrap(), vec![caller()]);
    assert_eq!(port.calls(), 1);
}

#[tokio::test]
async fn the_session_is_opened_for_the_callers_workspace() {
    struct Workspaces(Mutex<Vec<Uuid>>);
    #[async_trait::async_trait]
    impl FunctionLlm for Workspaces {
        async fn open(
            &self,
            _db: &DatabaseConnection,
            workspace_id: Uuid,
        ) -> Result<Arc<dyn LlmSession>, LlmFailure> {
            self.0.lock().unwrap().push(workspace_id);
            Err(LlmFailure::Unavailable)
        }
    }
    let port = Workspaces(Mutex::new(Vec::new()));
    let db = DatabaseConnection::default();
    Caller {
        port: &port,
        gate: &FakeLedger::default(),
        db: &db,
        agent_name: "app:a/f@production".into(),
        caller: caller(),
        invocation: &LlmInvocation::default(),
        storage: &attachments::FakeStore::default(),
    }
    .complete(text_request())
    .await
    .unwrap_err();
    assert_eq!(*port.0.lock().unwrap(), vec![Uuid::from_u128(9)]);
}

#[path = "llm_attachments_tests.rs"]
mod attachments;
