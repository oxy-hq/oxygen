//! `target_agentic`'s tests, beside it so the module stays under its size
//! budget (depth agentic-4, B2).

use super::*;

/// The judge (`CorrectnessSolverMapper`) reads `submission.output` as the
/// actual answer and never reads `relevant_contexts` / `references`. Assert
/// the spike's builder produces exactly that shape — the same one the old
/// `OutputContainer::Single` → `TargetOutput` conversion yields.
#[test]
fn build_target_output_matches_single_container_shape() {
    let out = build_target_output("42 orders".to_string(), 12.5, 100, 20);
    assert_eq!(out.output, "42 orders");
    assert_eq!(out.task_description, None);
    assert!(out.relevant_contexts.is_empty());
    assert!(out.references.is_empty());
    assert_eq!(out.input_tokens, 100);
    assert_eq!(out.output_tokens, 20);
    assert_eq!(out.duration_ms, 12.5);
}

fn executed(query: &str, success: bool) -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Domain(AnalyticsEvent::QueryExecuted {
        query: query.to_string(),
        row_count: 0,
        duration_ms: 0,
        success,
        error: None,
        columns: vec![],
        rows: vec![],
        source: agentic_analytics::QuerySource::Llm,
        is_preagg: false,
        sub_spec_index: None,
        semantic_query: None,
    })
}

#[test]
fn captures_last_successful_query_only() {
    let mut slot = None;
    for (q, ok) in [("A", true), ("B", false), ("C", true)] {
        last_successful_sql(&executed(q, ok), &mut slot);
    }
    assert_eq!(slot.as_deref(), Some("C"));

    let mut slot = None;
    last_successful_sql(&executed("X", false), &mut slot);
    assert_eq!(slot, None);

    let start = || {
        AgenticEvent::Core(CoreEvent::LlmStart {
            state: "s".into(),
            prompt_tokens: 1,
            sub_spec_index: None,
        })
    };
    let rounds: u32 = [start(), start(), start(), executed("A", true)]
        .iter()
        .map(count_llm_round)
        .sum();
    assert_eq!(rounds, 3);
}

fn selected() -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Domain(AnalyticsEvent::RuntimeSelected {
        runtime: "react".into(),
    })
}

fn answer(sql: &str) -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Domain(AnalyticsEvent::AnswerResult {
        result_id: "r2".into(),
        sql: sql.into(),
    })
}

fn done() -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Core(CoreEvent::Done {
        trace_id: "t".into(),
    })
}

fn observe_all(events: &[AgenticEvent<AnalyticsEvent>]) -> RunUsage {
    let mut usage = RunUsage::default();
    events.iter().for_each(|e| usage.observe(e));
    usage
}

fn executed_from(
    query: &str,
    success: bool,
    source: agentic_analytics::QuerySource,
) -> AgenticEvent<AnalyticsEvent> {
    let mut ev = executed(query, success);
    if let AgenticEvent::Domain(AnalyticsEvent::QueryExecuted { source: s, .. }) = &mut ev {
        *s = source;
    }
    ev
}

/// The answer's source is the source of the result it cites, not of the
/// last execution: here the semantic `a` is cited after a raw `b` ran.
#[test]
fn answer_source_follows_the_cited_result() {
    use agentic_analytics::QuerySource::{Llm, Semantic};
    let usage = observe_all(&[
        selected(),
        executed_from("a", true, Semantic),
        executed_from("b", true, Llm),
        answer("a"),
        executed_from("c", true, Llm),
    ]);
    assert_eq!(usage.answer_source.as_deref(), Some("semantic"));

    let usage = observe_all(&[selected(), executed_from("a", true, Semantic), answer("z")]);
    assert_eq!(
        usage.answer_source, None,
        "an uncited SQL has no known source"
    );
}

/// Without an `AnswerResult` (the FSM), the last successful execution decides;
/// a failed one does not.
#[test]
fn answer_source_without_answer_result_is_last_success() {
    use agentic_analytics::QuerySource::{Llm, Semantic};
    let usage = observe_all(&[
        executed_from("a", true, Llm),
        executed_from("b", true, Semantic),
        executed_from("c", false, Llm),
    ]);
    assert_eq!(usage.final_sql.as_deref(), Some("b"));
    assert_eq!(usage.answer_source.as_deref(), Some("semantic"));
    assert_eq!(RunUsage::default().answer_source, None);
}

#[test]
fn answer_result_pins_final_sql() {
    let usage = observe_all(&[
        selected(),
        executed("a", true),
        answer("b"),
        executed("c", true),
    ]);
    assert_eq!(usage.final_sql.as_deref(), Some("b"));
    assert_eq!(usage.runtime.as_deref(), Some("react"));
}

/// A row that does not read back fails the case, naming the event type,
/// and the stream is still drained: no partial score.
#[tokio::test]
async fn an_undecodable_row_fails_the_case() {
    let (tx, rx) = mpsc::channel(8);
    let consumer = spawn_event_consumer(rx, Instant::now());
    tx.send(selected().serialize()).await.unwrap();
    tx.send(("no_such_event".to_string(), serde_json::json!({ "x": 1 })))
        .await
        .unwrap();
    tx.send(executed("a", true).serialize()).await.unwrap();
    drop(tx);
    let Err(event_type) = consumer.await.unwrap() else {
        panic!("an undecodable row was scored past");
    };
    assert_eq!(event_type, "no_such_event");
    let err = unscored(event_type).to_string();
    assert!(
        err.contains("`no_such_event`") && err.contains("not scored"),
        "{err}"
    );
}

/// `AnswerResult` follows the core `Done`; the consumer must keep reading.
#[tokio::test]
async fn answer_result_after_done_still_pins_final_sql() {
    let (tx, rx) = mpsc::channel(8);
    let consumer = spawn_event_consumer(rx, Instant::now());
    for ev in [selected(), executed("a", true), done(), answer("b")] {
        tx.send(ev.serialize()).await.unwrap();
    }
    drop(tx);
    let (usage, _, _, _) = consumer.await.unwrap().unwrap();
    assert_eq!(usage.final_sql.as_deref(), Some("b"));
    assert_eq!(usage.runtime.as_deref(), Some("react"));
}

fn selected_fsm() -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Domain(AnalyticsEvent::RuntimeSelected {
        runtime: "fsm".into(),
    })
}

/// The recorded runtime is the one the stream names, never assumed: an
/// agent with no `runtime:` key may run on either.
#[test]
fn the_recorded_runtime_is_the_one_the_run_selected() {
    assert_eq!(RunUsage::default().runtime, None);
    assert_eq!(observe_all(&[selected()]).runtime.as_deref(), Some("react"));
    let fsm = observe_all(&[selected_fsm()]).runtime;
    assert_eq!(fsm.as_deref(), Some("fsm"));
}

#[test]
fn fsm_run_keeps_last_successful_sql() {
    let usage = observe_all(&[
        selected_fsm(),
        executed("a", true),
        executed("b", false),
        executed("c", true),
    ]);
    assert_eq!(usage.final_sql.as_deref(), Some("c"));
    assert_eq!(usage.runtime.as_deref(), Some("fsm"));
}

#[test]
fn react_turn_records_provider_usage_not_the_estimate() {
    let usage = observe_all(&[
        selected(),
        AgenticEvent::Core(CoreEvent::LlmStart {
            state: "react".into(),
            prompt_tokens: 99_999,
            sub_spec_index: None,
        }),
        AgenticEvent::Core(CoreEvent::LlmEnd {
            state: "react".into(),
            output_tokens: 22,
            input_tokens: 111,
            cache_creation_input_tokens: 44,
            cache_read_input_tokens: 3333,
            duration_ms: 5,
            model: "m-1".into(),
            sub_spec_index: None,
            advisor_calls: 0,
            advisor_input_tokens: 0,
            advisor_output_tokens: 0,
        }),
    ]);
    assert_eq!((usage.input_tokens, usage.output_tokens), (111, 22));
    assert_eq!(usage.model.as_deref(), Some("m-1"));
    assert_eq!(usage.llm_rounds, 1);
}

#[test]
fn fsm_input_still_comes_from_llm_start() {
    let usage = observe_all(&[
        AgenticEvent::Core(CoreEvent::LlmStart {
            state: "s".into(),
            prompt_tokens: 500,
            sub_spec_index: None,
        }),
        AgenticEvent::Core(CoreEvent::LlmEnd {
            state: "s".into(),
            output_tokens: 7,
            input_tokens: 0,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
            duration_ms: 5,
            model: "m-0".into(),
            sub_spec_index: None,
            advisor_calls: 0,
            advisor_input_tokens: 0,
            advisor_output_tokens: 0,
        }),
    ]);
    assert_eq!((usage.input_tokens, usage.output_tokens), (500, 7));
    assert_eq!(usage.model.as_deref(), Some("m-0"));
}

#[test]
fn a_suspended_run_answers_with_its_question() {
    let asked = Err(format!(
        "{}Which region?",
        agentic_runtime::errors::CLARIFYING_QUESTION_PREFIX
    ));
    let (text, question) = answer_or_question(asked).unwrap();
    assert_eq!(text, "Which region?");
    assert_eq!(question.as_deref(), Some("Which region?"));
    let (text, question) = answer_or_question(Ok("42".into())).unwrap();
    assert_eq!((text.as_str(), question), ("42", None));
    let err = answer_or_question(Err("max iterations exceeded".into())).unwrap_err();
    assert_eq!(err.to_string(), "max iterations exceeded");
}

/// The observer sees the answer's events and not the reflection's.
#[tokio::test]
async fn the_observer_reads_the_answer_events_only() {
    let (tx, rx) = mpsc::channel(32);
    let consumer = spawn_event_consumer(rx, Instant::now());
    let call = |name: &str| {
        AgenticEvent::Core(CoreEvent::ToolCall {
            name: name.into(),
            input: "{}".into(),
            llm_duration_ms: 0,
            sub_spec_index: None,
        })
    };
    let enter = AgenticEvent::Core(CoreEvent::StateEnter {
        state: agentic_runtime::react::REFLECT_STATE.into(),
        revision: 0,
        trace_id: "t".into(),
        sub_spec_index: None,
    });
    for ev in [selected(), call("query"), enter, call("remember")] {
        tx.send(ev.serialize()).await.unwrap();
    }
    drop(tx);
    let (_, _, _, observer) = consumer.await.unwrap().unwrap();
    assert_eq!(observer.finish(None).tools, vec!["query"]);
}

#[test]
fn eval_memory_reads_its_two_variables_and_treats_empty_as_unset() {
    use std::ffi::OsString;
    let off = eval_memory(|_| None);
    assert!(off.is_off());
    let cold = eval_memory(|k| match k {
        "OXY_EVAL_MEMORY_WRITE" => Some(OsString::from("/tmp/n.jsonl")),
        "OXY_EVAL_MEMORY_READ" => Some(OsString::new()),
        _ => None,
    });
    assert_eq!(cold.read, None);
    assert_eq!(
        cold.write.as_deref(),
        Some(std::path::Path::new("/tmp/n.jsonl"))
    );
}

fn llm_end(state: &str, input: usize, output: usize) -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Core(CoreEvent::LlmEnd {
        state: state.into(),
        output_tokens: output,
        input_tokens: input,
        cache_creation_input_tokens: 0,
        cache_read_input_tokens: 0,
        duration_ms: 1,
        model: "m".into(),
        sub_spec_index: None,
        advisor_calls: 0,
        advisor_input_tokens: 0,
        advisor_output_tokens: 0,
    })
}

fn llm_start() -> AgenticEvent<AnalyticsEvent> {
    AgenticEvent::Core(CoreEvent::LlmStart {
        state: "react".into(),
        prompt_tokens: 0,
        sub_spec_index: None,
    })
}

#[tokio::test]
async fn the_reflection_turn_is_counted_apart_and_the_answer_sql_still_pins() {
    let (tx, rx) = mpsc::channel(32);
    let consumer = spawn_event_consumer(rx, Instant::now());
    let enter = AgenticEvent::Core(CoreEvent::StateEnter {
        state: agentic_runtime::react::REFLECT_STATE.into(),
        revision: 0,
        trace_id: "t".into(),
        sub_spec_index: None,
    });
    for ev in [
        selected(),
        llm_start(),
        llm_end("react", 10, 5),
        enter,
        llm_start(),
        llm_end(agentic_runtime::react::REFLECT_STATE, 100, 50),
        answer("select 5"),
    ] {
        tx.send(ev.serialize()).await.unwrap();
    }
    drop(tx);
    let (usage, timing, reflect, _) = consumer.await.unwrap().unwrap();
    assert_eq!((usage.input_tokens, usage.output_tokens), (10, 5));
    assert_eq!(usage.llm_rounds, 1);
    assert_eq!(usage.final_sql.as_deref(), Some("select 5"));
    let r = reflect.unwrap().finish(Instant::now());
    assert_eq!((r.llm_calls, r.input_tokens, r.output_tokens), (1, 100, 50));
    assert_eq!(timing.finish(Instant::now()).llm_calls, 1);
}
