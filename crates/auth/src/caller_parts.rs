//! **The projection** from an authenticated request to the plain parts its
//! authorization caller is made of.
//!
//! Authentication knows its own credential, so it owns the one copy of this
//! mapping. `oxy_server_authz::Caller::of` builds its caller from it, and a
//! domain that authenticates a request itself (the custom-app gate, say)
//! builds the enforcement port's caller from it with
//! `contracts_authz::Caller::from_parts(caller_parts(..), authz)`. Moved here from
//! `oxy_server_authz::Caller::of` (C3a, 2026-11-28) with its body unchanged.

use oxy_authz::{
    CallerAccount, CallerParts, CallerToken, Principal, RequestPrincipal, StoredKind, UnixTime,
};

use crate::token::CredentialContext;
use crate::types::AuthenticatedUser;

/// The parts of the caller of a request: its authenticated user and the key or
/// token it used, if any. A legacy credential narrows nothing, so it reads as a
/// session does.
///
/// `credential` is the request's `CredentialContext` marker when the call site
/// has it in hand; otherwise the one the user carries is used — they are the
/// same value, set together by the auth entry points.
///
/// The token's expiry becomes a [`UnixTime`], and a configured service's
/// standing is read from its entry here, once.
pub fn caller_parts(
    user: &AuthenticatedUser,
    credential: Option<&CredentialContext>,
) -> CallerParts {
    let parts = credential
        .or(user.credential.as_ref())
        .map(credential_parts)
        .unwrap_or_default();
    with_user(parts, user.id, user.email.as_deref())
}

/// The parts a **credential** contributes to its caller: every field of
/// [`CallerParts`] but the user's, which are left empty for [`with_user`].
///
/// For a domain that authenticates through a port and fills in the user it
/// reads afterwards (the custom-app gate, which caches users without their
/// credential): `with_user(credential_parts(c), ..)` is exactly
/// [`caller_parts`] of that user with `c` attached. `caller_tests` pins it
/// against the projection's previous body.
pub fn credential_parts(credential: &CredentialContext) -> CallerParts {
    let token = credential.reach().map(|reach| CallerToken {
        id: credential.token_id,
        reach,
        expires_at: credential.expires_at.map(|at| UnixTime {
            secs: at.timestamp(),
            subsec_nanos: at.timestamp_subsec_nanos(),
        }),
    });
    let account = credential.is_service_account().then_some(CallerAccount {
        standing: credential.service_account,
    });
    let service = (credential.kind == StoredKind::Service)
        .then(|| crate::token::service::standing_of(credential.token_id))
        .flatten();
    CallerParts {
        user_id: uuid::Uuid::nil(),
        email: String::new(),
        token,
        account,
        app_publish: credential.app_publish.clone(),
        service,
    }
}

/// `parts` for the user `user_id` with address `email` (`""` for none).
pub fn with_user(parts: CallerParts, user_id: uuid::Uuid, email: Option<&str>) -> CallerParts {
    CallerParts {
        user_id,
        email: email.unwrap_or_default().to_owned(),
        ..parts
    }
}

/// Authorization reads the user through the kernel's [`Principal`]: its id, its
/// label, and [`caller_parts`]. So a crate that decides access takes
/// `&impl Principal` and never names this crate (domain S5).
impl Principal for AuthenticatedUser {
    type Credential = CredentialContext;

    fn user_id(&self) -> uuid::Uuid {
        self.id
    }

    fn label(&self) -> &str {
        AuthenticatedUser::label(self)
    }

    fn caller_parts(&self, credential: Option<&CredentialContext>) -> CallerParts {
        caller_parts(self, credential)
    }
}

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
