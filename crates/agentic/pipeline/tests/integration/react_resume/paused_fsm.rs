//! A run paused on the engine react replaced: answering or recovering it ends
//! it with one row that says to ask again. Nothing is rebuilt. With the org's
//! flag off that engine still runs, so the run resumes on it.

use super::*;

const ASK_AGAIN: &str =
    "This question was paused on an older version of the assistant. Please ask it again.";

/// A run the FSM parked on a question, awaiting its answer.
async fn paused(db: &DatabaseConnection, ws: Uuid) -> String {
    let run_id = format!("paused-fsm-{}", Uuid::new_v4());
    let metadata = Some(json!({ "agent_id": AGENT }));
    crud::insert_run(db, &run_id, QUESTION, None, "analytics", metadata, ws)
        .await
        .unwrap();
    park(db, &run_id).await;
    run_id
}

async fn park(db: &DatabaseConnection, run_id: &str) {
    let clarifying = SuspendedRunData {
        from_state: "clarifying".into(),
        original_input: QUESTION.into(),
        trace_id: run_id.into(),
        stage_data: json!({}),
        question: "Which year?".into(),
        suggestions: vec![],
    };
    crud::upsert_suspension(db, run_id, "Which year?", &[], &clarifying)
        .await
        .unwrap();
    crud::update_task_status(db, run_id, "awaiting_input", None)
        .await
        .unwrap();
}

async fn answer(db: &DatabaseConnection, ws: Uuid, run_id: &str, host: &Arc<Host>) {
    let queued = queue_answer(db, run_id, "2024").await.unwrap();
    assert_eq!(queued, QueuedAnswer::Queued);
    latency_pass(db, ws, host).await;
    until(db, run_id, "the answered run never ended", ended).await;
}

/// The run failed, its log holds the one row, and neither engine was built.
async fn assert_ended_once(db: &DatabaseConnection, run_id: &str, host: &Host) {
    let run = crud::get_run(db, run_id).await.unwrap().unwrap();
    assert_eq!(run.task_status.as_deref(), Some("failed"));
    let rows = rows(db, run_id).await;
    let errors: Vec<_> = rows.iter().filter(|(t, _)| t == "error").collect();
    assert_eq!(errors.len(), 1, "{rows:?}");
    assert_eq!(errors[0].1["message"], ASK_AGAIN);
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 0, "no fsm");
    assert_eq!(host.engines_built.load(Ordering::SeqCst), 0, "no react");
}

#[tokio::test(flavor = "multi_thread")]
async fn answering_a_paused_fsm_run_starts_and_ends_with_one_error_row() {
    let (db, ws) = (db().await, Uuid::new_v4());
    let run_id = paused(&db, ws).await;
    let host = Host::new(true, vec![]);
    answer(&db, ws, &run_id, &host).await;
    assert_ended_once(&db, &run_id, &host).await;
}

/// The same question answered again (a second tab, a retried request) reads
/// the end the run already has.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_answer_writes_no_second_row() {
    let (db, ws) = (db().await, Uuid::new_v4());
    let run_id = paused(&db, ws).await;
    let host = Host::new(true, vec![]);
    answer(&db, ws, &run_id, &host).await;
    park(&db, &run_id).await;
    answer(&db, ws, &run_id, &host).await;
    assert_ended_once(&db, &run_id, &host).await;
}

/// A process that died while it resumed such a run: recovery ends it the same
/// way.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_ends_a_paused_fsm_run_the_same_way() {
    let (db, ws) = (db().await, Uuid::new_v4());
    let run_id = paused(&db, ws).await;
    crud::update_run_running(&db, &run_id).await.unwrap();
    lapse(&db, &run_id).await;
    let host = Host::new(true, vec![]);
    recover_stranded(&db, ws, &host).await;
    until(&db, &run_id, "the recovered run never ended", ended).await;
    assert_ended_once(&db, &run_id, &host).await;
}

/// The rollback: with the flag off a start still runs the old engine, so its
/// question must be answerable.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_flag_off_a_paused_fsm_run_resumes_on_the_fsm() {
    let (db, ws) = (db().await, Uuid::new_v4());
    let run_id = paused(&db, ws).await;
    let host = Host::new(false, vec![]);
    answer(&db, ws, &run_id, &host).await;
    assert_eq!(host.fsm_params.load(Ordering::SeqCst), 1, "the old engine");
    assert_eq!(host.engines_built.load(Ordering::SeqCst), 0, "no react");
    let rows = rows(&db, &run_id).await;
    let told_to_ask_again = rows.iter().any(|(_, p)| p["message"] == ASK_AGAIN);
    assert!(!told_to_ask_again, "{rows:?}");
}
