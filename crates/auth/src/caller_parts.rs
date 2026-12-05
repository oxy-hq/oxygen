//! **Attaching a request's user.** The projection itself
//! (`oxy_authz::caller_parts`), its `Principal` impl and the user and
//! credential types moved to `oxy-authz` in Q1 P5; attaching them to a request
//! is authentication's act and stays here.

use oxy_authz::{AuthenticatedUser, CredentialContext, RequestPrincipal, caller_parts};

/// The request principal `user` and `credential` make: the [`caller_parts`]
/// projection and the user's label. What [`attach_user`] leaves beside the
/// user, for a test or a fixture that layers the two itself.
pub fn request_principal(
    user: &AuthenticatedUser,
    credential: Option<&CredentialContext>,
) -> RequestPrincipal {
    RequestPrincipal::new(caller_parts(user, credential), user.label().to_owned())
}

/// **The one way a request's user is attached.** Inserts the user as given,
/// the credential marker when there is one, and, from those same two values,
/// the [`RequestPrincipal`] that authorization reads (`oxy-server-authz`'s
/// guards and `Caller`). A request whose user was attached any other way has
/// no principal, and authorization refuses it as unauthenticated: it fails
/// closed, never open.
///
/// `user` is attached exactly as passed; a token entry point hands in
/// `user.with_credential(credential.clone())`, as it always did.
pub fn attach_user(
    extensions: &mut axum::http::Extensions,
    user: AuthenticatedUser,
    credential: Option<CredentialContext>,
) {
    extensions.insert(request_principal(&user, credential.as_ref()));
    extensions.insert(user);
    if let Some(credential) = credential {
        extensions.insert(credential);
    }
}

#[cfg(test)]
#[path = "caller_tests.rs"]
mod caller_tests;
