//! The fixed world the parity snapshot is taken in: two orgs, one store-ops
//! app in four access shapes, and one persona per standing a request can
//! arrive with. Every id is a constant, so two runs seed the same rows.
//!
//! The store-ops app is synthetic: it has the access shape of the store-ops
//! custom app (an org's store tablet app, `orgSlug`/`slug` in its manifest,
//! functions that read the org and its OLTP store), not its data. Who may open
//! an app is not in the manifest; it is the `apps` row's visibility plus the
//! `app_members` / `app_team_grants` rows, which is what is seeded here.

use chrono::{DateTime, FixedOffset};
use entity::org_members::OrgRole;
use entity::users::UserStatus;
use entity::workspace_members::WorkspaceRole;
use entity::workspaces::WorkspaceStatus;
use entity::{
    app_admin_scope_orgs, app_admins, app_members, app_team_grants, apps, locations,
    org_frontline_members, org_members, org_role_members, org_roles, org_team_members, org_teams,
    organizations, user_credentials, users, workspace_members, workspaces,
};
use oxy_authz::PlatformRole;
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection, EntityTrait};
use serde_json::json;
use uuid::Uuid;

/// A fixed id: the high word names the kind of row, the low word the row.
pub(super) const fn id(kind: u32, n: u32) -> Uuid {
    Uuid::from_u128(((0xA0_7A_u128) << 112) | ((kind as u128) << 32) | n as u128)
}

const K_ORG: u32 = 1;
const K_WS: u32 = 2;
const K_PLACE: u32 = 3;
const K_ROLE: u32 = 4;
const K_TEAM: u32 = 5;
const K_APP: u32 = 6;
const K_USER: u32 = 7;
const K_TARGET: u32 = 8;
const K_ROW: u32 = 9;

pub(super) const ORG: Uuid = id(K_ORG, 1);
pub(super) const OTHER_ORG: Uuid = id(K_ORG, 2);
pub(super) const ORG_SLUG: &str = "parity-poke";
pub(super) const OTHER_SLUG: &str = "parity-elsewhere";
pub(super) const WS: Uuid = id(K_WS, 1);
pub(super) const OTHER_WS: Uuid = id(K_WS, 2);
pub(super) const STORE_A: Uuid = id(K_PLACE, 1);
pub(super) const STORE_B: Uuid = id(K_PLACE, 2);
pub(super) const CREW_ROLE: Uuid = id(K_ROLE, 1);
pub(super) const AREA_ROLE: Uuid = id(K_ROLE, 2);
/// Granted on [`APP_TEAM`].
pub(super) const TEAM: Uuid = id(K_TEAM, 1);
/// Granted nothing: the team-membership writes land here, so they move no
/// app decision.
pub(super) const SCRATCH_TEAM: Uuid = id(K_TEAM, 2);

pub(super) const PIN: &str = "4821";

/// The store-ops app in the four shapes an app's audience can take.
#[derive(Clone, Copy)]
pub(super) struct AppShape {
    pub key: &'static str,
    pub id: Uuid,
    pub restricted: bool,
    pub published: bool,
}

pub(super) const APP_ORG: AppShape = AppShape {
    key: "store-ops",
    id: id(K_APP, 1),
    restricted: false,
    published: true,
};
pub(super) const APP_DIRECT: AppShape = AppShape {
    key: "store-ops-members-direct",
    id: id(K_APP, 2),
    restricted: true,
    published: true,
};
pub(super) const APP_TEAM: AppShape = AppShape {
    key: "store-ops-members-team",
    id: id(K_APP, 3),
    restricted: true,
    published: true,
};
pub(super) const APP_DRAFT: AppShape = AppShape {
    key: "store-ops-draft",
    id: id(K_APP, 4),
    restricted: false,
    published: false,
};
pub(super) const APPS: [AppShape; 4] = [APP_ORG, APP_DIRECT, APP_TEAM, APP_DRAFT];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Staff {
    GlobalAdmin,
    /// `AppOperator` scoped to [`ORG`].
    OperatorHere,
    /// `AppOperator` scoped to [`OTHER_ORG`] only.
    OperatorElsewhere,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Crew {
    Active,
    Suspended,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Rostered {
    Nowhere,
    StoreA,
    StoreB,
    OrgWide,
}

/// One standing a request can arrive with.
#[derive(Clone)]
pub(super) struct Persona {
    pub key: &'static str,
    pub n: u32,
    /// Membership in [`ORG`].
    pub org: Option<OrgRole>,
    /// A `workspace_members` row in [`WS`]: the override path.
    pub ws: Option<WorkspaceRole>,
    /// A plain membership in [`OTHER_ORG`].
    pub other_org: bool,
    pub staff: Option<Staff>,
    /// Opens an assume-role session for [`ORG`] before the matrix runs.
    pub assume: bool,
    pub crew: Option<Crew>,
    pub rostered: Rostered,
    /// `app_members` rows: (app, role).
    pub grants: &'static [(AppShape, &'static str)],
    pub in_team: bool,
    /// Marked deleted after its session is minted.
    pub deleted: bool,
}

const BASE: Persona = Persona {
    key: "",
    n: 0,
    org: None,
    ws: None,
    other_org: false,
    staff: None,
    assume: false,
    crew: None,
    rostered: Rostered::Nowhere,
    grants: &[],
    in_team: false,
    deleted: false,
};

const fn member(key: &'static str, n: u32) -> Persona {
    Persona {
        key,
        n,
        org: Some(OrgRole::Member),
        ..BASE
    }
}

const fn with_ws(mut p: Persona, role: Option<OrgRole>, ws: WorkspaceRole) -> Persona {
    p.org = role;
    p.ws = Some(ws);
    p
}

const fn staff(key: &'static str, n: u32, standing: Staff) -> Persona {
    Persona {
        key,
        n,
        staff: Some(standing),
        ..BASE
    }
}

const fn crew(key: &'static str, n: u32, status: Crew, rostered: Rostered) -> Persona {
    Persona {
        key,
        n,
        crew: Some(status),
        rostered,
        ..BASE
    }
}

/// Every persona, in the order the snapshot names them. `anonymous` (no
/// credential at all) is added by the HTTP sections, not seeded.
pub(super) const PERSONAS: &[Persona] = &[
    Persona {
        org: Some(OrgRole::Owner),
        ..member("org_owner", 1)
    },
    Persona {
        org: Some(OrgRole::Admin),
        ..member("org_admin", 2)
    },
    member("org_member", 3),
    with_ws(BASE, Some(OrgRole::Member), WorkspaceRole::Viewer).named("member+ws_viewer", 4),
    with_ws(BASE, Some(OrgRole::Member), WorkspaceRole::Member).named("member+ws_member", 5),
    with_ws(BASE, Some(OrgRole::Member), WorkspaceRole::Admin).named("member+ws_admin", 6),
    with_ws(BASE, Some(OrgRole::Member), WorkspaceRole::Owner).named("member+ws_owner", 7),
    with_ws(BASE, Some(OrgRole::Admin), WorkspaceRole::Viewer).named("admin+ws_viewer", 8),
    with_ws(BASE, Some(OrgRole::Admin), WorkspaceRole::Owner).named("admin+ws_owner", 9),
    with_ws(BASE, Some(OrgRole::Owner), WorkspaceRole::Viewer).named("owner+ws_viewer", 10),
    // A workspace row with no org membership: the override elevates a member,
    // it is not a way into the org.
    with_ws(BASE, None, WorkspaceRole::Admin).named("no_org+ws_admin", 11),
    Persona {
        in_team: true,
        ..member("team_member", 12)
    },
    Persona {
        grants: &[(APP_DIRECT, "member")],
        ..member("direct_grant_member", 13)
    },
    Persona {
        grants: &[(APP_ORG, "admin"), (APP_DIRECT, "admin")],
        ..member("app_admin_member", 14)
    },
    Persona {
        other_org: true,
        ..BASE
    }
    .named("outsider", 15),
    staff("staff", 16, Staff::GlobalAdmin),
    Persona {
        assume: true,
        ..staff("staff_assumed", 17, Staff::GlobalAdmin)
    },
    Persona {
        org: Some(OrgRole::Member),
        ..staff("staff_plain_member", 18, Staff::GlobalAdmin)
    },
    // A real plain membership AND a live assume session: the membership must
    // win, everywhere (an assume session must not elevate a real member).
    Persona {
        org: Some(OrgRole::Member),
        assume: true,
        ..staff("staff_member_assumed", 27, Staff::GlobalAdmin)
    },
    staff("operator_scoped_here", 19, Staff::OperatorHere),
    staff("operator_scoped_elsewhere", 20, Staff::OperatorElsewhere),
    Persona {
        deleted: true,
        ..member("deleted_member", 21)
    },
    Persona {
        grants: &[(APP_ORG, "member"), (APP_DIRECT, "member")],
        ..crew("crew_active", 22, Crew::Active, Rostered::StoreA)
    },
    crew("crew_ungranted", 23, Crew::Active, Rostered::StoreA),
    Persona {
        grants: &[(APP_ORG, "member")],
        ..crew("crew_suspended", 24, Crew::Suspended, Rostered::StoreA)
    },
    Persona {
        grants: &[(APP_ORG, "member")],
        ..crew("crew_org_wide", 25, Crew::Active, Rostered::OrgWide)
    },
    Persona {
        rostered: Rostered::StoreB,
        ..member("member_at_store_b", 26)
    },
];

impl Persona {
    const fn named(mut self, key: &'static str, n: u32) -> Self {
        self.key = key;
        self.n = n;
        self
    }

    pub(super) fn user_id(&self) -> Uuid {
        id(K_USER, self.n)
    }

    pub(super) fn email(&self) -> Option<String> {
        // A frontline worker has no mailbox, by design.
        self.crew
            .is_none()
            .then(|| format!("{}@parity.test", self.key.replace('+', ".")))
    }

    /// A per-persona row a mutating request targets, so one persona's write
    /// never changes what the next one is answered. `slot` names which.
    pub(super) fn target(&self, slot: u32) -> Uuid {
        id(K_TARGET, self.n * 100 + slot)
    }
}

/// The worker a sign-in cell signs in as.
pub(super) const fn login_worker(n: u32) -> Uuid {
    id(K_USER, n)
}

/// The target slots ([`Persona::target`]).
pub(super) const T_WORKER: u32 = 1;
pub(super) const T_DEVICE: u32 = 2;
pub(super) const T_UNBOUND_DEVICE: u32 = 3;
pub(super) const T_MEMBER: u32 = 4;
pub(super) const T_REMOVED: u32 = 5;

fn ts() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z").expect("fixed timestamp")
}

pub(super) async fn seed(db: &DatabaseConnection) {
    org(db, ORG, "Parity Poke", ORG_SLUG).await;
    org(db, OTHER_ORG, "Parity Elsewhere", OTHER_SLUG).await;
    workspace(db, WS, ORG).await;
    workspace(db, OTHER_WS, OTHER_ORG).await;
    places(db).await;
    for app in APPS {
        seed_app(db, app).await;
    }
    team(db, TEAM, "Store leads").await;
    team(db, SCRATCH_TEAM, "Scratch").await;
    app_team_grants::ActiveModel {
        id: ActiveValue::Set(id(K_ROW, 1)),
        app_id: ActiveValue::Set(APP_TEAM.id),
        team_id: ActiveValue::Set(TEAM),
        role: ActiveValue::Set("member".into()),
        created_at: ActiveValue::Set(ts()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed team grant");
    for p in PERSONAS {
        persona(db, p).await;
        targets(db, p).await;
    }
}

async fn org(db: &DatabaseConnection, org_id: Uuid, name: &str, slug: &str) {
    organizations::ActiveModel {
        id: ActiveValue::Set(org_id),
        name: ActiveValue::Set(name.into()),
        slug: ActiveValue::Set(slug.into()),
        created_at: ActiveValue::Set(ts()),
        updated_at: ActiveValue::Set(ts()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
}

async fn workspace(db: &DatabaseConnection, ws: Uuid, org_id: Uuid) {
    workspaces::ActiveModel {
        id: ActiveValue::Set(ws),
        name: ActiveValue::Set(format!("parity {}", ws.simple())),
        git_namespace_id: ActiveValue::Set(None),
        git_remote_url: ActiveValue::Set(None),
        created_at: ActiveValue::Set(ts()),
        updated_at: ActiveValue::Set(ts()),
        path: ActiveValue::Set(None),
        last_opened_at: ActiveValue::Set(None),
        created_by: ActiveValue::Set(None),
        org_id: ActiveValue::Set(Some(org_id)),
        status: ActiveValue::Set(WorkspaceStatus::Ready),
        error: ActiveValue::Set(None),
        monthly_vlm_budget_micros: ActiveValue::Set(None),
        current_revision_id: ActiveValue::Set(None),
        default_branch: ActiveValue::Set(None),
        repo_subdir: ActiveValue::Set(None),
        default_branch_attempted_at: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed workspace");
}

async fn places(db: &DatabaseConnection) {
    for (place, name) in [(STORE_A, "Store A"), (STORE_B, "Store B")] {
        locations::ActiveModel {
            id: ActiveValue::Set(place),
            org_id: ActiveValue::Set(ORG),
            name: ActiveValue::Set(name.into()),
            status: ActiveValue::Set("open".into()),
            timezone: ActiveValue::Set("UTC".into()),
            external_id: ActiveValue::Set(None),
            parent_id: ActiveValue::Set(None),
            kind: ActiveValue::Set(Some("store".into())),
            created_at: ActiveValue::Set(ts()),
            updated_at: ActiveValue::Set(ts()),
        }
        .insert(db)
        .await
        .expect("seed place");
    }
    for (role, name, scope) in [
        (CREW_ROLE, "Crew", "location"),
        (AREA_ROLE, "Area Manager", "franchisor"),
    ] {
        org_roles::ActiveModel {
            id: ActiveValue::Set(role),
            org_id: ActiveValue::Set(ORG),
            name: ActiveValue::Set(name.into()),
            scope: ActiveValue::Set(scope.into()),
            created_at: ActiveValue::Set(ts()),
            updated_at: ActiveValue::Set(ts()),
        }
        .insert(db)
        .await
        .expect("seed position");
    }
}

async fn seed_app(db: &DatabaseConnection, app: AppShape) {
    apps::ActiveModel {
        id: ActiveValue::Set(app.id),
        org_id: ActiveValue::Set(ORG),
        project_id: ActiveValue::Set(WS),
        slug: ActiveValue::Set(app.key.into()),
        name: ActiveValue::Set("Store Ops".into()),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("parity/store-ops".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(json!({})),
        visibility: ActiveValue::Set(if app.restricted { "members" } else { "org" }.into()),
        published_at: ActiveValue::Set(app.published.then(ts)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
}

async fn team(db: &DatabaseConnection, team_id: Uuid, name: &str) {
    org_teams::ActiveModel {
        id: ActiveValue::Set(team_id),
        org_id: ActiveValue::Set(ORG),
        name: ActiveValue::Set(name.into()),
        description: ActiveValue::Set(None),
        created_at: ActiveValue::Set(ts()),
        updated_at: ActiveValue::Set(ts()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed team");
}

pub(super) async fn user(
    db: &DatabaseConnection,
    user_id: Uuid,
    name: &str,
    email: Option<String>,
) {
    users::ActiveModel {
        id: ActiveValue::Set(user_id),
        email: ActiveValue::Set(email),
        name: ActiveValue::Set(name.into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        magic_link_token: ActiveValue::Set(None),
        magic_link_token_expires_at: ActiveValue::Set(None),
        status: ActiveValue::Set(UserStatus::Active),
        created_at: ActiveValue::Set(ts()),
        last_login_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed user");
}

pub(super) async fn org_member(
    db: &DatabaseConnection,
    row: Uuid,
    org_id: Uuid,
    user_id: Uuid,
    role: OrgRole,
) {
    org_members::ActiveModel {
        id: ActiveValue::Set(row),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(user_id),
        role: ActiveValue::Set(role),
        created_at: ActiveValue::Set(ts()),
        updated_at: ActiveValue::Set(ts()),
    }
    .insert(db)
    .await
    .expect("seed org membership");
}

/// A frontline worker of [`ORG`].
pub(super) struct Worker<'a> {
    pub id: Uuid,
    /// What they pick themselves out by on the kiosk.
    pub identifier: &'a str,
    pub status: Crew,
    /// Where their position is.
    pub at: Rostered,
    /// Their PIN credential's hash.
    pub hash: &'a str,
}

/// A frontline worker: standing, a PIN credential, and a position.
pub(super) async fn worker(db: &DatabaseConnection, w: &Worker<'_>) {
    let Worker {
        id: user_id,
        identifier,
        status,
        at,
        hash,
    } = *w;
    user(db, user_id, identifier, None).await;
    org_frontline_members::ActiveModel {
        org_id: ActiveValue::Set(ORG),
        user_id: ActiveValue::Set(user_id),
        status: ActiveValue::Set(
            match status {
                Crew::Active => org_frontline_members::STATUS_ACTIVE,
                Crew::Suspended => org_frontline_members::STATUS_SUSPENDED,
            }
            .into(),
        ),
        created_at: ActiveValue::Set(ts()),
    }
    .insert(db)
    .await
    .expect("seed frontline standing");
    user_credentials::ActiveModel {
        id: ActiveValue::Set(row_for(user_id, 1)),
        user_id: ActiveValue::Set(user_id),
        kind: ActiveValue::Set(oxy_authn::frontline::KIND_PIN.into()),
        org_id: ActiveValue::Set(Some(ORG)),
        identifier: ActiveValue::Set(identifier.into()),
        secret_hash: ActiveValue::Set(Some(hash.into())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed pin credential");
    roster(db, user_id, at).await;
}

/// A row id derived from a user id, for the rows a user owns one of.
fn row_for(user_id: Uuid, slot: u128) -> Uuid {
    Uuid::from_u128(user_id.as_u128() ^ (slot << 96))
}

async fn roster(db: &DatabaseConnection, user_id: Uuid, at: Rostered) {
    let (role, location) = match at {
        Rostered::Nowhere => return,
        Rostered::StoreA => (CREW_ROLE, Some(STORE_A)),
        Rostered::StoreB => (CREW_ROLE, Some(STORE_B)),
        Rostered::OrgWide => (AREA_ROLE, None),
    };
    org_role_members::ActiveModel {
        id: ActiveValue::Set(row_for(user_id, 2)),
        org_id: ActiveValue::Set(ORG),
        role_id: ActiveValue::Set(role),
        user_id: ActiveValue::Set(user_id),
        location_id: ActiveValue::Set(location),
        supervisor_id: ActiveValue::Set(None),
        created_at: ActiveValue::Set(ts()),
    }
    .insert(db)
    .await
    .expect("seed position");
}

async fn persona(db: &DatabaseConnection, p: &Persona) {
    let uid = p.user_id();
    match p.crew {
        // Never verified: the crew personas sign in by session, not PIN. The
        // PIN cells have workers of their own (`crew::login_cells`).
        Some(status) => {
            let w = Worker {
                id: uid,
                identifier: p.key,
                status,
                at: p.rostered,
                hash: "$argon2id$unused",
            };
            worker(db, &w).await
        }
        None => {
            user(db, uid, p.key, p.email()).await;
            roster(db, uid, p.rostered).await;
        }
    }
    if let Some(role) = p.org.clone() {
        org_member(db, row_for(uid, 3), ORG, uid, role).await;
    }
    if p.other_org {
        org_member(db, row_for(uid, 4), OTHER_ORG, uid, OrgRole::Member).await;
    }
    grant_rows(db, p).await;
    if let Some(standing) = p.staff {
        staff_grant(db, p, standing).await;
    }
}

/// A persona's workspace override, app grants and team membership.
async fn grant_rows(db: &DatabaseConnection, p: &Persona) {
    let uid = p.user_id();
    if let Some(role) = p.ws.clone() {
        workspace_members::ActiveModel {
            id: ActiveValue::Set(row_for(uid, 5)),
            workspace_id: ActiveValue::Set(WS),
            user_id: ActiveValue::Set(uid),
            role: ActiveValue::Set(role),
            created_at: ActiveValue::Set(ts()),
            updated_at: ActiveValue::Set(ts()),
        }
        .insert(db)
        .await
        .expect("seed workspace override");
    }
    for (i, (app, role)) in p.grants.iter().enumerate() {
        app_members::ActiveModel {
            id: ActiveValue::Set(row_for(uid, 10 + i as u128)),
            app_id: ActiveValue::Set(app.id),
            user_id: ActiveValue::Set(uid),
            role: ActiveValue::Set((*role).into()),
            ..Default::default()
        }
        .insert(db)
        .await
        .expect("seed app grant");
    }
    if p.in_team {
        org_team_members::ActiveModel {
            id: ActiveValue::Set(row_for(uid, 6)),
            team_id: ActiveValue::Set(TEAM),
            user_id: ActiveValue::Set(uid),
            created_at: ActiveValue::Set(ts()),
            created_by: ActiveValue::Set(None),
        }
        .insert(db)
        .await
        .expect("seed team membership");
    }
}

async fn staff_grant(db: &DatabaseConnection, p: &Persona, standing: Staff) {
    let row = row_for(p.user_id(), 7);
    let (role, scope) = match standing {
        Staff::GlobalAdmin => (PlatformRole::GlobalAdmin, None),
        Staff::OperatorHere => (PlatformRole::AppOperator, Some(ORG)),
        Staff::OperatorElsewhere => (PlatformRole::AppOperator, Some(OTHER_ORG)),
    };
    app_admins::ActiveModel {
        id: ActiveValue::Set(row),
        email: ActiveValue::Set(p.email().expect("staff have a mailbox")),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::Set(ts()),
        role: ActiveValue::Set(role.as_str().to_string()),
        scope_all: ActiveValue::Set(scope.is_none()),
        updated_at: ActiveValue::Set(ts()),
    }
    .insert(db)
    .await
    .expect("seed staff grant");
    if let Some(org_id) = scope {
        app_admin_scope_orgs::ActiveModel {
            id: ActiveValue::Set(row_for(p.user_id(), 8)),
            app_admin_id: ActiveValue::Set(row),
            org_id: ActiveValue::Set(org_id),
            created_at: ActiveValue::Set(ts()),
            created_by: ActiveValue::Set(None),
        }
        .insert(db)
        .await
        .expect("seed staff scope");
    }
}

/// The rows each persona's mutating requests target: a worker to suspend,
/// re-PIN and re-grant; a bound kiosk to rename and revoke; an unbound one to
/// re-issue a link for; a member to re-role and team; one to remove.
async fn targets(db: &DatabaseConnection, p: &Persona) {
    let identifier = format!("target-{}", p.n);
    let w = Worker {
        id: p.target(T_WORKER),
        identifier: &identifier,
        status: Crew::Active,
        at: Rostered::StoreA,
        hash: "$argon2id$unused",
    };
    worker(db, &w).await;
    for (slot, bound) in [(T_DEVICE, true), (T_UNBOUND_DEVICE, false)] {
        kiosk_row(db, p.target(slot), &format!("kiosk {} {slot}", p.n), bound).await;
    }
    for (slot, name) in [(T_MEMBER, "re-role"), (T_REMOVED, "remove")] {
        let uid = p.target(slot);
        user(db, uid, name, Some(format!("{name}-{}@parity.test", p.n))).await;
        org_member(db, row_for(uid, 3), ORG, uid, OrgRole::Member).await;
    }
}

/// A kiosk row of [`ORG`] at [`STORE_A`]: bound (an enrolled tablet, whose
/// secret is never presented here) or awaiting its enrol link.
async fn kiosk_row(db: &DatabaseConnection, device: Uuid, name: &str, bound: bool) {
    use sea_orm::ActiveValue::Set;
    let far = DateTime::parse_from_rfc3339("2099-01-01T00:00:00Z").expect("far future");
    entity::org_kiosk_devices::ActiveModel {
        id: Set(device),
        org_id: Set(ORG),
        name: Set(name.into()),
        return_to: Set(None),
        enrol_token_hash: Set((!bound).then(|| format!("parity-unused-{}", device.simple()))),
        enrol_expires_at: Set((!bound).then_some(far)),
        secret_hash: Set(bound.then(|| "parity-unused".to_string())),
        created_by: Set(None),
        created_at: Set(ts()),
        bound_at: Set(bound.then(ts)),
        last_seen_at: Set(None),
        revoked_at: Set(None),
        location_id: Set(Some(STORE_A)),
        idle_timeout_seconds: Set(None),
        public_key: Set(None),
        key_id: Set(None),
        key_alg: Set(None),
        key_bound_at: Set(None),
    }
    .insert(db)
    .await
    .expect("seed kiosk");
}

/// Marks a persona deleted, after its session exists.
pub(super) async fn delete_user(db: &DatabaseConnection, user_id: Uuid) {
    let mut row: users::ActiveModel = users::Entity::find_by_id(user_id)
        .one(db)
        .await
        .expect("read user")
        .expect("user exists")
        .into();
    row.status = ActiveValue::Set(UserStatus::Deleted);
    row.update(db).await.expect("mark deleted");
}
