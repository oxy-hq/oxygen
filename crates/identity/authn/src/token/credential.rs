//! What admits a stored token row into the request's credential marker
//! (`oxy_authz::CredentialContext`, which moved to the kernel in Q1 P5): the
//! row helpers and the presented-format mapping.
//!
//! The pure check that admits a stored token row is [`super::admission`]. Its items are re-exported here, where they used to
//! live, so every `credential::` path still resolves.

use entity::{api_tokens, service_accounts};

/// Moved to `oxy-authz` (kernel vocabulary). One-release re-exports: import
/// them from `oxy_authz` instead; these paths go once the next release ships.
pub use oxy_authz::{AccountStanding, AppPublishGrant, AppSandboxGrant, StoredKind};
use uuid::Uuid;

use super::format::TokenFormat;

pub use super::admission::{
    Links, ReadGrants, Refusal, admit, blocked_orgs, read_grants, readable_grants,
};
pub use super::sandbox_admission::{SandboxAppHome, place_sandbox_apps};

/// Where a row came from: the `api_tokens.source` values. Defined in the
/// kernel (`oxy_authz::token_source`), so a domain that names a source names no
/// authentication crate.
pub use oxy_authz::token_source as source;

/// The state of the `service_accounts` row behind a token's principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountLink {
    /// The principal is a person: no account row was looked for.
    NotAccount,
    Active(AccountStanding),
    /// `disabled_at` is set: every token of the account is refused.
    Disabled,
    /// No row, or a row whose `org_role` this release does not know.
    Missing,
}

impl AccountLink {
    /// The link a looked-up row gives. An `org_role` other than `member` or
    /// `admin` is refused rather than guessed at.
    pub fn of(row: Option<&service_accounts::Model>) -> Self {
        let Some(row) = row else {
            return Self::Missing;
        };
        if row.disabled_at.is_some() {
            return Self::Disabled;
        }
        let admin = match row.org_role.as_str() {
            service_accounts::ROLE_MEMBER => false,
            service_accounts::ROLE_ADMIN => true,
            _ => return Self::Missing,
        };
        Self::Active(AccountStanding {
            org_id: row.org_id,
            admin,
        })
    }
}

/// Whether a stored row mirrors an `api_keys` row: a legacy key, or a token
/// the legacy endpoint minted. All-access with both standings, always. The
/// row's counterpart of `oxy_authz::CredentialContext::is_legacy`.
pub fn row_is_legacy(row: &api_tokens::Model) -> bool {
    oxy_authz::stored_row_is_legacy(&row.kind, row.legacy_api_key_id)
}

/// The `api_keys` id behind a legacy row. A legacy key's token id *is* its key
/// id; a legacy-endpoint token names it.
pub fn legacy_key_id(row: &api_tokens::Model) -> Uuid {
    oxy_authz::stored_legacy_key_id(row.id, row.legacy_api_key_id)
}

/// The format a token of this stored kind is presented in: what
/// [`expected_for`] maps back to this kind. `None` for a kind no presented
/// format resolves to — a legacy key, a configured service, which has no row,
/// and an app's own credential.
///
/// A free function, not a `StoredKind` method, since the type moved to
/// `oxy-authz` and `TokenFormat` stays here.
pub(super) fn presented_as(kind: StoredKind) -> Option<TokenFormat> {
    match kind {
        StoredKind::Personal => Some(TokenFormat::Personal),
        StoredKind::ServiceAccount => Some(TokenFormat::ServiceAccount),
        StoredKind::Ci => Some(TokenFormat::Ci),
        StoredKind::SandboxAgent => Some(TokenFormat::SandboxAgent),
        // An app's credential is built by the host in-process and no
        // presented token resolves to one (admission refuses it).
        StoredKind::LegacyKey | StoredKind::Service | StoredKind::App => None,
    }
}

/// The stored kind a presented credential must resolve to. `None` for a
/// format this release has no stored kind for — including, now, anything
/// that would resolve to [`StoredKind::LegacyKey`]: no presented format maps
/// to it any more, which is the second of the two locks on a legacy row (the
/// first being admission's outright refusal).
pub(super) fn expected_for(presented: TokenFormat) -> Option<StoredKind> {
    match presented {
        TokenFormat::Personal => Some(StoredKind::Personal),
        TokenFormat::ServiceAccount => Some(StoredKind::ServiceAccount),
        TokenFormat::Ci => Some(StoredKind::Ci),
        TokenFormat::SandboxAgent => Some(StoredKind::SandboxAgent),
        TokenFormat::LegacyPublish => None,
    }
}
