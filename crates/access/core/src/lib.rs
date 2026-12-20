//! App-side authorization wiring. The decision layer itself lives in the
//! transport-agnostic [`oxy_authz`] crate; this module re-exports it so call sites use
//! `crate::server::authz::{Action, Resource, allows, enforce, ...}`, and adds the one
//! piece that can't live in the crate — the [`loader`] that fills
//! [`oxy_authz::PrincipalFacts`] from the database.
//!
//! Why the loader stays here: it reaches into app-specific primitives (org
//! membership, partner scope, the global-admin table). Moving it into `oxy-authz`
//! would make the crate depend back on `oxy-app` — a cycle. So the crate owns the
//! MODEL (portable), and the app owns FACT-LOADING (app-shaped).
//!
//! **Wiring a call site:** use [`enforce_guard`] (in a guard) or [`enforce_for`] (a
//! handler holding a DB handle), passing the shipped check as `existing_allow`. The
//! decision is `existing_allow && allows(..)`, so the model can only ever subtract, and
//! `existing_allow` is also the oracle the differential tests difference against. Call
//! [`require`] directly only where no legacy check exists — mapping [`oxy_authz::Denied`]
//! to 403 (or 404 for existence hiding).

pub use oxy_authz::*;

mod airdynamic_guards;
pub mod app_scope_guard;
pub mod assume;
pub mod assume_authority;
pub mod assume_liveness;
pub mod caller;
mod compile_check_guard;
mod enforcement;
pub mod globals;
pub mod loader;
pub mod org_context;
pub mod org_rows;
pub mod oxy_app_admin_guard;
pub mod oxy_owner_guard;
pub mod oxy_owner_or_app_admin_guard;
pub mod partner_authz;
mod partner_reach;
pub mod platform_access;
pub mod platform_cap_guard;
mod platform_db;
mod preview_guard;
pub mod role_guards;
pub mod staff;

#[cfg(test)]
mod differential;
#[cfg(test)]
mod no_database_tests;

use axum::http::Extensions;
use axum::http::request::Parts;
use uuid::Uuid;

pub use crate::caller::{Caller, cap_org_role, cap_workspace_role};
pub use crate::enforcement::{ServerAuthz, enforcer};
use crate::partner_authz::{PartnerCapability, PartnerScope};
pub use crate::platform_db::PlatformDatabase;
use entity::platform_db::PlatformDb;
use oxy_shared::errors::OxyError;

/// The principal's facts for THIS request, loaded once and memoized in the request's
/// extensions so repeated guard checks in a single request pay the load at most once.
///
/// `Ok(None)` means the facts are **unknown**: no authenticated user, or a lookup that
/// errored. It never means "this principal has no standing" — the caller decides what
/// unknown costs, and for [`enforce_guard`] that is deferring to the shipped check.
///
/// `Err` means the platform database could not be opened at all. That is not "unknown
/// facts" to defer on: [`enforce_guard`] refuses on it.
///
/// Only a successful load is memoized, so a blip on one guard doesn't pin an unknown
/// verdict onto every later guard in the same request.
pub async fn request_facts(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
) -> Result<Option<PrincipalFacts>, OxyError> {
    request_facts_in(&mut parts.extensions, platform).await
}

/// [`request_facts`] over the request's extensions, which is all it reads.
pub async fn request_facts_in(
    extensions: &mut Extensions,
    platform: &dyn PlatformDb<Error = OxyError>,
) -> Result<Option<PrincipalFacts>, OxyError> {
    if let Some(facts) = extensions.get::<PrincipalFacts>() {
        return Ok(Some(facts.clone()));
    }
    if Caller::from_extensions(extensions).is_none() {
        return Ok(None);
    }
    let db = platform_db::connect(platform).await?;
    Ok(request_facts_with(&db, extensions).await)
}

/// [`request_facts_in`] over a connection already open: what the enforcement port's
/// `request_facts` delegates to, for a domain that holds the extensions and a
/// connection but not this crate's `Parts`-taking guards. `None` is unknown, as above.
pub async fn request_facts_with(
    db: &sea_orm::DatabaseConnection,
    extensions: &mut Extensions,
) -> Option<PrincipalFacts> {
    if let Some(facts) = extensions.get::<PrincipalFacts>() {
        return Some(facts.clone());
    }
    // The caller is the user AND the credential the request arrived with, so an
    // API token's narrowing reaches every guard through these facts.
    //
    // A user with no email holds no platform standing, and that is the only
    // thing the loader reads an address for. `is_oxy_owner` refuses a blank
    // needle and `grant_of_email` short-circuits a blank key, so "" is the
    // established "no standing" value rather than a hole.
    let caller = Caller::from_extensions(extensions)?;
    let facts = loader::load_principal_facts(db, &caller).await?;
    extensions.insert(facts.clone());
    Some(facts)
}

/// **Enforce** one guard's ring: load the request's facts (memoized) and return
/// `existing_allow && allows(..)`. Wiring this into a guard makes the model binding for
/// every route that guard protects — which is why the nine role guards are the highest-
/// leverage call sites in the system.
///
/// Fail-safe by construction: if the facts are unknown — no authenticated user, **or a
/// lookup that errored** — we return `existing_allow` untouched rather than denying. A
/// query blip must not lock every tenant out of their org. The model only ever
/// subtracts, so that fallback cannot open a hole either.
///
/// That last case is the one that used to slip through. The loader averaged a failed
/// query into an empty set, which reads as the *fact* "belongs to no org" — so the model
/// denied and the conjunction 403'd a real org officer, never reaching this branch.
/// Unknown is now `None`, and lands here.
///
/// **No connection refuses.** When the platform database cannot be opened at all, the
/// guard does not defer: it answers `false`. The port is a required value (the router
/// cannot be built without it), so this branch is an outage, never a wiring gap.
pub async fn enforce_guard(
    parts: &mut Parts,
    platform: &dyn PlatformDb<Error = OxyError>,
    ask: Enforce<'_>,
) -> bool {
    enforce_guard_in(&mut parts.extensions, platform, ask).await
}

/// [`enforce_guard`] over the request's extensions, which is all it reads.
pub async fn enforce_guard_in(
    extensions: &mut Extensions,
    platform: &dyn PlatformDb<Error = OxyError>,
    ask: Enforce<'_>,
) -> bool {
    match request_facts_in(extensions, platform).await {
        Ok(Some(facts)) => enforce(
            ask.label,
            &facts,
            ask.action,
            &ask.resource,
            ask.existing_allow,
        ),
        Ok(None) => ask.existing_allow,
        Err(e) => {
            tracing::error!(
                target: "authz",
                label = ask.label,
                error = %e,
                "no platform database connection in the guard — refusing rather than deferring"
            );
            false
        }
    }
}

/// Enforce from a NON-guard call site that already holds a DB handle and the
/// [`Caller`]. Loads the caller's facts — capped by the API token the request arrived
/// with, if any — and returns `existing_allow && allows(..)`.
///
/// Unknown facts defer to `existing_allow` for a session, exactly as in
/// [`enforce_guard`]. For a **narrowing token** unknown facts deny: `existing_allow`
/// at these call sites is computed from the bearer's uncapped standing, so deferring
/// to it would hand the token its bearer's full reach for as long as the blip lasts.
///
/// Call sites on a hot path should instead load scoped facts
/// ([`loader::load_principal_facts_scoped`]) and call [`enforce`] directly, so they
/// don't pay for facts their ring never reads — see the custom-app data-plane gate.
/// If you do that, handle the `None` the same way: defer, don't deny.
pub async fn enforce_for(
    db: &sea_orm::DatabaseConnection,
    caller: &Caller,
    label: &str,
    action: Action,
    resource: Resource,
    existing_allow: bool,
) -> bool {
    match loader::load_principal_facts(db, caller).await {
        Some(facts) => enforce(label, &facts, action, &resource, existing_allow),
        None => existing_allow && !caller.reach().is_some_and(TokenReach::narrows),
    }
}

/// Of `orgs` — each paired with the caller's effective role there — the ones where the
/// caller may create a workspace: the same two halves `OrgWorkspaceProvisioner` asks.
/// An org Owner or Admin, **and** Oxy staff whose grant carries `OperatePlatform` over
/// that org (`Action::WorkspaceProvision`).
///
/// This is what `OrgResponse::may_provision_workspace` reports, so the web app shows the
/// "New workspace" control to exactly the people the server would admit. It exists
/// because `is_owner || is_app_admin` is true for every platform role: it cannot tell a
/// Global Admin from an App Operator, nor a grant scoped to other orgs from one that
/// reaches this org.
///
/// **UX only.** The guard re-decides on every call. Unknown facts answer "no" here,
/// the opposite of [`enforce_guard`]'s fallback: a hidden button is the safe direction
/// for a display field.
pub async fn workspace_provision_orgs(
    db: &sea_orm::DatabaseConnection,
    caller: &Caller,
    orgs: &[(Uuid, entity::org_members::OrgRole)],
) -> std::collections::HashSet<Uuid> {
    let officer_orgs: Vec<Uuid> = orgs
        .iter()
        .filter(|(_, role)| role_is_officer(role))
        .map(|(id, _)| *id)
        .collect();
    // The common case, a customer's own admin, is decided without loading any facts.
    if officer_orgs.is_empty() || !globals::platform_standing(db, caller).await.is_staff() {
        return Default::default();
    }
    match loader::load_principal_facts(db, caller).await {
        Some(facts) => provisionable(&facts, &officer_orgs),
        None => Default::default(),
    }
}

fn role_is_officer(role: &entity::org_members::OrgRole) -> bool {
    use entity::org_members::OrgRole;
    matches!(role, OrgRole::Owner | OrgRole::Admin)
}

/// The staff half of [`workspace_provision_orgs`], over facts already loaded.
fn provisionable(facts: &PrincipalFacts, org_ids: &[Uuid]) -> std::collections::HashSet<Uuid> {
    org_ids
        .iter()
        .copied()
        .filter(|id| allows(facts, Action::WorkspaceProvision, &Resource::org(*id)))
        .collect()
}

/// Translate the partner tier's capability enum into the authz vocabulary.
pub fn cap_of(cap: PartnerCapability) -> Cap {
    match cap {
        PartnerCapability::ManageMembers => Cap::ManageMembers,
        PartnerCapability::ManageApps => Cap::ManageApps,
        PartnerCapability::DevelopApps => Cap::DevelopApps,
        PartnerCapability::ViewAudit => Cap::ViewAudit,
        PartnerCapability::ManageBilling => Cap::ManageBilling,
        PartnerCapability::ManageSecrets => Cap::ManageSecrets,
        PartnerCapability::CreateOrgs => Cap::CreateOrgs,
        PartnerCapability::ManageOrgSettings => Cap::ManageOrgSettings,
    }
}

/// The action carrying `cap`'s ring.
pub fn partner_action(cap: PartnerCapability) -> Action {
    match cap {
        PartnerCapability::ManageMembers => Action::PartnerManageMembers,
        PartnerCapability::ManageApps => Action::PartnerManageApps,
        PartnerCapability::DevelopApps => Action::PartnerDevelopApps,
        PartnerCapability::ViewAudit => Action::PartnerViewAudit,
        PartnerCapability::ManageBilling => Action::PartnerManageBilling,
        PartnerCapability::ManageSecrets => Action::PartnerManageSecrets,
        PartnerCapability::CreateOrgs => Action::PartnerCreateOrgs,
        PartnerCapability::ManageOrgSettings => Action::PartnerManageOrgSettings,
    }
}

/// Facts for a decision that is ALREADY scoped to one partner — the console, where
/// `partner_middleware` resolved the [`PartnerScope`] (covering both a real operator and
/// a live assume session).
///
/// Pure and DB-free: the scope IS the standing, so there is nothing to load. `user_id`
/// is not read by any partner ring — the standing decides — so this is safe to build
/// without one.
fn partner_scope_facts(scope: &PartnerScope) -> PrincipalFacts {
    PrincipalFacts {
        partners: vec![PartnerStanding {
            partner_id: scope.partner_id,
            client_orgs: scope.org_ids.clone(),
            caps: PartnerCapability::ALL
                .into_iter()
                .filter(|c| scope.capabilities.allows(*c))
                .map(cap_of)
                .collect(),
        }],
        // The token the scope was resolved under decides with it: coverage, the
        // partner gate and the ceiling all apply in `allows`.
        token: scope.token.clone(),
        ..Default::default()
    }
}

/// Does the partner this scope is acting as hold `cap` — over `org_id` if given, or at
/// all if not?
///
/// This is the partner tier's decision, made by the same model as everything else. It
/// replaces the entirely separate decision engine the partner tier used to ship
/// (`partner_policy`), and is identical to it by construction rather than by luck:
/// the scope and the facts now come from the same standings
/// (`partner_authz::operated_partners` / `assumed_partners`), so the two cannot drift.
pub fn partner_allows(scope: &PartnerScope, org_id: Option<Uuid>, cap: PartnerCapability) -> bool {
    let facts = partner_scope_facts(scope);
    let resource = match org_id {
        // Scoped to a client: the capability must come from THIS partner, and the org
        // must be one of its clients.
        Some(org_id) => Resource::partner_client(org_id, scope.partner_id),
        // Capability-only (create-orgs, view-audit): the partner itself is the target.
        None => Resource::partner(scope.partner_id),
    };
    allows(&facts, partner_action(cap), &resource)
}
