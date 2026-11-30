use futures::stream::StreamExt;

use oxy::{
    config::{
        constants::{EVAL_METRICS_POSTFIX, EVAL_SOURCE},
        model::SolverKind,
    },
    exec_types::{Output, ProgressType, TargetOutput},
};
use oxy_shared::errors::OxyError;

use super::{
    EvalRun,
    correctness_solver::{parse_correctness_record, render_correctness_prompt},
    execution_solver::run_execution_solver,
    expectations,
    types::{Correctness, MetricKind, Record},
};

/// Score one metric over the target outputs, on the plain-async path (no
/// old-executor pipeline). The `.test.yml` entry point only ever builds
/// `SolverKind::Correctness`; the `Similarity` / `ContextRecall` solvers went
/// with the classic-agent eval retirement and are rejected here.
pub(super) async fn run_solver(
    execution_context: &EvalRun,
    solver_kind: SolverKind,
    outputs: Vec<(TargetOutput, TargetOutput)>,
    errors_with_expected: Vec<(String, TargetOutput)>,
    concurrency: usize,
) -> Result<MetricKind, OxyError> {
    let correctness_solver = match solver_kind {
        SolverKind::Correctness(s) => s,
        SolverKind::Execution(s) => {
            return run_execution_solver(
                execution_context,
                s,
                outputs,
                errors_with_expected,
                concurrency,
            )
            .await;
        }
        _ => {
            return Err(OxyError::ConfigurationError(
            "Only the correctness and execution solvers are supported; the similarity / context-recall solvers \
             were removed with the classic-agent eval retirement."
                .to_string(),
        ));
        }
    };

    let metric_context = execution_context.with_child_source(
        format!("{}-{}", execution_context.source.id, EVAL_METRICS_POSTFIX),
        EVAL_SOURCE.to_string(),
    );
    // The judge reaches the agentic LLM stack through the pipeline's one-shot
    // completer rather than building a provider client directly. Resolve the
    // model (explicit `model_ref`, else the project default) ONCE up front — so
    // a missing model/key fails fast before any judging, and the client is built
    // once and reused across pairs instead of per pair.
    let project_ctx = execution_context.project_ctx();
    let judge = agentic_ports::one_shot::prepare_one_shot(
        &*project_ctx,
        correctness_solver.model_ref.as_deref(),
        "eval-judge",
    )
    .await
    .map_err(OxyError::RuntimeError)?;
    let prompt_template = correctness_solver.prompt.to_string();
    let (outputs, ungraded): (Vec<_>, Vec<_>) = outputs
        .into_iter()
        .partition(|(actual, expected)| judges_answer(actual, expected));

    // Judge each (actual, expected) pair concurrently. `buffered` preserves
    // input order, though this arm no longer relies on it (each future pairs its
    // own record). Progress events are re-emitted on `metric_context` — the old
    // `ExecutableBuilder` concurrency wrapper drove the "Judging responses" bar
    // (service/eval.rs) and the Test Dashboard SSE series (service/test.rs) via
    // exactly these. Telemetry writes are best-effort.
    let total = outputs.len();
    if let Err(e) = metric_context
        .write_progress(ProgressType::Started(Some(total)))
        .await
    {
        tracing::warn!("eval: failed to emit judging progress Started: {e}");
    }
    let mut stream = futures::stream::iter(outputs)
        .map(|(actual, expected)| {
            let judge = judge.clone();
            let prompt_template = prompt_template.clone();
            let metric_context = metric_context.clone();
            async move {
                let prompt = render_correctness_prompt(
                    &metric_context,
                    &prompt_template,
                    &actual,
                    &expected,
                )?;
                // The rendered prompt is self-contained; send it as the single
                // user turn (empty system) so every vendor gets a user message.
                let response = judge
                    .complete("", &prompt)
                    .await
                    .map_err(OxyError::RuntimeError)?;
                judged_record(response, &actual, &expected)
            }
        })
        .buffered(concurrency.max(1));
    let mut judged: Vec<Result<Record, OxyError>> = Vec::with_capacity(total);
    while let Some(record) = stream.next().await {
        if let Err(e) = metric_context
            .write_progress(ProgressType::Updated(1))
            .await
        {
            tracing::warn!("eval: failed to emit judging progress Updated: {e}");
        }
        judged.push(record);
    }
    if let Err(e) = metric_context.write_progress(ProgressType::Finished).await {
        tracing::warn!("eval: failed to emit judging progress Finished: {e}");
    }
    let mut records = judged
        .into_iter()
        .collect::<Result<Vec<Record>, OxyError>>()?;

    for (actual, expected) in &ungraded {
        records.push(ungraded_record(actual, expected));
    }
    // Errored runs count as FAILs so the denominator is correct.
    for (error_msg, expected) in &errors_with_expected {
        records.push(errored_record(error_msg, expected));
    }

    Ok(MetricKind::Correctness(Correctness::from_records(records)))
}

/// The judge reads this run's answer: the run answered, and the case has an
/// `expected` to compare it with.
fn judges_answer(actual: &TargetOutput, expected: &TargetOutput) -> bool {
    expectations::grades_answer(actual, expected, !expected.output.trim().is_empty())
}

/// One judged run: the judge's verdict, with the case and the agent's answer.
pub(super) fn judged_record(
    response: String,
    actual: &TargetOutput,
    expected: &TargetOutput,
) -> Result<Record, OxyError> {
    let mut record = parse_correctness_record(Output::Text(response))?;
    record.prompt = expected.task_description.clone();
    record.expected = Some(expected.output.clone());
    record.actual_output = Some(actual.output.clone());
    record.references = actual.references.clone();
    record.duration_ms = actual.duration_ms;
    record.input_tokens = actual.input_tokens;
    record.output_tokens = actual.output_tokens;
    expectations::check_judged(&mut record, actual, expected);
    Ok(record)
}

/// One run whose answer text is not judged (it asked the question its case
/// expects, or the case has no `expected`): graded on its expectations alone.
pub(super) fn ungraded_record(actual: &TargetOutput, expected: &TargetOutput) -> Record {
    let base = Record {
        prompt: expected.task_description.clone(),
        expected: Some(expected.output.clone()).filter(|e| !e.trim().is_empty()),
        actual_output: Some(actual.output.clone()),
        duration_ms: actual.duration_ms,
        input_tokens: actual.input_tokens,
        output_tokens: actual.output_tokens,
        ..Record::default()
    };
    expectations::ungraded_judged(base, actual, expected)
}

/// A run that errored before answering counts as a FAIL, so the denominator
/// is correct.
pub(super) fn errored_record(error_msg: &str, expected: &TargetOutput) -> Record {
    Record {
        cot: format!("Run failed with error: {error_msg}"),
        choice: "FAIL".to_string(),
        score: 0.0,
        prompt: expected.task_description.clone(),
        expected: Some(expected.output.clone()),
        actual_output: Some(format!("[ERROR] {error_msg}")),
        references: vec![],
        duration_ms: 0.0,
        input_tokens: 0,
        output_tokens: 0,
        soft_f1: None,
        llm_rounds: 0,
        final_sql: None,
        judge_verdict: None,
        judge_reason: None,
        answer_text: None,
        gold_preview: None,
        timing: None,
        runtime: None,
        model: None,
        observed: None,
        unmet_expectations: vec![],
    }
}
