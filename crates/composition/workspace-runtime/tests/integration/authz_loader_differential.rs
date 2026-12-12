//! Differential tests for the authz **fact loader**, against a real PostgreSQL.
//!
//! Skips automatically when `OXY_DATABASE_URL` is unset (i.e. pure unit-test builds).
//!
//! To run locally:
//!   OXY_DATABASE_URL=postgres://... cargo nextest run -p oxy-workspace-runtime --test integration -E 'test(authz_loader_differential)'
//!
//! ## Why this exists
//!
//! The unit differential tests (`server::authz::differential`) prove the MODEL
//! matches the shipped guards — but they hand-build the [`PrincipalFacts`], so they
//! test an *assumption* about what the loader returns, not the loader. A loader bug
//! (wrong column, missed partner condition, an over-broad set) would sail straight
//! through them and only surface as a live wrong answer.
//!
//! So: seed real rows, run the REAL `load_principal_facts` against them, and assert
//! the facts are what the policy tests assume. Together the two layers are an
//! end-to-end proof with no production traffic required — which matters, because a
//! shadow window can't validate anything while there are ~no users to generate the
//! traffic it samples.
//!
//! Each test seeds its own uniquely-keyed rows, so they're independent and re-runnable.

use entity::{
    app_admins, app_members, app_team_grants, apps, org_members, org_team_members, org_teams,
    organizations, partner_capabilities, partner_grants, partner_orgs, partner_role_bindings,
    users, workspace_members, workspaces,
};
use oxy_authz::{Action, PlatformRole, Resource, allows};
use oxy_platform::db::establish_connection;
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use uuid::Uuid;

/// The real loader, asked as a browser session asks it: a user with no API
/// token, so nothing narrows the facts.
async fn load_principal_facts(
    conn: &DatabaseConnection,
    user_id: Uuid,
    email: &str,
) -> Option<oxy_authz::PrincipalFacts> {
    let caller = oxy_access::Caller::without_credential(user_id, email);
    oxy_access::loader::load_principal_facts(conn, &caller).await
}

fn db_unavailable() -> bool {
    std::env::var("OXY_DATABASE_URL").is_err()
}

async fn seed_user(conn: &DatabaseConnection) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let email = format!("authz-diff-{id}@example.com");
    users::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(Some(email.clone())),
        name: ActiveValue::Set("Authz Differential".into()),
        picture: ActiveValue::Set(None),
        email_verified: ActiveValue::Set(true),
        magic_link_token: ActiveValue::Set(None),
        magic_link_token_expires_at: ActiveValue::Set(None),
        status: ActiveValue::Set(users::UserStatus::Active),
        created_at: ActiveValue::NotSet,
        last_login_at: ActiveValue::NotSet,
    }
    .insert(conn)
    .await
    .expect("seed user");
    (id, email)
}

async fn seed_org(conn: &DatabaseConnection) -> Uuid {
    let id = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(id),
        name: ActiveValue::Set(format!("Authz Diff Org {id}")),
        slug: ActiveValue::Set(format!("authz-diff-{id}")),
        logo: ActiveValue::NotSet,
        logo_content_type: ActiveValue::NotSet,
        created_at: ActiveValue::NotSet,
        updated_at: ActiveValue::NotSet,
    }
    .insert(conn)
    .await
    .expect("seed org");
    id
}

async fn seed_membership(
    conn: &DatabaseConnection,
    org_id: Uuid,
    user_id: Uuid,
    role: org_members::OrgRole,
) -> Uuid {
    let id = Uuid::new_v4();
    org_members::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(user_id),
        role: ActiveValue::Set(role),
        created_at: ActiveValue::NotSet,
        updated_at: ActiveValue::NotSet,
    }
    .insert(conn)
    .await
    .expect("seed membership");
    id
}

async fn seed_app_admin(conn: &DatabaseConnection, email: &str) {
    seed_platform_grant(conn, email, PlatformRole::GlobalAdmin, None).await;
}

/// Seed a platform grant. `scope` of `None` is unbounded; `Some(orgs)` writes
/// `scope_all = false` plus the child rows.
async fn seed_platform_grant(
    conn: &DatabaseConnection,
    email: &str,
    role: PlatformRole,
    scope: Option<&[Uuid]>,
) {
    let id = Uuid::new_v4();
    app_admins::ActiveModel {
        id: ActiveValue::Set(id),
        email: ActiveValue::Set(email.to_string()),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        role: ActiveValue::Set(role.as_str().to_string()),
        scope_all: ActiveValue::Set(scope.is_none()),
        updated_at: ActiveValue::NotSet,
    }
    .insert(conn)
    .await
    .expect("seed app_admin");

    for org_id in scope.unwrap_or_default() {
        entity::app_admin_scope_orgs::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            app_admin_id: ActiveValue::Set(id),
            org_id: ActiveValue::Set(*org_id),
            created_at: ActiveValue::NotSet,
            created_by: ActiveValue::Set(None),
        }
        .insert(conn)
        .await
        .expect("seed app_admin scope org");
    }
}

/// The **positive** Global-Admin grant — the direction `app_admins` membership actually
/// *elevates* a principal. `loader_derives_org_role_sets_from_real_rows` only asserts the
/// negative (a user not in `app_admins` is not global admin), which a loader that never
/// set the flag would also pass. Seed the row and prove the grant flows through the
/// `authz::globals::is_app_admin_email` read the loader depends on.
#[tokio::test]
async fn loader_grants_global_admin_to_an_app_admins_member() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    seed_app_admin(&conn, &email).await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader must resolve facts against a live seeded database");
    assert!(
        facts.is_global_admin(),
        "a user seeded into app_admins must load as Global Admin — the elevation path that \
         only the negative case was guarding"
    );
}

/// **The capability split, against real rows.** The unit tests hand-build
/// `PlatformStanding`, so they test an *assumption* about the loader. This is the one
/// that tests the loader: seed an `app_operator` grant and prove the role survives the
/// round trip, so the app rings open and org deletion does not.
///
/// A loader that ignored `role` and kept minting Global Admins would pass every unit
/// test in `oxy-authz` and fail here.
#[tokio::test]
async fn loader_reads_the_role_so_an_app_operator_cannot_delete_an_org() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let org_id = seed_org(&conn).await;
    seed_platform_grant(&conn, &email, PlatformRole::AppOperator, None).await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader must resolve facts against a live seeded database");

    assert!(
        allows(
            &facts,
            Action::AppAdmin,
            &Resource::app(Uuid::new_v4(), org_id)
        ),
        "an app operator must reach the app rings — the role has to be useful"
    );
    assert!(
        !allows(&facts, Action::OrgOwnerManage, &Resource::org(org_id)),
        "an app operator must NOT reach org deletion; if this fails the loader is \
         discarding `role` and every grant is a Global Admin again"
    );
    assert!(
        !allows(&facts, Action::MemberInvite, &Resource::org(org_id)),
        "nor org member management"
    );
}

/// Scope, against real rows: a bounded grant reaches its own orgs and no others.
///
/// Pins the child-table read AND the fail-closed direction — `scope_all = false` with
/// rows for org A must not resolve to "everything" for org B.
#[tokio::test]
async fn loader_reads_scope_rows_and_fences_tenant_reach() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let in_scope = seed_org(&conn).await;
    let out_of_scope = seed_org(&conn).await;
    seed_platform_grant(&conn, &email, PlatformRole::AppOperator, Some(&[in_scope])).await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader must resolve facts against a live seeded database");

    assert!(
        allows(
            &facts,
            Action::AppAdmin,
            &Resource::app(Uuid::new_v4(), in_scope)
        ),
        "the granted org must be reachable"
    );
    assert!(
        !allows(
            &facts,
            Action::AppAdmin,
            &Resource::app(Uuid::new_v4(), out_of_scope)
        ),
        "an org outside the grant's scope must not be reachable — scope is loaded from \
         app_admin_scope_orgs, and dropping that read reads as unbounded"
    );
}

/// The org-role sets are the backbone of every tenant ring: `owned ⊆ admin ⊆ member`.
/// If this derivation is wrong, every ring is wrong.
#[tokio::test]
async fn loader_derives_org_role_sets_from_real_rows() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    for (role, expect_owned, expect_admin) in [
        (org_members::OrgRole::Owner, true, true),
        (org_members::OrgRole::Admin, false, true),
        (org_members::OrgRole::Member, false, false),
    ] {
        let (user_id, email) = seed_user(&conn).await;
        let org_id = seed_org(&conn).await;
        seed_membership(&conn, org_id, user_id, role.clone()).await;

        let facts = load_principal_facts(&conn, user_id, &email).await.expect(
            "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
        );

        assert_eq!(
            facts.owned_orgs.contains(&org_id),
            expect_owned,
            "owned_orgs for {role:?}"
        );
        assert_eq!(
            facts.admin_orgs.contains(&org_id),
            expect_admin,
            "admin_orgs for {role:?}"
        );
        // Every role is a member — the containment the rings rely on.
        assert!(
            facts.member_orgs.contains(&org_id),
            "member_orgs for {role:?}"
        );
    }
}

/// A user must never pick up standing in an org they don't belong to. This is the
/// tenant-isolation property the whole model rests on.
#[tokio::test]
async fn loader_gives_no_standing_in_a_foreign_org() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let mine = seed_org(&conn).await;
    let theirs = seed_org(&conn).await;
    seed_membership(&conn, mine, user_id, org_members::OrgRole::Owner).await;

    let facts = load_principal_facts(&conn, user_id, &email).await.expect(
        "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
    );

    assert!(facts.member_orgs.contains(&mine));
    for set in [&facts.owned_orgs, &facts.admin_orgs, &facts.member_orgs] {
        assert!(!set.contains(&theirs), "leaked standing into a foreign org");
    }
    assert!(
        !facts
            .partners
            .iter()
            .any(|p| p.client_orgs.contains(&theirs)),
        "leaked partner standing into a foreign org"
    );
}

/// A plain member of a NON-partner org must get no partner sets — the short-circuit
/// the loader relies on for the common case.
#[tokio::test]
async fn loader_gives_no_partner_sets_to_an_ordinary_member() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let org_id = seed_org(&conn).await;
    seed_membership(&conn, org_id, user_id, org_members::OrgRole::Member).await;

    let facts = load_principal_facts(&conn, user_id, &email).await.expect(
        "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
    );
    assert!(facts.partners.is_empty());
    assert!(!facts.is_global_admin(), "not seeded into app_admins");
}

/// The partner path end-to-end, and the distinction that a mis-model would have leaked:
/// `managed_orgs` is the coarse "operates this client"; `develop_apps_orgs` is the
/// narrower data-plane capability. A managing partner WITHOUT develop_apps must get the
/// former and NOT the latter — otherwise it reads another tenant's app data.
#[tokio::test]
async fn loader_separates_managed_orgs_from_the_develop_apps_data_plane() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    for develop_apps in [false, true] {
        let (user_id, email) = seed_user(&conn).await;
        let partner_org = seed_org(&conn).await;
        let client_org = seed_org(&conn).await;

        // The operator is an ordinary member of the PARTNER org...
        let membership_id =
            seed_membership(&conn, partner_org, user_id, org_members::OrgRole::Member).await;

        // ...that org holds an ACTIVE partner grant...
        partner_grants::ActiveModel {
            org_id: ActiveValue::Set(partner_org),
            status: ActiveValue::Set("active".into()),
            created_by: ActiveValue::Set(None),
            created_at: ActiveValue::NotSet,
        }
        .insert(&conn)
        .await
        .expect("seed grant");

        // ...with a ceiling that may or may not include develop_apps...
        partner_capabilities::ActiveModel {
            org_id: ActiveValue::Set(partner_org),
            manage_members: ActiveValue::Set(false),
            manage_apps: ActiveValue::Set(true),
            develop_apps: ActiveValue::Set(develop_apps),
            view_audit: ActiveValue::Set(false),
            manage_billing: ActiveValue::Set(false),
            manage_secrets: ActiveValue::Set(false),
            create_orgs: ActiveValue::Set(false),
            manage_org_settings: ActiveValue::Set(false),
            updated_at: ActiveValue::NotSet,
        }
        .insert(&conn)
        .await
        .expect("seed capabilities");

        // ...the member holds partner access...
        partner_role_bindings::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            org_member_id: ActiveValue::Set(membership_id),
            created_at: ActiveValue::NotSet,
        }
        .insert(&conn)
        .await
        .expect("seed binding");

        // ...and the partner manages the client.
        partner_orgs::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            partner_org_id: ActiveValue::Set(partner_org),
            managed_org_id: ActiveValue::Set(client_org),
            created_by: ActiveValue::Set(None),
            created_at: ActiveValue::NotSet,
        }
        .insert(&conn)
        .await
        .expect("seed partner_orgs");

        let facts = load_principal_facts(&conn, user_id, &email).await.expect(
            "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
        );

        let standing = facts
            .partners
            .iter()
            .find(|p| p.partner_id == partner_org)
            .expect("an operator of an active grant has a standing in that partner");
        assert!(
            standing.client_orgs.contains(&client_org),
            "an operator of an active grant manages the client (develop_apps={develop_apps})"
        );
        assert!(
            standing.caps.contains(&oxy_authz::Cap::ManageApps),
            "the seeded ceiling grants manage_apps"
        );
        assert_eq!(
            standing.caps.contains(&oxy_authz::Cap::DevelopApps),
            develop_apps,
            "the data plane must follow the develop_apps ceiling ONLY (develop_apps={develop_apps})"
        );
        // The client's own org is not one the operator is a member of.
        assert!(!facts.member_orgs.contains(&client_org));
    }
}

/// A member of a partner org WITHOUT a partner-access binding is just an employee of
/// that org — they manage nothing.
#[tokio::test]
async fn loader_gives_no_managed_orgs_without_a_partner_access_binding() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let partner_org = seed_org(&conn).await;
    let client_org = seed_org(&conn).await;
    seed_membership(&conn, partner_org, user_id, org_members::OrgRole::Member).await;

    partner_grants::ActiveModel {
        org_id: ActiveValue::Set(partner_org),
        status: ActiveValue::Set("active".into()),
        created_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
    }
    .insert(&conn)
    .await
    .expect("seed grant");
    partner_orgs::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        partner_org_id: ActiveValue::Set(partner_org),
        managed_org_id: ActiveValue::Set(client_org),
        created_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
    }
    .insert(&conn)
    .await
    .expect("seed partner_orgs");
    // NOTE: no partner_role_bindings row.

    let facts = load_principal_facts(&conn, user_id, &email).await.expect(
        "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
    );
    assert!(
        facts.partners.is_empty(),
        "a member without partner access manages nothing"
    );
}

/// A SUSPENDED grant confers nothing, however complete the rest of the setup is.
#[tokio::test]
async fn loader_ignores_a_suspended_partner_grant() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    let (user_id, email) = seed_user(&conn).await;
    let partner_org = seed_org(&conn).await;
    let client_org = seed_org(&conn).await;
    let membership_id =
        seed_membership(&conn, partner_org, user_id, org_members::OrgRole::Member).await;

    partner_grants::ActiveModel {
        org_id: ActiveValue::Set(partner_org),
        status: ActiveValue::Set("suspended".into()),
        created_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
    }
    .insert(&conn)
    .await
    .expect("seed grant");
    partner_role_bindings::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_member_id: ActiveValue::Set(membership_id),
        created_at: ActiveValue::NotSet,
    }
    .insert(&conn)
    .await
    .expect("seed binding");
    partner_orgs::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        partner_org_id: ActiveValue::Set(partner_org),
        managed_org_id: ActiveValue::Set(client_org),
        created_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
    }
    .insert(&conn)
    .await
    .expect("seed partner_orgs");

    let facts = load_principal_facts(&conn, user_id, &email).await.expect(
        "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
    );
    assert!(
        facts.partners.is_empty(),
        "a suspended grant must confer nothing"
    );
}

/// `ws_admin_override` must carry ONLY the exceptional elevations — a Viewer/Member
/// override must not appear, or a plain member would gain workspace-admin.
#[tokio::test]
async fn loader_loads_only_elevating_workspace_overrides() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");

    for (role, expect) in [
        (workspace_members::WorkspaceRole::Owner, true),
        (workspace_members::WorkspaceRole::Admin, true),
        (workspace_members::WorkspaceRole::Member, false),
        (workspace_members::WorkspaceRole::Viewer, false),
    ] {
        let (user_id, email) = seed_user(&conn).await;
        let org_id = seed_org(&conn).await;
        seed_membership(&conn, org_id, user_id, org_members::OrgRole::Member).await;

        let workspace_id = Uuid::new_v4();
        workspaces::ActiveModel {
            id: ActiveValue::Set(workspace_id),
            name: ActiveValue::Set(format!("authz-diff-ws-{workspace_id}")),
            org_id: ActiveValue::Set(Some(org_id)),
            created_by: ActiveValue::Set(Some(user_id)),
            status: ActiveValue::Set(workspaces::WorkspaceStatus::Ready),
            ..Default::default()
        }
        .insert(&conn)
        .await
        .expect("seed workspace");

        workspace_members::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            workspace_id: ActiveValue::Set(workspace_id),
            user_id: ActiveValue::Set(user_id),
            role: ActiveValue::Set(role.clone()),
            created_at: ActiveValue::NotSet,
            updated_at: ActiveValue::NotSet,
        }
        .insert(&conn)
        .await
        .expect("seed workspace member");

        let facts = load_principal_facts(&conn, user_id, &email).await.expect(
            "the loader must resolve facts against a live seeded database; None means a lookup \
         errored, which every caller reads as unknown-not-absent",
        );
        assert_eq!(
            facts.ws_admin_override.contains(&workspace_id),
            expect,
            "ws_admin_override must carry only Admin/Owner elevations (role={role:?})"
        );
    }
}

// ── Per-app membership facts ──────────────────────────────────────────────────

/// Seed a custom app. `project_id` is a workspace id but carries no FK, so a
/// bare uuid is enough here — we're testing membership, not the workspace join.
async fn seed_app(conn: &DatabaseConnection, org_id: Uuid, restricted: bool) -> Uuid {
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        slug: ActiveValue::Set(format!("authz-diff-app-{id}")),
        name: ActiveValue::Set("Authz Differential App".into()),
        org_id: ActiveValue::Set(org_id),
        project_id: ActiveValue::Set(Uuid::new_v4()),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("authz/diff".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        visibility: ActiveValue::Set(if restricted { "members" } else { "org" }.to_string()),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed app");
    id
}

async fn seed_app_member(conn: &DatabaseConnection, app_id: Uuid, user_id: Uuid, role: &str) {
    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app_id),
        user_id: ActiveValue::Set(user_id),
        role: ActiveValue::Set(role.to_string()),
        created_at: ActiveValue::NotSet,
        created_by: ActiveValue::Set(None),
    }
    .insert(conn)
    .await
    .expect("seed app member");
}

/// The facts half of the per-app work: `app_members` rows must reach
/// `PrincipalFacts`, with `admin ⊆ all` the way the org sets nest. If this
/// regresses, `Ring::AppAccess` denies a restricted app to its own members and
/// `Ring::AppAdmin` denies the app's admin — both silent, both fail-closed, and
/// neither visible to the hand-built unit differential.
#[tokio::test]
async fn loader_derives_app_membership_sets_from_real_rows() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let conn = establish_connection().await.expect("connect");
    let org_id = seed_org(&conn).await;

    // A plain app member: in `app_memberships`, NOT in the admin set.
    let (member_id, member_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, member_id, org_members::OrgRole::Member).await;
    let app_id = seed_app(&conn, org_id, true).await;
    seed_app_member(&conn, app_id, member_id, "member").await;

    let facts = load_principal_facts(&conn, member_id, &member_email)
        .await
        .expect("loader must resolve facts against a live seeded database");
    assert!(
        facts.app_memberships.contains(&app_id),
        "an app_members row must load into app_memberships"
    );
    assert!(
        !facts.app_admin_memberships.contains(&app_id),
        "role='member' must NOT load as an app admin — that would hand the app's \
         privileged surface to every member"
    );

    // An app admin: in BOTH sets (admin implies membership, like owner→member).
    let (admin_id, admin_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, admin_id, org_members::OrgRole::Member).await;
    seed_app_member(&conn, app_id, admin_id, "admin").await;
    let facts = load_principal_facts(&conn, admin_id, &admin_email)
        .await
        .expect("loader facts");
    assert!(facts.app_memberships.contains(&app_id));
    assert!(
        facts.app_admin_memberships.contains(&app_id),
        "role='admin' must load into app_admin_memberships"
    );

    // A user with no app_members row holds neither, even as an org member.
    let (outsider_id, outsider_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, outsider_id, org_members::OrgRole::Member).await;
    let facts = load_principal_facts(&conn, outsider_id, &outsider_email)
        .await
        .expect("loader facts");
    assert!(
        !facts.app_memberships.contains(&app_id) && !facts.app_admin_memberships.contains(&app_id),
        "plain org membership must not synthesize per-app membership — that would \
         make restricted apps meaningless"
    );
}

/// Membership must not bleed across apps: a row for app A says nothing about B.
#[tokio::test]
async fn loader_scopes_app_membership_to_its_own_app() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let conn = establish_connection().await.expect("connect");
    let org_id = seed_org(&conn).await;
    let (user_id, email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, user_id, org_members::OrgRole::Member).await;

    let mine = seed_app(&conn, org_id, true).await;
    let theirs = seed_app(&conn, org_id, true).await;
    seed_app_member(&conn, mine, user_id, "admin").await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader facts");
    assert!(facts.app_admin_memberships.contains(&mine));
    assert!(
        !facts.app_memberships.contains(&theirs) && !facts.app_admin_memberships.contains(&theirs),
        "admin of one app must not confer standing on another app in the same org"
    );
}

// ── Team-reached grants ─────────────────────────────────────────────────────
//
// Teams are the control surface an org admin actually uses, and they reach
// `PrincipalFacts` through a SECOND path (`org_team_members` → `app_team_grants`)
// that the hand-built unit differential cannot see. If this union regresses, every
// team-granted user silently loses the app while direct `app_members` rows keep
// working — the failure would look like "teams don't do anything."

async fn seed_team(conn: &DatabaseConnection, org_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    org_teams::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org_id),
        name: ActiveValue::Set(format!("authz-diff-team-{id}")),
        description: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        updated_at: ActiveValue::NotSet,
        created_by: ActiveValue::Set(None),
    }
    .insert(conn)
    .await
    .expect("seed team");
    id
}

async fn seed_team_member(conn: &DatabaseConnection, team_id: Uuid, user_id: Uuid) {
    org_team_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        team_id: ActiveValue::Set(team_id),
        user_id: ActiveValue::Set(user_id),
        created_at: ActiveValue::NotSet,
        created_by: ActiveValue::Set(None),
    }
    .insert(conn)
    .await
    .expect("seed team member");
}

async fn seed_team_grant(conn: &DatabaseConnection, app_id: Uuid, team_id: Uuid, role: &str) {
    app_team_grants::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app_id),
        team_id: ActiveValue::Set(team_id),
        role: ActiveValue::Set(role.to_string()),
        created_at: ActiveValue::NotSet,
        created_by: ActiveValue::Set(None),
    }
    .insert(conn)
    .await
    .expect("seed team grant");
}

/// A grant reached through a team must land in the same fact vectors a direct
/// `app_members` row does — that union is why no `oxy-authz` ring mentions teams.
#[tokio::test]
async fn loader_unions_team_reached_grants_into_app_membership_sets() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let conn = establish_connection().await.expect("connect");
    let org_id = seed_org(&conn).await;
    let app_id = seed_app(&conn, org_id, true).await;

    // Plain member grant through a team → app_memberships only.
    let (member_id, member_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, member_id, org_members::OrgRole::Member).await;
    let team = seed_team(&conn, org_id).await;
    seed_team_member(&conn, team, member_id).await;
    seed_team_grant(&conn, app_id, team, "member").await;

    let facts = load_principal_facts(&conn, member_id, &member_email)
        .await
        .expect("loader facts");
    assert!(
        facts.app_memberships.contains(&app_id),
        "a team grant must reach app_memberships, or teams grant nothing at all"
    );
    assert!(
        !facts.app_admin_memberships.contains(&app_id),
        "a role='member' team grant must not confer the app's privileged surface"
    );

    // Admin grant through a team → BOTH sets, exactly like a direct admin row.
    let (admin_id, admin_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, admin_id, org_members::OrgRole::Member).await;
    let admin_team = seed_team(&conn, org_id).await;
    seed_team_member(&conn, admin_team, admin_id).await;
    seed_team_grant(&conn, app_id, admin_team, "admin").await;

    let facts = load_principal_facts(&conn, admin_id, &admin_email)
        .await
        .expect("loader facts");
    assert!(
        facts.app_memberships.contains(&app_id) && facts.app_admin_memberships.contains(&app_id),
        "an admin team grant must nest admin ⊆ all, like a direct admin row"
    );
}

/// Being in a team that holds NO grant confers nothing. The team is the audience,
/// not the authority — this is the check that stops "add them to Finance" from
/// quietly meaning "give them every app".
#[tokio::test]
async fn loader_ignores_team_membership_without_a_grant() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let conn = establish_connection().await.expect("connect");
    let org_id = seed_org(&conn).await;
    let granted = seed_app(&conn, org_id, true).await;
    let ungranted = seed_app(&conn, org_id, true).await;

    let (user_id, email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, user_id, org_members::OrgRole::Member).await;
    let team = seed_team(&conn, org_id).await;
    seed_team_member(&conn, team, user_id).await;
    seed_team_grant(&conn, granted, team, "member").await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader facts");
    assert!(facts.app_memberships.contains(&granted));
    assert!(
        !facts.app_memberships.contains(&ungranted),
        "a team grant on one app must not reach another app in the same org"
    );

    // And someone in NO team holds nothing, even with the grant in place.
    let (outsider_id, outsider_email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, outsider_id, org_members::OrgRole::Member).await;
    let facts = load_principal_facts(&conn, outsider_id, &outsider_email)
        .await
        .expect("loader facts");
    assert!(
        !facts.app_memberships.contains(&granted),
        "a grant to a team the user is not in must not reach them"
    );
}

/// The strongest grant wins when both paths name the same app. A direct `member`
/// row plus an `admin` team grant must read as admin — the same way two org
/// memberships resolve — or the two sources would fight and the answer would depend
/// on load order.
#[tokio::test]
async fn loader_takes_the_strongest_grant_when_both_paths_apply() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let conn = establish_connection().await.expect("connect");
    let org_id = seed_org(&conn).await;
    let app_id = seed_app(&conn, org_id, true).await;
    let (user_id, email) = seed_user(&conn).await;
    seed_membership(&conn, org_id, user_id, org_members::OrgRole::Member).await;

    seed_app_member(&conn, app_id, user_id, "member").await;
    let team = seed_team(&conn, org_id).await;
    seed_team_member(&conn, team, user_id).await;
    seed_team_grant(&conn, app_id, team, "admin").await;

    let facts = load_principal_facts(&conn, user_id, &email)
        .await
        .expect("loader facts");
    assert!(
        facts.app_admin_memberships.contains(&app_id),
        "an admin team grant must win over a weaker direct row"
    );
    // And the app must appear exactly once — the union de-duplicates, or a ring
    // reading `.len()` would see phantom grants.
    assert_eq!(
        facts
            .app_memberships
            .iter()
            .filter(|a| **a == app_id)
            .count(),
        1,
        "the two grant paths must union, not append"
    );
}

// ── API tokens: facts capped at the source (API-tokens design §4.4) ─────────────
//
// The unit differential (`server::authz::differential`) hand-builds a token's
// facts. These run the REAL loader as a request carrying the token runs it, over
// seeded rows, and assert the three properties the design names: a ceiling `c`
// on a user of role `r` decides like a session of role `min(r, c)`; no grant on
// the target decides like a non-member; `platform = false` decides like a user
// with no standing. A legacy credential must change nothing at all.

/// What the token under test carries. `partner` is always off.
struct TokenShape {
    all_access: bool,
    platform: bool,
    grants: Vec<oxy_authz::TokenGrant>,
}

/// The real loader, asked as a request authenticated by this API token asks it.
/// `legacy` makes it a row mirroring `api_keys`, which narrows nothing.
async fn load_facts_as_token(
    conn: &DatabaseConnection,
    user_id: Uuid,
    email: &str,
    shape: TokenShape,
) -> oxy_authz::PrincipalFacts {
    let credential = oxy_authz::CredentialContext::from(oxy_authz::CredentialFields {
        token_id: Uuid::new_v4(),
        kind: oxy_authn::token::StoredKind::Personal,
        principal_user_id: user_id,
        all_access: shape.all_access,
        platform: shape.platform,
        partner: false,
        name: "differential".into(),
        display_prefix: "oxy_pat_diff".into(),
        blocked_orgs: Vec::new(),
        expires_at: None,
        service_account: None,
        grants: shape.grants,
        app_publish: Vec::new(),
        app_sandbox: Vec::new(),
        app_access: None,
    });
    let user = oxy_authz::AuthenticatedUser {
        id: user_id,
        email: Some(email.to_string()),
        name: "Authz Differential".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    };
    let caller = oxy_access::Caller::of(&user, Some(&credential));
    oxy_access::loader::load_principal_facts(conn, &caller)
        .await
        .expect("the loader must resolve a token's facts against a live seeded database")
}

fn org_wide(org_id: Uuid, ceiling: oxy_authz::RoleCeiling) -> oxy_authz::TokenGrant {
    oxy_authz::TokenGrant {
        org_id,
        workspace_id: None,
        ceiling,
    }
}

/// A ceiling caps the org role sets at the source, so every ring reads the
/// capped role: an Owner under `c` decides like a session of role `min(Owner, c)`.
#[tokio::test]
async fn loader_caps_a_tokens_org_role_sets_at_its_ceiling() {
    use oxy_authz::RoleCeiling;
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");
    let (user_id, email) = seed_user(&conn).await;
    let org_id = seed_org(&conn).await;
    seed_membership(&conn, org_id, user_id, org_members::OrgRole::Owner).await;
    let org = Resource::org(org_id);

    for (ceiling, admin, owner) in [
        (RoleCeiling::Viewer, false, false),
        (RoleCeiling::Member, false, false),
        (RoleCeiling::Admin, true, false),
        (RoleCeiling::Owner, true, true),
    ] {
        let shape = TokenShape {
            all_access: false,
            platform: false,
            grants: vec![org_wide(org_id, ceiling)],
        };
        let facts = load_facts_as_token(&conn, user_id, &email, shape).await;

        assert!(facts.member_orgs.contains(&org_id), "{ceiling:?}: a member");
        assert_eq!(facts.admin_orgs.contains(&org_id), admin, "{ceiling:?}");
        assert_eq!(facts.owned_orgs.contains(&org_id), owner, "{ceiling:?}");
        assert!(allows(&facts, Action::OrgRead, &org), "{ceiling:?}: reads");
        assert_eq!(
            allows(&facts, Action::MemberInvite, &org),
            admin,
            "{ceiling:?}: the org-admin ring"
        );
        assert_eq!(
            allows(&facts, Action::OrgOwnerManage, &org),
            owner,
            "{ceiling:?}: the owner-only ring"
        );
    }
}

/// No grant on the target decides like a non-member — even though the user is
/// the Owner there. And a workspace grant is not an org grant.
#[tokio::test]
async fn loader_gives_a_token_nothing_outside_its_grants() {
    use oxy_authz::RoleCeiling;
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");
    let (user_id, email) = seed_user(&conn).await;
    let granted = seed_org(&conn).await;
    let other = seed_org(&conn).await;
    for org in [granted, other] {
        seed_membership(&conn, org, user_id, org_members::OrgRole::Owner).await;
    }
    let (ws_granted, ws_sibling) = (Uuid::new_v4(), Uuid::new_v4());

    let shape = TokenShape {
        all_access: false,
        platform: false,
        grants: vec![oxy_authz::TokenGrant {
            org_id: granted,
            workspace_id: Some(ws_granted),
            ceiling: RoleCeiling::Owner,
        }],
    };
    let facts = load_facts_as_token(&conn, user_id, &email, shape).await;

    assert!(facts.member_orgs.contains(&granted));
    for set in [&facts.member_orgs, &facts.admin_orgs, &facts.owned_orgs] {
        assert!(!set.contains(&other), "no standing in an org with no grant");
    }
    assert!(
        !allows(&facts, Action::OrgRead, &Resource::org(other)),
        "an org outside the grants reads as a non-member's"
    );
    assert!(
        !allows(&facts, Action::OrgRead, &Resource::org(granted)),
        "a workspace grant does not cover the org's own routes"
    );
    assert!(allows(
        &facts,
        Action::WorkspaceEdit,
        &Resource::workspace(ws_granted, granted)
    ));
    assert!(
        !allows(
            &facts,
            Action::WorkspaceEdit,
            &Resource::workspace(ws_sibling, granted)
        ),
        "a sibling workspace in the same org is not covered"
    );

    // The same user's session holds all of it.
    let session = load_principal_facts(&conn, user_id, &email).await.unwrap();
    assert!(allows(&session, Action::OrgRead, &Resource::org(other)));
    assert!(allows(
        &session,
        Action::WorkspaceEdit,
        &Resource::workspace(ws_sibling, granted)
    ));
}

/// `platform = false` decides like a user with no standing; `platform = true`
/// carries it, bounded to the grants' orgs when the token is grant-bound.
#[tokio::test]
async fn loader_carries_staff_standing_only_on_a_platform_token() {
    use oxy_authz::RoleCeiling;
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL unset");
        return;
    }
    let conn = establish_connection().await.expect("db connect");
    let (user_id, email) = seed_user(&conn).await;
    seed_app_admin(&conn, &email).await;
    let (granted, other) = (seed_org(&conn).await, seed_org(&conn).await);

    let session = load_principal_facts(&conn, user_id, &email).await.unwrap();
    assert!(session.is_staff(), "the seeded grant makes the user staff");

    let all_access = |platform| TokenShape {
        all_access: true,
        platform,
        grants: Vec::new(),
    };
    let without = load_facts_as_token(&conn, user_id, &email, all_access(false)).await;
    assert!(
        !without.is_staff(),
        "platform=false: nobody to the platform"
    );
    assert!(!allows(
        &without,
        Action::PlatformOps,
        &Resource::platform()
    ));

    let with = load_facts_as_token(&conn, user_id, &email, all_access(true)).await;
    assert!(with.is_staff());
    assert!(allows(&with, Action::PlatformOps, &Resource::platform()));
    let scope = with.platform.as_ref().map(|s| s.scope.clone());
    assert!(
        scope.is_some_and(|s| s.is_all()),
        "an all-access platform token keeps its owner's scope"
    );

    let bound = TokenShape {
        all_access: false,
        platform: true,
        grants: vec![org_wide(granted, RoleCeiling::Owner)],
    };
    let bound = load_facts_as_token(&conn, user_id, &email, bound).await;
    let scope = bound
        .platform
        .as_ref()
        .map(|s| s.scope.clone())
        .expect("a grant-bound platform token keeps a standing");
    assert!(scope.covers(granted));
    assert!(
        !scope.covers(other),
        "its staff reach is fenced to the orgs it was granted"
    );
}

// `loader_gives_a_legacy_key_exactly_the_sessions_facts` stood here: §3.5's hard
// constraint that a legacy credential narrows nothing, its facts being the
// session's whatever its row said.
//
// There is no longer any such credential to load facts for. `CredentialContext`
// has no `legacy_api_key_id` and `StoredKind::LegacyKey` never reaches the
// loader, because admission refuses a row that mirrors `api_keys` before a
// context is built at all (`admission::is_legacy_row`). The nearest live
// assertion is `legacy_removed`, which pins the refusal itself.

// ── A failed read fails the whole load ───────────────────────────────────────
//
// The loader runs the reads that do not consume each other's results at once
// (`try_join!`). These prove that running them together did not turn a failed
// read into an absent fact: with any ONE table the loader reads made unreadable,
// the load is `None` (unknown), never `Some` with that table's set empty, which
// `enforce` would read as "belongs to nothing".
//
// The fault is real, not mocked. For one connection only, the table is shadowed
// by a same-named table with none of its columns, in a schema ahead of `public`
// on that connection's `search_path`, so the loader's own query fails in
// Postgres the way a broken table would. Every other read on that connection
// still succeeds, which the control case proves.

/// The tables the loader's own reads touch, for a user [`seed_every_read`]
/// seeds. Not `partner_grants`: `partner_authz` collapses a failed partner read
/// to "no standing" by design (see the NOTE in the loader), and a user with no
/// partner org never reaches its other tables.
const LOADER_TABLES: &[&str] = &[
    "org_members",
    "app_admins",
    "workspace_members",
    "workspace_factory_grants",
    "app_members",
    "org_team_members",
    "app_team_grants",
    "org_frontline_members",
    // The frontline workspace-grant join (`app_members` ⋈ `apps`).
    "apps",
];

/// A user for whom every read in [`LOADER_TABLES`] runs: an org member holding
/// an app directly and through a team (so `app_team_grants` is read), and an
/// active frontline worker (so the workspace-grant join is read). Fresh each
/// time, so no cached platform read stands in for the `app_admins` query.
async fn seed_every_read(conn: &DatabaseConnection) -> (Uuid, String, Uuid, Uuid) {
    let (user_id, email) = seed_user(conn).await;
    let org_id = seed_org(conn).await;
    seed_membership(conn, org_id, user_id, org_members::OrgRole::Member).await;
    let app_id = seed_app(conn, org_id, true).await;
    seed_app_member(conn, app_id, user_id, "member").await;
    let team = seed_team(conn, org_id).await;
    seed_team_member(conn, team, user_id).await;
    seed_team_grant(conn, app_id, team, "admin").await;
    entity::org_frontline_members::ActiveModel {
        org_id: ActiveValue::Set(org_id),
        user_id: ActiveValue::Set(user_id),
        status: ActiveValue::Set(entity::org_frontline_members::STATUS_ACTIVE.into()),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed frontline standing");
    (user_id, email, org_id, app_id)
}

/// A connection whose `search_path` puts a fresh schema ahead of `public`, with
/// `shadowed` (if any) created there as a table the loader cannot read. Returns
/// the connection and the schema, which [`drop_shadow`] removes.
async fn connect_shadowing(
    admin: &DatabaseConnection,
    shadowed: Option<&str>,
) -> (DatabaseConnection, String) {
    use sea_orm::ConnectionTrait;
    let schema = format!("authz_shadow_{}", Uuid::new_v4().simple());
    admin
        .execute_unprepared(&format!(r#"CREATE SCHEMA "{schema}""#))
        .await
        .expect("create shadow schema");
    if let Some(table) = shadowed {
        admin
            .execute_unprepared(&format!(
                r#"CREATE TABLE "{schema}"."{table}" (shadow integer)"#
            ))
            .await
            .expect("create shadow table");
    }
    let url = std::env::var("OXY_DATABASE_URL").expect("OXY_DATABASE_URL");
    let mut options = sea_orm::ConnectOptions::new(url);
    options
        .set_schema_search_path(format!("{schema},public"))
        .max_connections(8);
    let conn = sea_orm::Database::connect(options)
        .await
        .expect("connect with the shadow schema first");
    (conn, schema)
}

async fn drop_shadow(admin: &DatabaseConnection, conn: DatabaseConnection, schema: &str) {
    use sea_orm::ConnectionTrait;
    conn.close().await.expect("close the shadowed connection");
    admin
        .execute_unprepared(&format!(r#"DROP SCHEMA "{schema}" CASCADE"#))
        .await
        .expect("drop shadow schema");
}

#[tokio::test]
async fn loader_fails_the_whole_load_when_any_one_read_fails() {
    if db_unavailable() {
        eprintln!("skipping: OXY_DATABASE_URL not set");
        return;
    }
    let admin = establish_connection().await.expect("connect");

    // Control: the same kind of connection with nothing shadowed loads, and the
    // seeded user reaches the facts every read in the list feeds.
    let (user_id, email, org_id, app_id) = seed_every_read(&admin).await;
    let (conn, schema) = connect_shadowing(&admin, None).await;
    let facts = load_principal_facts(&conn, user_id, &email).await;
    drop_shadow(&admin, conn, &schema).await;
    let facts = facts.expect("with nothing shadowed, every read succeeds");
    assert!(facts.member_orgs.contains(&org_id));
    assert!(
        facts.app_admin_memberships.contains(&app_id),
        "the team grant was read"
    );
    assert!(
        facts.frontline_orgs.contains(&org_id),
        "the frontline standing was read"
    );

    let mut loaded_anyway = Vec::new();
    for table in LOADER_TABLES {
        let (user_id, email, _, _) = seed_every_read(&admin).await;
        let (conn, schema) = connect_shadowing(&admin, Some(table)).await;
        let facts = load_principal_facts(&conn, user_id, &email).await;
        drop_shadow(&admin, conn, &schema).await;
        if facts.is_some() {
            loaded_anyway.push(*table);
        }
    }
    assert!(
        loaded_anyway.is_empty(),
        "a failed read of {loaded_anyway:?} still produced facts: the loader must answer \
         None (unknown) when any of its reads fails, never facts with that set empty"
    );
}
