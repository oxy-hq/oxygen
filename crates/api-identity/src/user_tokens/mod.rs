//! Personal access tokens over HTTP (API-tokens design §3, §8 Phase 2).
//!
//! - `/api/user/tokens` — the caller's personal tokens **and** legacy keys:
//!   list, create, read, edit, extend, regenerate, revoke, activity
//!   ([`handlers`]), over [`service`];
//! - `GET /api/user/token-options` — what the create dialog may offer
//!   ([`options`]);
//! - `GET /api/{workspace_id}/api-tokens` — the tokens that can reach one
//!   workspace, for its admins ([`inventory`]);
//! - `GET|DELETE /api/auth/token` — the calling token, about itself
//!   ([`introspect`]);
//! - `POST /api/auth/browser-ticket` and its public `/redeem` — a personal
//!   token trades a one-time ticket for a browser session that acts as it
//!   ([`browser_session`]);
//! - `POST /api/auth/cli/authorize` and its public `/exchange` — `oxyc login`,
//!   and the same exchange minting a sandbox agent token ([`sandbox`]), an
//!   **agent token** ([`agent`]) or an org **service account's token**
//!   ([`service_account`]) the browser session approved ([`cli_login`]);
//! - `POST /api/auth/cli/device`, `/device/poll` and the session's
//!   `/device/requests/{user_code}` — the same approvals for a CLI no browser
//!   can reach, collected by polling ([`device_login`]);
//! - `/api/admin/standing-tokens` — every personal token that carries
//!   `platform` or `partner` standing, for the staff who govern staff access:
//!   list and revoke ([`standing_staff`], mounted by `admin::standing_tokens`).
//!
//! **Management is session-only** (§4.6): every `/api/user/…` route here takes
//! [`ManageTokens`], so a token cannot mint, widen, extend or revoke a token.
//! The standing-token staff routes take it too: they end other people's
//! credentials, so a credential cannot call them.
//! The introspection pair is the exception — it acts only on the credential
//! that calls it.
//!
//! **A legacy key is listed and never narrowed** (§3.5). Its owner may rename,
//! extend and revoke it; anything else answers 409 `legacy_immutable`. "Legacy"
//! is every row that mirrors `api_keys` — an `oxy_<hex>` key, and a token the
//! legacy `/api/{workspace_id}/api-keys` endpoint minted.

// `audit`, `access_audit`, `dto` and `view` are shared with the org's side of
// the same tokens (`api::org_api_access`): one wire shape and one
// lifecycle-event writer.
pub(crate) mod access_audit;
pub mod agent;
pub(crate) mod audit;
pub mod browser_session;
pub mod cli_login;
mod delivery_queue;
pub mod device_login;
pub(crate) mod dto;
pub mod error;
pub mod handlers;
pub mod hygiene;
pub mod introspect;
pub mod inventory;
pub mod leak;
mod login_lifetime;
pub mod options;
pub(crate) mod policy_cap;
mod policy_view;
mod reach;
pub(crate) mod recipients;
pub mod sandbox;
pub mod sandbox_describe;
pub(crate) mod sandbox_staff;
pub mod sandbox_staging;
mod service;
pub mod service_account;
pub(crate) mod standing_staff;
pub mod trust_policy_approval;
pub(crate) mod view;

use oxy_auth::extractor::{SESSION_REQUIRED, SessionAction};

/// The session-only gate on token management, with the contract's 403 body.
pub struct ManageTokens;

impl SessionAction for ManageTokens {
    const REFUSAL: &'static str = "managing API tokens requires a browser session";
    const CODE: Option<&'static str> = Some(SESSION_REQUIRED);
}
