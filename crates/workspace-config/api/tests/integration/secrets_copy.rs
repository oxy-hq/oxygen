//! `POST /admin/secrets/copy`: a workspace secret copied to another workspace by
//! name, the server holding the value and no client ever seeing it.
//!
//! The access rule under test is the one the handler's header states: the caller
//! needs staff reach (the assume-role door) over BOTH workspaces' orgs, and must be
//! able to reveal in the source by hand. The handler is called directly, as the
//! staff-scope suites do, with the reach the staff gate would record
//! (`fixture::scope_of`); the door and the acting block are `oxy-server`'s to prove.
//! Every value is read back through the secret manager, never over HTTP.

use axum::Json;
use axum::http::StatusCode;
use entity::audit_events;
use entity::org_members::OrgRole;
use oxy_api_workspace_config::secrets_copy::{self, CopySecretRequest};
use oxy_authz::AuthenticatedUser;
use oxy_platform::secrets::secret_manager::{CreateSecretParams, SecretManagerService};
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::fixture::{Reply, World, grant, grant_as, member_of, reply, scope_of, seed_user, world};

const VALUE: &str = "sk-live-0123456789-the-model-key";
const NAME: &str = "ANTHROPIC_API_KEY";

/// A world with the encryption key fixed and `NAME` set in org A's workspace.
async fn set_up() -> World {
    // SAFETY: nextest runs each test in its own process (`world` asserts it).
    unsafe {
        std::env::set_var(
            "OXY_ENCRYPTION_KEY",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        );
    }
    let w = world().await;
    put(&w.db, w.ws_a, NAME, VALUE, w.unbounded.id).await;
    w
}

async fn put(db: &DatabaseConnection, workspace: Uuid, name: &str, value: &str, by: Uuid) {
    SecretManagerService::new(workspace)
        .create_secret(
            db,
            CreateSecretParams {
                name: name.to_string(),
                value: value.to_string(),
                description: Some("the model key".to_string()),
                created_by: by,
            },
        )
        .await
        .expect("seed secret");
}

async fn value_in(workspace: Uuid, name: &str) -> Option<String> {
    SecretManagerService::new(workspace).get_secret(name).await
}

fn request(from: Uuid, to: Uuid, name: &str, overwrite: bool) -> Value {
    json!({
        "from_workspace_id": from,
        "to_workspace_id": to,
        "name": name,
        "reason": "set up the customer's staging workspace",
        "overwrite": overwrite,
    })
}

/// What the route answers `caller` for `body`.
async fn copy(w: &World, caller: &AuthenticatedUser, body: Value) -> Reply {
    let request: CopySecretRequest = serde_json::from_value(body).expect("a request body");
    reply(
        secrets_copy::copy_secret(
            RequestActor::session(caller.clone()),
            scope_of(&w.db, caller).await,
            Json(request),
        )
        .await,
    )
    .await
}

/// A `global_admin` bounded to exactly `orgs`.
async fn staff_of(w: &World, email: &str, orgs: &[Uuid]) -> AuthenticatedUser {
    let user = seed_user(&w.db, email).await;
    grant(&w.db, email, Some(orgs)).await;
    user
}

#[tokio::test]
async fn staff_scoped_to_both_orgs_copies_and_the_stored_value_is_equal() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;

    let answer = copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await;

    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.body["name"], NAME);
    assert_eq!(answer.body["workspace_id"], w.ws_b.to_string());
    assert_eq!(answer.body["outcome"], "created");
    assert!(answer.body["id"].is_string());
    assert_eq!(
        answer.body.as_object().map(|o| o.len()),
        Some(4),
        "the response carries id, name, workspace_id and the outcome, nothing else"
    );
    assert_eq!(value_in(w.ws_b, NAME).await.as_deref(), Some(VALUE));
    assert_eq!(
        value_in(w.ws_a, NAME).await.as_deref(),
        Some(VALUE),
        "the source keeps its value"
    );
}

#[tokio::test]
async fn an_all_orgs_grant_copies_too() {
    let w = set_up().await;
    let answer = copy(&w, &w.unbounded, request(w.ws_a, w.ws_b, NAME, false)).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(value_in(w.ws_b, NAME).await.as_deref(), Some(VALUE));
}

#[tokio::test]
async fn the_global_owner_copies_too() {
    // One world per test: the handler reads the process-wide pool, which points at
    // the database the first `world()` made.
    let w = set_up().await;
    let answer = copy(&w, &w.owner, request(w.ws_a, w.ws_b, NAME, false)).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(value_in(w.ws_b, NAME).await.as_deref(), Some(VALUE));
}

#[tokio::test]
async fn staff_scoped_to_only_one_org_gets_not_found_in_either_direction() {
    let w = set_up().await;
    // `bounded` reaches org A only. A -> B names an org it cannot see; B -> A
    // reads a workspace it cannot see.
    let forward = copy(&w, &w.bounded, request(w.ws_a, w.ws_b, NAME, false)).await;
    assert_eq!(forward.status, StatusCode::NOT_FOUND, "{}", forward.body);
    put(&w.db, w.ws_b, "B_ONLY", "b-value", w.unbounded.id).await;
    let backward = copy(&w, &w.bounded, request(w.ws_b, w.ws_a, "B_ONLY", false)).await;
    assert_eq!(backward.status, StatusCode::NOT_FOUND, "{}", backward.body);
    assert_eq!(value_in(w.ws_b, NAME).await, None, "nothing was written");
    assert_eq!(
        value_in(w.ws_a, "B_ONLY").await,
        None,
        "nothing was written"
    );
    // An unknown workspace answers exactly like an out-of-scope one.
    let unknown = copy(&w, &w.bounded, request(w.ws_a, Uuid::new_v4(), NAME, false)).await;
    assert_eq!(unknown.status, forward.status);
    assert_eq!(unknown.body, forward.body);
}

#[tokio::test]
async fn an_org_admin_of_both_with_no_platform_standing_is_refused() {
    let w = set_up().await;
    let admin = seed_user(&w.db, "admin@customer.test").await;
    member_of(&w.db, admin.id, w.org_a, OrgRole::Admin).await;
    member_of(&w.db, admin.id, w.org_b, OrgRole::Owner).await;

    let answer = copy(&w, &admin, request(w.ws_a, w.ws_b, NAME, false)).await;

    assert!(
        matches!(answer.status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "a customer admin copied a secret: {} {}",
        answer.status,
        answer.body
    );
    assert_eq!(value_in(w.ws_b, NAME).await, None);
}

#[tokio::test]
async fn an_app_operator_is_refused_even_over_every_org() {
    let w = set_up().await;
    let operator = seed_user(&w.db, "operator@staff-scope.test").await;
    grant_as(&w.db, "operator@staff-scope.test", "app_operator", None).await;

    let answer = copy(&w, &operator, request(w.ws_a, w.ws_b, NAME, false)).await;

    assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", answer.body);
    assert_eq!(value_in(w.ws_b, NAME).await, None);
}

#[tokio::test]
async fn staff_who_is_a_plain_member_of_the_source_org_cannot_copy_from_it() {
    // A real membership wins over the synthetic owner an assume session would give,
    // so by hand this caller reveals nothing in org A. The copy must not either.
    let w = set_up().await;
    let staff = staff_of(&w, "member@staff-scope.test", &[w.org_a, w.org_b]).await;
    member_of(&w.db, staff.id, w.org_a, OrgRole::Member).await;

    let answer = copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await;

    assert_eq!(answer.status, StatusCode::FORBIDDEN, "{}", answer.body);
    assert_eq!(value_in(w.ws_b, NAME).await, None);
}

#[tokio::test]
async fn an_existing_name_is_refused_without_overwrite_and_replaced_with_it() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;
    put(
        &w.db,
        w.ws_b,
        NAME,
        "the-old-destination-value",
        w.unbounded.id,
    )
    .await;
    let before = SecretManagerService::new(w.ws_b)
        .list_secrets(&w.db)
        .await
        .expect("rows")
        .into_iter()
        .find(|s| s.name == NAME)
        .expect("the destination row");

    let refused = copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(
        value_in(w.ws_b, NAME).await.as_deref(),
        Some("the-old-destination-value"),
        "a refused copy changes nothing"
    );

    let replaced = copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, true)).await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    assert_eq!(replaced.body["outcome"], "replaced");
    assert_eq!(
        replaced.body["id"],
        before.id.to_string(),
        "the row is kept"
    );
    assert_eq!(value_in(w.ws_b, NAME).await.as_deref(), Some(VALUE));
}

#[tokio::test]
async fn the_same_workspace_a_slash_name_and_a_missing_reason_are_refused() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;
    let same = copy(&w, &staff, request(w.ws_a, w.ws_a, NAME, false)).await;
    assert_eq!(same.status, StatusCode::BAD_REQUEST, "{}", same.body);

    let app_scoped = format!("apps/{}/KEY", Uuid::new_v4());
    let slash = copy(&w, &staff, request(w.ws_a, w.ws_b, &app_scoped, false)).await;
    assert_eq!(
        slash.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        slash.body
    );

    for reason in ["", "   "] {
        let mut body = request(w.ws_a, w.ws_b, NAME, false);
        body["reason"] = json!(reason);
        let answer = copy(&w, &staff, body).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "reason {reason:?}");
    }
    assert_eq!(value_in(w.ws_b, NAME).await, None, "nothing was written");
}

#[tokio::test]
async fn a_missing_source_secret_is_404_naming_it_and_listing_no_other() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;
    put(
        &w.db,
        w.ws_a,
        "SOME_OTHER_SECRET",
        "other-value",
        w.unbounded.id,
    )
    .await;

    let answer = copy(&w, &staff, request(w.ws_a, w.ws_b, "NO_SUCH_SECRET", false)).await;

    assert_eq!(answer.status, StatusCode::NOT_FOUND, "{}", answer.body);
    let text = answer.body.to_string();
    assert!(text.contains("NO_SUCH_SECRET"), "{text}");
    assert!(
        !text.contains("SOME_OTHER_SECRET") && !text.contains(NAME),
        "{text}"
    );
}

#[tokio::test]
async fn both_workspaces_get_an_audit_row_with_the_reason() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;
    let answer = copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);

    let rows = audit_rows(&w.db).await;
    assert_eq!(rows.len(), 2, "one row per workspace: {rows:#?}");
    for (ws, org) in [(w.ws_a, w.org_a), (w.ws_b, w.org_b)] {
        let row = rows
            .iter()
            .find(|r| r.workspace_id == Some(ws))
            .unwrap_or_else(|| panic!("no audit row on workspace {ws}"));
        assert_eq!(row.org_id, Some(org));
        assert_eq!(row.actor_email, "both@staff-scope.test");
        assert_eq!(
            row.reason.as_deref(),
            Some("set up the customer's staging workspace")
        );
        assert_eq!(row.metadata["secret_name"], NAME);
        assert_eq!(row.metadata["from_workspace_id"], w.ws_a.to_string());
        assert_eq!(row.metadata["to_workspace_id"], w.ws_b.to_string());
        assert_eq!(row.metadata["result"], "created");
    }
}

#[tokio::test]
async fn the_value_appears_in_no_response_error_or_audit_row() {
    let w = set_up().await;
    let staff = staff_of(&w, "both@staff-scope.test", &[w.org_a, w.org_b]).await;
    let mut bodies = vec![];

    // A success, a replace, and each refusal and failure the route can answer.
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await);
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, false)).await);
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_b, NAME, true)).await);
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_a, NAME, false)).await);
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_b, "MISSING", false)).await);
    bodies.push(copy(&w, &staff, request(w.ws_a, w.ws_b, "a/b", false)).await);
    bodies.push(copy(&w, &w.bounded, request(w.ws_a, w.ws_b, NAME, false)).await);
    let statuses: Vec<_> = bodies.iter().map(|b| b.status.as_u16()).collect();
    assert_eq!(
        statuses,
        [200, 409, 200, 400, 404, 422, 404],
        "the cases ran"
    );

    for (i, body) in bodies.iter().enumerate() {
        assert!(
            !body.body.to_string().contains(VALUE),
            "answer {i} leaked the value: {}",
            body.body
        );
    }
    for row in audit_rows(&w.db).await {
        let text = serde_json::to_string(&row).expect("a row serializes");
        assert!(
            !text.contains(VALUE),
            "an audit row leaked the value: {text}"
        );
    }
}

async fn audit_rows(db: &DatabaseConnection) -> Vec<audit_events::Model> {
    audit_events::Entity::find()
        .filter(audit_events::Column::Action.eq("admin.secret.copied"))
        .all(db)
        .await
        .expect("audit rows")
}
