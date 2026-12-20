//! The tenant part of one person's access: for each org they belong to, their role,
//! the workspaces that role (or a row on the workspace) gives them, their Factory
//! grants, teams, positions and the apps they can open.
//!
//! Every read is one `IN (..)` query over all of the person's orgs, never one per org,
//! workspace or app. The orgs are already narrowed to the caller's reach.

use std::collections::HashMap;

use entity::org_members::OrgRole;
use entity::workspace_members::WorkspaceRole;
use entity::{
    locations, org_members, org_role_members, org_roles, org_team_members, org_teams,
    organizations, workspace_factory_grants, workspace_members, workspaces,
};
use sea_orm::{ColumnTrait, DbErr, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use super::access_apps::{AppReads, read_apps};
use super::access_dto::{OrgAccess, PositionAccess, TeamRef, WorkspaceAccess};

/// The workspace role an org role gives, down the org to workspace hierarchy.
fn derived_role(role: &OrgRole) -> WorkspaceRole {
    match role {
        OrgRole::Owner => WorkspaceRole::Owner,
        OrgRole::Admin => WorkspaceRole::Admin,
        OrgRole::Member => WorkspaceRole::Member,
    }
}

fn workspace_rank(role: &WorkspaceRole) -> u8 {
    match role {
        WorkspaceRole::Owner => 3,
        WorkspaceRole::Admin => 2,
        WorkspaceRole::Member => 1,
        WorkspaceRole::Viewer => 0,
    }
}

/// The role on a workspace, and where it comes from. A row on the workspace only
/// ever raises the org's role, so it counts only when it is higher.
fn workspace_role(
    org_role: &OrgRole,
    row: Option<&WorkspaceRole>,
) -> (WorkspaceRole, &'static str) {
    let derived = derived_role(org_role);
    match row {
        Some(r) if workspace_rank(r) > workspace_rank(&derived) => (r.clone(), "override"),
        _ => (derived, "org"),
    }
}

/// What the org-keyed reads return, before they are laid out per org.
struct OrgReads {
    memberships: Vec<org_members::Model>,
    names: HashMap<Uuid, String>,
    workspaces: Vec<workspaces::Model>,
    overrides: HashMap<Uuid, WorkspaceRole>,
    factory: Vec<Uuid>,
    teams: Vec<org_teams::Model>,
    positions: Vec<PositionRow>,
}

struct PositionRow {
    org_id: Uuid,
    access: PositionAccess,
}

pub(super) async fn read_org_names(
    db: &impl sea_orm::ConnectionTrait,
    org_ids: &[Uuid],
) -> Result<HashMap<Uuid, String>, DbErr> {
    Ok(organizations::Entity::find()
        .filter(organizations::Column::Id.is_in(org_ids.to_vec()))
        .all(db)
        .await?
        .into_iter()
        .map(|o| (o.id, o.name))
        .collect())
}

async fn read_teams(
    db: &impl sea_orm::ConnectionTrait,
    user_id: Uuid,
    org_ids: &[Uuid],
) -> Result<Vec<org_teams::Model>, DbErr> {
    let team_ids: Vec<Uuid> = org_team_members::Entity::find()
        .filter(org_team_members::Column::UserId.eq(user_id))
        .all(db)
        .await?
        .into_iter()
        .map(|m| m.team_id)
        .collect();
    if team_ids.is_empty() {
        return Ok(Vec::new());
    }
    org_teams::Entity::find()
        .filter(org_teams::Column::Id.is_in(team_ids))
        .filter(org_teams::Column::OrgId.is_in(org_ids.to_vec()))
        .order_by_asc(org_teams::Column::Name)
        .all(db)
        .await
}

async fn read_positions(
    db: &impl sea_orm::ConnectionTrait,
    user_id: Uuid,
    org_ids: &[Uuid],
) -> Result<Vec<PositionRow>, DbErr> {
    let held = org_role_members::Entity::find()
        .filter(org_role_members::Column::UserId.eq(user_id))
        .filter(org_role_members::Column::OrgId.is_in(org_ids.to_vec()))
        .all(db)
        .await?;
    if held.is_empty() {
        return Ok(Vec::new());
    }
    let role_ids: Vec<Uuid> = held.iter().map(|h| h.role_id).collect();
    let roles: HashMap<Uuid, org_roles::Model> = org_roles::Entity::find()
        .filter(org_roles::Column::Id.is_in(role_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let place_ids: Vec<Uuid> = held.iter().filter_map(|h| h.location_id).collect();
    let places: HashMap<Uuid, String> = if place_ids.is_empty() {
        HashMap::new()
    } else {
        locations::Entity::find()
            .filter(locations::Column::Id.is_in(place_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|l| (l.id, l.name))
            .collect()
    };
    Ok(held
        .into_iter()
        .filter_map(|h| {
            let role = roles.get(&h.role_id)?;
            Some(PositionRow {
                org_id: h.org_id,
                access: PositionAccess {
                    role_id: h.role_id,
                    name: role.name.clone(),
                    scope: role.scope.clone(),
                    location_id: h.location_id,
                    location_name: h.location_id.and_then(|id| places.get(&id).cloned()),
                },
            })
        })
        .collect())
}

async fn read_workspaces(
    db: &impl sea_orm::ConnectionTrait,
    user_id: Uuid,
    org_ids: &[Uuid],
) -> Result<
    (
        Vec<workspaces::Model>,
        HashMap<Uuid, WorkspaceRole>,
        Vec<Uuid>,
    ),
    DbErr,
> {
    let all = workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.is_in(org_ids.to_vec()))
        .order_by_asc(workspaces::Column::Name)
        .all(db)
        .await?;
    let ids: Vec<Uuid> = all.iter().map(|w| w.id).collect();
    if ids.is_empty() {
        return Ok((all, HashMap::new(), Vec::new()));
    }
    let overrides = workspace_members::Entity::find()
        .filter(workspace_members::Column::UserId.eq(user_id))
        .filter(workspace_members::Column::WorkspaceId.is_in(ids.clone()))
        .all(db)
        .await?
        .into_iter()
        .map(|m| (m.workspace_id, m.role))
        .collect();
    let factory = workspace_factory_grants::Entity::find()
        .filter(workspace_factory_grants::Column::UserId.eq(user_id))
        .filter(workspace_factory_grants::Column::WorkspaceId.is_in(ids))
        .all(db)
        .await?
        .into_iter()
        .map(|g| g.workspace_id)
        .collect();
    Ok((all, overrides, factory))
}

async fn read_orgs(
    db: &impl sea_orm::ConnectionTrait,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
) -> Result<OrgReads, DbErr> {
    let mut query = org_members::Entity::find().filter(org_members::Column::UserId.eq(user_id));
    if let Some(orgs) = reach {
        query = query.filter(org_members::Column::OrgId.is_in(orgs.to_vec()));
    }
    let memberships = query.all(db).await?;
    let org_ids: Vec<Uuid> = memberships.iter().map(|m| m.org_id).collect();
    if org_ids.is_empty() {
        return Ok(OrgReads {
            memberships,
            names: HashMap::new(),
            workspaces: Vec::new(),
            overrides: HashMap::new(),
            factory: Vec::new(),
            teams: Vec::new(),
            positions: Vec::new(),
        });
    }
    let names = read_org_names(db, &org_ids).await?;
    let (workspaces, overrides, factory) = read_workspaces(db, user_id, &org_ids).await?;
    let teams = read_teams(db, user_id, &org_ids).await?;
    let positions = read_positions(db, user_id, &org_ids).await?;
    Ok(OrgReads {
        memberships,
        names,
        workspaces,
        overrides,
        factory,
        teams,
        positions,
    })
}

fn workspaces_of<'a>(reads: &'a OrgReads, m: &org_members::Model) -> Vec<&'a workspaces::Model> {
    reads
        .workspaces
        .iter()
        .filter(|ws| ws.org_id == Some(m.org_id))
        .collect()
}

fn lay_out_org(reads: &OrgReads, apps: &AppReads, m: &org_members::Model, name: &str) -> OrgAccess {
    let in_org = workspaces_of(reads, m);
    OrgAccess {
        org_id: m.org_id,
        org_name: name.to_string(),
        role: m.role.as_str().to_string(),
        workspaces: in_org
            .iter()
            .map(|ws| {
                let (role, source) = workspace_role(&m.role, reads.overrides.get(&ws.id));
                WorkspaceAccess {
                    id: ws.id,
                    name: ws.name.clone(),
                    role: role.as_str().to_string(),
                    source,
                }
            })
            .collect(),
        factory_workspaces: in_org
            .iter()
            .filter(|ws| reads.factory.contains(&ws.id))
            .map(|ws| ws.id)
            .collect(),
        teams: reads
            .teams
            .iter()
            .filter(|t| t.org_id == m.org_id)
            .map(|t| TeamRef {
                id: t.id,
                name: t.name.clone(),
            })
            .collect(),
        positions: reads
            .positions
            .iter()
            .filter(|p| p.org_id == m.org_id)
            .map(|p| p.access.clone())
            .collect(),
        apps: apps.for_org(m.org_id, !matches!(m.role, OrgRole::Member)),
    }
}

fn lay_out(reads: &OrgReads, apps: &AppReads) -> Vec<OrgAccess> {
    let mut out: Vec<OrgAccess> = reads
        .memberships
        .iter()
        .filter_map(|m| Some(lay_out_org(reads, apps, m, reads.names.get(&m.org_id)?)))
        .collect();
    out.sort_by(|a, b| a.org_name.cmp(&b.org_name));
    out
}

/// The person's tenant access, and the app reads the frontline part reuses.
pub(super) async fn load_orgs(
    db: &impl sea_orm::ConnectionTrait,
    user_id: Uuid,
    reach: Option<&[Uuid]>,
    frontline_orgs: &[Uuid],
) -> Result<(Vec<OrgAccess>, AppReads), DbErr> {
    let reads = read_orgs(db, user_id, reach).await?;
    let mut app_orgs: Vec<Uuid> = reads.memberships.iter().map(|m| m.org_id).collect();
    app_orgs.extend_from_slice(frontline_orgs);
    let team_ids: Vec<Uuid> = reads.teams.iter().map(|t| t.id).collect();
    let apps = read_apps(db, user_id, &app_orgs, &team_ids).await?;
    Ok((lay_out(&reads, &apps), apps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_row_counts_only_when_it_raises_the_org_role() {
        let (role, source) = workspace_role(&OrgRole::Member, Some(&WorkspaceRole::Admin));
        assert_eq!((role.as_str(), source), ("admin", "override"));
        let (role, source) = workspace_role(&OrgRole::Admin, Some(&WorkspaceRole::Member));
        assert_eq!((role.as_str(), source), ("admin", "org"));
        let (role, source) = workspace_role(&OrgRole::Owner, None);
        assert_eq!((role.as_str(), source), ("owner", "org"));
        let (role, source) = workspace_role(&OrgRole::Member, Some(&WorkspaceRole::Viewer));
        assert_eq!((role.as_str(), source), ("member", "org"));
    }
}
