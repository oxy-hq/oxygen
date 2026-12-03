//! Customer-owned hostnames for custom apps — `app.acme.com` serving the
//! production environment of one app, exactly as its platform subdomain
//! `<org>--<slug>.customer-apps.<zone>` does.
//!
//! This module is the read side every request touches, so it lives beside the
//! other two host dispatchers ([`crate::custom_apps_host_dispatch`],
//! [`crate::org_host_dispatch`]):
//!
//! - [`normalize_domain`] — the one spelling a hostname is stored and looked up
//!   in, and the refusal of names that can never be a customer's (our own
//!   zones, IP literals, single labels, reserved suffixes);
//! - [`resolve`] — a request's `Host` → the app it serves, through a bounded
//!   60-second cache (negatives included), from **verified** rows only;
//! - [`CustomDomainCtx`] — the request extension the rewrite middleware attaches
//!   on a hit, so the serve path, the sign-in handoff and logout can tell a
//!   custom domain from the product host without parsing the `Host` again.
//!
//! The write side (claim, DNS proof, removal) is `oxy_custom_apps::custom_domains`.
//!
//! ## Why a request extension and not a header
//!
//! A custom domain is not structural — `app.acme.com` names nothing — so unlike
//! the platform subdomain it cannot be re-derived from the `Host` by a pure
//! function wherever it is needed. The middleware resolves it once and hands the
//! answer down in-process. A header would be forgeable by the client.
//!
//! ## Production only
//!
//! A custom domain serves the app's production environment. Staging and
//! sandboxes stay on their platform hosts, where the environment is part of the
//! host label; nothing here parses an environment, so
//! `custom_app_env_request` reads a custom domain as production, which it is.

use std::sync::OnceLock;
use std::time::Duration;

use entity::platform_db::PlatformDb;
use entity::prelude::{AppCustomDomains, Apps, Organizations};
use entity::{app_custom_domains, apps};
use oxy_shared::errors::OxyError;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

use oxy_shared::ttl_lru::TtlLru;

/// A request that arrived on a verified custom domain. Inserted into the
/// request extensions by
/// [`subdomain_rewrite_middleware`](crate::custom_apps_host_dispatch::subdomain_rewrite_middleware).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomDomainCtx {
    /// The normalized hostname the request arrived on.
    pub domain: String,
    pub app_id: Uuid,
    pub org_id: Uuid,
    /// The workspace the app is published from.
    pub project_id: Uuid,
    pub org_slug: String,
    pub app_slug: String,
}

pub use oxy_shared::hosts::custom_domain::{
    CHALLENGE_LABEL, CHALLENGE_PREFIX, DomainError, candidate_host_against, challenge_name,
    challenge_value, normalize_domain_against,
};

/// The hostname a customer points their domain's CNAME at, from
/// `OXY_CUSTOM_DOMAIN_TARGET` — the TLS edge that issues certificates on
/// demand (it asks `GET /api/custom-domains/tls-ask` first). `None` on a
/// deployment that has no such edge; the console then says so.
pub fn cname_target() -> Option<String> {
    crate::hosts::current().custom_domain_target.clone()
}

/// [`normalize_domain_against`] this deployment's own zones.
pub fn normalize_domain(input: &str) -> Result<String, DomainError> {
    normalize_domain_against(input, platform_zones())
}

/// [`candidate_host_against`] this deployment's own zones. `None` is the fast
/// path every product-host request takes — no lookup.
pub fn candidate_host(host: &str) -> Option<String> {
    candidate_host_against(host, platform_zones())
}

/// [`oxy_shared::hosts::HostsConfig::platform_zones`] of this process's hosts,
/// read once: the environment does not change under a running process, and
/// [`candidate_host`] runs on every request.
fn platform_zones() -> &'static [String] {
    static ZONES: OnceLock<Vec<String>> = OnceLock::new();
    ZONES.get_or_init(|| crate::hosts::current().platform_zones())
}

// ── Resolver ──────────────────────────────────────────────────────────────

const CACHE_TTL: Duration = Duration::from_secs(60);
/// Hard bound on cached hostnames, misses included: a spray of forged `Host`
/// headers evicts its own cold entries, not a live domain's.
const CACHE_MAX: usize = 4096;

fn cache() -> &'static TtlLru<String, Option<CustomDomainCtx>> {
    static C: OnceLock<TtlLru<String, Option<CustomDomainCtx>>> = OnceLock::new();
    C.get_or_init(|| TtlLru::new(CACHE_MAX, CACHE_TTL))
}

/// Drop this process's cached answer for `domain`. Called on every write to a
/// domain row; other replicas converge within [`CACHE_TTL`], as the
/// org-subdomain resolver does.
pub fn invalidate(domain: &str) {
    cache().remove(&domain.to_string());
}

/// Drop every cached answer in this process: an app's slug or org changed, so
/// any domain may now name a stale `(org, slug)`.
pub fn invalidate_all() {
    cache().clear();
}

/// The app a verified custom domain serves, for an already-normalized
/// [`candidate_host`]. A transient database failure is not cached: that
/// request is treated as an unknown host and the next one asks again.
///
/// `db` is the platform database, read only on a miss: the middleware passes
/// its [`crate::HostDispatch`] state's, every other caller the process's
/// (`oxy_platform::ProcessPlatformDb`).
pub async fn resolve(
    db: &dyn PlatformDb<Error = OxyError>,
    domain: &str,
) -> Option<CustomDomainCtx> {
    let key = domain.to_string();
    if let Some(hit) = cache().get(&key) {
        return hit;
    }
    resolve_fresh(db, domain).await
}

/// [`resolve`] from the database, never this replica's cache, refreshing the
/// cached answer on the way. For the sign-in handoff, which mints a token on
/// the workspace this names: another replica's move invalidates only its own
/// cache, and a token minted from a stale answer would carry a grant on the
/// workspace the app has left for its whole twelve hours.
pub async fn resolve_fresh(
    db: &dyn PlatformDb<Error = OxyError>,
    domain: &str,
) -> Option<CustomDomainCtx> {
    let key = domain.to_string();
    match resolve_from_db(db, domain).await {
        Ok(resolved) => {
            cache().insert(key, resolved.clone());
            resolved
        }
        Err(()) => None,
    }
}

/// `Ok(None)` is definitive (no verified row, or its app or org is gone).
async fn resolve_from_db(
    db: &dyn PlatformDb<Error = OxyError>,
    domain: &str,
) -> Result<Option<CustomDomainCtx>, ()> {
    let db = db.connect().await.map_err(|e| {
        tracing::warn!("custom domain resolve: db connect failed: {e}");
    })?;
    let row = AppCustomDomains::find()
        .filter(app_custom_domains::Column::Domain.eq(domain))
        .filter(app_custom_domains::Column::VerifiedAt.is_not_null())
        .one(&db)
        .await
        .map_err(|e| tracing::warn!("custom domain resolve: lookup failed: {e}"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let app = Apps::find()
        .filter(apps::Column::Id.eq(row.app_id))
        .one(&db)
        .await
        .map_err(|e| tracing::warn!("custom domain resolve: app lookup failed: {e}"))?;
    let Some(app) = app else {
        return Ok(None);
    };
    let org = Organizations::find_by_id(app.org_id)
        .one(&db)
        .await
        .map_err(|e| tracing::warn!("custom domain resolve: org lookup failed: {e}"))?;
    Ok(org.map(|org| CustomDomainCtx {
        domain: row.domain,
        app_id: app.id,
        org_id: org.id,
        project_id: app.project_id,
        org_slug: org.slug,
        app_slug: app.slug,
    }))
}
