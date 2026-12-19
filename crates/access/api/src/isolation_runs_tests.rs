use super::*;

#[test]
fn no_kind_reads_every_isolated_kind_and_a_known_kind_reads_itself() {
    assert_eq!(
        kind_filter(None).unwrap(),
        vec!["isolation_agent", "isolation_probe"]
    );
    assert_eq!(kind_filter(Some("")).unwrap(), kind_filter(None).unwrap());
    assert_eq!(
        kind_filter(Some("isolation_probe")).unwrap(),
        vec!["isolation_probe"]
    );
}

/// A typo or another run kind is refused, not answered with an empty page that
/// reads as "no runs", and never widens the read past the isolated kinds.
#[test]
fn an_unknown_kind_is_a_400() {
    for kind in ["compile", "isolation", "airway", "isolation_agent "] {
        let refused = kind_filter(Some(kind)).unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{kind}");
    }
}

#[test]
fn the_window_is_one_to_ninety_days_and_a_week_by_default() {
    assert_eq!(window_days(None).unwrap(), 7);
    assert_eq!(window_days(Some(1)).unwrap(), 1);
    assert_eq!(window_days(Some(90)).unwrap(), 90);
    for days in [0, 91, u32::MAX] {
        assert_eq!(
            window_days(Some(days)).unwrap_err().status(),
            StatusCode::BAD_REQUEST,
            "{days}"
        );
    }
}

#[test]
fn a_page_is_one_to_a_hundred_rows_and_a_huge_page_does_not_overflow() {
    assert_eq!(paginate(None, None).limit, 50);
    assert_eq!(paginate(None, Some(0)).limit, 1);
    assert_eq!(paginate(None, Some(10_000)).limit, 100);
    assert_eq!(paginate(Some(0), None).offset, 0);
    assert_eq!(paginate(Some(3), Some(20)).offset, 40);
    assert_eq!(paginate(Some(u64::MAX), Some(100)).offset, i64::MAX);
}

/// The JSON path reads only a number, so a report of another shape (a string
/// where a number was) is NULL, not a cast error that fails the whole page.
#[test]
fn a_report_field_is_read_only_when_it_is_a_number() {
    let sql = num("model_calls,calls");
    assert!(
        sql.contains("jsonb_typeof(ar.task_metadata #> '{model_calls,calls}') = 'number'"),
        "{sql}"
    );
    assert!(
        sql.contains("(ar.task_metadata #>> '{model_calls,calls}')::float8"),
        "{sql}"
    );
}

/// Postgres uses the partial index only when the query states its predicate
/// literally; a bound `= ANY($1)` alone never implies it.
#[test]
fn both_reads_state_the_isolated_index_predicate() {
    use agentic_runtime::migration::{ISOLATED_RUNS_INDEX_SQL, ISOLATED_RUNS_PREDICATE};
    for sql in [list_sql(""), summary_sql("")] {
        assert!(
            sql.contains(&format!("WHERE ar.{ISOLATED_RUNS_PREDICATE}")),
            "{sql}"
        );
    }
    for kind in KINDS {
        assert!(
            ISOLATED_RUNS_PREDICATE.contains(&format!("'{kind}'")),
            "{kind} is not indexed"
        );
    }
    assert!(ISOLATED_RUNS_INDEX_SQL.contains("(created_at DESC, id DESC)"));
}

/// Model calls come from the proxy's tally, so a failed run (no report) has them.
#[test]
fn model_calls_are_read_from_the_proxy_tally_not_the_report() {
    for sql in [list_sql(""), summary_sql("")] {
        assert!(
            sql.contains("FROM isolation_run_tokens t WHERE t.run_id = ar.id"),
            "{sql}"
        );
        assert!(!sql.contains("model_calls,calls"), "{sql}");
    }
}
