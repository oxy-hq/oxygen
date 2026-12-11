//! Who reaches the sandbox management routes (`sandbox_routes` drives what
//! they do): each handler's own refusals — a caller without non-production
//! reach, a publish token — and the staff console's layers in front of them:
//! a caller with no platform standing, an operator whose grant reaches
//! another org, and that production mounts the routes inside those layers.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::{Extension, Json};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_authn::user::LOCAL_GUEST_EMAIL;
use oxy_authz::AuthenticatedUser;
use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::SandboxError;
use oxy_server::custom_apps_environments_door::custom_apps_sandboxes::handlers::{
    self, CreateEnvironmentRequest,
};
use oxy_surface_core::audit::RequestActor;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::app_environments::seed_sandbox;
use crate::custom_app_functions_fixture::seeded_tenant;
use crate::sandbox_routes::{published_app, sandbox_rows, send, staffed_app};

fn caller(id: Uuid, email: &str) -> AuthenticatedUserExtractor {
    AuthenticatedUserExtractor(AuthenticatedUser {
        id,
        email: Some(email.to_string()),
        name: "Sandboxes".to_string(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    })
}

async fn refusal(result: Result<impl IntoResponse, SandboxError>) -> (StatusCode, String) {
    let error = result.map(|_| ()).expect_err("refused");
    (error.status(), error.code().to_string())
}

/// Past the console's own guards, each handler still decides for itself:
/// a caller oxy-authz does not let open the app's non-production
/// environments is `403 non_production_refused`, and a publish token is
/// `403 publish_token_refused` whoever minted it. Nothing is created.
#[tokio::test]
async fn a_caller_without_reach_and_a_publish_token_are_refused_by_every_handler() {
    let t = seeded_tenant().await;
    let app = staffed_app(&t).await;
    seed_sandbox(&t.db, app, "dev-a1", t.guest_id).await;
    let request = |name: &str| {
        Json(CreateEnvironmentRequest {
            name: name.to_string(),
            ..Default::default()
        })
    };
    let named = || Path((app, "dev-a1".to_string()));

    let tenant = || caller(Uuid::new_v4(), "tenant-admin@customer.example");
    let expected = (StatusCode::FORBIDDEN, "non_production_refused".to_string());
    assert_eq!(
        refusal(handlers::list(tenant(), None, Path(app)).await).await,
        expected
    );
    assert_eq!(
        refusal(
            handlers::create(
                (
                    State(crate::publisher()),
                    axum::extract::State(oxy_server::runtime_host::task_queue()),
                    RequestActor::session(tenant().0)
                ),
                None,
                None,
                Path(app),
                request("dev-b2")
            )
            .await
        )
        .await,
        expected
    );
    assert_eq!(
        refusal(handlers::show(tenant(), None, named()).await).await,
        expected
    );
    assert_eq!(
        refusal(
            handlers::delete(
                axum::extract::State(oxy_server::runtime_host::task_queue()),
                RequestActor::session(tenant().0),
                None,
                named()
            )
            .await
        )
        .await,
        expected
    );

    let staff = || caller(t.guest_id, LOCAL_GUEST_EMAIL);
    let token = || {
        Some(Extension(AppPublishTokenAuth {
            token_id: Uuid::new_v4(),
            app_id: Some(app),
            machine_identity: None,
        }))
    };
    let expected = (StatusCode::FORBIDDEN, "publish_token_refused".to_string());
    assert_eq!(
        refusal(handlers::list(staff(), token(), Path(app)).await).await,
        expected
    );
    assert_eq!(
        refusal(
            handlers::create(
                (
                    State(crate::publisher()),
                    axum::extract::State(oxy_server::runtime_host::task_queue()),
                    RequestActor::session(staff().0)
                ),
                token(),
                None,
                Path(app),
                request("dev-b2")
            )
            .await
        )
        .await,
        expected
    );
    assert_eq!(
        refusal(handlers::show(staff(), token(), named()).await).await,
        expected
    );
    assert_eq!(
        refusal(
            handlers::delete(
                axum::extract::State(oxy_server::runtime_host::task_queue()),
                RequestActor::session(staff().0),
                token(),
                named()
            )
            .await
        )
        .await,
        expected
    );

    assert_eq!(
        sandbox_rows(&t.db, app).await,
        vec![("dev-a1".to_string(), false, false)],
        "nothing was created or marked"
    );
    // Control: the same staff caller without the token is let through.
    let _shown = handlers::show(staff(), None, named()).await.expect("staff");
}

/// Without platform standing the console's own layers answer first, with
/// no body — the handler is never reached.
#[tokio::test]
async fn the_console_guards_refuse_a_caller_who_is_not_staff() {
    let t = seeded_tenant().await;
    let app = published_app(&t).await;
    let (status, body) = send("GET", &format!("{app}/environments"), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body, Value::Null, "a router layer's refusal has no body");
    let (status, _) = send(
        "POST",
        &format!("{app}/environments"),
        Some(json!({ "name": "dev-a1" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(sandbox_rows(&t.db, app).await.is_empty());
}

/// Platform standing for the guest that reaches `orgs` and no other: an
/// App Operator's grant, scoped.
async fn scope_guest_to(db: &DatabaseConnection, orgs: &[Uuid]) {
    use sea_orm::{ActiveModelTrait, ActiveValue};
    let grant = Uuid::new_v4();
    entity::app_admins::ActiveModel {
        id: ActiveValue::Set(grant),
        email: ActiveValue::Set(LOCAL_GUEST_EMAIL.to_string()),
        granted_by: ActiveValue::Set(None),
        created_at: ActiveValue::NotSet,
        role: ActiveValue::Set("app_operator".to_string()),
        scope_all: ActiveValue::Set(false),
        updated_at: ActiveValue::NotSet,
    }
    .insert(db)
    .await
    .expect("seed the grant");
    for org in orgs {
        entity::app_admin_scope_orgs::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            app_admin_id: ActiveValue::Set(grant),
            org_id: ActiveValue::Set(*org),
            created_at: ActiveValue::NotSet,
            created_by: ActiveValue::Set(None),
        }
        .insert(db)
        .await
        .expect("seed the grant's scope");
    }
}

/// An App Operator whose grant reaches another org is told the app is not
/// there — the console layer's bare `404`, on every route — and creates
/// nothing. Not `403`: an out-of-scope caller must not learn which apps
/// exist.
#[tokio::test]
async fn an_operator_scoped_to_another_org_finds_no_app() {
    let t = seeded_tenant().await;
    // The grant first: platform standing is cached per email, and the publish
    // below asks for it.
    let elsewhere = crate::custom_app_functions_fixture::throwaway_org(&t).await;
    scope_guest_to(&t.db, &[elsewhere.org_id]).await;
    let app = published_app(&t).await;
    seed_sandbox(&t.db, app, "dev-a1", t.guest_id).await;

    for (method, path, body) in [
        ("GET", format!("{app}/environments"), None),
        (
            "POST",
            format!("{app}/environments"),
            Some(json!({ "name": "dev-b2" })),
        ),
        ("GET", format!("{app}/environments/dev-a1"), None),
        ("DELETE", format!("{app}/environments/dev-a1"), None),
    ] {
        let (status, body) = send(method, &path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        assert_eq!(
            body,
            Value::Null,
            "{method} {path}: a layer's refusal has no body"
        );
    }
    assert_eq!(
        sandbox_rows(&t.db, app).await,
        vec![("dev-a1".to_string(), false, false)],
        "nothing was created or marked"
    );
}

/// The same grant, reaching the app's own org, is let through all four
/// layers and the handler's own check: the control for the test above.
#[tokio::test]
async fn an_operator_scoped_to_the_apps_org_uses_its_sandboxes() {
    let t = seeded_tenant().await;
    // The grant first, as above.
    scope_guest_to(&t.db, &[t.org_id]).await;
    let app = published_app(&t).await;
    let (status, created) = send(
        "POST",
        &format!("{app}/environments"),
        Some(json!({ "name": "dev-a1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, listed) = send("GET", &format!("{app}/environments"), None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
}

/// Production mounts the two paths in the `/customer-apps` nest of this crate's
/// `routes()` (merged by `oxy-server`; the paths themselves are the environments
/// piece's console routes since custom-apps split C6, merged as
/// `environments.console`), **inside** the `admin::apps::guarded(…)` call that
/// [`console`] copies — axum applies a `.layer` only to routes registered
/// before it — and names the app id `id`, which `enforce_app_scope` reads by
/// name.
#[test]
fn the_routes_are_mounted_inside_the_console_guards() {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"),
    )
    .expect("read src/lib.rs");
    // Whole-line comments dropped: they name the symbols and carry parentheses.
    let code = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let nest = code
        .find("\"/customer-apps\",")
        .expect("src/lib.rs mounts the /customer-apps nest");
    // Everything is looked for inside the nest: the same guards also wrap
    // other trees earlier in the file.
    let position = |needle: &str| {
        nest + code[nest..]
            .find(needle)
            .unwrap_or_else(|| panic!("the /customer-apps nest no longer contains {needle:?}"))
    };
    let open = position("admin::apps::guarded(") + "admin::apps::guarded".len();
    let mut depth = 0;
    let close = code[open..]
        .char_indices()
        .find_map(|(at, c)| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(open + at)
        })
        .expect("the guarded( call closes");
    for route in [
        // The sandboxes' routes arrive as the environments piece's console
        // router (custom-apps split C6), merged here inside the stack.
        position(".merge(environments.console)"),
        // The outbox and the live tail are the serve surface's since
        // custom-apps split C7, and "Test notifications" the notifications
        // surface's (notifications contracts PR4): handed in as `console`
        // (`oxy_server::custom_apps_console_routes`) and merged here.
        position(".merge(console)"),
    ] {
        assert!(
            open < route && route < close,
            "a route registered outside `admin::apps::guarded(…)` is not covered by its layers"
        );
    }
    // And that router holds the sandbox routes, under the same `id` name.
    let pieces = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../api-custom-apps-environments/src/lib.rs"),
    )
    .expect("read the environments piece's src/lib.rs");
    let piece = pieces
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let console_at = piece
        .find("pub fn console_routes(")
        .expect("the environments piece builds its console routes");
    let in_console = |needle: &str| {
        assert!(
            piece[console_at..].contains(needle),
            "the environments piece's console routes no longer contain {needle:?}"
        );
    };
    for route in [
        "\"/{id}/environments\",",
        "\"/{id}/environments/{name}\",",
        "\"/{id}/environments/{name}/planes\",",
        "\"/{id}/environments/{name}/reset\",",
    ] {
        in_console(route);
    }
    for handler in ["list", "create", "show", "delete"] {
        in_console(&format!("custom_apps_sandboxes::handlers::{handler})"));
    }
    in_console("custom_apps_sandboxes::planes::set)");
    in_console("custom_apps_sandboxes::reset::reset)");
}

/// The operate surface's console routes (custom-apps split C11b) arrive the way
/// the serve and notifications pieces' do, inside `console`, which
/// [`the_routes_are_mounted_inside_the_console_guards`] finds merged inside
/// the stack (`oxy_server::custom_apps_console_routes` merges them;
/// `custom_app_functions_manual_run_guards` pins that), under the same `id` name.
#[test]
fn the_operate_routes_arrive_in_the_console_hand_in() {
    let operate = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../api-custom-apps-operate/src/lib.rs"),
    )
    .expect("read the operate piece's src/lib.rs");
    let operate = operate
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let operate_console = &operate[operate
        .find("pub fn console_routes(")
        .expect("the operate piece builds its console routes")..];
    for route in [
        "\"/{id}/functions/{name}/runs\",",
        "\"/{id}/invocations\",",
        "\"/{id}/data/tables\",",
        "\"/{id}/data/rows\",",
        "\"/data-flow\",",
    ] {
        assert!(
            operate_console.contains(route),
            "the operate piece's console routes no longer contain {route:?}"
        );
    }
}
