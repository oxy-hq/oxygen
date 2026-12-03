//! Where an `api_tokens` row came from. Text in the table; constants here so
//! the writers agree. Moved here from `oxy_auth::token::credential::source`
//! (domain CA5), which re-exports this module at its old path.

/// Copied from `api_keys` by the migration.
pub const LEGACY_BACKFILL: &str = "legacy_backfill";
/// Copied from `api_keys` at first use (a key an older pod minted).
pub const LEGACY_LAZY: &str = "legacy_lazy";
/// Minted by `POST /api/{workspace_id}/api-keys`.
pub const LEGACY_ENDPOINT: &str = "legacy_endpoint";
/// Minted by `POST /api/user/tokens` — Account → Personal access tokens.
pub const UI: &str = "ui";
/// Minted by `POST /api/auth/cli/exchange` — `oxyc login`.
pub const OXYC_LOGIN: &str = "oxyc_login";
/// Minted by `POST /api/auth/oidc/exchange` — trusted access.
pub const OIDC: &str = "oidc";
/// Minted by `POST /api/auth/cli/exchange` (or a device-code poll) for a
/// code that asked for a token other than the login's — `oxyc tokens
/// create --sandbox-agent`, and `--org-service-account` (an `oxy_sat_`).
pub const OXYC: &str = "oxyc";
/// Minted by `POST /api/auth/cli/exchange` for a code approved as an
/// **agent token** (`super::agent`): an all-access personal token an
/// engineer's agent asked for, for hours. Fixed at mint, so the routes
/// that edit a token read this.
pub const OXYC_AGENT: &str = "oxyc_agent";
/// Minted by the custom-domain sign-in handoff
/// (`oxy_custom_apps::custom_domains::session`): one workspace, `Member` at
/// most, twelve hours, named `custom-domain:<domain>`. What a cookie on a
/// customer-owned domain carries, so that the domain's owner never holds a
/// visitor's login.
pub const CUSTOM_DOMAIN: &str = "custom_domain";
/// Written when an org admin approves a custom app's platform access
/// (`super::app_access`): the app's secretless row of kind `app`.
pub const APP_APPROVAL: &str = "app_approval";
