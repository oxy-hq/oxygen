//! Every role in one org at once: who holds which org role, what that gives
//! them on each workspace, and what they hold on each app, with the reason.
//!
//! The per-app answer is [`audience`](super::audience)'s, read for every app
//! in a fixed number of queries instead of once per app. The map states
//! reasons, not cells, so an org-wide app does not repeat itself once per
//! member:
//!
//! - a person's `every_app_role`: what their org role gives on every app (an
//!   owner or admin administers all of them);
//! - an app's `member_role`: what every org member holds on it with no grant
//!   (an org-wide app is open to all of them);
//! - a person's `apps`: their grant-shaped reasons per app, direct or through
//!   a team, already ANDed with membership.
//!
//! [`reasons`] puts the three together for one person and one app, and a
//! client does the same. The integration test
//! (`crates/tenancy/api/tests/integration/org_role_map.rs`) expands the map
//! that way and compares it with `read_audience` app by app, so the two reads
//! cannot disagree.
//!
//! Oxy staff, partners and service accounts are not people of the org and are
//! not listed.

use std::collections::{HashMap, HashSet};

use entity::prelude::{
    AppMembers, AppTeamGrants, Apps, OrgFrontlineMembers, OrgMembers, OrgTeamMembers, OrgTeams,
    Users, WorkspaceMembers, Workspaces,
};
use entity::workspace_members::WorkspaceRole;
use entity::{
    app_members, app_team_grants, apps, org_frontline_members, org_members, org_team_members,
    org_teams, users, workspace_members, workspaces,
};
use http::StatusCode;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, Order, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect,
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::audience::{
    AudienceVia, Grants, Member, ORDER_BY_NAME, ROLE_ADMIN, ROLE_MEMBER, crew_among, holder_vias,
    is_officer, officer_via, open_via, role_of, sort_key, strongest,
};
use super::service::{VISIBILITY_MEMBERS, db_err, display_name};

/// The most people one map lists; `people_total` counts everyone.
pub const MAX_MAP_PEOPLE: usize = 500;
/// The most apps one map lists; `apps_total` counts every app.
pub const MAX_MAP_APPS: usize = 100;
/// An org has one workspace; the cap is a backstop.
const MAX_MAP_WORKSPACES: u64 = 20;

/// How many of each the org has, whatever the lists below show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct RoleCounts {
    pub owners: u64,
    pub admins: u64,
    pub members: u64,
    /// Active frontline workers.
    pub crew: u64,
    pub teams: u64,
    pub apps: u64,
    /// Apps only chosen people can open. Counted over every app, as `apps` is:
    /// the list below stops at [`MAX_MAP_APPS`], so a reader cannot count it.
    pub restricted_apps: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapWorkspace {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapTeam {
    pub id: Uuid,
    pub name: String,
    pub members: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapApp {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    /// `"org"` or `"members"`.
    pub visibility: String,
    /// What every org member holds on it with no grant: `"member"` on an
    /// org-wide app, null on a restricted one.
    pub member_role: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapWorkspaceRole {
    pub workspace_id: Uuid,
    /// `"owner"`, `"admin"`, `"member"` or `"viewer"`.
    pub role: &'static str,
    /// `"org"` (from the org role) or `"override"` (a row on the workspace).
    pub source: &'static str,
}

/// One person's grant-shaped reasons on one app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapAppReasons {
    pub app_id: Uuid,
    pub via: Vec<AudienceVia>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MapPerson {
    pub user_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    /// `"member"` (holds an org membership) or `"frontline"` (a crew worker).
    pub kind: &'static str,
    /// `"owner"`, `"admin"` or `"member"`; null for a frontline worker.
    pub org_role: Option<&'static str>,
    /// What the org role gives on every app: `"admin"` for an owner or admin.
    pub every_app_role: Option<&'static str>,
    /// Empty for a frontline worker.
    pub workspaces: Vec<MapWorkspaceRole>,
    /// Ids into the map's `teams`.
    pub teams: Vec<Uuid>,
    /// Only the listed apps the person holds a grant on.
    pub apps: Vec<MapAppReasons>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RoleMapDto {
    pub counts: RoleCounts,
    pub workspaces: Vec<MapWorkspace>,
    /// By name.
    pub teams: Vec<MapTeam>,
    /// By name, at most [`MAX_MAP_APPS`].
    pub apps: Vec<MapApp>,
    pub apps_total: u64,
    /// Owners, admins, then members by name, then crew by name; at most
    /// [`MAX_MAP_PEOPLE`].
    pub people: Vec<MapPerson>,
    /// Every org member, plus the crew who hold a grant on a listed app.
    pub people_total: u64,
}

/// Why `person` reaches `app`, in the order officer, open, direct, teams.
/// Empty means they do not.
pub fn reasons(person: &MapPerson, app: &MapApp) -> Vec<AudienceVia> {
    let mut via = Vec::new();
    if person.every_app_role.is_some() {
        via.push(officer_via());
    }
    if person.kind == KIND_MEMBER && app.member_role.is_some() {
        via.push(open_via());
    }
    if let Some(held) = person.apps.iter().find(|a| a.app_id == app.id) {
        via.extend(held.via.iter().cloned());
    }
    via
}

/// The role `reasons` add up to: the strongest one, or none.
pub fn app_role(via: &[AudienceVia]) -> Option<&'static str> {
    (!via.is_empty()).then(|| strongest(via))
}

const KIND_MEMBER: &str = "member";
const KIND_FRONTLINE: &str = "frontline";

/// Owners, admins, then members.
const ORDER_BY_RANK: &str = "CASE \"org_members\".\"role\" WHEN 'owner' THEN 0 \
     WHEN 'admin' THEN 1 ELSE 2 END";

async fn count_members(
    db: &DatabaseConnection,
    org_id: Uuid,
    role: org_members::OrgRole,
) -> Result<u64, StatusCode> {
    OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::Role.eq(role))
        .count(db)
        .await
        .map_err(db_err)
}

async fn count_crew(db: &DatabaseConnection, org_id: Uuid) -> Result<u64, StatusCode> {
    OrgFrontlineMembers::find()
        .filter(org_frontline_members::Column::OrgId.eq(org_id))
        .filter(org_frontline_members::Column::Status.eq(org_frontline_members::STATUS_ACTIVE))
        .count(db)
        .await
        .map_err(db_err)
}

/// One page of the org's members, officers first, then by name.
async fn member_page(db: &DatabaseConnection, org_id: Uuid) -> Result<Vec<Member>, StatusCode> {
    let rows = OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .find_also_related(Users)
        .order_by(Expr::cust(ORDER_BY_RANK), Order::Asc)
        .order_by(Expr::cust(ORDER_BY_NAME), Order::Asc)
        .order_by_asc(org_members::Column::UserId)
        .limit(MAX_MAP_PEOPLE as u64)
        .all(db)
        .await
        .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .filter_map(|(m, u)| Some((m, u?)))
        .collect())
}

async fn load_teams(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<Vec<org_teams::Model>, StatusCode> {
    let mut teams = OrgTeams::find()
        .filter(org_teams::Column::OrgId.eq(org_id))
        .all(db)
        .await
        .map_err(db_err)?;
    teams.sort_by_key(|t| (t.name.to_lowercase(), t.id));
    Ok(teams)
}

/// `team -> the people on it`, for the org's teams.
async fn load_rosters(
    db: &DatabaseConnection,
    teams: &[org_teams::Model],
) -> Result<HashMap<Uuid, Vec<Uuid>>, StatusCode> {
    let mut out: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    if teams.is_empty() {
        return Ok(out);
    }
    let ids: Vec<Uuid> = teams.iter().map(|t| t.id).collect();
    let rows = OrgTeamMembers::find()
        .filter(org_team_members::Column::TeamId.is_in(ids))
        .all(db)
        .await
        .map_err(db_err)?;
    for row in rows {
        out.entry(row.team_id).or_default().push(row.user_id);
    }
    Ok(out)
}

/// How many apps the org has, and how many of them are restricted.
#[derive(Clone, Copy)]
struct AppTotals {
    all: u64,
    restricted: u64,
}

/// The org's apps by name, at most [`MAX_MAP_APPS`], and how many there are.
async fn load_apps(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<(Vec<apps::Model>, AppTotals), StatusCode> {
    let all = Apps::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .count(db)
        .await
        .map_err(db_err)?;
    let restricted = Apps::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .filter(apps::Column::Visibility.eq(VISIBILITY_MEMBERS))
        .count(db)
        .await
        .map_err(db_err)?;
    let page = Apps::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .order_by_asc(apps::Column::Name)
        .order_by_asc(apps::Column::Id)
        .limit(MAX_MAP_APPS as u64)
        .all(db)
        .await
        .map_err(db_err)?;
    Ok((page, AppTotals { all, restricted }))
}

/// The org's teams and who is on each.
struct Teams {
    rows: Vec<org_teams::Model>,
    rosters: HashMap<Uuid, Vec<Uuid>>,
}

impl Teams {
    fn name(&self, id: Uuid) -> Option<&str> {
        self.rows
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.name.as_str())
    }
}

fn no_grants() -> Grants {
    Grants {
        direct: Vec::new(),
        teams: Vec::new(),
        rosters: Vec::new(),
    }
}

/// One team grant, added to its app's grants with the team's roster.
fn add_team_grant(grants: &mut Grants, row: &app_team_grants::Model, name: &str, teams: &Teams) {
    grants
        .teams
        .push((row.team_id, name.to_string(), role_of(&row.role)));
    let roster = teams.rosters.get(&row.team_id).into_iter().flatten();
    grants
        .rosters
        .extend(roster.map(|user| (row.team_id, *user)));
}

/// `app -> each holder's grant-shaped reasons`, for the listed apps: two reads
/// whatever their number. A grant naming a team of another org names no team
/// here and confers nothing.
async fn load_grants(
    db: &DatabaseConnection,
    apps: &[apps::Model],
    teams: &Teams,
) -> Result<HashMap<Uuid, HashMap<Uuid, Vec<AudienceVia>>>, StatusCode> {
    let mut per_app: HashMap<Uuid, Grants> = HashMap::new();
    if apps.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<Uuid> = apps.iter().map(|a| a.id).collect();
    let direct = AppMembers::find()
        .filter(app_members::Column::AppId.is_in(ids.clone()))
        .all(db)
        .await
        .map_err(db_err)?;
    for row in direct {
        let grants = per_app.entry(row.app_id).or_insert_with(no_grants);
        grants.direct.push((row.user_id, role_of(&row.role)));
    }
    let through_teams = AppTeamGrants::find()
        .filter(app_team_grants::Column::AppId.is_in(ids))
        .all(db)
        .await
        .map_err(db_err)?;
    for row in &through_teams {
        if let Some(name) = teams.name(row.team_id) {
            let grants = per_app.entry(row.app_id).or_insert_with(no_grants);
            add_team_grant(grants, row, name, teams);
        }
    }
    Ok(per_app
        .into_iter()
        .map(|(app, grants)| (app, holder_vias(&grants)))
        .collect())
}

async fn load_workspaces(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<Vec<workspaces::Model>, StatusCode> {
    Workspaces::find()
        .filter(workspaces::Column::OrgId.eq(org_id))
        .order_by_asc(workspaces::Column::Name)
        .order_by_asc(workspaces::Column::Id)
        .limit(MAX_MAP_WORKSPACES)
        .all(db)
        .await
        .map_err(db_err)
}

/// `(workspace, user) -> the row on the workspace`, for the people shown.
async fn load_overrides(
    db: &DatabaseConnection,
    workspaces: &[workspaces::Model],
    members: &[Member],
) -> Result<HashMap<(Uuid, Uuid), WorkspaceRole>, StatusCode> {
    if workspaces.is_empty() || members.is_empty() {
        return Ok(HashMap::new());
    }
    let ws: Vec<Uuid> = workspaces.iter().map(|w| w.id).collect();
    let people: Vec<Uuid> = members.iter().map(|(_, u)| u.id).collect();
    Ok(WorkspaceMembers::find()
        .filter(workspace_members::Column::WorkspaceId.is_in(ws))
        .filter(workspace_members::Column::UserId.is_in(people))
        .all(db)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(|m| ((m.workspace_id, m.user_id), m.role))
        .collect())
}

/// Everything read, before it is laid out per person.
struct Reads {
    teams: Teams,
    apps: Vec<apps::Model>,
    grants: HashMap<Uuid, HashMap<Uuid, Vec<AudienceVia>>>,
    workspaces: Vec<workspaces::Model>,
    overrides: HashMap<(Uuid, Uuid), WorkspaceRole>,
}

impl Reads {
    /// The teams `user` is on, in the teams' own order.
    fn teams_of(&self, user: Uuid) -> Vec<Uuid> {
        self.teams
            .rows
            .iter()
            .filter(|t| {
                self.teams
                    .rosters
                    .get(&t.id)
                    .is_some_and(|r| r.contains(&user))
            })
            .map(|t| t.id)
            .collect()
    }

    /// `user`'s grant-shaped reasons, in the apps' own order.
    fn apps_of(&self, user: Uuid) -> Vec<MapAppReasons> {
        self.apps
            .iter()
            .filter_map(|app| {
                let via = self.grants.get(&app.id)?.get(&user)?;
                Some(MapAppReasons {
                    app_id: app.id,
                    via: via.clone(),
                })
            })
            .collect()
    }

    fn workspaces_of(&self, member: &org_members::Model) -> Vec<MapWorkspaceRole> {
        self.workspaces
            .iter()
            .map(|ws| {
                let row = self.overrides.get(&(ws.id, member.user_id));
                let (role, source) = crate::workspace_role::effective(&member.role, row);
                MapWorkspaceRole {
                    workspace_id: ws.id,
                    role: role.as_str(),
                    source,
                }
            })
            .collect()
    }

    fn member(&self, (m, u): &Member) -> MapPerson {
        MapPerson {
            user_id: u.id,
            name: display_name(u),
            email: u.email.clone(),
            kind: KIND_MEMBER,
            org_role: Some(m.role.as_str()),
            every_app_role: is_officer(&m.role).then_some(ROLE_ADMIN),
            workspaces: self.workspaces_of(m),
            teams: self.teams_of(u.id),
            apps: self.apps_of(u.id),
        }
    }

    fn crew(&self, u: &users::Model) -> MapPerson {
        MapPerson {
            user_id: u.id,
            name: display_name(u),
            email: u.email.clone(),
            kind: KIND_FRONTLINE,
            org_role: None,
            every_app_role: None,
            workspaces: Vec::new(),
            teams: self.teams_of(u.id),
            apps: self.apps_of(u.id),
        }
    }

    /// Everyone who holds a grant on a listed app.
    fn holders(&self) -> Vec<Uuid> {
        let all: HashSet<Uuid> = self
            .grants
            .values()
            .flat_map(|by_user| by_user.keys().copied())
            .collect();
        all.into_iter().collect()
    }

    fn map_teams(&self) -> Vec<MapTeam> {
        self.teams
            .rows
            .iter()
            .map(|t| MapTeam {
                id: t.id,
                name: t.name.clone(),
                members: self.teams.rosters.get(&t.id).map_or(0, Vec::len) as u64,
            })
            .collect()
    }

    fn map_apps(&self) -> Vec<MapApp> {
        self.apps
            .iter()
            .map(|a| MapApp {
                id: a.id,
                slug: a.slug.clone(),
                name: a.name.clone(),
                visibility: a.visibility.clone(),
                member_role: (a.visibility != VISIBILITY_MEMBERS).then_some(ROLE_MEMBER),
            })
            .collect()
    }
}

async fn read_counts(
    db: &DatabaseConnection,
    org_id: Uuid,
    teams: u64,
    apps: AppTotals,
) -> Result<RoleCounts, StatusCode> {
    use org_members::OrgRole;
    Ok(RoleCounts {
        owners: count_members(db, org_id, OrgRole::Owner).await?,
        admins: count_members(db, org_id, OrgRole::Admin).await?,
        members: count_members(db, org_id, OrgRole::Member).await?,
        crew: count_crew(db, org_id).await?,
        teams,
        apps: apps.all,
        restricted_apps: apps.restricted,
    })
}

/// Every role the org itself hands out, per person. A fixed number of reads
/// whatever the org's size.
pub async fn read_role_map(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<RoleMapDto, StatusCode> {
    let rows = load_teams(db, org_id).await?;
    let rosters = load_rosters(db, &rows).await?;
    let teams = Teams { rows, rosters };
    let (apps, app_totals) = load_apps(db, org_id).await?;
    let grants = load_grants(db, &apps, &teams).await?;
    let members = member_page(db, org_id).await?;
    let workspaces = load_workspaces(db, org_id).await?;
    let overrides = load_overrides(db, &workspaces, &members).await?;
    let reads = Reads {
        teams,
        apps,
        grants,
        workspaces,
        overrides,
    };

    let counts = read_counts(db, org_id, reads.teams.rows.len() as u64, app_totals).await?;
    let mut crew = crew_among(db, org_id, &reads.holders()).await?;
    crew.sort_by_key(sort_key);

    let member_total = counts.owners + counts.admins + counts.members;
    let mut people: Vec<MapPerson> = members.iter().map(|m| reads.member(m)).collect();
    people.extend(crew.iter().map(|u| reads.crew(u)));
    people.truncate(MAX_MAP_PEOPLE);
    Ok(RoleMapDto {
        counts,
        workspaces: reads
            .workspaces
            .iter()
            .map(|w| MapWorkspace {
                id: w.id,
                name: w.name.clone(),
            })
            .collect(),
        teams: reads.map_teams(),
        apps: reads.map_apps(),
        apps_total: app_totals.all,
        people,
        people_total: member_total + crew.len() as u64,
    })
}
