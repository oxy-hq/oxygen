use super::*;

#[test]
fn a_hold_needs_no_arguments_and_holds_until_released() {
    for payload in [Value::Null, json!({})] {
        assert_eq!(
            read_hold_request(&payload).unwrap(),
            HoldRequest {
                reason: String::new(),
                for_secs: None
            }
        );
    }
}

#[test]
fn the_reason_is_a_trimmed_label_of_at_most_200_characters() {
    let ok = read_hold_request(&json!({ "reason": "  daily budget spent  " })).unwrap();
    assert_eq!(ok.reason, "daily budget spent");
    assert!(read_hold_request(&json!({ "reason": "x".repeat(200) })).is_ok());
    let err = read_hold_request(&json!({ "reason": "x".repeat(201) })).unwrap_err();
    assert!(err.to_string().contains("TaskBadRequest"), "{err}");
    assert!(read_hold_request(&json!({ "reason": 7 })).is_err());
}

#[test]
fn for_seconds_is_a_minute_to_a_week() {
    for (secs, ok) in [
        (json!(59), false),
        (json!(60), true),
        (json!(21_600), true),
        (json!(604_800), true),
        (json!(604_801), false),
        (json!(-1), false),
        (json!(1.5), false),
        (json!("3600"), false),
    ] {
        assert_eq!(
            read_hold_request(&json!({ "forSeconds": secs })).is_ok(),
            ok,
            "{secs}"
        );
    }
    let kept = read_hold_request(&json!({ "forSeconds": 21_600 })).unwrap();
    assert_eq!(kept.for_secs, Some(21_600));
}

#[test]
fn hold_takes_an_object_or_nothing() {
    assert!(read_hold_request(&json!("budget")).is_err());
    assert!(read_hold_request(&json!([1])).is_err());
}

#[test]
fn the_answer_leaves_until_out_of_a_hold_with_no_end() {
    let since = chrono::DateTime::parse_from_rfc3339("2026-12-21T10:00:00+00:00").unwrap();
    let open = AppHold {
        reason: "budget".into(),
        held_by: "fn:drain/1".into(),
        since,
        until: None,
    };
    let answer = hold_answer(&open);
    assert_eq!(answer["held"], true);
    assert_eq!(answer["reason"], "budget");
    assert_eq!(answer["since"], "2026-12-21T10:00:00+00:00");
    assert!(answer.get("until").is_none(), "{answer}");
    assert!(
        answer.get("held_by").is_none(),
        "who held it stays the platform's: {answer}"
    );

    let bounded = AppHold {
        until: Some(since + chrono::Duration::hours(6)),
        ..open
    };
    assert_eq!(hold_answer(&bounded)["until"], "2026-12-21T16:00:00+00:00");
}
