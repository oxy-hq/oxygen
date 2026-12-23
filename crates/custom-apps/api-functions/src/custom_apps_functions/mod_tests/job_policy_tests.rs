use super::{function_task_policy, mail_task_policy};
use agentic_core::delegation::BackoffStrategy;
use serde_json::json;

#[test]
fn no_retries_block_is_none() {
    assert!(function_task_policy(&json!({ "route": true })).is_none());
}

#[test]
fn single_attempt_is_none() {
    // maxAttempts: 1 means "try once" — no retry policy.
    assert!(function_task_policy(&json!({ "retries": { "maxAttempts": 1 } })).is_none());
}

#[test]
fn maps_attempts_to_retries_and_exponential_backoff() {
    let policy = function_task_policy(&json!({
        "retries": { "maxAttempts": 3, "minTimeoutMs": 2000, "maxTimeoutMs": 40000 }
    }))
    .expect("expected a policy");
    let retry = policy.retry.expect("expected retry");
    // 3 attempts total = 2 retries after the first.
    assert_eq!(retry.max_retries, 2);
    match retry.backoff {
        BackoffStrategy::Exponential {
            initial_delay_ms,
            max_delay_ms,
        } => {
            assert_eq!(initial_delay_ms, 2000);
            assert_eq!(max_delay_ms, 40000);
        }
        other => panic!("expected exponential backoff, got {other:?}"),
    }
}

#[test]
fn defaults_backoff_window_when_omitted() {
    let policy = function_task_policy(&json!({ "retries": { "maxAttempts": 2 } })).expect("policy");
    match policy.retry.unwrap().backoff {
        BackoffStrategy::Exponential {
            initial_delay_ms,
            max_delay_ms,
        } => {
            assert_eq!(initial_delay_ms, 1000);
            assert_eq!(max_delay_ms, 30000);
        }
        other => panic!("expected exponential backoff, got {other:?}"),
    }
}

#[test]
fn caps_runaway_retry_count() {
    let policy =
        function_task_policy(&json!({ "retries": { "maxAttempts": 9999 } })).expect("policy");
    assert_eq!(
        policy.retry.unwrap().max_retries,
        oxy_custom_apps_runtime::function_manifest::MAX_JOB_RETRIES
    );
}

#[test]
fn a_mail_run_is_retried_unless_the_manifest_says_how_often() {
    let retries = |manifest| {
        mail_task_policy(&manifest)
            .and_then(|policy| policy.retry)
            .map(|retry| retry.max_retries)
    };
    let mail = json!({ "allowFrom": ["*@costco.com"] });
    assert_eq!(retries(json!({ "mail": mail })), Some(2), "three attempts");
    let once = json!({ "mail": mail, "retries": { "maxAttempts": 1 } });
    assert_eq!(retries(once), None, "a function may say it must run once");
    let five = json!({ "mail": mail, "retries": { "maxAttempts": 5 } });
    assert_eq!(retries(five), Some(4));
}
