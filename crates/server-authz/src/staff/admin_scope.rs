//! [`AdminScope`]: the caller's platform reach, resolved **once, at the gate**, and
//! handed to every staff handler as an extractor.
//!
//! ## Why at the gate
//!
//! [`scope`](super::scope) put the rule in one place, but every handler still had to
//! *remember to call it*: `deny_out_of_scope(&db, &actor, org_id)` on a by-id route,
//! `list_scope(&db, &actor)` on a listing. Forgetting is silent. When this landed,
//! `GET /admin/observability/orgs/{org_id}/{cost,apps,resources}` had no fence at all,
//! so a grant bounded to one org read any other org's cost, apps and resources.
//!
//! So the reach is now a request fact, not a handler's query:
//!
//! 1. **The staff door and the capability guard insert it.** Both already load the
//!    caller's platform facts to decide; they put the answer in the request's
//!    extensions as an [`AdminScope`] ([`AdminScope::insert_from_facts`]). No second read.
//! 2. **[`fence_path_ids`] refuses an out-of-scope id in the path** (`{org_id}`,
//!    `{workspace_id}`) with a 404 before the handler runs. It is mounted over the whole
//!    console, so a new `{org_id}` route is fenced by construction.
//! 3. **[`require_unbounded`] closes a platform-wide section** to bounded grants (the
//!    partner registry, feature flags, the routing manifest). A section declares that
//!    when it is mounted (`AdminSection::reach`), so the decision is made in one place.
//! 4. **Handlers take `AdminScope` as an extractor** for what the path can't express:
//!    a listing's filter ([`AdminScope::orgs`], [`AdminScope::sql_clause`]), ids in a
//!    body ([`AdminScope::require`]), or a resource whose org needs a lookup
//!    ([`AdminScope::require_workspace`]).
//!
//! ## The answers, said once
//!
//! * **404, never 403.** A bounded grant must not learn that an org exists by being
//!   refused it.
//! * **Unknown never reads as unbounded.** If the gate could not read the grant it
//!   inserts nothing, and the extractor answers **500**. The Global Owner is the one
//!   exception: their standing is the `OXY_OWNER` env list, which no outage takes away.
//! * **No standing reaches nothing.** A fence refuses and a listing comes back empty.
//!   This implements the 2026-10-03 ruling in `roles-and-authorization.md`, where the
//!   old fence let a caller with no standing through.
//! * **A row with no org is platform-level**: only an unbounded grant reaches it.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{Extensions, Request, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use oxy_authz::{PrincipalFacts, Scope};
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use crate::PlatformDatabase;

/// Where the caller's platform grant reaches. `orgs: None` is unbounded (an all-orgs
/// grant, or the Global Owner); `Some(orgs)` is exactly those orgs, and an empty set
/// reaches nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminScope {
    orgs: Option<Arc<[Uuid]>>,
}

impl AdminScope {
    /// Every org: an all-orgs grant, or the Global Owner.
    pub fn unbounded() -> Self {
        Self { orgs: None }
    }

    /// Exactly `orgs`. Empty reaches nothing.
    pub fn bounded(orgs: impl Into<Arc<[Uuid]>>) -> Self {
        Self {
            orgs: Some(orgs.into()),
        }
    }

    /// The model's answer (`PrincipalFacts::platform_scope`). `None`, meaning no
    /// platform standing at all, reaches nothing.
    pub fn from_scope(scope: Option<&Scope>) -> Self {
        match scope {
            Some(Scope::All) => Self::unbounded(),
            Some(Scope::Orgs(orgs)) => Self::bounded(orgs.clone()),
            None => Self::bounded(Vec::new()),
        }
    }

    /// Record the reach the gate just decided on. `facts: None` means the grant could
    /// not be read: nothing is inserted, so a handler that asks answers 500, except
    /// for the Global Owner, whose standing is the env list.
    pub fn insert_from_facts(
        extensions: &mut Extensions,
        facts: Option<&PrincipalFacts>,
        is_global_owner: bool,
    ) {
        let scope = match facts {
            Some(facts) => Self::from_scope(facts.platform_scope()),
            None if is_global_owner => Self::unbounded(),
            None => return,
        };
        extensions.insert(scope);
    }

    /// Resolve the reach without the gate: for a test that calls a handler directly,
    /// and for the few staff routes the door does not wrap. Same answers as the gate:
    /// the Global Owner is unbounded without a read, and an unreadable grant is 500.
    pub async fn resolve(
        db: &DatabaseConnection,
        actor: &impl oxy_authz::Principal,
    ) -> Result<Self, StatusCode> {
        let caller = crate::Caller::from_user(actor);
        if crate::globals::is_global_owner(&caller) {
            return Ok(Self::unbounded());
        }
        match crate::loader::load_platform_facts(db, &caller).await {
            Some(facts) => Ok(Self::from_scope(facts.platform_scope())),
            None => {
                tracing::error!(target: "authz", "platform grant unreadable resolving an admin scope; refusing");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }

    pub fn is_unbounded(&self) -> bool {
        self.orgs.is_none()
    }

    /// Does the grant reach `org_id`?
    pub fn reaches(&self, org_id: Uuid) -> bool {
        match &self.orgs {
            None => true,
            Some(orgs) => orgs.contains(&org_id),
        }
    }

    /// Refuse an org the grant does not reach, with the same 404 a missing row gets.
    pub fn require(&self, org_id: Uuid) -> Result<(), StatusCode> {
        if self.reaches(org_id) {
            Ok(())
        } else {
            Err(StatusCode::NOT_FOUND)
        }
    }

    /// [`Self::require`] for a resource whose org is nullable. A row with no org is
    /// platform-level, so only an unbounded grant reaches it.
    pub fn require_opt(&self, org_id: Option<Uuid>) -> Result<(), StatusCode> {
        match org_id {
            Some(org_id) => self.require(org_id),
            None => self.require_platform(),
        }
    }

    /// Refuse a platform-wide operation (a fleet sweep, a deployment-wide flag) for a
    /// bounded grant: its reach is every tenant at once.
    pub fn require_platform(&self) -> Result<(), StatusCode> {
        if self.is_unbounded() {
            Ok(())
        } else {
            Err(StatusCode::NOT_FOUND)
        }
    }

    /// Resolve a workspace's org and fence on it. A missing workspace answers the same
    /// 404 as an out-of-scope one, so the route cannot probe the directory.
    ///
    /// It reads the workspace for an unbounded grant too: the handlers that call it
    /// (a compile run, a health eval) rely on that read as their existence check, as
    /// they did on `scope::deny_out_of_scope_for_workspace` before #5026, and an
    /// unbounded caller naming a missing workspace gets the same 404. The path fence
    /// ([`fence_path_ids`]) does not call it for an unbounded grant, so it still reads
    /// nothing there.
    pub async fn require_workspace(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<(), StatusCode> {
        let workspace = entity::workspaces::Entity::find_by_id(workspace_id)
            .one(db)
            .await
            .map_err(|e| {
                tracing::error!(target: "authz", error = %e, "workspace unreadable on a scoped admin route");
                StatusCode::INTERNAL_SERVER_ERROR
            })?
            .ok_or(StatusCode::NOT_FOUND)?;
        self.require_opt(workspace.org_id)
    }

    /// The org ids a listing is narrowed to, `None` when unbounded. Put it **in the
    /// query**, before `LIMIT`/`OFFSET`, so a page is never short and a count never
    /// includes a row the caller cannot see.
    pub fn orgs(&self) -> Option<&[Uuid]> {
        self.orgs.as_deref()
    }

    /// [`Self::orgs`] as an owned vector, the shape `scope::list_scope` answered.
    pub fn org_vec(&self) -> Option<Vec<Uuid>> {
        self.orgs().map(<[Uuid]>::to_vec)
    }

    /// ` AND <column> = ANY($n)` for a bounded grant, the empty string for an
    /// unbounded one. See [`super::scope::org_scope_clause`].
    pub fn sql_clause(&self, column: &str, values: &mut Vec<sea_orm::Value>) -> String {
        super::scope::org_scope_clause(column, self.orgs(), values)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for AdminScope {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        from_extensions(&parts.extensions)
    }
}

/// The reach the gate recorded, or 500: either the route is not behind the staff door,
/// or the grant could not be read. Neither may read as unbounded.
fn from_extensions(extensions: &Extensions) -> Result<AdminScope, StatusCode> {
    extensions.get::<AdminScope>().cloned().ok_or_else(|| {
        tracing::error!(
            target: "authz",
            "no admin scope on the request: the route is outside the staff gate, or the grant was unreadable; refusing"
        );
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// The ids in the matched path that name a tenant.
#[derive(Debug, Default, PartialEq, Eq)]
struct PathIds {
    org: Option<Uuid>,
    workspace: Option<Uuid>,
}

impl PathIds {
    /// `{org_id}` and `{workspace_id}`, when present and parseable. An unparseable id
    /// is the handler's 400 to give; this layer only ever subtracts.
    async fn read(parts: &mut Parts) -> Self {
        let Ok(Path(params)) =
            Path::<HashMap<String, String>>::from_request_parts(parts, &()).await
        else {
            return Self::default();
        };
        let id = |key: &str| params.get(key).and_then(|v| Uuid::parse_str(v).ok());
        Self {
            org: id("org_id"),
            workspace: id("workspace_id"),
        }
    }
}

/// Refuse a request whose path names an org or a workspace the grant does not reach,
/// with a 404, before any handler runs.
///
/// Mounted over the whole staff console inside the door, which recorded the
/// [`AdminScope`]. An unbounded grant passes without a read. A bounded grant naming a
/// `{workspace_id}` costs one lookup of that workspace's org.
pub async fn fence_path_ids(
    State(platform): State<PlatformDatabase>,
    request: Request<Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let scope = from_extensions(request.extensions())?;
    if scope.is_unbounded() {
        return Ok(next.run(request).await);
    }
    let (mut parts, body) = request.into_parts();
    let ids = PathIds::read(&mut parts).await;
    let request = Request::from_parts(parts, body);

    if let Some(org_id) = ids.org {
        scope.require(org_id)?;
    }
    if let Some(workspace_id) = ids.workspace {
        let db = crate::platform_db::connect(&*platform).await.map_err(|e| {
            tracing::error!(target: "authz", error = %e, "no database connection in the path fence; refusing");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        scope.require_workspace(&db, workspace_id).await?;
    }
    Ok(next.run(request).await)
}

/// Close a platform-wide section to bounded grants: a 404 for anything but an
/// unbounded grant or the Global Owner.
pub async fn require_unbounded(request: Request<Body>, next: Next) -> Result<Response, StatusCode> {
    from_extensions(request.extensions())?.require_platform()?;
    Ok(next.run(request).await)
}

#[cfg(test)]
#[path = "admin_scope_tests.rs"]
mod tests;
