use super::*;
use serde_json::json;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_900_000_000, 0).unwrap()
}

fn body(value: serde_json::Value) -> MaintenanceBody {
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_pause_records_the_staff_member_and_needs_a_reason() {
    let change = change_of(
        body(json!({ "paused": true, "reason": " incident 42 " })),
        "ada@oxy.tech",
        now(),
    )
    .unwrap();
    assert_eq!(
        change,
        Change::Pause(Pause {
            reason: "incident 42".into(),
            paused_by: "ada@oxy.tech".into(),
            paused_until: None,
        })
    );
    let (status, message) = change_of(body(json!({ "paused": true })), "ada", now()).unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(message.contains("reason is required"), "{message}");
}

#[test]
fn a_resume_carries_nothing_else() {
    assert_eq!(
        change_of(body(json!({ "paused": false })), "ada", now()).unwrap(),
        Change::Resume
    );
    let (status, _) = change_of(
        body(json!({ "paused": false, "reason": "r" })),
        "ada",
        now(),
    )
    .unwrap_err();
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[test]
fn the_body_cannot_name_who_paused_it() {
    let spoofed = json!({ "paused": true, "reason": "r", "paused_by": "someone-else" });
    assert!(serde_json::from_value::<MaintenanceBody>(spoofed).is_err());
}

#[test]
fn each_failure_has_its_status_and_words() {
    let cases = [
        (MaintenanceError::Invalid("bad".into()), 400, "bad"),
        (MaintenanceError::TenantUnknown("acme".into()), 404, "acme"),
        (
            MaintenanceError::NoRoute,
            501,
            "Not available on this Airhouse build.",
        ),
        (MaintenanceError::Paused, 409, "Paused, resume first."),
        (MaintenanceError::Unauthorized, 502, "AIRHOUSE_ADMIN_TOKEN"),
        (MaintenanceError::Forbidden, 502, "AIRHOUSE_ADMIN_TOKEN"),
        (MaintenanceError::Upstream("down".into()), 502, "down"),
    ];
    for (err, code, words) in cases {
        let (status, message) = answer_for(&err);
        assert_eq!(status.as_u16(), code, "{err:?}");
        assert!(message.contains(words), "{err:?}: {message}");
    }
}

async fn engine(m: &str, p: &str, response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method(m))
        .and(path(p))
        .respond_with(response)
        .expect(1)
        .mount(&server)
        .await;
    server
}

fn client_of(server: &MockServer) -> AirhouseAdminClient {
    AirhouseAdminClient::new(server.uri(), "tok")
}

#[tokio::test]
async fn an_old_engine_reads_as_501() {
    let server = engine(
        "GET",
        "/admin/v1/tenants/acme/maintenance",
        ResponseTemplate::new(404),
    )
    .await;
    let (status, _) = read_maintenance(&client_of(&server), "acme")
        .await
        .unwrap_err();
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}

#[tokio::test]
async fn a_resume_reaches_the_engine_as_paused_false() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/admin/v1/tenants/acme/maintenance"))
        .and(body_json(json!({ "paused": false })))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "tenant": "acme", "paused": false })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let state = apply(&client_of(&server), "acme", Change::Resume)
        .await
        .unwrap();
    assert!(!state.paused);
}

#[tokio::test]
async fn a_run_on_a_paused_tenant_is_a_409() {
    let server = engine(
        "POST",
        "/admin/v1/tenants/acme/maintenance/run",
        ResponseTemplate::new(409),
    )
    .await;
    let (status, message) = request_run(&client_of(&server), "acme").await.unwrap_err();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(message, "Paused, resume first.");
}
