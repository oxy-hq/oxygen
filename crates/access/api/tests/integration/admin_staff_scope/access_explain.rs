//! `POST /admin/access/explain` and `GET /admin/access/catalog`: the verdict is the
//! model's, the target is fenced as a by-id read is, and a bad request is a 400 with
//! a stable code.

use axum::Json;
use axum::http::StatusCode;
use entity::org_members::OrgRole;
use oxy_api_admin::access_catalog::catalog;
use oxy_api_admin::access_explain::{ExplainBody, explain_access};
use serde_json::{Value, json};

use super::fixture::{Reply, World, member_of, reply, scope_of, seed_user, world};

fn request(user: uuid::Uuid, action: &str, kind: &str, id: Option<uuid::Uuid>) -> Value {
    json!({"user_id": user, "action": action, "target": {"kind": kind, "id": id}})
}

async fn ask(w: &World, caller: &oxy_authz::AuthenticatedUser, body: Value) -> Reply {
    let scope = scope_of(&w.db, caller).await;
    let body: ExplainBody = serde_json::from_value(body).expect("an explain body");
    reply(explain_access(scope, Json(body)).await).await
}

fn facts(of: &Value, key: &str) -> Vec<String> {
    of[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} in {of}"))
        .iter()
        .map(|f| f["fact"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn an_org_owner_is_explained_by_the_owner_fact() {
    let w = world().await;
    let person = seed_user(&w.db, "owner-person@staff-scope.test").await;
    member_of(&w.db, person.id, w.org_a, OrgRole::Owner).await;

    let got = ask(
        &w,
        &w.unbounded,
        request(person.id, "org_owner_manage", "org", Some(w.org_a)),
    )
    .await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    assert_eq!(got.body["allowed"], true);
    assert_eq!(got.body["ring"], "owner_only");
    assert_eq!(facts(&got.body, "necessary"), vec!["org_owner"]);
    assert_eq!(got.body["necessary"][0]["label"], "Owner of this org");
    assert!(got.body["admits"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(got.body["caveats"].as_array().unwrap().len() >= 2);

    // The same person, asked of the other org, holds nothing there.
    let other = ask(
        &w,
        &w.unbounded,
        request(person.id, "org_owner_manage", "org", Some(w.org_b)),
    )
    .await;
    assert_eq!(other.body["allowed"], false);
    assert!(facts(&other.body, "necessary").is_empty());
}

#[tokio::test]
async fn a_stranger_is_denied_and_holds_nothing() {
    let w = world().await;
    let stranger = seed_user(&w.db, "stranger@staff-scope.test").await;
    let got = ask(
        &w,
        &w.unbounded,
        request(stranger.id, "member_invite", "org", Some(w.org_a)),
    )
    .await;
    assert_eq!(got.status, StatusCode::OK);
    assert_eq!(got.body["allowed"], false);
    assert_eq!(got.body["ring"], "org_admin");
    assert!(facts(&got.body, "holds").is_empty());
    assert!(facts(&got.body, "blocked_by").is_empty());
}

#[tokio::test]
async fn a_workspace_target_resolves_its_org_from_the_row() {
    let w = world().await;
    let admin = seed_user(&w.db, "ws-admin@staff-scope.test").await;
    member_of(&w.db, admin.id, w.org_a, OrgRole::Admin).await;
    let got = ask(
        &w,
        &w.unbounded,
        request(admin.id, "workspace_manage", "workspace", Some(w.ws_a)),
    )
    .await;
    assert_eq!(got.body["allowed"], true, "{}", got.body);
    // Asked of the other org's workspace, the same person is a stranger.
    let denied = ask(
        &w,
        &w.unbounded,
        request(admin.id, "workspace_manage", "workspace", Some(w.ws_b)),
    )
    .await;
    assert_eq!(denied.body["allowed"], false);
}

#[tokio::test]
async fn a_bounded_grant_explains_only_inside_its_reach() {
    let w = world().await;
    let in_a = seed_user(&w.db, "in-a@staff-scope.test").await;
    member_of(&w.db, in_a.id, w.org_a, OrgRole::Member).await;
    let in_b = seed_user(&w.db, "in-b@staff-scope.test").await;
    member_of(&w.db, in_b.id, w.org_b, OrgRole::Member).await;

    let own = ask(
        &w,
        &w.bounded,
        request(in_a.id, "org_read", "org", Some(w.org_a)),
    )
    .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.body);
    assert_eq!(own.body["allowed"], true);

    // The other org is the 404 a missing one gets.
    let theirs = ask(
        &w,
        &w.bounded,
        request(in_a.id, "org_read", "org", Some(w.org_b)),
    )
    .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    let their_workspace = ask(
        &w,
        &w.bounded,
        request(in_a.id, "workspace_edit", "workspace", Some(w.ws_b)),
    )
    .await;
    assert_eq!(their_workspace.status, StatusCode::NOT_FOUND);
    // So is a person it cannot already see.
    let unseen = ask(
        &w,
        &w.bounded,
        request(in_b.id, "org_read", "org", Some(w.org_a)),
    )
    .await;
    assert_eq!(unseen.status, StatusCode::NOT_FOUND);
    // The unbounded grant reaches both.
    let all = ask(
        &w,
        &w.unbounded,
        request(in_a.id, "org_read", "org", Some(w.org_b)),
    )
    .await;
    assert_eq!(all.status, StatusCode::OK);
}

#[tokio::test]
async fn a_bad_request_is_a_400_with_a_stable_code() {
    let w = world().await;
    let person = seed_user(&w.db, "bad@staff-scope.test").await;
    let code = |got: &Reply| got.body["code"].as_str().unwrap_or_default().to_string();

    let unknown = ask(
        &w,
        &w.unbounded,
        request(person.id, "no_such_action", "org", Some(w.org_a)),
    )
    .await;
    assert_eq!(
        (unknown.status, code(&unknown)),
        (StatusCode::BAD_REQUEST, "unknown_action".into())
    );
    let mismatch = ask(
        &w,
        &w.unbounded,
        request(person.id, "org_read", "platform", None),
    )
    .await;
    assert_eq!(
        (mismatch.status, code(&mismatch)),
        (StatusCode::BAD_REQUEST, "target_mismatch".into())
    );
    let no_id = ask(
        &w,
        &w.unbounded,
        request(person.id, "org_read", "org", None),
    )
    .await;
    assert_eq!(
        (no_id.status, code(&no_id)),
        (StatusCode::BAD_REQUEST, "target_id_required".into())
    );
    let kind = ask(
        &w,
        &w.unbounded,
        request(person.id, "org_read", "galaxy", None),
    )
    .await;
    assert_eq!(
        (kind.status, code(&kind)),
        (StatusCode::BAD_REQUEST, "unknown_target_kind".into())
    );
    let other = ask(
        &w,
        &w.unbounded,
        request(person.id, "namespace_delete", "other", None),
    )
    .await;
    assert_eq!(
        (other.status, code(&other)),
        (StatusCode::BAD_REQUEST, "target_not_supported".into())
    );
    let mut env = request(person.id, "app_access", "app", Some(uuid::Uuid::new_v4()));
    env["environment"] = json!("moon");
    let env = ask(&w, &w.unbounded, env).await;
    assert_eq!(
        (env.status, code(&env)),
        (StatusCode::BAD_REQUEST, "unknown_environment".into())
    );
    // A platform target needs no id, and the person's staff grant shows.
    let staff = ask(
        &w,
        &w.unbounded,
        request(w.unbounded.id, "platform_ops", "platform", None),
    )
    .await;
    assert_eq!(staff.body["allowed"], true, "{}", staff.body);
    assert_eq!(facts(&staff.body, "necessary"), vec!["platform_grant"]);
    assert_eq!(
        staff.body["necessary"][0]["label"],
        "Staff grant: Global Admin over all orgs"
    );
}

#[tokio::test]
async fn the_catalog_is_the_models_own_vocabulary() {
    let got = reply(catalog().await).await;
    let ids = |key: &str| -> Vec<String> {
        got.body[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        ids("roles"),
        vec!["global_admin", "app_operator", "app_checker"]
    );
    assert_eq!(ids("capabilities").len(), oxy_authz::Cap::ALL.len());
    assert_eq!(ids("actions").len(), oxy_authz::Action::ALL.len());
    let checker = &got.body["roles"][2];
    assert_eq!(checker["grantable"], false);
    assert_eq!(checker["capabilities"], json!(["check_apps"]));
    let manage_billing = got.body["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "manage_billing")
        .unwrap();
    assert_eq!(manage_billing["partner"], true);
    let operate = got.body["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "platform_operate")
        .unwrap();
    assert_eq!(operate["target"], "platform");
}
