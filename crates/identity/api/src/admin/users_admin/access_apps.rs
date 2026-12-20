//! The apps part of one person's access: which published apps of an org they can
//! open, and why. The same facts `Ring::AppAccess` reads (org officer, an `app_members`
//! row, a team grant, an open app), derived per app from three batched reads.

use std::collections::HashMap;

use entity::{app_members, app_team_grants, apps};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::access_dto::{AppAccess, FrontlineApp};

/// Everything the person's app access is derived from.
#[derive(Default)]
pub(super) struct AppReads {
    /// Published apps of the orgs asked about.
    apps: Vec<apps::Model>,
    /// The person's own `app_members` rows: app id to role.
    direct: HashMap<Uuid, String>,
    /// Grants to the person's teams: app id to the roles granted.
    team: HashMap<Uuid, Vec<String>>,
}

pub(super) async fn read_apps<C: ConnectionTrait>(
    db: &C,
    user_id: Uuid,
    org_ids: &[Uuid],
    team_ids: &[Uuid],
) -> Result<AppReads, DbErr> {
    if org_ids.is_empty() {
        return Ok(AppReads::default());
    }
    let apps = apps::Entity::find()
        .filter(apps::Column::OrgId.is_in(org_ids.to_vec()))
        .filter(apps::Column::PublishedAt.is_not_null())
        .all(db)
        .await?;
    let direct = app_members::Entity::find()
        .filter(app_members::Column::UserId.eq(user_id))
        .all(db)
        .await?
        .into_iter()
        .map(|m| (m.app_id, m.role))
        .collect();
    let mut team: HashMap<Uuid, Vec<String>> = HashMap::new();
    if !team_ids.is_empty() {
        for grant in app_team_grants::Entity::find()
            .filter(app_team_grants::Column::TeamId.is_in(team_ids.to_vec()))
            .all(db)
            .await?
        {
            team.entry(grant.app_id).or_default().push(grant.role);
        }
    }
    Ok(AppReads { apps, direct, team })
}

fn rank(role: &str) -> u8 {
    u8::from(role == "admin")
}

fn role_name(role: &str) -> &'static str {
    if role == "admin" { "admin" } else { "member" }
}

/// How one person reaches one app, or `None` when they do not. The person is a
/// member of the app's org: a grant narrows an org and never widens into one.
///
/// An open app with no grant reaches by membership alone (`open`, no role). A
/// restricted app appears only through an officer, a direct row or a team grant.
pub(super) fn resolve_app(
    app: &apps::Model,
    officer: bool,
    direct: Option<&str>,
    team_roles: &[String],
) -> Option<AppAccess> {
    let mut via = Vec::new();
    let mut best: Option<&str> = None;
    let mut take = |role: &'static str, why: &'static str, via: &mut Vec<&'static str>| {
        via.push(why);
        if best.is_none_or(|b| rank(role) > rank(b)) {
            best = Some(role);
        }
    };
    if officer {
        take("admin", "officer", &mut via);
    }
    if let Some(role) = direct {
        take(role_name(role), "direct", &mut via);
    }
    if let Some(top) = team_roles.iter().max_by_key(|r| rank(r)) {
        take(role_name(top), "team", &mut via);
    }
    let restricted = app.visibility == "members";
    if via.is_empty() {
        if restricted {
            return None;
        }
        via.push("open");
    }
    Some(AppAccess {
        app_id: app.id,
        name: app.name.clone(),
        slug: app.slug.clone(),
        visibility: if restricted { "members" } else { "org" },
        role: best.map(role_name),
        via,
    })
}

impl AppReads {
    /// The apps of `org_id` the person can open, by name.
    pub(super) fn for_org(&self, org_id: Uuid, officer: bool) -> Vec<AppAccess> {
        let mut out: Vec<AppAccess> = self
            .apps
            .iter()
            .filter(|app| app.org_id == org_id)
            .filter_map(|app| {
                let team = self.team.get(&app.id).map_or(&[][..], Vec::as_slice);
                resolve_app(
                    app,
                    officer,
                    self.direct.get(&app.id).map(String::as_str),
                    team,
                )
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// The apps of `org_id` a frontline worker was granted: a direct row, nothing else.
    pub(super) fn frontline_in(&self, org_id: Uuid) -> Vec<FrontlineApp> {
        let mut out: Vec<FrontlineApp> = self
            .apps
            .iter()
            .filter(|app| app.org_id == org_id && self.direct.contains_key(&app.id))
            .map(|app| FrontlineApp {
                app_id: app.id,
                name: app.name.clone(),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}
