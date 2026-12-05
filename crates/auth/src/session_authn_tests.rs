//! [`SessionKeyAuthn`] is the session key exactly as `oxy-surface-core` used it
//! before the port (Q1 P3): a token either side signs verifies on the other,
//! and nothing signed with another key, or expired, verifies. The key cases
//! moved here from app-core's `cookie_session` tests with the key.

use chrono::Utc;
use jsonwebtoken::{EncodingKey, Header, Validation, decode, encode};
use oxy_shared::session_cookie::{Claims, SessionAuthn};

use super::SessionKeyAuthn;
use crate::ports::test_platform;
use crate::session_key::{self, Purpose};

/// The port, with this process's root fixed (`session_key::test_key`) so no
/// database is read.
fn root_installed() -> SessionKeyAuthn {
    let _ = session_key::test_key(Purpose::Session);
    SessionKeyAuthn::new(test_platform())
}

fn claims(sub: &str, exp_offset_secs: i64) -> Claims {
    let now = Utc::now().timestamp();
    Claims {
        sub: sub.to_string(),
        email: "a@example.test".to_string(),
        exp: (now + exp_offset_secs) as usize,
        iat: now as usize,
    }
}

fn signed_with(key: &[u8], claims: &Claims) -> String {
    encode(&Header::default(), claims, &EncodingKey::from_secret(key)).expect("encode")
}

#[tokio::test]
async fn what_the_port_signs_is_the_session_key_under_the_default_header() {
    let port = root_installed();
    let jwt = port
        .sign_session(&claims("user-a", 3600))
        .await
        .expect("sign");

    // As every reader that names the key directly decodes it (the built-in
    // authenticator, `/auth/session`, the mobile refresh).
    let key = session_key::decoding_key(&test_platform(), Purpose::Session)
        .await
        .expect("a key");
    let decoded = decode::<Claims>(&jwt, &key, &Validation::default()).expect("verifies");
    assert_eq!(decoded.header, Header::default());
    assert_eq!(decoded.claims.sub, "user-a");
    assert_eq!(decoded.claims.email, "a@example.test");

    // And it is not an OAuth `state`.
    let state_key = session_key::decoding_key(&test_platform(), Purpose::OAuthState)
        .await
        .expect("a key");
    assert!(decode::<Claims>(&jwt, &state_key, &Validation::default()).is_err());
}

#[tokio::test]
async fn a_token_signed_with_the_session_key_verifies_through_the_port() {
    let port = root_installed();
    let key = session_key::encoding_key(&test_platform(), Purpose::Session)
        .await
        .expect("a key");
    let jwt = encode(&Header::default(), &claims("user-b", 3600), &key).expect("encode");
    let verified = port.verify_session(&jwt).await.expect("verifies");
    assert_eq!(verified.sub, "user-b");
}

#[tokio::test]
async fn an_expired_forged_or_foreign_purpose_token_verifies_as_nobody() {
    let port = root_installed();
    let session = session_key::key(&test_platform(), Purpose::Session)
        .await
        .expect("a key");

    let expired = signed_with(&session, &claims("user-a", -3600));
    assert!(port.verify_session(&expired).await.is_none());

    // Signed with a key that is not this deployment's — the string every
    // session was once signed with among them.
    for not_ours in [&b"not-our-key"[..], &b"authentication_secret"[..]] {
        let forged = signed_with(not_ours, &claims("user-a", 3600));
        assert!(port.verify_session(&forged).await.is_none());
    }

    // This deployment's key, for another purpose.
    let state = session_key::key(&test_platform(), Purpose::OAuthState)
        .await
        .expect("a key");
    let other_purpose = signed_with(&state, &claims("user-a", 3600));
    assert!(port.verify_session(&other_purpose).await.is_none());

    assert!(port.verify_session("").await.is_none());
    assert!(port.verify_session("not.a.jwt").await.is_none());

    // The positive control, so the refusals above are about the token.
    let live = signed_with(&session, &claims("user-a", 3600));
    assert!(port.verify_session(&live).await.is_some());
}
