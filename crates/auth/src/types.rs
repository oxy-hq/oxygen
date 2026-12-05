//! Request-extension markers authentication leaves on a request. The request's
//! user (`AuthenticatedUser`) moved to `oxy-authz` in Q1 P5; building one from
//! a `users` row is [`crate::user::authenticated_user_from_row`].

/// Request-extension marker: the request authenticated via an app publish token
/// (`oxypublish_...` bearer), not a session JWT/cookie or an API key.
///
/// App publish tokens are deliberately narrow — they authorize the customer-apps
/// admin surface only. This marker is what the scope-enforcement middleware
/// keys off to reject an app-publish-token request that targets any other route.
/// Its presence means "downstream must treat this identity as scope-limited."
#[derive(Debug, Clone)]
pub struct AppPublishTokenAuth {
    pub token_id: uuid::Uuid,
    /// Set for any **app-scoped** publish token — OIDC-minted (no human) or
    /// partner-minted (a real `created_by`, design §7). The publish path authorizes
    /// such a token strictly by this app id + the client's consent, so it is
    /// confined to that one app. `None` for an app-unscoped staff token.
    pub app_id: Option<uuid::Uuid>,
    /// Set iff this is an OIDC-minted machine token: the identity the exchange
    /// verified (the token's `name`). The request's user is then
    /// `oxy_authz::AuthenticatedUser::machine_publisher`, which has no `users` row, so
    /// anything recording "who did this" must write this, never that user's id.
    pub machine_identity: Option<String>,
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod types_tests;
