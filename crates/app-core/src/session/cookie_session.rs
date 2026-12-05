//! Whose session cookie a request carries — read, never renewed.
//!
//! `GET /auth/session` answers "is there a session cookie" too, but it is a
//! hydration endpoint: it mints a fresh thirty-day token and cookie and writes
//! `last_login_at`. That is right for a browser arriving on a new origin and
//! wrong for a check a kiosk repeats every minute — it would slide an admin's
//! session forever and stretch a crew member's twelve-hour shift session
//! (`frontline::SHIFT_HOURS`) to thirty days. This module decodes and nothing
//! else.

use axum::http::HeaderMap;
use oxy_shared::session_cookie::{SessionAuthn, extract_session_cookie};

/// The user id (`sub`) of the `oxy_session` cookie on this request, when that
/// cookie holds a token the server would accept: signed with this deployment's
/// session key and not expired. `None` for no cookie, an empty one, a forged
/// one, an expired one — and when the key itself cannot be read, which is
/// answered as "no session" rather than as an error a probe has to handle.
///
/// The cookie alone. An `Authorization` header is ignored on purpose: the web
/// app attaches its stored bearer token to every call, and the question this
/// answers is whether the *cookie* still backs that token. The token is
/// verified through `session`, the session key's port ([`SessionAuthn`]); the
/// key cases (forged, expired, other purpose) are `oxy-authn`'s `session_authn` tests.
pub async fn session_cookie_user_id(
    session: &dyn SessionAuthn,
    headers: &HeaderMap,
) -> Option<String> {
    let jwt = extract_session_cookie(headers)?;
    session.verify_session(&jwt).await.map(|claims| claims.sub)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use oxy_shared::errors::OxyError;
    use oxy_shared::session_cookie::Claims;

    /// A port that accepts a token `ok:<sub>` and nothing else, so these tests
    /// are about which header is read, not about the key.
    struct Fake;

    #[async_trait::async_trait]
    impl SessionAuthn for Fake {
        async fn sign_session(&self, claims: &Claims) -> Result<String, OxyError> {
            Ok(format!("ok:{}", claims.sub))
        }

        async fn verify_session(&self, jwt: &str) -> Option<Claims> {
            jwt.strip_prefix("ok:").map(|sub| Claims {
                sub: sub.to_string(),
                email: String::new(),
                exp: 0,
                iat: 0,
            })
        }
    }

    fn headers(pairs: &[(&'static str, String)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[tokio::test]
    async fn a_valid_session_cookie_names_its_user() {
        let h = headers(&[("cookie", "oxy_kiosk=k.s; oxy_session=ok:user-a".into())]);
        assert_eq!(
            session_cookie_user_id(&Fake, &h).await.as_deref(),
            Some("user-a")
        );
    }

    #[tokio::test]
    async fn the_authorization_header_is_not_the_cookie() {
        // A bearer alone — the web app after `/api/logout` cleared the cookie.
        let h = headers(&[("authorization", "ok:user-a".into())]);
        assert_eq!(session_cookie_user_id(&Fake, &h).await, None);
        // Both, naming different people: the cookie's answer, not the bearer's.
        let h = headers(&[
            ("authorization", "ok:user-a".into()),
            ("cookie", "oxy_session=ok:user-b".into()),
        ]);
        assert_eq!(
            session_cookie_user_id(&Fake, &h).await.as_deref(),
            Some("user-b")
        );
    }

    #[tokio::test]
    async fn a_refused_or_empty_cookie_names_nobody() {
        let refused = headers(&[("cookie", "oxy_session=forged".into())]);
        assert_eq!(session_cookie_user_id(&Fake, &refused).await, None);
        let empty = headers(&[("cookie", "oxy_session=; x=y".into())]);
        assert_eq!(session_cookie_user_id(&Fake, &empty).await, None);
        assert_eq!(session_cookie_user_id(&Fake, &HeaderMap::new()).await, None);
    }
}
