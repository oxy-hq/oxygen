use super::*;
use ::airhouse::stats::data_planes::DataPlanePool;
use proptest::prelude::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::tests::pool;

const TENANT: &str = "acme";
const ROUTE: &str = "/api/v1/diagnostics/acme";

fn on(pod: &str, until: &str, remaining: u64) -> Value {
    json!({"api": "v1", "pod": pod, "tenant": TENANT, "active": true,
        "types": ["http"], "until": until, "remaining_seconds": remaining,
        "entries_emitted": 10, "entries_dropped": 0})
}

fn off() -> Value {
    json!({"api": "v1", "pod": "dp-x", "tenant": TENANT, "active": false})
}

async fn pod_answering(verb: &str, template: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method(verb))
        .and(path(ROUTE))
        .respond_with(template)
        .mount(&server)
        .await;
    server
}

fn coded() -> Value {
    json!({"error": {"code": "not_found", "message": "no such tenant instance on this pod"}})
}

fn only(server: &MockServer) -> Vec<DataPlanePool> {
    vec![pool("serving", server)]
}

#[test]
fn minutes_are_one_to_thirty_or_none() {
    assert_eq!(validate_minutes(None).unwrap(), None);
    for m in [1, 5, 30] {
        assert_eq!(validate_minutes(Some(m)).unwrap(), Some(m as u32));
    }
    for m in [0, -1, 31, 3000, i64::MIN, i64::MAX] {
        let (status, why) = validate_minutes(Some(m)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST, "{m}");
        assert!(why.contains("from 1 to 30"), "{why}");
    }
}

#[test]
fn the_body_refuses_a_field_it_does_not_know() {
    assert!(serde_json::from_value::<DiagnosisRequest>(json!({"minutes": 5})).is_ok());
    assert!(serde_json::from_value::<DiagnosisRequest>(json!({})).is_ok());
    assert!(serde_json::from_value::<DiagnosisRequest>(json!({"minute": 5})).is_err());
}

/// Every engine answer, from a real pod over HTTP, is its own state: none is folded
/// into another and none is an error of Oxy's.
#[tokio::test]
async fn each_engine_answer_has_its_own_state() {
    let cases: Vec<(u16, Option<Value>, DiagnosisState)> = vec![
        (
            200,
            Some(on("dp-0", "2026-12-21T09:15:00Z", 200)),
            DiagnosisState::On,
        ),
        (200, Some(off()), DiagnosisState::Off),
        (404, Some(coded()), DiagnosisState::Idle),
        (404, None, DiagnosisState::Unsupported),
        (405, None, DiagnosisState::Unsupported),
        (403, None, DiagnosisState::Forbidden),
        (401, None, DiagnosisState::Rejected),
        (503, None, DiagnosisState::Unavailable),
        (500, None, DiagnosisState::Failed),
        (400, None, DiagnosisState::Failed),
    ];
    for (code, body, expected) in cases {
        let template = match &body {
            Some(b) => ResponseTemplate::new(code).set_body_json(b),
            None => ResponseTemplate::new(code),
        };
        for (verb, action) in [
            ("GET", DiagnosisAction::Read),
            ("POST", DiagnosisAction::On { minutes: None }),
            ("DELETE", DiagnosisAction::Off),
        ] {
            let server = pod_answering(verb, template.clone()).await;
            let got = run(&only(&server), TENANT, action).await;
            assert_eq!(got.state, expected, "{verb} HTTP {code}");
            assert_eq!(got.pods.len(), 1);
            assert_eq!(got.tenant, TENANT);
        }
    }
}

#[tokio::test]
async fn a_pod_nobody_answers_for_is_unreachable_and_says_why() {
    let pools = vec![DataPlanePool {
        name: "serving".into(),
        host: "127.0.0.1:1".into(),
    }];
    let got = run(&pools, TENANT, DiagnosisAction::Read).await;
    assert_eq!(got.state, DiagnosisState::Unreachable);
    assert_eq!(got.pods[0].outcome, PodOutcome::Unreachable);
    assert!(got.pods[0].message.is_some());
}

#[tokio::test]
async fn no_pools_is_no_pods_and_asks_nobody() {
    let got = run(&[], TENANT, DiagnosisAction::On { minutes: Some(5) }).await;
    assert_eq!(got.state, DiagnosisState::NoPods);
    assert!(got.pods.is_empty());
}

#[tokio::test]
async fn a_pool_that_cannot_be_resolved_is_unreachable_not_absent() {
    let pools = vec![DataPlanePool {
        name: "serving".into(),
        host: "no-such-host.invalid:8080".into(),
    }];
    let got = run(&pools, TENANT, DiagnosisAction::Read).await;
    assert_eq!(got.state, DiagnosisState::Unreachable);
    assert!(got.pods.is_empty());
    assert_eq!(got.pool_errors.len(), 1);
}

/// The tenant is on one pod, idle on another and the third is an older engine: the
/// pod that has it decides, and each pod is still listed with its own outcome.
#[tokio::test]
async fn pods_fold_to_the_one_that_has_the_switch_and_each_is_listed() {
    let live = pod_answering(
        "POST",
        ResponseTemplate::new(200).set_body_json(on("dp-0", "2026-12-21T09:15:00Z", 200)),
    )
    .await;
    let idle = pod_answering("POST", ResponseTemplate::new(404).set_body_json(coded())).await;
    let old = pod_answering("POST", ResponseTemplate::new(404)).await;
    let pools = vec![pool("a", &live), pool("b", &idle), pool("c", &old)];
    let got = run(&pools, TENANT, DiagnosisAction::On { minutes: Some(5) }).await;
    assert_eq!(got.state, DiagnosisState::On);
    let outcomes: Vec<_> = got.pods.iter().map(|p| p.outcome).collect();
    assert_eq!(
        outcomes,
        [PodOutcome::On, PodOutcome::Idle, PodOutcome::Unsupported]
    );
    assert_eq!(got.pods[0].pod, "dp-0");
    assert_eq!(got.until.as_deref(), Some("2026-12-21T09:15:00Z"));
    assert_eq!(got.remaining_seconds, Some(200));
}

#[tokio::test]
async fn the_latest_time_and_the_most_left_win_across_pods() {
    let a = pod_answering(
        "POST",
        ResponseTemplate::new(200).set_body_json(on("dp-0", "2026-12-21T09:15:00Z", 90)),
    )
    .await;
    let b = pod_answering(
        "POST",
        ResponseTemplate::new(200).set_body_json(on("dp-1", "2026-12-21T09:20:00+00:00", 390)),
    )
    .await;
    let got = run(
        &[pool("a", &a), pool("b", &b)],
        TENANT,
        DiagnosisAction::On { minutes: None },
    )
    .await;
    assert_eq!(got.until.as_deref(), Some("2026-12-21T09:20:00+00:00"));
    assert_eq!(got.remaining_seconds, Some(390));
}

#[tokio::test]
async fn the_minutes_asked_are_the_minutes_sent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(ROUTE))
        .and(body_json(json!({"minutes": 12})))
        .respond_with(ResponseTemplate::new(200).set_body_json(on(
            "dp-0",
            "2026-12-21T09:15:00Z",
            720,
        )))
        .expect(1)
        .mount(&server)
        .await;
    let got = run(
        &only(&server),
        TENANT,
        DiagnosisAction::On { minutes: Some(12) },
    )
    .await;
    assert_eq!(got.state, DiagnosisState::On);
}

#[tokio::test]
async fn a_pod_that_is_off_carries_no_time() {
    let server = pod_answering("DELETE", ResponseTemplate::new(200).set_body_json(off())).await;
    let got = run(&only(&server), TENANT, DiagnosisAction::Off).await;
    let out = serde_json::to_value(&got).unwrap();
    assert_eq!(out["state"], "off");
    assert!(out.get("until").is_none(), "{out}");
    assert!(out.get("remaining_seconds").is_none(), "{out}");
    assert!(out["pods"][0].get("until").is_none());
    assert_eq!(out["log_target"], "airhouse::diagnostics");
    assert_eq!(out["default_minutes"], 5);
    assert_eq!(out["max_minutes"], 30);
}

#[test]
fn the_precedence_among_refusals_is_the_documented_one() {
    use PodOutcome as P;
    let order = [
        (P::Forbidden, DiagnosisState::Forbidden),
        (P::Rejected, DiagnosisState::Rejected),
        (P::Unavailable, DiagnosisState::Unavailable),
        (P::Unreachable, DiagnosisState::Unreachable),
        (P::Failed, DiagnosisState::Failed),
        (P::Unsupported, DiagnosisState::Unsupported),
        (P::Idle, DiagnosisState::Idle),
    ];
    for (i, (outcome, state)) in order.iter().enumerate() {
        assert_eq!(headline(&[*outcome]), *state);
        // Every outcome after it in the list loses to it, in either order.
        for (later, _) in &order[i + 1..] {
            assert_eq!(
                headline(&[*later, *outcome]),
                *state,
                "{outcome:?} over {later:?}"
            );
        }
    }
    assert_eq!(
        headline(&[P::Unsupported, P::Idle]),
        DiagnosisState::Unsupported
    );
    assert_eq!(headline(&[]), DiagnosisState::NoPods);
}

fn any_outcome() -> impl Strategy<Value = PodOutcome> {
    use PodOutcome as P;
    prop::sample::select(vec![
        P::On,
        P::Off,
        P::Idle,
        P::Unsupported,
        P::Forbidden,
        P::Rejected,
        P::Unavailable,
        P::Unreachable,
        P::Failed,
    ])
}

proptest! {
    /// Order never matters, a pod that has the switch always decides, and the whole is
    /// never `on` or `off` unless some pod said so.
    #[test]
    fn the_headline_ignores_order_and_follows_the_pod_that_has_it(
        mut outcomes in proptest::collection::vec(any_outcome(), 0..8)
    ) {
        let state = headline(&outcomes);
        outcomes.reverse();
        prop_assert_eq!(headline(&outcomes), state);
        prop_assert_eq!(state == DiagnosisState::On, outcomes.contains(&PodOutcome::On));
        prop_assert_eq!(
            state == DiagnosisState::Off,
            !outcomes.contains(&PodOutcome::On) && outcomes.contains(&PodOutcome::Off)
        );
        prop_assert_eq!(state == DiagnosisState::NoPods, outcomes.is_empty());
    }
}

#[tokio::test]
async fn a_pod_that_is_off_drops_a_time_it_still_sent() {
    let stale = json!({"api": "v1", "pod": "dp-x", "tenant": TENANT, "active": false,
        "types": ["http"], "until": "2026-12-21T09:15:00Z", "remaining_seconds": 212});
    let server = pod_answering("GET", ResponseTemplate::new(200).set_body_json(stale)).await;
    let got = run(&only(&server), TENANT, DiagnosisAction::Read).await;
    let out = serde_json::to_value(&got).unwrap();
    assert_eq!(out["state"], "off");
    for key in ["until", "remaining_seconds"] {
        assert!(out.get(key).is_none(), "{key}: {out}");
        assert!(out["pods"][0].get(key).is_none(), "pod {key}: {out}");
    }
    assert!(
        out["pods"][0].get("types").is_none_or(|t| t == &json!([])),
        "{out}"
    );
}
