//! A react run no person can answer: an automation step (a delegation
//! child), a scheduled run, an auto-accept chat. It runs with no `ask_user`,
//! so it never parks, and stays so when it is re-driven or recovered, though
//! neither path is handed a human-input provider that says so.

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::react::ToolCallReq;
use agentic_core::task_executor::TaskExecutor;
use agentic_pipeline::executor::PipelineTaskExecutor;

use super::*;

/// The metadata a react run no person can answer is stamped with.
fn unattended() -> Value {
    json!({ "agent_id": AGENT, "runtime": "react", "can_ask": false })
}

/// A child run row as the coordinator inserts one: no metadata.
pub(super) async fn child_row(
    db: &DatabaseConnection,
    ws: Uuid,
    metadata: Option<Value>,
) -> String {
    let run_id = format!("child-{}", Uuid::new_v4());
    crud::insert_run(db, &run_id, QUESTION, None, "analytics", metadata, ws)
        .await
        .unwrap();
    run_id
}

/// Claims `run_id` as an automation step's agent task, the way the
/// coordinator hands a child to the executor (`parent_task_id` set, so the
/// executor injects `NoClarificationProvider`).
pub(super) async fn execute_child(
    db: &DatabaseConnection,
    host: &Arc<Host>,
    run_id: &str,
    extra: Option<Value>,
) -> ExecutingTask {
    let platform: Arc<dyn PlatformContext> = host.clone();
    let executor = PipelineTaskExecutor::bare(
        platform,
        db.clone(),
        &agentic_core::run_observers::RunObservers::none(),
    );
    let assignment = TaskAssignment {
        task_id: run_id.to_string(),
        parent_task_id: Some("parent".into()),
        run_id: run_id.to_string(),
        spec: TaskSpec::Agent {
            agent_id: AGENT.into(),
            question: QUESTION.into(),
            extra,
        },
        policy: None,
        claim_epoch: agentic_core::NO_CLAIM,
    };
    match executor.execute(assignment).await {
        Ok(task) => task,
        Err(e) => panic!("the child did not start: {e}"),
    }
}

/// The task's first outcome and every row it forwarded.
pub(super) async fn finish(mut task: ExecutingTask) -> (TaskOutcome, Vec<(String, Value)>) {
    let outcome = task.outcomes.recv().await.expect("an outcome");
    let mut rows = Vec::new();
    while let Some(row) = task.events.recv().await {
        rows.push(row);
    }
    (outcome, rows)
}

/// No call offered `ask_user`, no prompt told the model to call it, and
/// nothing parked.
fn assert_never_asked(host: &Host, rows: &[(String, Value)]) {
    let offered = host.offered();
    assert!(!offered.is_empty(), "the model was called");
    for names in &offered {
        assert!(!names.iter().any(|n| n == "ask_user"), "{names:?}");
    }
    for t in host.seen() {
        assert!(!t.system.contains("ask_user"), "{}", t.system);
        assert!(
            t.system
                .contains("No one can answer a question during this run")
        );
    }
    assert_eq!(count(rows, "awaiting_input"), 0, "{rows:?}");
    assert_eq!(count(rows, "react_suspended"), 0, "{rows:?}");
}

/// The answer a model that tries to ask anyway, then answers, ends with.
fn ask_then_reply() -> Vec<Decision> {
    vec![
        ask_user(),
        Decision::Reply(turn("2024 sold most {{result:r1|primary}}.", vec![])),
    ]
}

/// An automation step on a flagged org runs on react: its row is stamped
/// `runtime: react, can_ask: false`, a stray `ask_user` is an unknown tool,
/// and the outcome is what the automation parent reads (`step_decider` folds
/// `answer` alone): `Done` with the answer text, markers stripped.
#[tokio::test(flavor = "multi_thread")]
async fn react_child_runs_with_no_ask_user_and_answers_text() {
    let db = db().await;
    let ws = Uuid::new_v4();
    let run_id = child_row(&db, ws, None).await;
    let host = Host::new(true, ask_then_reply());
    let (outcome, rows) = finish(execute_child(&db, &host, &run_id, None).await).await;

    let TaskOutcome::Done { answer, metadata } = outcome else {
        panic!("expected Done, got {outcome:?}");
    };
    assert_eq!(answer, "2024 sold most.");
    assert_eq!(metadata, None);
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "not the fsm");
    let sink_reads = host.sink_reads.load(Ordering::SeqCst);
    assert!(
        sink_reads > 0,
        "react asks for the metric sink, as the fsm does"
    );
    assert_never_asked(&host, &rows);
    assert_eq!(count(&rows, "done"), 1, "{rows:?}");
    let refused = rows
        .iter()
        .find(|(t, p)| t == "react_tool_result" && p["name"] == "ask_user")
        .expect("the stray ask_user got a result");
    assert_eq!(refused.1["is_error"], true, "{refused:?}");
    let row = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    let metadata = row.metadata.unwrap();
    assert_eq!(metadata["runtime"], "react");
    assert_eq!(metadata["can_ask"], false);
}

/// An automation step that asks for SQL back (`output: { mode: sql }`) runs on
/// react and answers with the SQL it submits. Its row records the mode.
#[tokio::test(flavor = "multi_thread")]
async fn a_sql_step_is_stamped_and_answers_with_its_sql() {
    let db = db().await;
    let run_id = child_row(&db, Uuid::new_v4(), None).await;
    let host = Host::new(true, vec![submit("select 5 as n")]);
    let extra = json!({ "output_mode": "sql" });
    let task = execute_child(&db, &host, &run_id, Some(extra)).await;
    let (outcome, rows) = finish(task).await;

    assert_sql(&outcome, "select 5 as n");
    assert_eq!(count(&rows, "done"), 1, "{rows:?}");
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "not the fsm");
    let row = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    let metadata = row.metadata.unwrap();
    assert_eq!(metadata["runtime"], "react");
    assert_eq!(metadata["output_mode"], "sql");
}

/// A SQL step that replied in prose and then died is recovered as a SQL step:
/// the recorded prose is not its answer, and the model is asked to submit.
#[tokio::test(flavor = "multi_thread")]
async fn a_recovered_sql_step_never_answers_with_prose() {
    let db = db().await;
    let ws = Uuid::new_v4();
    let mut metadata = unattended();
    metadata["output_mode"] = json!("sql");
    let run_id = child_row(&db, ws, Some(metadata)).await;
    let prose = ReactEvent::ReactTurn {
        turn: turn("You could use select 1.", vec![]),
    };
    append(&db, &run_id, &[prose.to_row()]).await;
    lapse(&db, &run_id).await;

    let host = Host::new(true, vec![submit("select 1")]);
    recover_stranded(&db, ws, &host).await;
    let run = until(&db, &run_id, "the recovered step never ended", ended).await;
    assert_eq!(run.task_status.as_deref(), Some("done"));
    assert_eq!(run.answer.as_deref(), Some("select 1"));
    assert_eq!(host.seen().len(), 1, "one model call: the submission");
}

fn submit(sql: &str) -> Decision {
    let call = ToolCallReq {
        id: "s1".into(),
        name: "submit_sql".into(),
        input: json!({ "sql": sql }),
    };
    Decision::CallTools(turn("", vec![call]))
}

fn assert_sql(outcome: &TaskOutcome, sql: &str) {
    let TaskOutcome::Done { answer, .. } = outcome else {
        panic!("expected done, got {outcome:?}");
    };
    assert_eq!(answer, sql);
}

fn query(id: &str) -> ToolCallReq {
    ToolCallReq {
        id: id.into(),
        name: "query".into(),
        input: json!({ "sql": "SELECT 5 AS n" }),
    }
}

/// A first attempt that asked for a query and died before its result.
fn first_attempt() -> Vec<(String, Value)> {
    vec![
        ReactEvent::ReactTurn {
            turn: turn("", vec![query("q1")]),
        }
        .to_row(),
    ]
}

/// An automation step whose claim went back to the queue is claimed again,
/// on a host whose flag is now off: its log holds a react attempt, so it
/// continues on react, still with no `ask_user`.
#[tokio::test(flavor = "multi_thread")]
async fn react_redriven_child_stays_on_react_with_no_ask_user() {
    let db = db().await;
    let ws = Uuid::new_v4();
    let run_id = child_row(&db, ws, Some(unattended())).await;
    append(&db, &run_id, &first_attempt()).await;
    let host = Host::new(false, ask_then_reply());
    let (outcome, rows) = finish(execute_child(&db, &host, &run_id, None).await).await;

    assert!(
        matches!(outcome, TaskOutcome::Done { ref answer, .. } if answer == "2024 sold most."),
        "{outcome:?}"
    );
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "not the fsm");
    let sink_reads = host.sink_reads.load(Ordering::SeqCst);
    assert!(
        sink_reads > 0,
        "react asks for the metric sink, as the fsm does"
    );
    assert_eq!(host.engines_built.load(Ordering::SeqCst), 1);
    assert_eq!(count(&rows, "runtime_selected"), 0, "continued: {rows:?}");
    assert_never_asked(&host, &rows);
    let row = crud::get_run(&db, &run_id).await.unwrap().unwrap();
    let metadata = row.metadata.unwrap();
    assert_eq!(metadata["runtime"], "react");
    assert_eq!(metadata["can_ask"], false);
}

/// A run no person can answer, recovered after its process died: recovery
/// resumes it with no human-input provider, and it is rebuilt from its
/// stamp, with no `ask_user`, so it ends instead of parking.
#[tokio::test(flavor = "multi_thread")]
async fn react_recovered_run_no_person_can_answer_never_parks() {
    let db = db().await;
    let ws = Uuid::new_v4();
    let run_id = format!("react-{}", Uuid::new_v4());
    let metadata = Some(unattended());
    crud::insert_run(&db, &run_id, QUESTION, None, "analytics", metadata, ws)
        .await
        .unwrap();
    append(&db, &run_id, &first_attempt()).await;
    lapse(&db, &run_id).await;

    let host = Host::new(true, ask_then_reply());
    recover_stranded(&db, ws, &host).await;
    let run = until(&db, &run_id, "the recovered run never ended", ended).await;

    assert_eq!(
        run.task_status.as_deref(),
        Some("done"),
        "{:?}",
        run.error_message
    );
    assert_eq!(run.answer.as_deref(), Some("2024 sold most."));
    let rows = rows(&db, &run_id).await;
    assert_never_asked(&host, &rows);
    assert_eq!(count(&rows, "done"), 1, "{rows:?}");
    assert!(crud::get_suspension(&db, &run_id).await.unwrap().is_none());
}
