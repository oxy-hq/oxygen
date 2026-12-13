use chrono::TimeZone;

use super::*;

fn key() -> UsageKey {
    UsageKey {
        app_id: Uuid::nil(),
        function_name: "read-bill".into(),
        environment: "production".into(),
    }
}

fn answer() -> LlmAnswer {
    LlmAnswer {
        text: "never kept".into(),
        model: "m-answered".into(),
        stop_reason: "end_turn",
        input_tokens: 11,
        output_tokens: 7,
        cache_read_tokens: 3,
        cache_write_tokens: 2,
    }
}

#[test]
fn an_answer_counts_under_the_model_that_answered() {
    let usage = Usage::of(Some("asked"), &Ok(answer()));
    assert_eq!(usage.model, "m-answered");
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

#[test]
fn a_failure_counts_under_the_name_asked_for_or_default_with_no_tokens() {
    let failed = || Err(LlmFailure::Failed { class: "timeout" });
    let asked = Usage::of(Some("gpt-9"), &failed());
    assert_eq!((asked.model.as_str(), asked.failed), ("gpt-9", true));
    assert_eq!(asked.input_tokens + asked.output_tokens, 0);
    let unnamed = Usage::of(None, &failed());
    assert_eq!(unnamed.model, "default");
    let missing = Usage::of(None, &Err(LlmFailure::ModelNotFound("x".into())));
    assert!(missing.failed, "a model that is not there is a failed call");
}

#[test]
fn the_upsert_adds_to_the_row_and_keys_it_by_utc_day() {
    let at = chrono::Utc
        .with_ymd_and_hms(2026, 12, 11, 23, 59, 59)
        .unwrap();
    let stmt = upsert_statement(&key(), &Usage::of(None, &Ok(answer())), at);
    for column in [
        "calls",
        "failed_calls",
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "cache_write_tokens",
    ] {
        let add = format!("{column} = app_llm_usage_daily.{column} + EXCLUDED.{column}");
        assert!(stmt.sql.contains(&add), "{column} must be additive");
    }
    assert!(
        stmt.sql
            .contains("GREATEST(app_llm_usage_daily.last_called_at, EXCLUDED.last_called_at)")
    );
    assert!(
        stmt.sql
            .contains("ON CONFLICT (app_id, function_name, environment, model, day)")
    );
    let values = stmt.values.expect("bound values").0;
    assert_eq!(values.len(), 11);
    assert_eq!(
        values[4],
        Value::from(chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap())
    );
}
