//! **The projection** from an authenticated request to the plain parts its
//! authorization caller is made of, and [`AuthenticatedUser`]'s [`Principal`]
//! impl, which must live with the type (orphan rule).
//!
//! Moved here from `oxy_authn::caller_parts` (Q1 P5) with its body unchanged;
//! it was `oxy_server_authz::Caller::of`'s before that (C3a, 2026-11-28).
//! `oxy-authn`'s `caller_tests` still pins it against its earlier body.
//! Attaching a request's user (`oxy_authn::attach_user`) and the principal it
//! leaves beside it (`oxy_authn::request_principal`) stay authentication's.

use crate::{
    AuthenticatedUser, CallerAccount, CallerParts, CallerToken, CredentialContext, Principal,
    StoredKind, UnixTime,
};

/// The parts of the caller of a request: its authenticated user and the key or
/// token it used, if any. A legacy credential narrows nothing, so it reads as a
/// session does.
///
/// `credential` is the request's `CredentialContext` marker when the call site
/// has it in hand; otherwise the one the user carries is used — they are the
/// same value, set together by the auth entry points.
///
/// The token's expiry becomes a [`UnixTime`], and a configured service's
/// standing is the one its credential was given when it authenticated.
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
        .then(|| credential.service_standing())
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
