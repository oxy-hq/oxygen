//! `revoke_token`: a revoked credential answers true, an unknown one false,
//! and a service account that did not issue it is refused.

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::super::*;

#[tokio::test]
async fn test_revoke_token_204_returns_true() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/admin/v1/tenants/acme/tokens/eph_a1b2c3d4ef98"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let revoked = client
        .revoke_token("acme", "eph_a1b2c3d4ef98", TokenAuth::Admin)
        .await
        .unwrap();
    assert!(revoked);
}

#[tokio::test]
async fn test_revoke_token_404_returns_false() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/admin/v1/tenants/acme/tokens/eph_missing"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let revoked = client
        .revoke_token("acme", "eph_missing", TokenAuth::Admin)
        .await
        .unwrap();
    assert!(!revoked);
}

#[tokio::test]
async fn test_revoke_token_403_when_sa_did_not_issue() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/admin/v1/tenants/acme/tokens/eph_a1b2c3d4ef98"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_string("service account 'sa_other' did not issue this credential"),
        )
        .mount(&server)
        .await;

    let client = AirhouseAdminClient::new(server.uri(), "tok");
    let err = client
        .revoke_token(
            "acme",
            "eph_a1b2c3d4ef98",
            TokenAuth::ServiceAccount("ahsa_other_sa"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AirhouseError::Forbidden(_)));
}
