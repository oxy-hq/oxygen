//! Who a request names, as authorization reads it.
//!
//! Authentication holds the full record of a request's user (`oxy_auth`'s
//! `AuthenticatedUser`: a row status, a `chrono` expiry, `axum` refusals), and
//! this crate names none of that. What authorization reads of it is small: the
//! user's id, a label for its logs, and the [`CallerParts`] projection. So the
//! kernel states that much as a trait, [`Principal`], which authentication
//! implements for its user, and as one value, [`RequestPrincipal`], which
//! authentication attaches to a request beside the user, from the same user and
//! credential. A crate that decides access (`oxy-server-authz`) takes either,
//! and never names authentication (domain S5, 2026-12-02).
//!
//! **Data only, as [`CallerParts`] is.** Nothing here reads a credential; a
//! value built from invented parts claims whatever standing the parts claim.
//! Authentication builds them (`oxy_auth::request_principal`,
//! `oxy_auth::attach_user`), never a handler.

use std::convert::Infallible;

use uuid::Uuid;

use crate::CallerParts;

/// The principal behind a call: what authorization reads of the user a request,
/// a job or a lookup names.
///
/// `Send + Sync`, so an `async` fence over `&impl Principal` stays `Send`.
pub trait Principal: Send + Sync {
    /// The credential a call site may hold beside the principal: the request's
    /// credential marker, for authentication's user. Uninhabited for a
    /// [`RequestPrincipal`], whose credential is already in its parts.
    type Credential: Send + Sync;

    /// The user's id. For a request, the same value as
    /// [`CallerParts::user_id`].
    fn user_id(&self) -> Uuid;

    /// A human-readable label for logs. Never used to resolve a user: it is
    /// not unique.
    fn label(&self) -> &str;

    /// The caller parts, with `credential` when the call site has the
    /// request's marker in hand, otherwise the one the principal carries.
    fn caller_parts(&self, credential: Option<&Self::Credential>) -> CallerParts;
}

impl<P: Principal + ?Sized> Principal for &P {
    type Credential = P::Credential;

    fn user_id(&self) -> Uuid {
        (**self).user_id()
    }

    fn label(&self) -> &str {
        (**self).label()
    }

    fn caller_parts(&self, credential: Option<&Self::Credential>) -> CallerParts {
        (**self).caller_parts(credential)
    }
}

/// The authenticated requester, as authorization reads it from a request's
/// extensions: the [`CallerParts`] projection of the request's user and
/// credential, and the user's label.
///
/// Authentication attaches it beside the user, from the same two values, at
/// every point that attaches a user (`oxy_auth::attach_user`). A request
/// without one reads as unauthenticated: the reader refuses, as it refused a
/// request without a user.
#[derive(Clone, Debug)]
pub struct RequestPrincipal {
    parts: CallerParts,
    label: String,
}

impl RequestPrincipal {
    /// The requester `parts` describe, labelled `label`. Built by
    /// authentication's projection, never by hand.
    pub fn new(parts: CallerParts, label: String) -> Self {
        Self { parts, label }
    }

    /// The caller parts the request's user and credential project to.
    pub fn parts(&self) -> &CallerParts {
        &self.parts
    }
}

impl Principal for RequestPrincipal {
    type Credential = Infallible;

    fn user_id(&self) -> Uuid {
        self.parts.user_id
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn caller_parts(&self, _credential: Option<&Infallible>) -> CallerParts {
        self.parts.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn principal() -> RequestPrincipal {
        RequestPrincipal::new(
            CallerParts {
                user_id: Uuid::from_u128(9),
                email: "ada@example.com".into(),
                ..Default::default()
            },
            "ada@example.com".into(),
        )
    }

    #[test]
    fn a_request_principal_reads_back_the_parts_it_was_built_from() {
        let p = principal();
        assert_eq!(p.user_id(), Uuid::from_u128(9));
        assert_eq!(p.label(), "ada@example.com");
        let parts = p.caller_parts(None);
        assert_eq!(parts.user_id, Uuid::from_u128(9));
        assert_eq!(parts.email, "ada@example.com");
        assert!(parts.token.is_none() && parts.account.is_none());
    }

    #[test]
    fn a_reference_reads_as_the_principal_it_names() {
        let p = principal();
        let by_ref = &p;
        assert_eq!(Principal::user_id(&by_ref), p.user_id());
        assert_eq!(Principal::label(&by_ref), p.label());
    }
}
