//! [`SessionKeyAuthn`]: the one production implementation of the kernel port
//! `oxy_shared::session_cookie::SessionAuthn`, the port a browser session's
//! JWT is signed and verified through (Q1 P3).
//!
//! It is this crate's session key ([`session_key`], [`Purpose::Session`])
//! under the default JWT header and validation: exactly what `oxy-surface-core`'s
//! session did itself before the port, so a token minted on either side of
//! the change verifies on the other. A kernel port with one shape, so this
//! infrastructure crate implements it directly; each surface builds it over
//! the `AuthPlatform` it already builds and hands it to app-core's session
//! functions.

use async_trait::async_trait;
use jsonwebtoken::{Header, Validation, decode, encode};
use oxy_shared::errors::OxyError;
use oxy_shared::session_cookie::{Claims, SessionAuthn};

use crate::ports::AuthPlatform;
use crate::session_key::{self, Purpose};

/// Signs and verifies the session JWT with this process's session key, read
/// through `platform`.
pub struct SessionKeyAuthn {
    platform: AuthPlatform,
}

impl SessionKeyAuthn {
    pub fn new(platform: AuthPlatform) -> Self {
        Self { platform }
    }
}

#[async_trait]
impl SessionAuthn for SessionKeyAuthn {
    async fn sign_session(&self, claims: &Claims) -> Result<String, OxyError> {
        let key = session_key::encoding_key(&self.platform, Purpose::Session).await?;
        encode(&Header::default(), claims, &key).map_err(|e| {
            tracing::error!("Failed to generate JWT token: {}", e);
            OxyError::AuthenticationError(format!("encode a session JWT: {e}"))
        })
    }

    async fn verify_session(&self, jwt: &str) -> Option<Claims> {
        let key = session_key::decoding_key(&self.platform, Purpose::Session)
            .await
            .ok()?;
        decode::<Claims>(jwt, &key, &Validation::default())
            .ok()
            .map(|data| data.claims)
    }
}

#[cfg(test)]
#[path = "session_authn_tests.rs"]
mod tests;
