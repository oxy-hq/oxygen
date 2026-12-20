//! `POST /api/admin/access/explain` — why a person may, or may not, do a thing.
//!
//! The verdict and the reason come from `oxy_authz::explain`, which asks `allows()`
//! itself; this file only loads the person's facts, builds the resource the way the
//! call sites do, and names what the model found. Same door as the user directory
//! (`manage_members`), and the target is fenced as a by-id read is.
//!
//! It explains the model. A route's own check can still refuse what the model allows,
//! a token narrows further, and partner-console decisions are not asked here; the
//! response says so in `caveats`.

use axum::http::StatusCode;
use axum::{Json, Router, routing::post};
use entity::{apps, org_members, organizations, users, workspaces};
use oxy_access::loader::load_principal_facts;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_access::staff::delegation::Refusal;
use oxy_authz::{Action, EnvFacet, FactGroup, PrincipalFacts, Resource, TargetKind, explain};
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn router() -> Router {
    Router::new().route("/access/explain", post(explain_access))
}

#[derive(Deserialize)]
pub struct ExplainBody {
    pub user_id: Uuid,
    pub action: String,
    pub target: TargetBody,
    /// `production` or `staging`, for an app target. Omitted names none.
    #[serde(default)]
    pub environment: Option<String>,
}

#[derive(Deserialize)]
pub struct TargetBody {
    pub kind: String,
    #[serde(default)]
    pub id: Option<Uuid>,
}

#[derive(Serialize)]
pub struct FactEntry {
    pub fact: &'static str,
    pub label: String,
}

#[derive(Serialize)]
pub struct Explained {
    pub allowed: bool,
    pub action: &'static str,
    pub ring: &'static str,
    pub admits: &'static str,
    pub necessary: Vec<FactEntry>,
    pub sufficient: Vec<FactEntry>,
    pub blocked_by: Vec<FactEntry>,
    pub holds: Vec<FactEntry>,
    pub caveats: Vec<&'static str>,
}

const CAVEATS: [&str; 2] = [
    "A route's own check may still refuse what the model allows.",
    "This is the person on a browser session. A token narrows further, and partner-console decisions are not explained here.",
];

fn bad(code: &'static str, message: &'static str) -> Refusal {
    Refusal::coded(StatusCode::BAD_REQUEST, code, message)
}

fn internal<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> Refusal {
    move |e| {
        tracing::error!("access explain: {what}: {e}");
        StatusCode::INTERNAL_SERVER_ERROR.into()
    }
}

/// The action and the kind of target it is asked of, checked against each other.
fn parse_request(body: &ExplainBody) -> Result<(Action, TargetKind), Refusal> {
    let action = Action::from_id(&body.action)
        .ok_or_else(|| bad("unknown_action", "No action has that id."))?;
    let kind = TargetKind::from_id(&body.target.kind).ok_or_else(|| {
        bad(
            "unknown_target_kind",
            "The target kind is not one of platform, org, workspace or app.",
        )
    })?;
    if kind == TargetKind::Other {
        return Err(bad(
            "target_not_supported",
            "Partner and namespace decisions are not explained here.",
        ));
    }
    if action.target() != kind {
        return Err(bad(
            "target_mismatch",
            "This action is not asked of that kind of target.",
        ));
    }
    Ok((action, kind))
}

fn parse_environment(raw: Option<&str>) -> Result<Option<EnvFacet>, Refusal> {
    match raw {
        None => Ok(None),
        Some("production") => Ok(Some(EnvFacet::Production)),
        Some("staging") => Ok(Some(EnvFacet::Staging)),
        Some(_) => Err(bad(
            "unknown_environment",
            "The environment is production or staging.",
        )),
    }
}

/// The resource a call site would build for this target, fenced to the caller's
/// reach. A missing row and an out-of-reach one are the same 404.
async fn resource_for(
    db: &DatabaseConnection,
    scope: &AdminScope,
    kind: TargetKind,
    id: Option<Uuid>,
    environment: Option<EnvFacet>,
) -> Result<Resource, Refusal> {
    if kind == TargetKind::Platform {
        return Ok(Resource::platform());
    }
    let id = id.ok_or_else(|| bad("target_id_required", "This target needs an id."))?;
    let resource = match kind {
        TargetKind::Org => {
            scope.require(id)?;
            org_exists(db, id).await?;
            Resource::org(id)
        }
        TargetKind::Workspace => {
            let row = workspaces::Entity::find_by_id(id)
                .one(db)
                .await
                .map_err(internal("workspace read"))?
                .ok_or(StatusCode::NOT_FOUND)?;
            scope.require_opt(row.org_id)?;
            let org_id = row.org_id.ok_or(StatusCode::NOT_FOUND)?;
            Resource::workspace(row.id, org_id)
        }
        _ => app_resource(db, scope, id, environment).await?,
    };
    Ok(resource)
}

async fn org_exists(db: &DatabaseConnection, org_id: Uuid) -> Result<(), Refusal> {
    organizations::Entity::find_by_id(org_id)
        .one(db)
        .await
        .map_err(internal("org read"))?
        .map(|_| ())
        .ok_or_else(|| StatusCode::NOT_FOUND.into())
}

async fn app_resource(
    db: &DatabaseConnection,
    scope: &AdminScope,
    id: Uuid,
    environment: Option<EnvFacet>,
) -> Result<Resource, Refusal> {
    let app = apps::Entity::find_by_id(id)
        .one(db)
        .await
        .map_err(internal("app read"))?
        .ok_or(StatusCode::NOT_FOUND)?;
    scope.require(app.org_id)?;
    let resource = Resource::app_with_visibility(app.id, app.org_id, app.visibility == "members")
        .published_from(app.project_id);
    Ok(match environment {
        Some(facet) => resource.in_environment(facet),
        None => resource,
    })
}

/// A bounded grant explains only someone it can already see: a member of one of its
/// orgs. Otherwise the answer would tell it what a stranger holds elsewhere.
async fn require_person_in_reach(
    db: &DatabaseConnection,
    scope: &AdminScope,
    user_id: Uuid,
) -> Result<(), Refusal> {
    let Some(orgs) = scope.org_vec() else {
        return Ok(());
    };
    let seen = org_members::Entity::find()
        .filter(org_members::Column::UserId.eq(user_id))
        .filter(org_members::Column::OrgId.is_in(orgs))
        .count(db)
        .await
        .map_err(internal("membership read"))?;
    if seen == 0 {
        return Err(StatusCode::NOT_FOUND.into());
    }
    Ok(())
}

fn entries(groups: &[FactGroup], facts: &PrincipalFacts, resource: &Resource) -> Vec<FactEntry> {
    groups
        .iter()
        .map(|group| FactEntry {
            fact: group.as_str(),
            label: group.describe(facts, resource),
        })
        .collect()
}

pub async fn explain_access(
    scope: AdminScope,
    Json(body): Json<ExplainBody>,
) -> Result<Json<Explained>, Refusal> {
    let (action, kind) = parse_request(&body)?;
    let environment = parse_environment(body.environment.as_deref())?;
    let db = establish_connection().await.map_err(internal("connect"))?;
    let resource = resource_for(&db, &scope, kind, body.target.id, environment).await?;
    require_person_in_reach(&db, &scope, body.user_id).await?;
    let person = users::Entity::find_by_id(body.user_id)
        .one(&db)
        .await
        .map_err(internal("user read"))?
        .ok_or(StatusCode::NOT_FOUND)?;

    // The real loader, as a browser session: no token narrows the person.
    let caller = oxy_access::Caller::from_user(&oxy_authn::authenticated_user_from_row(person));
    let facts = load_principal_facts(&db, &caller)
        .await
        .ok_or_else(|| internal("facts")("unreadable"))?;
    let found = explain(&facts, action, &resource);
    Ok(Json(Explained {
        allowed: found.allowed,
        action: action.id(),
        ring: found.ring,
        admits: found.admits,
        necessary: entries(&found.necessary, &facts, &resource),
        sufficient: entries(&found.sufficient, &facts, &resource),
        blocked_by: entries(&found.blocked_by, &facts, &resource),
        holds: entries(&found.holds, &facts, &resource),
        caveats: CAVEATS.to_vec(),
    }))
}
