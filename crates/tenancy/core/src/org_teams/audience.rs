//! Who can open one app, and through what: the resolved audience.
//!
//! The access dialog shows grants, which is not the audience: a person on two
//! granted teams is one person, an officer opens every app, an org-wide app is
//! open to every member, and a removed member's leftover grant opens nothing.
//! This reads the rows once and answers per person, with the reason.
//!
//! **This restates `Ring::AppAccess` and `Ring::AppAdmin` (`oxy-authz`) over
//! rows, so it can drift from them.** The differential test
//! (`crates/tenancy/api/tests/integration/app_audience_differential.rs`) loads
//! real facts for every seeded person and asks `oxy_authz::allows`, so a ring
//! that changes without this fails the build. The terms it restates:
//!
//! - an org officer (owner or admin) opens every app and administers it;
//! - on an org-wide app every org member opens it;
//! - on a restricted app an org member opens it only through a grant, direct or
//!   through a team (the grant is ANDed with current membership);
//! - an active frontline worker opens an app they hold a grant on, whatever its
//!   visibility, with no org membership;
//! - an app admin is a holder of an `admin` grant, direct or through a team.
//!
//! Oxy staff and partners reach apps through standing of their own and are not
//! listed: this is the org's own audience.
//!
//! A bounded number of queries whatever the org's size: the grants (at most 200
//! per app), the team rosters those grants name, one page of members for an
//! org-wide app, and one read each for the crew and the people shown.

use std::collections::{HashMap, HashSet};

use entity::prelude::{
    AppMembers, AppTeamGrants, OrgFrontlineMembers, OrgMembers, OrgTeamMembers, OrgTeams, Users,
};
use entity::{
    app_members, app_team_grants, apps, org_frontline_members, org_members, org_team_members,
    org_teams, users,
};
use http::StatusCode;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, EntityTrait, Order, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::service::{VISIBILITY_MEMBERS, db_err, display_name};

/// The most people one response lists; `total` always counts everyone.
pub const MAX_PEOPLE: usize = 500;

/// Why a person is in the audience. A person may have several.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AudienceVia {
    /// `"officer"`, `"direct"`, `"team"` or `"open"` (an org-wide app).
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team_name: Option<String>,
    /// `"admin"` or `"member"`: what this one reason confers.
    pub role: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AudiencePerson {
    pub user_id: Uuid,
    pub name: String,
    pub email: Option<String>,
    /// `"member"` (holds an org membership) or `"frontline"` (a crew worker).
    pub kind: &'static str,
    /// `"owner"`, `"admin"` or `"member"`; null for a frontline worker.
    pub org_role: Option<&'static str>,
    /// The strongest role any reason confers: an officer is `"admin"`.
    pub app_role: &'static str,
    pub via: Vec<AudienceVia>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AudienceDto {
    /// `"org"` or `"members"`.
    pub visibility: String,
    /// Everyone in the audience, whatever `people` shows.
    pub total: u64,
    pub truncated: bool,
    /// Sorted by name, at most [`MAX_PEOPLE`].
    pub people: Vec<AudiencePerson>,
}

pub(super) const ROLE_ADMIN: &str = app_members::ROLE_ADMIN;
pub(super) const ROLE_MEMBER: &str = app_members::ROLE_MEMBER;

/// Rows are free text; only `admin` confers more.
pub(super) fn role_of(raw: &str) -> &'static str {
    if raw == ROLE_ADMIN {
        ROLE_ADMIN
    } else {
        ROLE_MEMBER
    }
}

/// The app's grants and the rosters of the teams it grants.
pub(super) struct Grants {
    /// `(user, role)` for each `app_members` row.
    pub(super) direct: Vec<(Uuid, &'static str)>,
    /// `(team id, team name, role)` for each `app_team_grants` row.
    pub(super) teams: Vec<(Uuid, String, &'static str)>,
    /// `(team id, user)` for every person on a granted team.
    pub(super) rosters: Vec<(Uuid, Uuid)>,
}

async fn load_grants(db: &DatabaseConnection, app_id: Uuid) -> Result<Grants, StatusCode> {
    let direct = AppMembers::find()
        .filter(app_members::Column::AppId.eq(app_id))
        .all(db)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(|m| (m.user_id, role_of(&m.role)))
        .collect();
    let grants = AppTeamGrants::find()
        .filter(app_team_grants::Column::AppId.eq(app_id))
        .find_also_related(OrgTeams)
        .all(db)
        .await
        .map_err(db_err)?;
    let teams: Vec<(Uuid, String, &'static str)> = grants
        .into_iter()
        .filter_map(|(g, t)| t.map(|t: org_teams::Model| (t.id, t.name, role_of(&g.role))))
        .collect();
    let team_ids: Vec<Uuid> = teams.iter().map(|t| t.0).collect();
    let rosters = if team_ids.is_empty() {
        Vec::new()
    } else {
        OrgTeamMembers::find()
            .filter(org_team_members::Column::TeamId.is_in(team_ids))
            .all(db)
            .await
            .map_err(db_err)?
            .into_iter()
            .map(|m| (m.team_id, m.user_id))
            .collect()
    };
    Ok(Grants {
        direct,
        teams,
        rosters,
    })
}

/// Each person's grant-shaped reasons: the direct row, then each team.
pub(super) fn holder_vias(grants: &Grants) -> HashMap<Uuid, Vec<AudienceVia>> {
    let mut out: HashMap<Uuid, Vec<AudienceVia>> = HashMap::new();
    for (user, role) in &grants.direct {
        out.entry(*user).or_default().push(AudienceVia {
            kind: "direct",
            team_id: None,
            team_name: None,
            role,
        });
    }
    let mut teams: Vec<&(Uuid, String, &'static str)> = grants.teams.iter().collect();
    teams.sort_by(|a, b| (a.1.to_lowercase(), a.0).cmp(&(b.1.to_lowercase(), b.0)));
    for (team_id, name, role) in teams {
        for (_, user) in grants.rosters.iter().filter(|(t, _)| t == team_id) {
            out.entry(*user).or_default().push(AudienceVia {
                kind: "team",
                team_id: Some(*team_id),
                team_name: Some(name.clone()),
                role,
            });
        }
    }
    out
}

pub(super) fn is_officer(role: &org_members::OrgRole) -> bool {
    !matches!(role, org_members::OrgRole::Member)
}

/// The sort key the page query orders by too (`ORDER_BY_NAME`).
pub(super) fn sort_key(user: &users::Model) -> (String, Uuid) {
    (display_name(user).to_lowercase(), user.id)
}

/// SQL twin of [`sort_key`]'s name: a blank name falls back to the address,
/// compared bytewise so the database and Rust cut the same page.
pub(super) const ORDER_BY_NAME: &str = "lower(CASE WHEN btrim(\"users\".\"name\") = '' \
     THEN COALESCE(\"users\".\"email\", '') ELSE \"users\".\"name\" END) COLLATE \"C\"";

pub(super) type Member = (org_members::Model, users::Model);

/// Officers, plus every holder who is a member: all a restricted app's org
/// members can be.
async fn restricted_members(
    db: &DatabaseConnection,
    org_id: Uuid,
    holders: &[Uuid],
) -> Result<Vec<Member>, StatusCode> {
    let reach = Condition::any()
        .add(
            org_members::Column::Role
                .is_in([org_members::OrgRole::Owner, org_members::OrgRole::Admin]),
        )
        .add(org_members::Column::UserId.is_in(holders.to_vec()));
    let rows = OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(reach)
        .find_also_related(Users)
        .all(db)
        .await
        .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .filter_map(|(m, u)| Some((m, u?)))
        .collect())
}

/// One page of an org-wide app's members by name, and how many there are.
async fn member_page(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<(Vec<Member>, u64), StatusCode> {
    let total = OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .count(db)
        .await
        .map_err(db_err)?;
    let rows = OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .find_also_related(Users)
        .order_by(Expr::cust(ORDER_BY_NAME), Order::Asc)
        .order_by_asc(org_members::Column::UserId)
        .limit(MAX_PEOPLE as u64)
        .all(db)
        .await
        .map_err(db_err)?;
    let page = rows
        .into_iter()
        .filter_map(|(m, u)| Some((m, u?)))
        .collect();
    Ok((page, total))
}

/// Which of `ids` hold an org membership.
async fn members_among(
    db: &DatabaseConnection,
    org_id: Uuid,
    ids: &[Uuid],
) -> Result<HashSet<Uuid>, StatusCode> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    Ok(OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.is_in(ids.to_vec()))
        .all(db)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(|m| m.user_id)
        .collect())
}

/// The active frontline workers among `ids`, with their user rows. Suspended
/// workers hold nothing the ring reads, so they are not here.
async fn active_crew(
    db: &DatabaseConnection,
    org_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<users::Model>, StatusCode> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let crew: Vec<Uuid> = OrgFrontlineMembers::find()
        .filter(org_frontline_members::Column::OrgId.eq(org_id))
        .filter(org_frontline_members::Column::Status.eq(org_frontline_members::STATUS_ACTIVE))
        .filter(org_frontline_members::Column::UserId.is_in(ids.to_vec()))
        .all(db)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(|m| m.user_id)
        .collect();
    if crew.is_empty() {
        return Ok(Vec::new());
    }
    Users::find()
        .filter(users::Column::Id.is_in(crew))
        .all(db)
        .await
        .map_err(db_err)
}

pub(super) fn strongest(via: &[AudienceVia]) -> &'static str {
    if via.iter().any(|v| v.role == ROLE_ADMIN) {
        ROLE_ADMIN
    } else {
        ROLE_MEMBER
    }
}

fn person(
    user: &users::Model,
    org_role: Option<&org_members::OrgRole>,
    via: Vec<AudienceVia>,
) -> AudiencePerson {
    AudiencePerson {
        user_id: user.id,
        name: display_name(user),
        email: user.email.clone(),
        kind: if org_role.is_some() {
            "member"
        } else {
            "frontline"
        },
        org_role: org_role.map(org_members::OrgRole::as_str),
        app_role: strongest(&via),
        via,
    }
}

/// One member's reasons, in the order officer, open, direct, teams. Empty
/// means they do not reach the app.
fn member_via(
    role: &org_members::OrgRole,
    open: bool,
    holder: Option<&Vec<AudienceVia>>,
) -> Vec<AudienceVia> {
    let mut via = Vec::new();
    if is_officer(role) {
        via.push(officer_via());
    }
    if open {
        via.push(open_via());
    }
    via.extend(holder.cloned().unwrap_or_default());
    via
}

/// An org owner or admin opens every app and administers it.
pub(super) fn officer_via() -> AudienceVia {
    AudienceVia {
        kind: "officer",
        team_id: None,
        team_name: None,
        role: ROLE_ADMIN,
    }
}

/// Every org member opens an org-wide app.
pub(super) fn open_via() -> AudienceVia {
    AudienceVia {
        kind: "open",
        team_id: None,
        team_name: None,
        role: ROLE_MEMBER,
    }
}

/// The active crew among the grant holders who hold no org membership.
pub(super) async fn crew_among(
    db: &DatabaseConnection,
    org_id: Uuid,
    holders: &[Uuid],
) -> Result<Vec<users::Model>, StatusCode> {
    let members = members_among(db, org_id, holders).await?;
    let outside: Vec<Uuid> = holders
        .iter()
        .copied()
        .filter(|id| !members.contains(id))
        .collect();
    active_crew(db, org_id, &outside).await
}

type Listed = Vec<(users::Model, AudiencePerson)>;

/// Everyone who gets in, with the reasons: the members who have one, then the crew.
fn list_people(
    members: &[Member],
    crew: &[users::Model],
    open: bool,
    vias: &HashMap<Uuid, Vec<AudienceVia>>,
) -> Listed {
    let mut people: Listed = Vec::new();
    for (m, u) in members {
        let via = member_via(&m.role, open, vias.get(&u.id));
        if !via.is_empty() {
            people.push((u.clone(), person(u, Some(&m.role), via)));
        }
    }
    for u in crew {
        let via = vias.get(&u.id).cloned().unwrap_or_default();
        people.push((u.clone(), person(u, None, via)));
    }
    people.sort_by_key(|(u, _)| sort_key(u));
    people
}

/// Everyone the org itself has who can open `app`, with the reason.
pub async fn read_audience(
    db: &DatabaseConnection,
    app: &apps::Model,
) -> Result<AudienceDto, StatusCode> {
    let open = app.visibility != VISIBILITY_MEMBERS;
    let grants = load_grants(db, app.id).await?;
    let vias = holder_vias(&grants);
    let holders: Vec<Uuid> = vias.keys().copied().collect();

    let (members, member_total) = if open {
        let (page, total) = member_page(db, app.org_id).await?;
        (page, Some(total))
    } else {
        (restricted_members(db, app.org_id, &holders).await?, None)
    };
    let crew = crew_among(db, app.org_id, &holders).await?;
    let mut people = list_people(&members, &crew, open, &vias);

    // An org-wide app counts every member, however many the page shows.
    let total = member_total.map_or(people.len() as u64, |n| n + crew.len() as u64);
    people.truncate(MAX_PEOPLE);
    Ok(AudienceDto {
        visibility: app.visibility.clone(),
        total,
        truncated: total > people.len() as u64,
        people: people.into_iter().map(|(_, p)| p).collect(),
    })
}
